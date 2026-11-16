// SPDX-License-Identifier: BSD-2-Clause
//! Packet F v1: ready/start/end getppid markers, one fixed result write, exit(0).
use crate::{
    elf::Manifest,
    metrics::{Boundary, Phases},
};

pub const MARKER_MAGIC: u64 = 0x31463143;
pub const RESULT_SIZE: usize = 80;

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Return(u64),
    Exit,
    Barrier,
}

pub struct Protocol {
    pub phases: Phases,
    pub result_seen: bool,
    exited: bool,
    expected: Manifest,
    thread: u64,
    pub barrier_ns: Option<u64>,
}

impl Protocol {
    pub fn new(expected: Manifest) -> Self {
        Self::for_thread(expected, 0).expect("thread zero is approved")
    }
    pub fn for_thread(expected: Manifest, thread: u64) -> Result<Self, &'static str> {
        if thread >= expected.threads() as u64 {
            return Err("unapproved thread");
        }
        Ok(Self {
            phases: Phases::default(),
            result_seen: false,
            exited: false,
            expected,
            thread,
            barrier_ns: None,
        })
    }
    pub fn handle(
        &mut self,
        number: u64,
        args: [u64; 6],
        record: Option<&[u8]>,
        boundary: Boundary,
    ) -> Result<Reply, &'static str> {
        if self.exited {
            return Err("call after exit");
        }
        match number {
            39 => {
                let e = &self.expected;
                if self.result_seen
                    || args[0] != MARKER_MAGIC
                    || args[2..]
                        != [
                            e.workload,
                            e.iterations,
                            u64::from(e.warm),
                            if e.threads() == 2 {
                                2 | (self.thread << 32)
                            } else {
                                1
                            },
                        ]
                {
                    return Err("marker identity/work mismatch");
                }
                if e.threads() == 2 {
                    if args[1] == 4 {
                        if self.barrier_ns.is_some() || self.phases.boundaries.len() != 1 {
                            return Err("invalid barrier order");
                        }
                        if boundary.ns < self.phases.boundaries[0].ns {
                            return Err("barrier clock reversal");
                        }
                        self.barrier_ns = Some(boundary.ns);
                        return Ok(Reply::Barrier);
                    }
                    if args[1] == 2 && self.barrier_ns.is_none() {
                        return Err("missing barrier");
                    }
                }
                self.phases.mark(args[1], boundary)?;
                Ok(Reply::Return(1)) // Synthetic PPID, never an input to the checksum.
            }
            4 => {
                if self.phases.boundaries.len() != 3
                    || self.result_seen
                    || args[0] != 1
                    || args[2] != RESULT_SIZE as u64
                {
                    return Err("invalid result write");
                }
                let bytes = record.ok_or("missing result bytes")?;
                if bytes.len() != RESULT_SIZE {
                    return Err("invalid result size");
                }
                let words: Vec<_> = bytes
                    .chunks_exact(8)
                    .map(|s| u64::from_le_bytes(s.try_into().unwrap()))
                    .collect();
                let e = &self.expected;
                if words
                    != [
                        MARKER_MAGIC,
                        if e.threads() == 2 { 2 } else { 1 },
                        e.workload,
                        e.iterations,
                        u64::from(e.warm),
                        e.checksum,
                        e.checksum,
                        0,
                        e.work,
                        self.thread,
                    ]
                {
                    return Err("result checksum/work/status mismatch");
                }
                self.result_seen = true;
                Ok(Reply::Return(RESULT_SIZE as u64))
            }
            1 => {
                if !self.result_seen || args[0] != 0 {
                    return Err("early or unsuccessful exit");
                }
                self.exited = true;
                Ok(Reply::Exit)
            }
            _ => Err("unsupported syscall"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Snapshot;
    fn manifest() -> Manifest {
        Manifest {
            hash: String::new(),
            fixture_manifest_hash: String::new(),
            payload_instructions: 1055,
            entry: 0x10000,
            workload: 2,
            iterations: 3,
            work: 12,
            checksum: 99,
            warm: true,
            loads: vec![],
        }
    }
    fn mark(seq: u64) -> [u64; 6] {
        [MARKER_MAGIC, seq, 2, 3, 1, 1]
    }
    fn boundary(seq: u64) -> Boundary {
        Boundary {
            ns: 100 * seq,
            totals: Snapshot {
                calls: seq,
                ..Snapshot::default()
            },
        }
    }
    fn record(checksum: u64) -> Vec<u8> {
        [MARKER_MAGIC, 1, 2, 3, 1, checksum, 99, 0, 12, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }
    fn ready() -> Protocol {
        let mut p = Protocol::new(manifest());
        for seq in 1..=3 {
            p.handle(39, mark(seq), None, boundary(seq)).unwrap();
        }
        p
    }
    #[test]
    fn full_protocol_validates_before_success() {
        let mut p = ready();
        assert_eq!(p.phases.timed().unwrap().ns, 100);
        assert_eq!(
            p.handle(4, [1, 0x10000, 80, 3, 1, 1], Some(&record(99)), boundary(4)),
            Ok(Reply::Return(80))
        );
        assert!(p
            .handle(4, [1, 0x10000, 80, 0, 0, 0], Some(&record(99)), boundary(5))
            .is_err());
        assert_eq!(
            p.handle(1, [0, 0x10000, 80, 3, 1, 1], None, boundary(5)),
            Ok(Reply::Exit)
        );
        assert!(p.handle(1, [0; 6], None, boundary(6)).is_err());
    }
    #[test]
    fn two_thread_identity_barrier_and_results_are_independently_validated() {
        let mut m = manifest();
        m.workload = 9;
        assert!(Protocol::for_thread(m.clone(), 2).is_err());
        for thread in 0..2 {
            let mut p = Protocol::for_thread(m.clone(), thread).unwrap();
            let mark = |seq| [MARKER_MAGIC, seq, 9, 3, 1, 2 | (thread << 32)];
            let mut wrong = mark(1);
            wrong[5] = 2 | ((1 - thread) << 32);
            assert!(p.handle(39, wrong, None, boundary(1)).is_err());
            assert!(p.handle(39, mark(4), None, boundary(1)).is_err());
            p.handle(39, mark(1), None, boundary(1)).unwrap();
            assert!(p.handle(39, mark(2), None, boundary(2)).is_err());
            assert_eq!(p.handle(39, mark(4), None, boundary(2)), Ok(Reply::Barrier));
            assert!(p.handle(39, mark(4), None, boundary(2)).is_err());
            p.handle(39, mark(2), None, boundary(3)).unwrap();
            p.handle(39, mark(3), None, boundary(4)).unwrap();
            let words = [MARKER_MAGIC, 2, 9, 3, 1, 99, 99, 0, 12, thread];
            let bytes: Vec<_> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
            let mut wrong = bytes.clone();
            wrong[72] = (1 - thread) as u8;
            assert!(p
                .handle(4, [1, 0, 80, 0, 0, 0], Some(&wrong), boundary(5))
                .is_err());
            assert_eq!(
                p.handle(4, [1, 0, 80, 0, 0, 0], Some(&bytes), boundary(5)),
                Ok(Reply::Return(80))
            );
            assert_eq!(p.handle(1, [0; 6], None, boundary(6)), Ok(Reply::Exit));
        }
    }

    #[test]
    fn reject_unexpected_calls_bad_markers_results_and_exit() {
        let mut p = Protocol::new(manifest());
        for number in [0, 3, 20, 59, 455, u64::MAX] {
            assert!(p.handle(number, [0; 6], None, boundary(1)).is_err());
        }
        assert!(p.handle(1, [0; 6], None, boundary(1)).is_err());
        for index in [0, 2, 3, 4, 5] {
            let mut args = mark(1);
            args[index] += 1;
            assert!(p.handle(39, args, None, boundary(1)).is_err());
        }
        assert!(p.handle(39, mark(2), None, boundary(2)).is_err());
        let mut p = ready();
        assert!(p
            .handle(4, [1, 0, 81, 0, 0, 0], Some(&record(99)), boundary(4))
            .is_err());
        assert!(p
            .handle(4, [1, 0, 80, 0, 0, 0], Some(&record(98)), boundary(4))
            .is_err());
        assert!(p.handle(4, [1, 0, 80, 0, 0, 0], None, boundary(4)).is_err());
        assert!(p.handle(1, [1, 0, 0, 0, 0, 0], None, boundary(4)).is_err());
    }
}
