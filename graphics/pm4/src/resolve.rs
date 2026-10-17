// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Following `INDIRECT_BUFFER` jumps through a caller-supplied memory.
//!
//! The walker reports a jump and stops there; this module is the caller side. It reads
//! each buffer through [`Memory`], which is where the guest-to-host translation (the MAP
//! table of chapter 09) lives, and walks it with a fresh [`Walker`].
//!
//! Semantics (radeon `cik_ring_ib_execute`, Mesa `ac_emit_cp_indirect_buffer`): an
//! `INDIRECT_BUFFER` without `CHAIN` runs the target and then returns to the packet after
//! the jump; with `CHAIN` the current buffer ends and the walk continues in the target at
//! the same depth. `INDIRECT_BUFFER_CONST` feeds the constant engine and is not followed
//! unless [`Limits::follow_constant`] is set.

use crate::packet::{Engine, Jump};
use crate::walk::{Item, Walker};

/// A memory error: `len` bytes at `va` could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryError {
    /// GPU VA of the failed read.
    pub va: u64,
    /// Bytes asked for.
    pub len: usize,
}

/// GPU memory as the resolver sees it.
pub trait Memory {
    /// Fill `out` with the bytes at GPU VA `va`.
    fn read(&self, va: u64, out: &mut [u8]) -> Result<(), MemoryError>;
}

/// Bounds for one resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Deepest call level. The root buffer is depth 0. GFX7 has two IB levels (IB1
    /// from the ring, IB2 from an IB1), so with a submitted DCB as the root the default
    /// is 1.
    pub max_depth: u8,
    /// Most dwords walked in total, across chains and calls. Stops chain loops.
    pub max_dwords: u64,
    /// Follow `INDIRECT_BUFFER_CONST` too.
    pub follow_constant: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_depth: 1,
            max_dwords: 1 << 26,
            follow_constant: false,
        }
    }
}

/// Why a resolve stopped early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveError {
    /// A buffer could not be read.
    Memory(MemoryError),
    /// A call would go past [`Limits::max_depth`].
    TooDeep {
        /// VA of the jump packet.
        at: u64,
        /// Depth the target would have had.
        depth: u8,
    },
    /// [`Limits::max_dwords`] reached.
    Budget {
        /// VA of the jump that would have gone over it.
        at: u64,
    },
}

impl From<MemoryError> for ResolveError {
    fn from(e: MemoryError) -> Self {
        ResolveError::Memory(e)
    }
}

/// Where an item came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// Call depth (0 for the root buffer).
    pub depth: u8,
    /// GPU VA of the buffer being walked.
    pub base: u64,
}

/// Counts from one resolve.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    /// Items visited.
    pub items: u64,
    /// Dwords read.
    pub dwords: u64,
    /// Calls followed.
    pub calls: u64,
    /// Chains followed.
    pub chains: u64,
    /// Jumps reported but not followed (constant engine).
    pub skipped: u64,
}

struct Open {
    bytes: Vec<u8>,
    base: u64,
    resume_dw: usize,
    depth: u8,
}

fn load<M: Memory>(mem: &M, va: u64, size_dw: u32, depth: u8) -> Result<Open, MemoryError> {
    let mut bytes = vec![0; size_dw as usize * 4];
    mem.read(va, &mut bytes)?;
    Ok(Open {
        bytes,
        base: va,
        resume_dw: 0,
        depth,
    })
}

/// Walk the buffer at `va` (`size_dw` dwords) and every jump it makes, calling `visit` on
/// each item in CP order. Jump items are visited before their target.
pub fn resolve<M: Memory>(
    mem: &M,
    va: u64,
    size_dw: u32,
    limits: &Limits,
    mut visit: impl FnMut(Frame, &Item<'_>),
) -> Result<Summary, ResolveError> {
    let mut sum = Summary {
        dwords: size_dw as u64,
        ..Summary::default()
    };
    if sum.dwords > limits.max_dwords {
        return Err(ResolveError::Budget { at: va });
    }
    let mut stack = vec![load(mem, va, size_dw, 0)?];
    while let Some(top) = stack.last_mut() {
        let frame = Frame {
            depth: top.depth,
            base: top.base,
        };
        let mut walker = Walker::at(&top.bytes, top.base, top.resume_dw);
        let mut next: Option<(Jump, u64)> = None;
        for item in walker.by_ref() {
            sum.items += 1;
            visit(frame, &item);
            if let Some(j) = item.jump() {
                if j.engine == Engine::Constant && !limits.follow_constant {
                    sum.skipped += 1;
                    continue;
                }
                next = Some((*j, item.va()));
                break;
            }
        }
        top.resume_dw = walker.offset() / 4;
        let Some((jump, at)) = next else {
            stack.pop();
            continue;
        };
        sum.dwords += jump.size_dw() as u64;
        if sum.dwords > limits.max_dwords {
            return Err(ResolveError::Budget { at });
        }
        if jump.chain() {
            let depth = frame.depth;
            stack.pop();
            stack.push(load(mem, jump.target(), jump.size_dw(), depth)?);
            sum.chains += 1;
        } else {
            let depth = frame.depth + 1;
            if depth > limits.max_depth {
                return Err(ResolveError::TooDeep { at, depth });
            }
            stack.push(load(mem, jump.target(), jump.size_dw(), depth)?);
            sum.calls += 1;
        }
    }
    Ok(sum)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::{pkt3, PKT2_NOP_PAD};
    use crate::opcode as op;
    use crate::packet::Op;
    use crate::words::to_bytes;
    use std::collections::BTreeMap;

    /// Buffers placed at VAs that have nothing to do with host addresses.
    struct Map(BTreeMap<u64, Vec<u8>>);

    impl Memory for Map {
        fn read(&self, va: u64, out: &mut [u8]) -> Result<(), MemoryError> {
            let err = MemoryError { va, len: out.len() };
            let (&base, bytes) = self.0.range(..=va).next_back().ok_or(err)?;
            let off = (va - base) as usize;
            let src = bytes.get(off..off + out.len()).ok_or(err)?;
            out.copy_from_slice(src);
            Ok(())
        }
    }

    fn ib(target: u64, size: u32, chain: bool) -> [u32; 4] {
        [
            pkt3(op::INDIRECT_BUFFER, 2, false),
            target as u32,
            (target >> 32) as u32,
            size | (chain as u32) << 20 | 1 << 23,
        ]
    }

    fn nop(v: u32) -> [u32; 2] {
        [pkt3(op::NOP, 0, false), v]
    }

    fn nops_seen(
        m: &Map,
        root: u64,
        size: u32,
        limits: &Limits,
    ) -> (Vec<(u8, u32)>, Result<Summary, ResolveError>) {
        let mut seen = Vec::new();
        let r = resolve(m, root, size, limits, |f, it| {
            if let Item::Type3 {
                op: Op::Nop { body },
                ..
            } = it
            {
                seen.push((f.depth, body.at(0)));
            }
        });
        (seen, r)
    }

    #[test]
    fn call_returns_and_chain_does_not() {
        let mut m = BTreeMap::new();
        let a: Vec<u32> = [
            &nop(1)[..],
            &ib(0x20_0000, 4, false),
            &nop(2),
            &ib(0x30_0000, 2, true),
            &nop(99),
        ]
        .concat();
        m.insert(0x10_0000, to_bytes(&a));
        m.insert(
            0x20_0000,
            to_bytes(&[&nop(10)[..], &[PKT2_NOP_PAD, PKT2_NOP_PAD]].concat()),
        );
        m.insert(0x30_0000, to_bytes(&nop(3)));
        let m = Map(m);
        let (seen, r) = nops_seen(&m, 0x10_0000, a.len() as u32, &Limits::default());
        assert_eq!(seen, vec![(0, 1), (1, 10), (0, 2), (0, 3)]);
        let s = r.unwrap();
        assert_eq!((s.calls, s.chains), (1, 1));
    }

    #[test]
    fn depth_limit() {
        let mut m = BTreeMap::new();
        m.insert(0x1000, to_bytes(&ib(0x2000, 4, false)));
        m.insert(0x2000, to_bytes(&ib(0x3000, 2, false)));
        m.insert(0x3000, to_bytes(&nop(0)));
        let m = Map(m);
        let (_, r) = nops_seen(&m, 0x1000, 4, &Limits::default());
        assert_eq!(
            r,
            Err(ResolveError::TooDeep {
                at: 0x2000,
                depth: 2
            })
        );
    }

    #[test]
    fn chain_loop_hits_the_budget() {
        let mut m = BTreeMap::new();
        m.insert(0x1000, to_bytes(&ib(0x1000, 4, true)));
        let m = Map(m);
        let limits = Limits {
            max_dwords: 1000,
            ..Limits::default()
        };
        let (_, r) = nops_seen(&m, 0x1000, 4, &limits);
        assert_eq!(r, Err(ResolveError::Budget { at: 0x1000 }));
    }

    #[test]
    fn unreadable_target() {
        let mut m = BTreeMap::new();
        m.insert(0x1000, to_bytes(&ib(0x9000, 4, false)));
        let m = Map(m);
        let (_, r) = nops_seen(&m, 0x1000, 4, &Limits::default());
        assert_eq!(
            r,
            Err(ResolveError::Memory(MemoryError {
                va: 0x9000,
                len: 16
            }))
        );
    }

    #[test]
    fn constant_ib_is_reported_not_followed() {
        let mut m = BTreeMap::new();
        let mut a = ib(0x2000, 2, false);
        a[0] = pkt3(op::INDIRECT_BUFFER_CONST, 2, false);
        m.insert(0x1000, to_bytes(&a));
        m.insert(0x2000, to_bytes(&nop(5)));
        let m = Map(m);
        let (seen, r) = nops_seen(&m, 0x1000, 4, &Limits::default());
        assert!(seen.is_empty());
        assert_eq!(r.unwrap().skipped, 1);
        let follow = Limits {
            follow_constant: true,
            ..Limits::default()
        };
        let (seen, _) = nops_seen(&m, 0x1000, 4, &follow);
        assert_eq!(seen, vec![(1, 5)]);
    }
}
