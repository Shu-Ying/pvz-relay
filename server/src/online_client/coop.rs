use std::{
    collections::VecDeque,
    ffi::{CStr, c_char},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio::{sync::Notify, task::JoinHandle, time::{Instant, sleep_until, timeout}};
use tokio_tungstenite::tungstenite::Message;


use super::net::{Endpoint, EndpointInput, endpoint_from_c, open_websocket, runtime};
use crate::coop;

const MAX_QUEUED_INPUTS: usize = 4;
const MAX_V2_OUTGOING_FRAMES: usize = 16;
const MAX_V2_OUTGOING_CONTROL: usize = 16;
const MAX_V2_OUTGOING_AGE: Duration = Duration::from_millis(750);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const WRITE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Buffer {
    server_ms: u16,
    effective_ms: u16,
    generation: u64,
    closed: bool,
    outgoing: VecDeque<Vec<u8>>,
    outgoing_v2_control: VecDeque<Vec<u8>>,
    outgoing_frame_times: VecDeque<Instant>,
    input_deadlines: VecDeque<(u64, Instant)>,
    incoming: VecDeque<Vec<u8>>,
}

fn input_sequence(data: &[u8]) -> Option<u64> {
    coop::Header::read(data)
        .filter(|header| header.kind == coop::Kind::InputCmd)
        .map(|header| header.cmd_seq)
}

impl Buffer {
    // Keep the first deadline even after a write, so a retry cannot extend it.
    fn expire_inputs(&mut self, now: Instant) {
        while let Some(&(seq, deadline)) = self.input_deadlines.front() {
            if deadline > now {
                break;
            }
            self.input_deadlines.pop_front();
            self.outgoing.retain(|data| input_sequence(data) != Some(seq));
        }
    }

    fn expire_v2_frames(&mut self, now: Instant) -> bool {
        if self
            .outgoing_frame_times
            .front()
            .is_some_and(|sent| now.saturating_duration_since(*sent) > MAX_V2_OUTGOING_AGE)
        {
            self.outgoing.clear();
            self.outgoing_frame_times.clear();
            return true;
        }
        false
    }
}

#[derive(Default)]
struct Link {
    buffer: Mutex<Buffer>,
    outgoing: Notify,
}

pub struct Peer {
    link: Arc<Link>,
    task: JoinHandle<()>,
    frame: bool,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const STEPS: [u16; 6] = [17, 25, 33, 50, 67, 100];

#[derive(Default)]
struct Probe {
    step: usize,
    healthy: u8,
}

impl Probe {
    fn observe(&mut self, ms: u128) {
        self.healthy = if ms < 100 { self.healthy + 1 } else { 0 };
        self.step = match ms {
            500.. => 5,
            320.. => self.step.max(4),
            220.. => (self.step + 2).min(5),
            140.. => (self.step + 1).min(5),
            _ if self.healthy >= 5 => {
                self.healthy = 0;
                self.step.saturating_sub(1)
            }
            _ => self.step,
        };
    }

    fn spacing(&self, server: u16) -> u16 {
        STEPS[self.step].max(server)
    }
}

const MAX_FRAME_MESSAGE: usize = 64 * 1024;

fn enqueue(queue: &mut VecDeque<Vec<u8>>, frame: bool, data: Vec<u8>) -> bool {
    if frame {
        if crate::sync_v2::is_v2_wire_packet(&data) {
            if queue.len() >= 128 {
                return false;
            }
        } else {
            queue.clear();
        }
    } else if !coop::prepare_control(queue, &data) {
        return true;
    } else if queue.len() >= coop::QUEUE_LIMIT {
        return false;
    }
    queue.push_back(data);
    true
}

async fn run(link: &Link, address: Endpoint, frame: bool, bind: Vec<u8>) -> Option<()> {
    let (path, limit) = if frame {
        ("/coop/frame", MAX_FRAME_MESSAGE)
    } else {
        ("/coop", coop::MAX_CONTROL)
    };
    let mut ws = timeout(CONNECT_TIMEOUT, open_websocket(&address, path, limit))
        .await
        .ok()?
        .ok()?;
    timeout(WRITE_TIMEOUT, ws.send(Message::Binary(bind.into())))
        .await
        .ok()?
        .ok()?;
    let Message::Binary(bound) = timeout(CONNECT_TIMEOUT, ws.next()).await.ok()??.ok()? else {
        return None;
    };
    if bound.len() != 13
        || bound[0] != coop::VERSION
        || u32::from_le_bytes(bound[1..5].try_into().ok()?) & coop::CAPABILITIES == 0
    {
        return None;
    }
    let generation = u64::from_le_bytes(bound[5..13].try_into().ok()?);
    if generation == 0 {
        return None;
    }
    link.buffer.lock().unwrap().generation = generation;
    // A successful socket write can still leave seconds of video in the OS send buffer.
    // Probe only the uploading frame socket. Pongs travel behind the uploaded frames.
    let mut probe: Option<Instant> = None;
    let mut next_probe = Instant::now();
    let mut last_frame = None;
    let mut pacing = Probe::default();
    let mut server_ms = 0;
    let mut pending_step = 0;
    let mut previous_spacing = 0;
    loop {
        let now = Instant::now();
        if let Some(sent) = probe {
            let age = now.saturating_duration_since(sent).as_millis();
            if age >= 5000 { return None; }
            let step = if age >= 500 { 5 } else if age >= 320 { 4 } else { 0 };
            if step > pending_step {
                pacing.observe(age);
                pending_step = step;
            }
        }
        let spacing = pacing.spacing(server_ms);
        let next_frame = last_frame.map_or(now, |last: Instant| last + Duration::from_millis(spacing.into()));
        let (next, is_control_pkt) = {
            let mut buffer = link.buffer.lock().unwrap();
            if frame && (previous_spacing != spacing || buffer.server_ms != server_ms) {
                buffer.effective_ms = spacing;
                buffer.server_ms = server_ms;
                previous_spacing = spacing;
            }
            if buffer.closed {
                return None;
            }
            if frame {
                if let Some(ctrl) = buffer.outgoing_v2_control.pop_front() {
                    (Some(ctrl), true)
                } else if now < next_frame {
                    (None, false)
                } else {
                    buffer.expire_v2_frames(now);
                    let pkt = buffer.outgoing.pop_front();
                    if pkt.is_some() {
                        buffer.outgoing_frame_times.pop_front();
                    }
                    (pkt, false)
                }
            } else {
                buffer.expire_inputs(now);
                (buffer.outgoing.pop_front(), false)
            }
        };
        if let Some(data) = next {
            timeout(WRITE_TIMEOUT, ws.send(Message::Binary(data.into())))
                .await
                .ok()?
                .ok()?;
            if frame && !is_control_pkt {
                let now = Instant::now();
                last_frame = Some(now);
                if probe.is_none() && now >= next_probe {
                    timeout(WRITE_TIMEOUT, ws.send(Message::Ping(Default::default()))).await.ok()?.ok()?;
                    probe = Some(now);
                    pending_step = 0;
                    next_probe = now + Duration::from_millis(150);
                }
            }
        }
        let (has_outgoing, has_control) = {
            let buffer = link.buffer.lock().unwrap();
            (buffer.outgoing.front().is_some(), buffer.outgoing_v2_control.front().is_some())
        };
        let now = Instant::now();
        let wake_ms = match pending_step { 0 => 320, 4 => 500, _ => 5000 };
        let probe_deadline = probe.map_or(now, |sent| sent + Duration::from_millis(wake_ms));
        tokio::select! {
            biased;
            input = ws.next() => match input?.ok()? {
                Message::Binary(data) if frame && data.len() == 5 && data.starts_with(coop::PACING_PREFIX) => {
                    let value = u16::from_le_bytes([data[3], data[4]]);
                    if matches!(value, 17 | 33 | 50) { server_ms = value; }
                }
                Message::Binary(data) => {
                    let mut buffer = link.buffer.lock().unwrap();
                    if !enqueue(&mut buffer.incoming, frame, data.to_vec()) { return None; }
                }
                Message::Ping(_) => { timeout(WRITE_TIMEOUT, ws.flush()).await.ok()?.ok()?; }
                Message::Pong(_) => {
                    if let Some(sent) = probe.take() {
                        pacing.observe(sent.elapsed().as_millis());
                    }
                }
                _ => return None,
            },
            _ = link.outgoing.notified() => {}
            _ = std::future::ready(()), if has_control || (has_outgoing && (!frame || now >= next_frame)) => {}
            _ = sleep_until(next_frame), if frame && has_outgoing && now < next_frame => {}
            _ = sleep_until(probe_deadline), if probe.is_some() => {}
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_coop_open(
    endpoint: *const EndpointInput,
    allow_insecure: bool,
    room: *const c_char,
    ticket: *const c_char,
    frame: bool,
) -> *mut Peer {
    let open = || {
        if room.is_null() || ticket.is_null() {
            return None;
        }
        let room = unsafe { CStr::from_ptr(room) }.to_bytes();
        let ticket = unsafe { CStr::from_ptr(ticket) }.to_bytes();
        if room.len() != 32
            || ticket.len() != 32
            || !room.iter().chain(ticket).all(u8::is_ascii_hexdigit)
        {
            return None;
        }
        let address = unsafe { endpoint_from_c(endpoint, allow_insecure) }.ok()?;
        let link = Arc::new(Link::default());
        let worker = link.clone();
        let mut bind = vec![coop::VERSION];
        bind.extend(coop::CAPABILITIES.to_le_bytes());
        bind.extend(room);
        bind.extend(ticket);
        let task = runtime().ok()?.spawn(async move {
            let _ = run(&worker, address, frame, bind).await;
            let mut buffer = worker.buffer.lock().unwrap();
            buffer.closed = true;
            buffer.outgoing.clear();
            buffer.outgoing_v2_control.clear();
            buffer.outgoing_frame_times.clear();
            buffer.incoming.clear();
        });
        Some(Box::into_raw(Box::new(Peer { link, task, frame })))
    };
    open().unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_coop_close(peer: *mut Peer) {
    if !peer.is_null() {
        drop(unsafe { Box::from_raw(peer) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_coop_status(peer: *const Peer, generation: *mut u64) -> bool {
    let (Some(peer), Some(generation)) = (unsafe { peer.as_ref() }, unsafe { generation.as_mut() })
    else {
        return false;
    };
    let buffer = peer.link.buffer.lock().unwrap();
    *generation = buffer.generation;
    !buffer.closed
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_coop_upload_spacing_ms(peer: *const Peer, server: *mut u16) -> u16 {
    let Some(peer) = (unsafe { peer.as_ref() }) else { return 17 };
    let buffer = peer.link.buffer.lock().unwrap();
    if let Some(out) = unsafe { server.as_mut() } {
        *out = buffer.server_ms;
    }
    buffer.effective_ms.max(17)
}

#[cfg(test)]
#[test]
fn upload_backoff_requires_consecutive_healthy_pongs() {
    let mut p = Probe::default();
    assert_eq!(p.spacing(33), 33);
    for (ms, expected) in [(140, 25), (220, 50), (320, 67), (520, 100)] {
        p.observe(ms);
        assert_eq!(p.spacing(0), expected);
    }
    for _ in 0..4 { p.observe(80); }
    p.observe(100);
    for _ in 0..4 { p.observe(80); }
    assert_eq!(p.spacing(0), 100);
    p.observe(80);
    assert_eq!(p.spacing(0), 67);
    for _ in 0..20 { p.observe(50); }
    assert_eq!(p.spacing(0), 17);
    assert_eq!(p.spacing(50), 50);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_coop_send(peer: *const Peer, data: *const u8, len: usize) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    let max = if peer.frame {
        MAX_FRAME_MESSAGE
    } else {
        coop::MAX_CONTROL
    };
    if data.is_null() || !(1..=max).contains(&len) {
        return false;
    }
    let mut buffer = peer.link.buffer.lock().unwrap();
    if buffer.closed || buffer.generation == 0 {
        return false;
    }
    let data = unsafe { std::slice::from_raw_parts(data, len) };
    // A blocked WS writer must not accumulate another window of expired clicks.
    // Signal backpressure to C++ so its original deadline still applies.
    let seq = if peer.frame { None } else { input_sequence(data) };
    let now = Instant::now();
    if seq.is_some() {
        buffer.expire_inputs(now);
        if buffer.outgoing.iter().any(|old| old.as_slice() == data) {
            return true;
        }
        if buffer.outgoing.iter().filter(|old| input_sequence(old).is_some()).count() >= MAX_QUEUED_INPUTS {
            return false;
        }
    }
    let accepted = if peer.frame && crate::sync_v2::is_v2_control_magic(data) {
        if buffer.outgoing_v2_control.len() >= MAX_V2_OUTGOING_CONTROL {
            false
        } else {
            buffer.outgoing_v2_control.push_back(data.to_vec());
            true
        }
    } else if peer.frame && crate::sync_v2::is_v2_frame_magic(data) {
        if buffer.expire_v2_frames(now) || buffer.outgoing.len() >= MAX_V2_OUTGOING_FRAMES {
            buffer.outgoing.clear();
            buffer.outgoing_frame_times.clear();
            false
        } else {
            buffer.outgoing.push_back(data.to_vec());
            buffer.outgoing_frame_times.push_back(now);
            true
        }
    } else {
        let ok = enqueue(&mut buffer.outgoing, peer.frame, data.to_vec());
        if peer.frame && ok {
            buffer.outgoing_frame_times.clear();
            buffer.outgoing_frame_times.push_back(now);
        }
        ok
    };
    if let Some(seq) = seq {
        if accepted && !buffer.input_deadlines.iter().any(|&(id, _)| id == seq) {
            buffer.input_deadlines.push_back((seq, now + Duration::from_secs(1)));
        }
    }
    drop(buffer);
    if accepted {
        peer.link.outgoing.notify_one();
    }
    accepted
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_coop_poll(peer: *const Peer, out: *mut u8, len: usize) -> isize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    let mut buffer = peer.link.buffer.lock().unwrap();
    let Some(message) = buffer.incoming.pop_front() else {
        return 0;
    };
    // Never leave a poisoned head blocking later catch-up frames.
    if message.is_empty() || message.len() > MAX_FRAME_MESSAGE {
        return -2;
    }
    if message.len() > len {
        return -1;
    }
    unsafe { std::ptr::copy_nonoverlapping(message.as_ptr(), out, message.len()) };
    message.len() as isize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn coop_poll_bundle_and_bad_heads() {
        use crate::sync_v2::{self, CoopExtSection, SyncFramePayloadV2, MAX_BUNDLE_BYTES};
        // Four valid frames, sized to fill exactly one 48 KiB bundle.
        let frames: Vec<_> = (1..=4).map(|seq| {
            let mut ext = CoopExtSection {
                hotspots: vec![(3, 0x10001, 50, 90, 30); if seq <= 2 { 816 } else { 815 }],
                ..Default::default()
            };
            if seq == 1 {
                // 12 x 14-byte slots plus 806 x 15-byte hotspots fill the first frame.
                ext.hotspots.truncate(806);
                ext.p2_slots = vec![Default::default(); 12];
                ext.tracks = Some([(60, 1), (120, 0)]);
            }
            let payload = SyncFramePayloadV2 { coop_ext: Some(ext), ..Default::default() };
            sync_v2::encode_single_frame_raw(seq == 1, 0, 2, 1, seq, seq - 1, seq * 3, &payload).unwrap().into()
        }).collect();
        let bundles = sync_v2::pack_sync_bundles(&frames, MAX_BUNDLE_BYTES).unwrap();
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles[0].len(), MAX_BUNDLE_BYTES);
        let peer = Peer { link: Arc::default(), frame: true, task: tokio::spawn(async {}) };
        let mut out = vec![0; MAX_FRAME_MESSAGE];
        let mut poll = |len| unsafe { pvz_coop_poll(&peer, out.as_mut_ptr(), len) };
        assert_eq!(poll(MAX_FRAME_MESSAGE), 0);
        peer.link.buffer.lock().unwrap().incoming.extend([
            vec![1; MAX_FRAME_MESSAGE + 1], vec![2; 4097], bundles[0].to_vec(),
        ]);
        assert_eq!(poll(MAX_FRAME_MESSAGE), -2);
        assert_eq!(poll(4096), -1);
        assert_eq!(poll(MAX_FRAME_MESSAGE), 48 * 1024);
        assert_eq!(poll(MAX_FRAME_MESSAGE), 0);
        assert_eq!(&out[..MAX_BUNDLE_BYTES], bundles[0].as_ref());
    }

    #[test]
    fn blocked_writer_discards_only_expired_inputs() {
        let packet = |kind, cmd_seq| {
            coop::Header {
                kind,
                phase: coop::Phase::Playing,
                match_id: 7,
                board_epoch: 7,
                round_revision: 1,
                conn_gen: 1,
                cmd_seq,
            }
            .write(&[3])
        };
        let now = Instant::now();
        let old = packet(coop::Kind::InputCmd, 1);
        let ack = packet(coop::Kind::InputAck, 1);
        let fresh = packet(coop::Kind::InputCmd, 2);
        let mut buffer = Buffer::default();
        buffer.outgoing.extend([old, ack.clone(), fresh.clone()]);
        buffer.input_deadlines.extend([(1, now), (2, now + Duration::from_secs(1))]);
        buffer.expire_inputs(now);
        assert_eq!(buffer.outgoing, [ack, fresh]);
        assert_eq!(buffer.input_deadlines.len(), 1);
    }
}
