use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use bytes::Bytes;
use tokio::sync::Notify;

use super::PeerSpectate;

pub(super) const MAX_CHUNK: usize = 16 * 1024;
pub(super) const BUFFER_CAPACITY: usize = 256 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(6);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Queues {
    incoming: VecDeque<u8>,
    outgoing: VecDeque<u8>,
    pending_send: usize,
    ever_received: bool,
    open: bool,
    closed: bool,
    finishing: Option<Instant>,
}

pub(super) struct Pipe {
    queues: Mutex<Queues>,
    changed: Condvar,
    activity: Arc<Notify>,
    pub outgoing: Notify,
    pub spectate: Arc<PeerSpectate>,
}

impl Pipe {
    pub fn new(activity: Arc<Notify>) -> Arc<Self> {
        Arc::new(Self {
            queues: Mutex::new(Queues::default()),
            changed: Condvar::new(),
            activity,
            outgoing: Notify::new(),
            spectate: Arc::default(),
        })
    }

    pub fn try_open(&self) -> bool {
        let mut queues = self.queues.lock().unwrap();
        if queues.closed || queues.finishing.is_some() {
            return false;
        }
        queues.open = true;
        drop(queues);
        self.activity.notify_one();
        self.outgoing.notify_one();
        true
    }

    pub fn receive(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut queues = self.queues.lock().unwrap();
        if queues.closed || queues.finishing.is_some() {
            return;
        }
        if bytes.len() > MAX_CHUNK || bytes.len() > BUFFER_CAPACITY - queues.incoming.len() {
            drop(queues);
            self.close();
            return;
        }
        queues.incoming.extend(bytes);
        if !queues.ever_received {
            self.activity.notify_one();
        }
        queues.ever_received = true;
        self.changed.notify_all();
    }

    pub fn close(&self) {
        self.queues.lock().unwrap().closed = true;
        self.spectate.close();
        self.notify_closed();
    }

    pub fn close_during_negotiation(&self) {
        let mut queues = self.queues.lock().unwrap();
        if queues.open || queues.closed || queues.finishing.is_some() {
            return;
        }
        queues.closed = true;
        drop(queues);
        self.notify_closed();
    }

    fn notify_closed(&self) {
        self.changed.notify_all();
        self.activity.notify_one();
        self.outgoing.notify_one();
    }

    pub fn status(&self) -> (bool, bool, bool) {
        let queues = self.queues.lock().unwrap();
        (
            queues.open && !queues.closed && queues.finishing.is_none(),
            queues.ever_received,
            queues.closed,
        )
    }

    pub fn stopping(&self) -> (bool, Option<Instant>) {
        let queues = self.queues.lock().unwrap();
        (queues.closed, queues.finishing)
    }

    pub fn pop_outgoing(&self) -> Option<Bytes> {
        let mut queues = self.queues.lock().unwrap();
        let count = MAX_CHUNK.min(queues.outgoing.len());
        (count != 0).then(|| queues.outgoing.drain(..count).collect::<Vec<_>>().into())
    }

    pub(super) fn control_pending(&self) -> bool {
        self.queues.lock().unwrap().pending_send != 0
    }

    pub fn delivered(&self, count: usize) {
        let mut queues = self.queues.lock().unwrap();
        queues.pending_send -= count;
        self.changed.notify_all();
    }

    fn consume(queues: &mut Queues, output: &mut [u8]) -> usize {
        let count = output.len().min(queues.incoming.len());
        for (dest, byte) in output.iter_mut().zip(queues.incoming.drain(..count)) {
            *dest = byte;
        }
        count
    }

    fn append(&self, queues: &mut Queues, bytes: &[u8]) {
        queues.outgoing.extend(bytes);
        queues.pending_send += bytes.len();
        self.outgoing.notify_one();
    }
}

pub struct PeerStream(pub(super) Arc<Pipe>);

impl PeerStream {
    pub fn spectate(&self) -> Arc<PeerSpectate> {
        self.0.spectate.clone()
    }

    #[cfg(any(windows, target_os = "android"))]
    pub(super) fn poll(&self, output: &mut [u8]) -> isize {
        let mut queues = self.0.queues.lock().unwrap();
        let count = Pipe::consume(&mut queues, output);
        if count == 0 && queues.closed {
            return -1;
        }
        count as isize
    }

    #[cfg(any(windows, target_os = "android"))]
    pub(super) fn send(&self, bytes: &[u8]) -> bool {
        let mut queues = self.0.queues.lock().unwrap();
        if queues.closed || bytes.len() > BUFFER_CAPACITY - queues.pending_send {
            return false;
        }
        self.0.append(&mut queues, bytes);
        true
    }

    #[cfg(any(windows, target_os = "android"))]
    pub(super) fn capacity(&self) -> usize {
        let queues = self.0.queues.lock().unwrap();
        if queues.closed {
            return 0;
        }
        BUFFER_CAPACITY - queues.pending_send
    }
}

impl Read for PeerStream {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        let queues = self.0.queues.lock().unwrap();
        let (mut queues, _) = self
            .0
            .changed
            .wait_timeout_while(queues, READ_TIMEOUT, |queues| {
                queues.incoming.is_empty() && !queues.closed
            })
            .unwrap();
        let count = Pipe::consume(&mut queues, output);
        if count == 0 && !queues.closed {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(count)
    }
}

impl Write for PeerStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let queues = self.0.queues.lock().unwrap();
        let (mut queues, _) = self
            .0
            .changed
            .wait_timeout_while(queues, WRITE_TIMEOUT, |queues| {
                queues.pending_send == BUFFER_CAPACITY && !queues.closed
            })
            .unwrap();
        if queues.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let count = bytes.len().min(BUFFER_CAPACITY - queues.pending_send);
        if count == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.0.append(&mut queues, &bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        let queues = self.0.queues.lock().unwrap();
        let (queues, _) = self
            .0
            .changed
            .wait_timeout_while(queues, WRITE_TIMEOUT, |queues| {
                queues.pending_send != 0 && !queues.closed
            })
            .unwrap();
        if queues.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if queues.pending_send != 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

impl Drop for PeerStream {
    fn drop(&mut self) {
        self.0.queues.lock().unwrap().finishing = Some(Instant::now());
        self.0.spectate.close();
        self.0.outgoing.notify_one();
    }
}
