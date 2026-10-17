// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Graph facts over a [`Program`]: predecessors, reverse post-order, dominators (Cooper,
//! Harvey and Kennedy, "A Simple, Fast Dominance Algorithm", 2001), the reducibility test
//! (every DFS retreating edge must be a back edge, i.e. its target dominates its source)
//! and natural loops.

use super::{BlockId, CfgError, Program};

/// Successors, predecessors, depth-first order and dominators of a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Graph {
    /// Successors of each block (taken first for a branch).
    pub succs: Vec<Vec<BlockId>>,
    /// Predecessors of each block, without duplicates.
    pub preds: Vec<Vec<BlockId>>,
    /// Blocks reachable from the entry in reverse post-order.
    pub rpo: Vec<BlockId>,
    /// Position of each block in `rpo` (`usize::MAX` if unreachable).
    pub rpo_index: Vec<usize>,
    /// Immediate dominator of each reachable block (the entry is its own); `None` if
    /// unreachable.
    pub idom: Vec<Option<BlockId>>,
    /// DFS retreating edges `(from, to)`: `to` is on the DFS stack when the edge is seen.
    pub retreating: Vec<(BlockId, BlockId)>,
}

impl Graph {
    /// Compute the graph facts of `p`.
    pub fn of(p: &Program) -> Graph {
        let n = p.blocks.len();
        let succs: Vec<Vec<BlockId>> = p.blocks.iter().map(|b| b.term.successors()).collect();
        let mut preds = vec![Vec::new(); n];
        for (b, ss) in succs.iter().enumerate() {
            for &s in ss {
                if !preds[s].contains(&b) {
                    preds[s].push(b);
                }
            }
        }
        // Iterative DFS for post-order and retreating edges.
        let mut post = Vec::with_capacity(n);
        let mut retreating = Vec::new();
        let mut state = vec![0u8; n]; // 0 new, 1 on stack, 2 done
        if n > 0 {
            let mut stack: Vec<(BlockId, usize)> = vec![(0, 0)];
            state[0] = 1;
            while let Some(&mut (b, ref mut k)) = stack.last_mut() {
                if let Some(&s) = succs[b].get(*k) {
                    *k += 1;
                    match state[s] {
                        0 => {
                            state[s] = 1;
                            stack.push((s, 0));
                        }
                        1 => retreating.push((b, s)),
                        _ => {}
                    }
                } else {
                    state[b] = 2;
                    post.push(b);
                    stack.pop();
                }
            }
        }
        let rpo: Vec<BlockId> = post.into_iter().rev().collect();
        let mut order = vec![usize::MAX; n];
        for (i, &b) in rpo.iter().enumerate() {
            order[b] = i;
        }
        let mut idom: Vec<Option<BlockId>> = vec![None; n];
        if n > 0 {
            idom[0] = Some(0);
            let mut changed = true;
            while changed {
                changed = false;
                for &b in rpo.iter().skip(1) {
                    let mut new: Option<BlockId> = None;
                    for &p in &preds[b] {
                        if idom[p].is_none() {
                            continue;
                        }
                        new = Some(match new {
                            None => p,
                            Some(mut a) => {
                                // intersect
                                let mut c = p;
                                while a != c {
                                    while order[a] > order[c] {
                                        a = idom[a].expect("processed");
                                    }
                                    while order[c] > order[a] {
                                        c = idom[c].expect("processed");
                                    }
                                }
                                a
                            }
                        });
                    }
                    if new.is_some() && idom[b] != new {
                        idom[b] = new;
                        changed = true;
                    }
                }
            }
        }
        Graph {
            succs,
            preds,
            rpo,
            rpo_index: order,
            idom,
            retreating,
        }
    }

    /// Whether `a` dominates `b` (both reachable).
    pub fn dominates(&self, a: BlockId, b: BlockId) -> bool {
        let mut x = b;
        loop {
            if x == a {
                return true;
            }
            match self.idom[x] {
                Some(d) if d != x => x = d,
                _ => return false,
            }
        }
    }

    /// Whether `b` is reachable from the entry.
    pub fn reachable(&self, b: BlockId) -> bool {
        self.idom[b].is_some()
    }
}

/// A natural loop (after merging the loops of back edges that share a header).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NaturalLoop {
    pub header: BlockId,
    /// Sources of the back edges, in block order.
    pub latches: Vec<BlockId>,
    /// `body[b]`: block `b` is in the loop.
    pub body: Vec<bool>,
    /// The block after the loop.
    pub merge: BlockId,
    /// `tail[b]`: block `b` is outside the loop on an exit path that leads only to the merge
    /// (or ends the program); a `break` runs it before leaving.
    pub tail: Vec<bool>,
    /// The single latch when it can serve as the continue block: it is not the header and
    /// it goes only to the header and the merge.
    pub continue_block: Option<BlockId>,
}

/// An "early exit": a block that ends the program and is not dominated by `h`. Edges from
/// inside a construct headed by `h` to such a block leave the construct by ending the wave
/// (the kill/discard block compilers share between sites); they never constrain where the
/// construct merges, and the block is emitted once per site.
pub(super) fn early_exit(p: &Program, g: &Graph, h: BlockId, b: BlockId) -> bool {
    p.blocks[b].term.is_exit() && !g.dominates(h, b)
}

/// Check reducibility and find the natural loops, keyed by header.
pub(super) fn loops(p: &Program, g: &Graph) -> Result<Vec<NaturalLoop>, CfgError> {
    let n = p.blocks.len();
    let off = |b: BlockId| p.blocks[b].start;
    for &(u, v) in &g.retreating {
        if !g.dominates(v, u) {
            return Err(CfgError::Irreducible {
                from: off(u),
                to: off(v),
            });
        }
    }
    let mut headers: Vec<BlockId> = g.retreating.iter().map(|&(_, h)| h).collect();
    headers.sort_unstable();
    headers.dedup();
    let headers_all = headers.clone();
    let mut out = Vec::new();
    for h in headers {
        let mut latches: Vec<BlockId> = g.preds[h]
            .iter()
            .copied()
            .filter(|&u| g.reachable(u) && g.dominates(h, u))
            .collect();
        latches.sort_unstable();
        let mut body = vec![false; n];
        body[h] = true;
        let mut stack = latches.clone();
        while let Some(x) = stack.pop() {
            if body[x] {
                continue;
            }
            body[x] = true;
            stack.extend(g.preds[x].iter().copied());
        }
        let mut exits: Vec<BlockId> = Vec::new();
        for b in (0..n).filter(|&b| body[b]) {
            for &s in &g.succs[b] {
                if !body[s] && !exits.contains(&s) {
                    exits.push(s);
                }
            }
        }
        exits.sort_unstable();
        // The merge is the one exit target that does not end the program. Exit targets that
        // end the program have no successor, so they can sit inside the loop body as
        // terminal arms. When every target ends the program, the merge is the one a latch
        // reaches, else the one the header dominates (the others are early exits shared
        // with code outside the loop).
        let continuing: Vec<BlockId> = exits
            .iter()
            .copied()
            .filter(|&x| !p.blocks[x].term.is_exit())
            .collect();
        let from_latch: Vec<BlockId> = exits
            .iter()
            .copied()
            .filter(|x| latches.iter().any(|&l| g.succs[l].contains(x)))
            .collect();
        let dominated: Vec<BlockId> = exits
            .iter()
            .copied()
            .filter(|&x| !early_exit(p, g, h, x))
            .collect();
        // Several continuing exits: one of them is the merge if every path from each other
        // one leads to it (or ends the program) without entering a loop; those paths are
        // exit tails.
        let mut tail = vec![false; n];
        let mut continuing = continuing;
        if continuing.len() > 1 {
            let leads = |x: BlockId, m: BlockId| -> Option<Vec<BlockId>> {
                let mut seen = Vec::new();
                let mut st = vec![x];
                while let Some(y) = st.pop() {
                    if y == m || seen.contains(&y) {
                        continue;
                    }
                    if body[y] || headers_all.contains(&y) {
                        return None;
                    }
                    seen.push(y);
                    st.extend(g.succs[y].iter().copied());
                }
                Some(seen)
            };
            let found: Vec<(BlockId, Vec<BlockId>)> = continuing
                .iter()
                .filter_map(|&m| {
                    let mut all = Vec::new();
                    for &x in continuing.iter().filter(|&&x| x != m) {
                        all.extend(leads(x, m)?);
                    }
                    Some((m, all))
                })
                .collect();
            if let [(m, ref t)] = found[..] {
                for &b in t {
                    tail[b] = true;
                }
                continuing = vec![m];
            }
        }
        let pick = if exits.len() <= 1 {
            &exits
        } else if !continuing.is_empty() {
            &continuing
        } else if from_latch.len() == 1 {
            &from_latch
        } else if !dominated.is_empty() {
            &dominated
        } else {
            &exits
        };
        let merge = match pick[..] {
            [] => return Err(CfgError::LoopWithoutExit { header: off(h) }),
            [m] => m,
            [a, b, ..] => {
                return Err(CfgError::LoopExits {
                    header: off(h),
                    first: off(a),
                    second: off(b),
                })
            }
        };
        let continue_block = match latches[..] {
            [l] if l != h && g.succs[l].iter().all(|&s| s == h || s == merge) => Some(l),
            _ => None,
        };
        out.push(NaturalLoop {
            header: h,
            latches,
            body,
            merge,
            tail,
            continue_block,
        });
    }
    Ok(out)
}
