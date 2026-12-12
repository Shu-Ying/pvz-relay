use std::{
    collections::VecDeque,
    ffi::{CStr, c_char},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio::{sync::Notify, task::JoinHandle, time::timeout};
use tokio_tungstenite::tungstenite::Message;


use super::net::{Endpoint, EndpointInput, endpoint_from_c, open_websocket, runtime};
use crate::coop;

const QUEUE_LIMIT: usize = 64;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const WRITE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Buffer {
    generation: u64,
    closed: bool,
    outgoing: VecDeque<Vec<u8>>,
    incoming: VecDeque<Vec<u8>>,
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

fn enqueue(queue: &mut VecDeque<Vec<u8>>, frame: bool, data: Vec<u8>) -> bool {
    if frame {
        queue.clear();
    } else if queue.len() >= QUEUE_LIMIT {
        return false;
    }
    queue.push_back(data);
    true
}

async fn run(link: &Link, address: Endpoint, frame: bool, bind: Vec<u8>) -> Option<()> {
    let (path, limit) = if frame {
        ("/coop/frame", coop::MAX_FRAME)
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
    loop {
        let next = {
            let mut buffer = link.buffer.lock().unwrap();
            if buffer.closed {
                return None;
            }
            buffer.outgoing.pop_front()
        };
        if let Some(data) = next {
            timeout(WRITE_TIMEOUT, ws.send(Message::Binary(data.into())))
                .await
                .ok()?
                .ok()?;
        }
        tokio::select! {
            biased;
            input = ws.next() => match input?.ok()? {
                Message::Binary(data) => {
                    let mut buffer = link.buffer.lock().unwrap();
                    if !enqueue(&mut buffer.incoming, frame, data.to_vec()) { return None; }
                }
                Message::Ping(_) => { timeout(WRITE_TIMEOUT, ws.flush()).await.ok()?.ok()?; }
                Message::Pong(_) => {}
                _ => return None,
            },
            _ = link.outgoing.notified() => {}
            _ = std::future::ready(()), if link.buffer.lock().unwrap().outgoing.front().is_some() => {}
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
pub unsafe extern "C" fn pvz_coop_send(peer: *const Peer, data: *const u8, len: usize) -> bool {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return false;
    };
    let max = if peer.frame {
        coop::MAX_FRAME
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
    let accepted = enqueue(
        &mut buffer.outgoing,
        peer.frame,
        unsafe { std::slice::from_raw_parts(data, len) }.to_vec(),
    );
    drop(buffer);
    if accepted {
        peer.link.outgoing.notify_one();
    }
    accepted
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pvz_coop_poll(peer: *const Peer, out: *mut u8, len: usize) -> usize {
    let Some(peer) = (unsafe { peer.as_ref() }) else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    let mut buffer = peer.link.buffer.lock().unwrap();
    let Some(message) = buffer.incoming.front() else {
        return 0;
    };
    if message.len() > len {
        return 0;
    }
    let message = buffer.incoming.pop_front().unwrap();
    unsafe { std::ptr::copy_nonoverlapping(message.as_ptr(), out, message.len()) };
    message.len()
}
