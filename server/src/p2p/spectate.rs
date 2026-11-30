use std::{collections::VecDeque, sync::Mutex};

use bytes::Bytes;
use tokio::sync::Notify;

use crate::spectate_wire::{
    DOWNLOAD, DOWNLOAD_FRAGMENT_OFFSET, HEARTBEAT, MAX_DATAGRAM, SpectateLink, TOKEN_BYTES, UPLOAD,
    UPLOAD_FRAGMENT_OFFSET, fragment,
};

#[derive(Default)]
struct Packets {
    latest: (u32, u32),
    fragments: u32,
    complete_mask: u32,
    previous: VecDeque<Bytes>,
    pending: VecDeque<Bytes>,
    heartbeat: Option<Bytes>,
}

impl Packets {
    fn push(&mut self, packet: Bytes) -> bool {
        if packet.len() > MAX_DATAGRAM {
            return false;
        }
        if packet.first() == Some(&HEARTBEAT) && packet.len() == 1 + TOKEN_BYTES {
            self.heartbeat = Some(packet);
            return true;
        }
        let (generation, offset) = match packet.first() {
            Some(&UPLOAD) => (0, UPLOAD_FRAGMENT_OFFSET),
            Some(&DOWNLOAD) => {
                let Some(generation) = packet.get(2..6) else {
                    return false;
                };
                (
                    u32::from_le_bytes(generation.try_into().unwrap()),
                    DOWNLOAD_FRAGMENT_OFFSET,
                )
            }
            _ => return false,
        };
        let Some(fragment) = fragment(&packet, offset) else {
            return false;
        };
        let frame = (generation, fragment.sequence);
        if frame < self.latest {
            return false;
        }
        if frame > self.latest {
            if self.latest.0 != frame.0 {
                self.previous.clear();
            } else if self.fragments == self.complete_mask && !self.pending.is_empty() {
                self.previous = std::mem::take(&mut self.pending);
            }
            self.latest = frame;
            self.fragments = 0;
            self.complete_mask = (1 << fragment.count) - 1;
            self.pending.clear();
        } else if self.complete_mask != (1 << fragment.count) - 1 {
            return false;
        }
        let bit = 1 << fragment.index;
        if self.fragments & bit != 0 {
            return false;
        }
        self.fragments |= bit;
        self.pending.push_back(packet);
        true
    }

    fn pop(&mut self) -> Option<Bytes> {
        self.heartbeat
            .take()
            .or_else(|| self.previous.pop_front())
            .or_else(|| self.pending.pop_front())
    }
}

#[derive(Default)]
struct Queues {
    incoming: Packets,
    outgoing: Packets,
    open: bool,
    closed: bool,
    link: SpectateLink,
}

#[derive(Default)]
pub struct PeerSpectate {
    queues: Mutex<Queues>,
    pub(super) changed: Notify,
}

impl PeerSpectate {
    pub fn link(&self) -> SpectateLink {
        self.queues.lock().unwrap().link
    }

    pub(super) fn set_link(&self, link: SpectateLink) -> bool {
        let mut queues = self.queues.lock().unwrap();
        if queues.closed || queues.link == link {
            return false;
        }
        queues.link = link;
        true
    }

    pub(super) fn open(&self) {
        let mut queues = self.queues.lock().unwrap();
        if !queues.closed {
            queues.open = true;
        }
        self.changed.notify_one();
    }

    pub(super) fn close(&self) {
        let mut queues = self.queues.lock().unwrap();
        *queues = Queues {
            closed: true,
            ..Default::default()
        };
        self.changed.notify_one();
    }

    pub fn ready(&self) -> bool {
        self.queues.lock().unwrap().open
    }

    pub(super) fn status(&self) -> (bool, bool) {
        let queues = self.queues.lock().unwrap();
        (queues.open, queues.closed)
    }

    pub fn send(&self, packet: &[u8]) -> bool {
        let mut queues = self.queues.lock().unwrap();
        if !queues.open || packet.len() > MAX_DATAGRAM {
            return false;
        }
        let accepted = queues.outgoing.push(Bytes::copy_from_slice(packet));
        if accepted {
            self.changed.notify_one();
        }
        accepted
    }

    pub fn receive(&self, buffer: &mut [u8]) -> isize {
        let mut queues = self.queues.lock().unwrap();
        if queues.closed || buffer.len() < MAX_DATAGRAM {
            return -1;
        }
        let Some(packet) = queues.incoming.pop() else {
            return 0;
        };
        buffer[..packet.len()].copy_from_slice(&packet);
        packet.len() as isize
    }

    pub(super) fn ingest(&self, packet: Bytes) {
        let mut queues = self.queues.lock().unwrap();
        if queues.open {
            queues.incoming.push(packet);
        }
    }

    pub(super) fn pop_outgoing(&self) -> Option<Bytes> {
        self.queues.lock().unwrap().outgoing.pop()
    }
}
