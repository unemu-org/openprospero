// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Shared checks for the control-flow tests: graph properties of a [`Program`], invariants
//! of its region tree, and trace equivalence between walking the CFG and walking the tree.

#![allow(dead_code)]

use opgpu_gcn::cfg::{BlockId, Graph, Program, Region, Structure, Terminator};

/// Graph properties every built program must have.
pub fn check_program(p: &Program) {
    assert!(!p.blocks.is_empty());
    assert_eq!(p.blocks[0].start, 0, "the entry is block 0");
    let g = Graph::of(p);
    for (b, blk) in p.blocks.iter().enumerate() {
        // Instructions are contiguous inside a block and the block covers them.
        let insts = p.instructions(b);
        assert!(!insts.is_empty());
        assert_eq!(insts[0].0, blk.start);
        let mut at = blk.start;
        for (o, i) in insts {
            assert_eq!(*o, at, "block @{} is contiguous", blk.start);
            at += usize::from(i.dwords);
        }
        assert_eq!(at, blk.end);
        // Every edge goes to an instruction boundary that starts a block.
        for s in blk.term.successors() {
            let t = p.blocks[s].start;
            assert!(p.insts.binary_search_by_key(&t, |(o, _)| *o).is_ok());
            assert_eq!(p.block_at(t), Some(s));
        }
        // Every block is reachable (recursive traversal decodes nothing else).
        assert!(g.reachable(b), "block @{} reachable", blk.start);
    }
    // Instructions do not overlap.
    for w in p.insts.windows(2) {
        assert!(w[0].0 + usize::from(w[0].1.dwords) <= w[1].0);
    }
}

/// Invariants of a region tree: every block appears; every extra appearance is listed in
/// `duplicated`; branch blocks appear only as selection headers.
pub fn check_structure(p: &Program, s: &Structure) {
    let mut seen = vec![0usize; p.blocks.len()];
    fn walk(p: &Program, r: &Region, seen: &mut [usize]) {
        match r {
            Region::Block(b) => {
                assert!(!matches!(p.blocks[*b].term, Terminator::Branch { .. }));
                seen[*b] += 1;
            }
            Region::Seq(v) => v.iter().for_each(|r| walk(p, r, seen)),
            Region::If {
                header,
                taken,
                fall,
                ..
            } => {
                assert!(matches!(p.blocks[*header].term, Terminator::Branch { .. }));
                seen[*header] += 1;
                walk(p, taken, seen);
                walk(p, fall, seen);
            }
            Region::Loop {
                body,
                continue_block,
                ..
            } => {
                if let Some(c) = continue_block {
                    seen[*c] += 1;
                }
                walk(p, body, seen);
            }
            Region::Break | Region::Continue => {}
        }
    }
    walk(p, &s.root, &mut seen);
    let mut dup = vec![0usize; p.blocks.len()];
    for &d in &s.duplicated {
        dup[d] += 1;
    }
    for b in 0..p.blocks.len() {
        assert!(seen[b] >= 1, "block @{} placed", p.blocks[b].start);
        assert_eq!(
            seen[b] - 1,
            dup[b],
            "block @{} duplicates",
            p.blocks[b].start
        );
    }
}

/// Deterministic branch outcome for the `visit`-th execution of block `b`.
fn outcome(seed: u64, b: BlockId, visit: usize) -> bool {
    let mut x = seed ^ (b as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (visit as u64) << 32;
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^= x >> 33;
    x & 1 == 1
}

const CAP: usize = 4000;

/// The blocks a wave runs when it follows the CFG, with branch outcomes from `seed`.
pub fn cfg_trace(p: &Program, seed: u64) -> Vec<BlockId> {
    let mut visits = vec![0usize; p.blocks.len()];
    let mut trace = Vec::new();
    let mut cur = 0;
    while trace.len() < CAP {
        trace.push(cur);
        visits[cur] += 1;
        cur = match p.blocks[cur].term {
            Terminator::Fall(t) | Terminator::Jump(t) | Terminator::Call { next: t, .. } => t,
            Terminator::Branch { taken, fall, .. } => {
                if outcome(seed, cur, visits[cur] - 1) {
                    taken
                } else {
                    fall
                }
            }
            Terminator::End | Terminator::Return { .. } => break,
        };
    }
    trace
}

enum Flow {
    Normal,
    Break,
    Continue,
    End,
    Cap,
}

struct Walk<'a> {
    p: &'a Program,
    seed: u64,
    visits: Vec<usize>,
    trace: Vec<BlockId>,
}

impl Walk<'_> {
    fn visit(&mut self, b: BlockId) -> bool {
        if self.trace.len() >= CAP {
            return false;
        }
        self.trace.push(b);
        self.visits[b] += 1;
        true
    }

    fn run(&mut self, r: &Region) -> Flow {
        match r {
            Region::Block(b) => {
                if !self.visit(*b) {
                    return Flow::Cap;
                }
                if self.p.blocks[*b].term.is_exit() {
                    Flow::End
                } else {
                    Flow::Normal
                }
            }
            Region::Seq(v) => {
                for r in v {
                    match self.run(r) {
                        Flow::Normal => {}
                        f => return f,
                    }
                }
                Flow::Normal
            }
            Region::If {
                header,
                taken,
                fall,
                merge,
                ..
            } => {
                if !self.visit(*header) {
                    return Flow::Cap;
                }
                let arm = if outcome(self.seed, *header, self.visits[*header] - 1) {
                    taken
                } else {
                    fall
                };
                let f = self.run(arm);
                if matches!(f, Flow::Normal) {
                    assert!(merge.is_some(), "an arm without a merge falls through");
                }
                f
            }
            Region::Loop {
                header,
                body,
                continue_block,
                merge,
            } => loop {
                let before = self.trace.len();
                let f = self.run(body);
                assert!(self.trace.len() > before, "a loop iteration runs no block");
                match f {
                    Flow::Break => return Flow::Normal,
                    Flow::Continue => {
                        if let Some(c) = continue_block {
                            if !self.visit(*c) {
                                return Flow::Cap;
                            }
                            let next = match self.p.blocks[*c].term {
                                Terminator::Fall(t)
                                | Terminator::Jump(t)
                                | Terminator::Call { next: t, .. } => t,
                                Terminator::Branch { taken, fall, .. } => {
                                    if outcome(self.seed, *c, self.visits[*c] - 1) {
                                        taken
                                    } else {
                                        fall
                                    }
                                }
                                t => panic!("continue block ends in {t:?}"),
                            };
                            if next == *merge {
                                return Flow::Normal;
                            }
                            assert_eq!(next, *header);
                        }
                    }
                    Flow::Normal => {
                        panic!("loop body @{} falls through", self.p.blocks[*header].start)
                    }
                    f => return f,
                }
            },
            Region::Break => Flow::Break,
            Region::Continue => Flow::Continue,
        }
    }
}

/// The blocks a wave runs when it follows the region tree.
pub fn tree_trace(p: &Program, s: &Structure, seed: u64) -> Vec<BlockId> {
    let mut w = Walk {
        p,
        seed,
        visits: vec![0; p.blocks.len()],
        trace: Vec::new(),
    };
    match w.run(&s.root) {
        Flow::End | Flow::Cap => {}
        Flow::Normal => panic!("the program falls off the tree"),
        Flow::Break | Flow::Continue => panic!("break/continue outside a loop"),
    }
    w.trace
}

/// The tree runs the same blocks as the CFG for `seeds` branch-outcome sequences.
pub fn check_traces(p: &Program, s: &Structure, seeds: u64) {
    for seed in 0..seeds {
        assert_eq!(cfg_trace(p, seed), tree_trace(p, s, seed), "seed {seed}");
    }
}

/// Little-endian dwords of a byte string.
pub fn words(bytes: &[u8]) -> Vec<u32> {
    assert!(bytes.len().is_multiple_of(4));
    bytes
        .chunks(4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}
