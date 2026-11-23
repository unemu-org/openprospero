// SPDX-License-Identifier: BSD-2-Clause
//! Negotiated opgpu input revision 1. Queue 1 is independent of GPU execution.
use crate::{mem::GuestRam, proto::Header, virtq::Queue};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

mod wire {
    include!(concat!(env!("OUT_DIR"), "/input.rs"));
}
pub const FEATURE: u64 = wire::FEATURE as u64;
pub const POLL: u16 = wire::POLL as u16;
pub const STATE: u16 = wire::STATE as u16;
pub const BUTTONS: u32 = wire::BUTTONS;
pub const SIZE: usize = wire::SIZE as usize;
pub const CAPACITY: usize = 128;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub attached: bool,
    pub buttons: u32,
}
impl State {
    pub fn valid(self) -> bool {
        self.buttons & !BUTTONS == 0 && (self.attached || self.buttons == 0)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub epoch: u64,
    pub sample: u64,
    pub state: State,
}
impl Frame {
    pub fn encode(self, ty: u16, seq: u32) -> [u8; SIZE] {
        let mut b = [0; SIZE];
        b[..16].copy_from_slice(
            &Header {
                version: 1,
                ty,
                length: 24,
                seq,
            }
            .encode(),
        );
        b[16..24].copy_from_slice(&self.epoch.to_le_bytes());
        b[24..32].copy_from_slice(&self.sample.to_le_bytes());
        b[32..36].copy_from_slice(&self.state.buttons.to_le_bytes());
        b[36] = u8::from(self.state.attached);
        // slot 0; input revision 1.
        b[38..40].copy_from_slice(&(wire::REVISION as u16).to_le_bytes());
        b
    }
    pub fn decode(b: &[u8], ty: u16) -> Option<(u32, Self)> {
        let h = Header::parse(b).ok()?;
        if b.len() != SIZE
            || h.version != 1
            || h.ty != ty
            || h.length != 24
            || b[36] > 1
            || b[37] != 0
            || b[38..40] != (wire::REVISION as u16).to_le_bytes()
        {
            return None;
        }
        let f = Self {
            epoch: u64::from_le_bytes(b[16..24].try_into().ok()?),
            sample: u64::from_le_bytes(b[24..32].try_into().ok()?),
            state: State {
                buttons: u32::from_le_bytes(b[32..36].try_into().ok()?),
                attached: b[36] != 0,
            },
        };
        (f.epoch != 0 && (ty != STATE || f.sample != 0) && f.state.valid()).then_some((h.seq, f))
    }
}
struct Samples {
    current: (u64, State),
    queue: VecDeque<(u64, State)>,
    failed: bool,
}
/// Bounded edge FIFO. Overflow explicitly disconnects and disables the source
/// for this process lifetime; never silently coalesce a pending PS edge.
#[derive(Clone)]
pub struct Source(Arc<Mutex<Samples>>);
impl Default for Source {
    fn default() -> Self {
        let current = (1, State::default());
        Self(Arc::new(Mutex::new(Samples {
            current,
            queue: VecDeque::from([current]),
            failed: false,
        })))
    }
}
impl Source {
    /// Observe host policy without consuming an acknowledged transition.
    pub fn snapshot(&self) -> State {
        self.0.lock().unwrap().current.1
    }
    pub fn publish(&self, state: State) {
        assert!(state.valid());
        let mut s = self.0.lock().unwrap();
        if s.failed || state == s.current.1 {
            return;
        }
        let seq = s
            .current
            .0
            .checked_add(1)
            .expect("pad sample sequence exhausted");
        if s.queue.len() == CAPACITY {
            eprintln!("opgpu: pad input overflow; disconnecting, restart backend to reenable");
            s.failed = true;
            s.queue.clear();
            s.current = (seq, State::default());
        } else {
            s.current = (seq, state);
        }
        let current = s.current;
        s.queue.push_back(current);
    }
}

pub struct Endpoint {
    source: Source,
    epoch: u64,
    last_request: Option<([u8; SIZE], [u8; SIZE])>,
}
impl Endpoint {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            epoch: 0,
            last_request: None,
        }
    }
    fn reply(&mut self, bytes: &[u8]) -> Option<[u8; SIZE]> {
        let (seq, request) = Frame::decode(bytes, POLL)?;
        if request.state != State::default() {
            return None;
        }
        if let Some((old, reply)) = self.last_request {
            if old.as_slice() == bytes {
                return Some(reply);
            }
            if request.epoch == self.epoch
                && (seq.wrapping_sub(u32::from_le_bytes(old[12..16].try_into().ok()?)) as i32) <= 0
            {
                return None;
            }
        }
        let mut s = self.source.0.lock().unwrap();
        if self.epoch != 0 && request.epoch != self.epoch {
            // New guest session: don't replay old-session presses.
            s.queue.clear();
            let current = s.current;
            s.queue.push_back(current);
        }
        self.epoch = request.epoch;
        if s.queue.front().is_some_and(|(id, _)| *id == request.sample) {
            s.queue.pop_front();
        }
        let (sample, state) = s.queue.front().copied().unwrap_or(s.current);
        let reply = Frame {
            epoch: self.epoch,
            sample,
            state,
        }
        .encode(STATE, seq);
        self.last_request = Some((bytes.try_into().ok()?, reply));
        Some(reply)
    }
    pub fn process(&mut self, ram: &GuestRam, q: &mut Queue) -> u64 {
        let mut count = 0;
        while let Some(chain) = q.pop() {
            let Ok((head, bufs)) = chain else {
                break;
            };
            let mut n = 0;
            if bufs.len() == 2
                && !bufs[0].write
                && bufs[1].write
                && bufs[0].len == SIZE as u32
                && bufs[1].len >= SIZE as u32
            {
                let mut request = [0; SIZE];
                if ram.read(bufs[0].gpa, &mut request).is_ok() {
                    if let Some(reply) = self.reply(&request) {
                        if ram.write(bufs[1].gpa, &reply).is_ok() {
                            n = SIZE as u32;
                        }
                    }
                }
            }
            q.push(head, n);
            count += 1;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codec_rejects_every_unnegotiated_shape() {
        let f = Frame {
            epoch: 123,
            sample: u64::MAX,
            state: State {
                attached: true,
                buttons: BUTTONS,
            },
        };
        let b = f.encode(STATE, u32::MAX);
        assert_eq!(Frame::decode(&b, STATE), Some((u32::MAX, f)));
        assert_eq!(&b[..4], &crate::proto::MAGIC.to_le_bytes());
        for (offset, value) in [
            (0, 0),
            (4, 2),
            (6, 0),
            (8, 0),
            (36, 2),
            (37, 1),
            (38, 2),
            (39, 1),
            (32, 1),
        ] {
            let mut bad = b;
            bad[offset] = value;
            assert!(Frame::decode(&bad, STATE).is_none(), "offset {offset}");
        }
        assert!(Frame::decode(&b[..39], STATE).is_none());
        for range in [16..24, 24..32] {
            let mut bad = b;
            bad[range].fill(0);
            assert!(Frame::decode(&bad, STATE).is_none());
        }
        let mut long = b.to_vec();
        long.push(0);
        assert!(Frame::decode(&long, STATE).is_none());
        let mut bad = b;
        bad[36] = 0;
        assert!(Frame::decode(&bad, STATE).is_none());
    }
    #[test]
    fn edges_ack_replay_reset_and_overflow() {
        let source = Source::default();
        let mut ep = Endpoint::new(source.clone());
        source.publish(State {
            attached: true,
            buttons: 0x80000000,
        });
        source.publish(State {
            attached: true,
            buttons: 0,
        });
        let poll = |epoch, sample, seq| {
            Frame {
                epoch,
                sample,
                state: State::default(),
            }
            .encode(POLL, seq)
        };
        let first = ep.reply(&poll(7, 0, 1)).unwrap();
        assert_eq!(ep.reply(&poll(7, 0, 1)).unwrap(), first);
        let down = ep.reply(&poll(7, 1, 2)).unwrap();
        assert_eq!(
            Frame::decode(&down, STATE).unwrap().1.state.buttons,
            0x80000000
        );
        let up = ep.reply(&poll(7, 2, 3)).unwrap();
        assert_eq!(Frame::decode(&up, STATE).unwrap().1.state.buttons, 0);
        assert!(ep.reply(&poll(7, 0, 2)).is_none());
        assert_eq!(
            Frame::decode(&ep.reply(&poll(8, 0, 1)).unwrap(), STATE)
                .unwrap()
                .1
                .epoch,
            8
        );
        for n in 0..CAPACITY + 2 {
            source.publish(State {
                attached: true,
                buttons: if n % 2 == 0 { 0x4000 } else { 0 },
            });
        }
        assert!(source.0.lock().unwrap().failed);
        assert_eq!(source.0.lock().unwrap().current.1, State::default());
    }
    #[test]
    fn unacknowledged_state_is_retried_after_delivery_error_and_new_epoch_resyncs() {
        let source = Source::default();
        source.publish(State {
            attached: true,
            buttons: 0x80000000,
        });
        source.publish(State {
            attached: true,
            buttons: 0,
        });
        let mut ep = Endpoint::new(source);
        let poll = |epoch, sample, seq| {
            Frame {
                epoch,
                sample,
                state: State::default(),
            }
            .encode(POLL, seq)
        };
        let first = ep.reply(&poll(1, 0, u32::MAX - 1)).unwrap();
        let down = ep.reply(&poll(1, 1, u32::MAX)).unwrap();
        // A response arriving late is replayed byte-for-byte. Failed guest
        // delivery advances request seq, but must not acknowledge the sample.
        assert_eq!(ep.reply(&poll(1, 1, u32::MAX)).unwrap(), down);
        let retried = ep.reply(&poll(1, 1, 0)).unwrap();
        assert_eq!(
            Frame::decode(&down, STATE).unwrap().1,
            Frame::decode(&retried, STATE).unwrap().1
        );
        assert_eq!(Frame::decode(&first, STATE).unwrap().1.sample, 1);
        let up = ep.reply(&poll(1, 2, 1)).unwrap();
        assert_eq!(Frame::decode(&up, STATE).unwrap().1.state.buttons, 0);
        let resynced = ep.reply(&poll(2, 0, 1)).unwrap();
        let (_, state) = Frame::decode(&resynced, STATE).unwrap();
        assert_eq!(state.epoch, 2);
        assert_eq!(state.sample, 3);
        assert_eq!(state.state.buttons, 0);
    }

    #[test]
    fn fifo_bound_acknowledgement_and_exact_replay() {
        let source = Source::default();
        // The initial neutral snapshot occupies one entry. No coalescing of
        // admitted alternating edges, even if no guest is currently polling.
        for index in 1..CAPACITY {
            source.publish(State {
                attached: true,
                buttons: if index % 2 == 0 { 0 } else { BUTTONS },
            });
        }
        assert_eq!(source.0.lock().unwrap().queue.len(), CAPACITY);
        let mut endpoint = Endpoint::new(source.clone());
        let poll = |ack, seq| {
            Frame {
                epoch: 1,
                sample: ack,
                state: State::default(),
            }
            .encode(POLL, seq)
        };
        let first = endpoint.reply(&poll(0, 1)).unwrap();
        // A non-head ACK cannot discard an edge. Changed bytes with the same
        // sequence are rejected, and do not poison exact last-request replay.
        assert!(endpoint.reply(&poll(1, 1)).is_none());
        assert_eq!(endpoint.reply(&poll(0, 1)), Some(first));
        let retry = endpoint.reply(&poll(CAPACITY as u64, 2)).unwrap();
        assert_eq!(Frame::decode(&retry, STATE).unwrap().1.sample, 1);
        assert_eq!(source.0.lock().unwrap().queue.len(), CAPACITY);
        for sample in 1..=CAPACITY as u64 {
            let reply = endpoint.reply(&poll(sample, sample as u32 + 2)).unwrap();
            assert_eq!(
                Frame::decode(&reply, STATE).unwrap().1.sample,
                (sample + 1).min(CAPACITY as u64)
            );
        }
        assert!(source.0.lock().unwrap().queue.is_empty());
        assert!(!source.0.lock().unwrap().failed);
        source.publish(State {
            attached: true,
            buttons: 0,
        });
        assert_eq!(source.0.lock().unwrap().queue.len(), 1);
    }
    #[test]
    fn paired_descriptors_and_poll_fields_are_validated() {
        use std::os::fd::IntoRawFd;
        let path = std::env::temp_dir().join(format!("pad-frames-{}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(0x10000).unwrap();
        let mut ram = GuestRam::default();
        ram.add(file.into_raw_fd(), 0, 0x10000, 0x100000, 0)
            .unwrap();
        let mut queue = Queue::new(
            &ram,
            8,
            crate::virtq::VringAddr {
                desc: 0x101000,
                avail: 0x102000,
                used: 0x103000,
            },
            0,
        )
        .unwrap();
        let mut endpoint = Endpoint::new(Source::default());
        let poll = Frame {
            epoch: 1,
            sample: 0,
            state: State::default(),
        }
        .encode(POLL, 1);
        for (
            index,
            (request_len, request_flags, response_len, response_flags, response_gpa, valid),
        ) in [
            (39, 1, 40, 2, 0x9000, false), // short request
            (41, 1, 40, 2, 0x9000, false), // trailing request bytes
            (40, 3, 40, 2, 0x9000, false), // writable request
            (40, 1, 39, 2, 0x9000, false), // short response
            (40, 1, 40, 0, 0x9000, false), // readable response
            (40, 1, 40, 2, 0xffff, false), // response GPA outside RAM
            (40, 1, 80, 2, 0x9000, true),  // capacity may exceed frame size
        ]
        .into_iter()
        .enumerate()
        {
            ram.write(0x8000, &poll).unwrap();
            ram.write(0x9000, &[0xa5; SIZE]).unwrap();
            for (at, gpa, len, flags, next) in [
                (
                    0x1000,
                    0x8000u64,
                    request_len as u32,
                    request_flags as u16,
                    1u16,
                ),
                (0x1010, response_gpa, response_len, response_flags, 0),
            ] {
                ram.write(
                    at,
                    &[
                        gpa.to_le_bytes().as_slice(),
                        len.to_le_bytes().as_slice(),
                        flags.to_le_bytes().as_slice(),
                        next.to_le_bytes().as_slice(),
                    ]
                    .concat(),
                )
                .unwrap();
            }
            ram.write(0x2004 + index as u64 * 2, &0u16.to_le_bytes())
                .unwrap();
            ram.write(0x2002, &(index as u16 + 1).to_le_bytes())
                .unwrap();
            assert_eq!(endpoint.process(&ram, &mut queue), 1);
            let mut used_len = [0; 4];
            ram.read(0x3008 + index as u64 * 8, &mut used_len).unwrap();
            assert_eq!(
                u32::from_le_bytes(used_len),
                if valid { SIZE as u32 } else { 0 }
            );
            let mut bytes = [0; SIZE];
            ram.read(0x9000, &mut bytes).unwrap();
            if valid {
                assert!(Frame::decode(&bytes, STATE).is_some());
            } else {
                assert_eq!(bytes, [0xa5; SIZE]);
            }
        }
        let mut invalid = poll;
        invalid[36] = 1; // POLL must carry no state
        assert!(endpoint.reply(&invalid).is_none());
    }
}
