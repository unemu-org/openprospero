// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The structured region tree: selections and loops recovered from a [`Program`]'s CFG,
//! without changing what the program does.
//!
//! The target is SPIR-V's structured control flow (Khronos SPIR-V spec 2.11, "Structured
//! Control Flow"): a selection has a header and a merge block, a loop a header, a continue
//! target and a merge block; inside a construct, control may also leave by `break` (to the
//! innermost loop's merge), `continue` (to its continue target) or by ending the program.
//! The rules, as implemented:
//!
//! * Loops are natural loops of a reducible CFG (every DFS retreating edge goes to a block
//!   that dominates its source; otherwise [`CfgError::Irreducible`]). Back edges that share a
//!   header form one loop. The exit edges must all reach one block, the loop's merge
//!   ([`CfgError::LoopExits`] otherwise); exits to an "early exit" (a block that ends the
//!   program and is not dominated by the header) do not count. When the loop has one latch,
//!   other than the header, that goes only to the header or the merge, the latch is the
//!   loop's continue block; otherwise each back edge is a `continue` straight to the header.
//!   A loop header may be the program entry (a SPIR-V backend adds its own entry block).
//! * A selection's merge is the immediate post-dominator of its header in the CFG cut to the
//!   enclosing construct: edges to the enclosing loop's header, continue block and merge go
//!   to the virtual exit; edges to an early exit of the header (other than the enclosing
//!   region's end), and edges into blocks that cannot reach the enclosing region's end, are
//!   ignored (those paths end the wave). With no
//!   such post-dominator, both arms end in `break`, `continue` or the end of the program, and
//!   the selection has no merge.
//! * Every block belongs to one region. The exception is a tail: when a block is reached from
//!   a second region and every path from it reaches the end of the region being built, ends
//!   the program, or leaves the innermost loop (`break`/`continue`), without passing a loop
//!   header, the tail up to the region's end is emitted again there
//!   ([`Structure::duplicated`]). This is node splitting of an acyclic part of the graph and
//!   is exact. Any other block reached from two regions is [`Unstructured::CrossEdge`];
//!   duplication beyond [`DUPLICATION_LIMIT`] times the program's instructions is
//!   [`Unstructured::Duplication`].
//!
//! This is recovery, not restructuring: nothing is split except acyclic tails, and no guard
//! variables are introduced. LLVM (`StructurizeCFG` before `SILowerControlFlow`) and Mesa ACO
//! (`aco_isel_cfg.cpp`: `begin_divergent_if_then`, `begin_loop`, `emit_loop_break`) both emit
//! structured control flow for GFX7; after their block placement and branch folding the
//! wave-level CFG nests up to shared tails (`s_cbranch_execz` from one arm of a selection into
//! the other, a kill block shared by several sites, a latch shared by two paths). `tests/cfg.rs` checks LLVM 21's output.

use super::graph::{early_exit, loops, Graph, NaturalLoop};
use super::{BlockId, CfgError, Cond, Program, Terminator, Unstructured};

/// A structured region.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Region {
    /// A block that does not end in a conditional branch: run it, then go on.
    Block(BlockId),
    /// Regions one after another.
    Seq(Vec<Region>),
    /// A selection: run the `header` block (it ends in a conditional branch), then the
    /// `taken` or the `fall` arm, then continue at `merge` (`None` when no arm reaches it).
    If {
        /// The block with the branch.
        header: BlockId,
        /// The branch condition.
        cond: Cond,
        /// The arm for the branch target.
        taken: Box<Region>,
        /// The arm for the next instruction.
        fall: Box<Region>,
        /// Where the arms meet.
        merge: Option<BlockId>,
    },
    /// A loop: `body` starts at `header`; every path through it ends in `Break`,
    /// `Continue` or the end of the program. A `Continue` runs `continue_block` (when
    /// there is one), which goes back to the header or to `merge`.
    Loop {
        /// The loop header.
        header: BlockId,
        /// The body.
        body: Box<Region>,
        /// The continue block.
        continue_block: Option<BlockId>,
        /// The block after the loop.
        merge: BlockId,
    },
    /// Leave the innermost loop (go to its merge).
    Break,
    /// Go to the innermost loop's continue block, or straight to its header.
    Continue,
}

/// A loop of the program.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Loop {
    /// The header.
    pub header: BlockId,
    /// Blocks with a back edge to the header.
    pub latches: Vec<BlockId>,
    /// The continue block, if the loop has one.
    pub continue_block: Option<BlockId>,
    /// The block after the loop.
    pub merge: BlockId,
    /// The blocks of the loop, in block order.
    pub body: Vec<BlockId>,
}

/// The region tree of a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Structure {
    /// The program as one region.
    pub root: Region,
    /// Every loop.
    pub loops: Vec<Loop>,
    /// Blocks of tails emitted more than once (once per extra appearance; module docs).
    pub duplicated: Vec<BlockId>,
}

/// Recover the region tree of `p`.
pub fn structurize(p: &Program) -> Result<Structure, CfgError> {
    let g = Graph::of(p);
    let nl = loops(p, &g)?;
    let mut b = Builder {
        p,
        g: &g,
        loops: &nl,
        claimed: vec![false; p.blocks.len()],
        duplicated: Vec::new(),
        copying: 0,
        copied: 0,
    };
    let root = b.region(0, None, None, false)?;
    let duplicated = b.duplicated;
    debug_assert!(
        b.claimed.iter().all(|&c| c),
        "every reachable block is placed"
    );
    let loops = nl
        .iter()
        .map(|l| Loop {
            header: l.header,
            latches: l.latches.clone(),
            continue_block: l.continue_block,
            merge: l.merge,
            body: (0..p.blocks.len()).filter(|&x| l.body[x]).collect(),
        })
        .collect();
    Ok(Structure {
        root,
        loops,
        duplicated,
    })
}

struct Builder<'a> {
    p: &'a Program,
    g: &'a Graph,
    loops: &'a [NaturalLoop],
    claimed: Vec<bool>,
    duplicated: Vec<BlockId>,
    /// Nonzero while a tail is being emitted again.
    copying: usize,
    /// Instructions emitted again so far.
    copied: usize,
}

/// Most instructions [`structurize`] emits again, as a multiple of the program's
/// instructions.
pub const DUPLICATION_LIMIT: usize = 4;

/// A set of dense node indices, or every node (⊤: the node only reaches ignored paths).
type Set = Option<Vec<u64>>;

/// How a selection's merge is looked for, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// The immediate post-dominator when every edge into a block that ends the program
    /// (other than the region's end) and every `break` and `continue` edge is ignored: where
    /// the paths that go on meet.
    SkipExits,
    /// The immediate post-dominator when only edges to early exits of the header and to
    /// blocks that cannot reach the region's end are ignored.
    Exits,
    /// Without a post-dominator: the first block, in reverse post-order, that both arms
    /// reach.
    FirstCommon,
}

impl Builder<'_> {
    fn err(&self, b: BlockId, why: Unstructured) -> CfgError {
        CfgError::Unstructured {
            block: self.p.blocks[b].start,
            why,
        }
    }

    /// The region from `entry` up to (not including) `stop` (`None`: up to the end of the
    /// program, or of the loop body when `ctx` is set). `body` marks the start of `ctx`'s
    /// body, whose first block is the loop header itself.
    fn region(
        &mut self,
        entry: BlockId,
        stop: Option<BlockId>,
        ctx: Option<&NaturalLoop>,
        body: bool,
    ) -> Result<Region, CfgError> {
        let mut seq = Vec::new();
        let mut cur = entry;
        let mut at_body_start = body;
        loop {
            if Some(cur) == stop {
                break;
            }
            if let Some(c) = ctx {
                if cur == c.merge {
                    seq.push(Region::Break);
                    break;
                }
                if !at_body_start && (cur == c.header || Some(cur) == c.continue_block) {
                    seq.push(Region::Continue);
                    break;
                }
                if !c.body[cur] && !c.tail[cur] && !self.p.blocks[cur].term.is_exit() {
                    return Err(self.err(cur, Unstructured::Escape));
                }
            }
            if !at_body_start {
                if let Some(l) = self.loops.iter().find(|l| l.header == cur) {
                    // A loop is entered once; it is never duplicated.
                    if self.claimed[cur] || self.copying > 0 {
                        return Err(self.err(cur, Unstructured::CrossEdge));
                    }
                    let inner = self.region(cur, None, Some(l), true)?;
                    seq.push(Region::Loop {
                        header: cur,
                        body: Box::new(inner),
                        continue_block: l.continue_block,
                        merge: l.merge,
                    });
                    if let Some(cb) = l.continue_block {
                        if self.claimed[cb] {
                            return Err(self.err(cb, Unstructured::CrossEdge));
                        }
                        self.claimed[cb] = true;
                    }
                    cur = l.merge;
                    continue;
                }
            }
            at_body_start = false;
            let term = self.p.blocks[cur].term;
            if self.copying > 0 {
                self.duplicated.push(cur);
                self.copied += self.p.blocks[cur].insts.len();
                if self.copied > DUPLICATION_LIMIT * self.p.insts.len() {
                    return Err(self.err(cur, Unstructured::Duplication));
                }
            } else if self.claimed[cur] {
                if !self.terminal_tail(cur, stop, ctx) {
                    return Err(self.err(cur, Unstructured::CrossEdge));
                }
                self.copying += 1;
                let tail = self.region(cur, stop, ctx, false);
                self.copying -= 1;
                seq.push(tail?);
                break;
            } else {
                self.claimed[cur] = true;
            }
            match term {
                Terminator::End | Terminator::Return { .. } => {
                    seq.push(Region::Block(cur));
                    break;
                }
                Terminator::Fall(t) | Terminator::Jump(t) | Terminator::Call { next: t, .. } => {
                    seq.push(Region::Block(cur));
                    cur = t;
                }
                Terminator::Branch { cond, taken, fall } => {
                    let merge = self
                        .merge_of(cur, stop, ctx)
                        .or_else(|| self.continue_merge(cur, stop, ctx));
                    let arm_stop = merge.or(stop);
                    let t = self.arm(taken, arm_stop, ctx)?;
                    let f = self.arm(fall, arm_stop, ctx)?;
                    seq.push(Region::If {
                        header: cur,
                        cond,
                        taken: Box::new(t),
                        fall: Box::new(f),
                        merge,
                    });
                    match merge {
                        Some(m) => cur = m,
                        None => break,
                    }
                }
            }
        }
        Ok(if seq.len() == 1 {
            seq.pop().expect("one region")
        } else {
            Region::Seq(seq)
        })
    }

    /// Whether every path from `b` reaches `stop`, ends the program, or reaches the innermost
    /// loop's header, continue block or merge, without passing a loop header or a block
    /// outside the loop.
    fn terminal_tail(&self, b: BlockId, stop: Option<BlockId>, ctx: Option<&NaturalLoop>) -> bool {
        let p = self.p;
        let mut seen = vec![false; p.blocks.len()];
        let mut st = vec![b];
        while let Some(x) = st.pop() {
            if std::mem::replace(&mut seen[x], true) {
                continue;
            }
            if Some(x) == stop {
                continue;
            }
            if let Some(c) = ctx {
                if x == c.header || x == c.merge || Some(x) == c.continue_block {
                    continue;
                }
                if !c.body[x] && !c.tail[x] && !p.blocks[x].term.is_exit() {
                    return false;
                }
            }
            if self.loops.iter().any(|l| l.header == x) {
                return false;
            }
            st.extend(self.g.succs[x].iter().copied());
        }
        true
    }

    fn arm(
        &mut self,
        target: BlockId,
        stop: Option<BlockId>,
        ctx: Option<&NaturalLoop>,
    ) -> Result<Region, CfgError> {
        if Some(target) == stop {
            return Ok(Region::Seq(Vec::new()));
        }
        self.region(target, stop, ctx, false)
    }

    /// The merge of the selection headed by `h` (see the module docs): first where the paths
    /// that do not end the program meet; failing that, with blocks that end the program
    /// taking part.
    fn merge_of(
        &self,
        h: BlockId,
        stop: Option<BlockId>,
        ctx: Option<&NaturalLoop>,
    ) -> Option<BlockId> {
        self.post_dominator(h, stop, ctx, Pass::SkipExits)
            .or_else(|| self.post_dominator(h, stop, ctx, Pass::Exits))
            .or_else(|| self.post_dominator(h, stop, ctx, Pass::FirstCommon))
    }

    /// The innermost loop's continue block, when every path from the selection headed by
    /// `h` goes on to it inside the loop body (no `break`, no inner loop, not past `stop`):
    /// the arms meet there, where the iteration ends. Without it such a selection has no
    /// merge and both arms end in `continue`, which leaves the lanes a selection on EXEC
    /// skips without a place to wait (S35, `loop_inner_if.s`).
    fn continue_merge(
        &self,
        h: BlockId,
        stop: Option<BlockId>,
        ctx: Option<&NaturalLoop>,
    ) -> Option<BlockId> {
        let c = ctx?;
        let cb = c.continue_block?;
        if h == cb {
            return None;
        }
        let mut seen = vec![false; self.p.blocks.len()];
        let mut pending = self.g.succs[h].clone();
        while let Some(x) = pending.pop() {
            if x == cb || std::mem::replace(&mut seen[x], true) {
                continue;
            }
            if Some(x) == stop
                || x == c.header
                || !c.body[x]
                || self.loops.iter().any(|l| l.header == x)
            {
                return None;
            }
            pending.extend(self.g.succs[x].iter().copied());
        }
        Some(cb)
    }

    /// A merge candidate for `h` in the cut graph (see [`Pass`]).
    fn post_dominator(
        &self,
        h: BlockId,
        stop: Option<BlockId>,
        ctx: Option<&NaturalLoop>,
        pass: Pass,
    ) -> Option<BlockId> {
        let skip_exits = pass == Pass::SkipExits;
        let p = self.p;
        let g = self.g;
        let n = p.blocks.len();
        // Blocks that can reach `stop`.
        let reaches_stop: Option<Vec<bool>> = stop.map(|s| {
            let mut r = vec![false; n];
            let mut st = vec![s];
            while let Some(x) = st.pop() {
                if !r[x] {
                    r[x] = true;
                    st.extend(g.preds[x].iter().copied());
                }
            }
            r
        });
        // A selection none of whose paths reaches the region's end is a terminal region of
        // its own: look for its merge as if at the top level.
        let (stop, reaches_stop) = match reaches_stop {
            Some(r) if !r[h] => (None, None),
            r => (stop, r),
        };
        // Successors in the cut graph: Some(v) a block, None the virtual exit; ignored
        // edges are dropped.
        let cut = |b: BlockId| -> Vec<Option<BlockId>> {
            if p.blocks[b].term.is_exit() || Some(b) == stop {
                return vec![None];
            }
            let mut out = Vec::new();
            for &s in &g.succs[b] {
                // Some(Some(b)): an edge to b; Some(None): to the virtual exit; None: ignored.
                let leaf = ctx
                    .is_some_and(|c| s == c.header || s == c.merge || Some(s) == c.continue_block);
                let escapes =
                    ctx.is_some_and(|c| !c.body[s] && !c.tail[s] && !p.blocks[s].term.is_exit());
                let ends = Some(s) != stop && p.blocks[s].term.is_exit();
                let e = if leaf && skip_exits {
                    // `break`/`continue` leave the construct like the end of the program.
                    None
                } else if leaf || escapes {
                    Some(None)
                } else if (ends && skip_exits)
                    || (Some(s) != stop && early_exit(p, g, h, s))
                    || reaches_stop.as_ref().is_some_and(|r| !r[s])
                {
                    // Paths that end the wave before the region's end.
                    None
                } else {
                    Some(Some(s))
                };
                if let Some(v) = e {
                    if !out.contains(&v) {
                        out.push(v);
                    }
                }
            }
            out
        };
        // Nodes reachable from h in the cut graph, densely numbered; the exit is last.
        let mut idx = vec![usize::MAX; n];
        let mut nodes = vec![h];
        idx[h] = 0;
        let mut succ: Vec<Vec<Option<BlockId>>> = Vec::new();
        let mut k = 0;
        while k < nodes.len() {
            let ss = cut(nodes[k]);
            for &s in ss.iter().flatten() {
                if idx[s] == usize::MAX {
                    idx[s] = nodes.len();
                    nodes.push(s);
                }
            }
            succ.push(ss);
            k += 1;
        }
        let m = nodes.len();
        if pass == Pass::FirstCommon {
            // Blocks reachable from both successors of h, the first in reverse post-order.
            let reach = |from: BlockId| {
                let mut r = vec![false; m];
                let mut st = vec![idx[from]];
                while let Some(i) = st.pop() {
                    if !std::mem::replace(&mut r[i], true) {
                        st.extend(succ[i].iter().flatten().map(|&b| idx[b]));
                    }
                }
                r
            };
            let arms: Vec<BlockId> = succ[0].iter().flatten().copied().collect();
            let [a, b] = arms[..] else { return None };
            let (ra, rb) = (reach(a), reach(b));
            return (1..m)
                .filter(|&i| ra[i] && rb[i])
                .min_by_key(|&i| g.rpo_index[nodes[i]])
                .map(|i| nodes[i]);
        }
        let words = (m + 1).div_ceil(64);
        let exit_set = {
            let mut v = vec![0u64; words];
            v[m / 64] |= 1 << (m % 64);
            v
        };
        let mut pd: Vec<Set> = vec![None; m];
        let mut changed = true;
        while changed {
            changed = false;
            for i in (0..m).rev() {
                // Intersection over the successors; ⊤ (None) is the neutral element, so a
                // node whose paths are all ignored stays ⊤.
                let mut acc: Set = None;
                for s in &succ[i] {
                    let ps: Set = match s {
                        None => Some(exit_set.clone()),
                        Some(b) => pd[idx[*b]].clone(),
                    };
                    acc = match (acc, ps) {
                        (None, x) | (x, None) => x,
                        (Some(mut a), Some(b)) => {
                            for (x, y) in a.iter_mut().zip(b) {
                                *x &= y;
                            }
                            Some(a)
                        }
                    };
                }
                let new = acc.map(|mut a| {
                    a[i / 64] |= 1 << (i % 64);
                    a
                });
                if new != pd[i] {
                    pd[i] = new;
                    changed = true;
                }
            }
        }
        // The closest proper post-dominator is the one with the largest post-dominator set
        // (the post-dominators of h form a chain). The exit (index m) is never a merge.
        let set = pd[0].as_ref()?;
        let card = |s: &Set| {
            s.as_ref().map_or(usize::MAX, |v| {
                v.iter().map(|w| w.count_ones() as usize).sum()
            })
        };
        (1..m)
            .filter(|&i| set[i / 64] >> (i % 64) & 1 == 1)
            .max_by_key(|&i| card(&pd[i]))
            .map(|i| nodes[i])
    }
}

impl Region {
    /// A compact text form with blocks named by start offset, for tests and debugging:
    /// `@4` a block, `[a b]` a sequence, `if@0.vccz(taken | fall)->@6` (`->end` without a
    /// merge), `loop@1(body; cont @5)->@7` (`cont -` without a continue block), `break`,
    /// `continue`.
    pub fn describe(&self, p: &Program) -> String {
        let at = |b: BlockId| format!("@{}", p.blocks[b].start);
        match self {
            Region::Block(b) => at(*b),
            Region::Seq(v) => format!(
                "[{}]",
                v.iter()
                    .map(|r| r.describe(p))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            Region::If {
                header,
                cond,
                taken,
                fall,
                merge,
            } => format!(
                "if{}.{}({} | {})->{}",
                at(*header),
                &cond.name()["s_cbranch_".len()..],
                taken.describe(p),
                fall.describe(p),
                merge.map_or("end".to_string(), at)
            ),
            Region::Loop {
                header,
                body,
                continue_block,
                merge,
            } => format!(
                "loop{}({}; cont {})->{}",
                at(*header),
                body.describe(p),
                continue_block.map_or("-".to_string(), at),
                at(*merge)
            ),
            Region::Break => "break".to_string(),
            Region::Continue => "continue".to_string(),
        }
    }
}
