// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Control flow (port 8c): SPIR-V structured control flow from the region tree of
//! `opgpu_gcn::cfg::structurize`. No second structurizer: each [`Region`] becomes the
//! construct it names.
//!
//! * `Block`: its instructions; `s_branch` is the next region, `s_endpgm` is `OpReturn` of
//!   the program function (registers live in module variables, so the host ABI's
//!   end-of-program code runs in `main` after the call), `s_swappc_b64` is an inlined
//!   subroutine.
//! * `If`: `OpSelectionMerge` + `OpBranchConditional`; an arm that ends in `break`,
//!   `continue` or the end of the program does not branch to the merge; a selection
//!   without a merge gets an unreachable one.
//! * `Loop`: a header block with `OpLoopMerge` only, the body (which starts at the GCN loop
//!   header), a continue target that only branches back, the merge. A GCN continue block
//!   runs in the body (review 8d round 2, B1): the body is wrapped in a loop that runs once,
//!   whose merge holds the continue block's instructions; `continue` branches there, `break`
//!   too, with a flag that sends it on to the merge.
//!
//! A branch is a whole-wave decision (cfg module docs). One invocation per lane evaluates
//! it as follows ([`cond`]):
//!
//! * SCC, EXEC or VCC that is the same in every invocation ([`Spread::Wave`]) and not
//!   foreign (not diverged, or written in a region instance being translated): the
//!   wave's condition, exactly; every invocation running the branch takes the hardware's
//!   path.
//! * `s_cbranch_execz/execnz` on a per-lane EXEC: this lane's EXEC bit. Per-lane model v2
//!   ("shrink-only", research note 8c): the lanes outside EXEC go straight to the merge,
//!   whose arm must be empty (rule R-c); the arm of the lanes in EXEC is a region instance
//!   that leaves only at the merge (R-h) and may not add lanes to EXEC beyond its current
//!   visit (R-a, R-b, `salu::exec_write_ok`). A loop whose continue block or top-level
//!   exit test is such a test is an instance too (R-e). Scalar values written in an
//!   instance are diverged ([`Spread::Diverged`]); a vector instruction, a branch or a
//!   message that reads one outside it is a named error (R-f).
//! * `s_cbranch_scc*` on a per-lane SCC ([`Spread::Any`], "T != 0" of a per-lane mask T,
//!   W3): every invocation takes the `T != 0` side when `scc_mask.rs` proves that lanes of
//!   quads with `T` = 0 have no effect after the branch on any path (LLVM's `kill`); else a
//!   named error. `s_cbranch_vcc*` on a VCC that is not proven uniform: a named error
//!   (decision O-3); the uniformity analysis is in `valu/mod.rs` (a compare whose sources
//!   are all uniform writes a wave-wide VCC).
//!
//! Static facts ([`Flow`]) are joined where paths meet. A loop header assumes the facts on
//! entry; if a back edge brings less precise ones, the program is translated again with the
//! header's assumption widened ([`Hints`]), until it holds.

use std::collections::BTreeMap;

use opgpu_gcn::cfg::{structurize, BlockId, Cond, Program, Region, Terminator};
use rspirv::spirv::{LoopControl, Op, SelectionControl, Word};

use crate::abi::{Fault, Half, Spread, StateReg};
use crate::error::CompileError;
use crate::regs::{unsupported, CResult, Ctx, Flow};

const END_IN_REGION: &str =
    "s_endpgm or a return under per-lane control flow (the wave would end lanes waiting at \
     the region's exit; model v2, rule R-h)";
const INACTIVE_ARM: &str = "the arm lanes outside EXEC take is not empty (model v2, rule R-c)";
const ACTIVE_ARM: &str = "the arm lanes in EXEC take leaves the selection other than at its \
                          merge (model v2, rule R-h)";

/// Most subroutines inlined behind address tests at one call whose target is not known.
pub(crate) const MAX_CANDIDATES: usize = 4;

/// Widened loop-header assumptions, by (subroutine VA or `None` for the shader, header).
#[derive(Debug, Default)]
pub(crate) struct Hints {
    /// The widened facts at each loop header.
    pub flows: BTreeMap<(Option<u64>, BlockId), Flow>,
}

impl Hints {
    pub fn new() -> Self {
        Self::default()
    }
}

struct LoopCtx {
    cont: Word,
    merge: Word,
    cont_states: Vec<Flow>,
    break_states: Vec<Flow>,
    /// The loop's instance tag when it is a per-lane loop (model v2, rule R-e).
    tag: Option<u32>,
    /// A loop whose GCN continue block runs in the body (review 8d round 2, B1): `cont` is
    /// the merge of the once-loop around the body, which a `break` cannot leave for the
    /// loop's merge; it sets this `Private` bool and goes to `cont`, where the bool
    /// sends it on to `merge`.
    flag: Option<Word>,
}

/// Whether `r` is the empty region (an arm that goes straight to the merge).
fn is_empty(r: &Region) -> bool {
    matches!(r, Region::Seq(v) if v.is_empty())
}

/// Whether `r` is the exit test of a per-lane loop (rule R-e): a selection on an EXEC test
/// whose arm for the lanes outside EXEC is a bare `break`.
fn is_exit_test(r: &Region) -> bool {
    match r {
        Region::If {
            cond, taken, fall, ..
        } => match cond {
            Cond::Execz => matches!(**taken, Region::Break),
            Cond::Execnz => matches!(**fall, Region::Break),
            _ => false,
        },
        _ => false,
    }
}

fn shape(why: &'static str) -> CompileError {
    CompileError::Shape(why)
}

/// Where control can go from a region: fall off its end, `continue` or `break` the
/// innermost loop, or end the program (or return from the subroutine). Model v2, rule
/// R-h: the arm of an EXEC test that the lanes in EXEC take may only fall to the merge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Exits {
    fall: bool,
    cont: bool,
    brk: bool,
    end: bool,
}

impl Exits {
    fn or(self, o: Exits) -> Exits {
        Exits {
            fall: self.fall || o.fall,
            cont: self.cont || o.cont,
            brk: self.brk || o.brk,
            end: self.end || o.end,
        }
    }
}

/// The exits of `r`, over every path (each arm of a selection may be taken).
fn exits(p: &Program, r: &Region) -> Exits {
    let none = Exits::default();
    match r {
        Region::Block(b) => match p.blocks.get(*b).map(|x| x.term) {
            Some(Terminator::End | Terminator::Return { .. }) => Exits { end: true, ..none },
            _ => Exits { fall: true, ..none },
        },
        Region::Seq(rs) => {
            let mut e = none;
            for x in rs {
                let ex = exits(p, x);
                e = e.or(Exits { fall: false, ..ex });
                if !ex.fall {
                    return e;
                }
            }
            Exits { fall: true, ..e }
        }
        Region::If {
            taken, fall, merge, ..
        } => {
            let e = exits(p, taken).or(exits(p, fall));
            Exits {
                fall: e.fall && merge.is_some(),
                ..e
            }
        }
        // A nested loop's `continue` and `break` are its own; leaving it goes on after it.
        Region::Loop { body, .. } => Exits {
            fall: true,
            end: exits(p, body).end,
            ..none
        },
        Region::Break => Exits { brk: true, ..none },
        Region::Continue => Exits { cont: true, ..none },
    }
}

/// Whether, for a lane outside EXEC, the EXEC test ending a block leads from `from` to
/// `to`: `s_cbranch_execz` is taken by such a lane, `s_cbranch_execnz` is not.
fn inactive_target(term: Terminator) -> Option<BlockId> {
    match term {
        Terminator::Branch {
            cond: Cond::Execz,
            taken,
            ..
        } => Some(taken),
        Terminator::Branch {
            cond: Cond::Execnz,
            fall,
            ..
        } => Some(fall),
        _ => None,
    }
}

/// Translating one program (the shader, or an inlined subroutine).
pub(crate) struct Emitter<'p> {
    pub p: &'p Program,
    /// The subroutine's VA, `None` for the shader.
    pub va: Option<u64>,
    pub subs: &'p BTreeMap<u64, Program>,
    pub hints: &'p mut Hints,
    /// Set when a loop header's assumption had to be widened.
    pub retry: bool,
    loops: Vec<LoopCtx>,
    /// Set while the region being translated is a top-level selection of a loop body that
    /// has the shape of an exit test (rule R-e).
    exit_test: bool,
    /// States at `s_endpgm` (shader) or at the return (subroutine).
    pub ends: Vec<Flow>,
    /// For an inlined subroutine: the wrapper loop's depth, the return address it must go
    /// back to (u64).
    ret: Option<(usize, Word)>,
}

impl<'p> Emitter<'p> {
    pub fn new(
        p: &'p Program,
        va: Option<u64>,
        subs: &'p BTreeMap<u64, Program>,
        hints: &'p mut Hints,
    ) -> Self {
        Emitter {
            p,
            va,
            subs,
            hints,
            retry: false,
            loops: Vec::new(),
            exit_test: false,
            ends: Vec::new(),
            ret: None,
        }
    }

    /// The whole program; returns whether control falls off the last region (it does
    /// not: every path ends in `s_endpgm` or a return).
    pub fn program(&mut self, c: &mut Ctx) -> CResult<bool> {
        let st = structurize(self.p).map_err(CompileError::Cfg)?;
        c.s.shape.source_loops += st.loops.len();
        c.s.shape.duplicated_blocks += st.duplicated.len();
        self.region(c, &st.root)
    }

    /// Translate `r`; returns whether the current block is still open (control goes on).
    fn region(&mut self, c: &mut Ctx, r: &Region) -> CResult<bool> {
        match r {
            Region::Seq(rs) => {
                for x in rs {
                    if !self.region(c, x)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Region::Block(b) => self.block(c, *b),
            Region::If {
                header,
                cond,
                taken,
                fall,
                merge,
            } => self.selection(c, *header, *cond, taken, fall, merge.is_some()),
            Region::Loop {
                header,
                body,
                continue_block,
                merge,
            } => self.lp(c, *header, body, *continue_block, *merge),
            Region::Break => {
                let l = self.loops.last_mut().ok_or(shape("break outside a loop"))?;
                l.break_states.push(c.snapshot());
                let (m, flag) = match l.flag {
                    Some(f) => (l.cont, Some(f)),
                    None => (l.merge, None),
                };
                if let Some(f) = flag {
                    let t = c.s.boolc(true);
                    c.s.store(f, t)?;
                }
                c.s.b.branch(m)?;
                Ok(false)
            }
            Region::Continue => {
                let l = self
                    .loops
                    .last_mut()
                    .ok_or(shape("continue outside a loop"))?;
                l.cont_states.push(c.snapshot());
                let k = l.cont;
                c.s.b.branch(k)?;
                Ok(false)
            }
        }
    }

    /// The instructions of block `b` but its terminating branch.
    fn body(&mut self, c: &mut Ctx, b: BlockId) -> CResult<()> {
        c.s.shape.block_instances += 1;
        let blk = self
            .p
            .blocks
            .get(b)
            .ok_or(shape("a block outside the program"))?;
        let insts = self.p.instructions(b);
        let n = match blk.term {
            Terminator::Fall(_) => insts.len(),
            _ => insts
                .len()
                .checked_sub(1)
                .ok_or(shape("a block without its branch"))?,
        };
        let mut at = 0;
        while at < n {
            let batched = crate::mem::fetch_batch(c, &insts[at..n])?;
            if batched > 0 {
                at += batched;
            } else {
                let (o, i) = &insts[at];
                crate::step(c, *o, i)?;
                at += 1;
            }
        }
        Ok(())
    }

    /// The terminator of block `b` (review S1: block ids come from the CFG, checked all
    /// the same).
    fn term(&self, b: BlockId) -> CResult<Terminator> {
        Ok(self
            .p
            .blocks
            .get(b)
            .ok_or(shape("a block outside the program"))?
            .term)
    }

    /// The offset of the first instruction of block `b`.
    fn start_offset(&self, b: BlockId) -> CResult<usize> {
        Ok(self
            .p
            .instructions(b)
            .first()
            .ok_or(shape("an empty block"))?
            .0)
    }

    /// The last instruction of block `b`.
    fn last(&self, b: BlockId) -> CResult<(usize, opgpu_gcn::decode::Instruction)> {
        self.p
            .instructions(b)
            .last()
            .copied()
            .ok_or(shape("an empty block"))
    }

    fn block(&mut self, c: &mut Ctx, b: BlockId) -> CResult<bool> {
        self.body(c, b)?;
        let (o, i) = self.last(b)?;
        match self.term(b)? {
            Terminator::Fall(_) | Terminator::Jump(_) => Ok(true),
            Terminator::End => {
                c.at(o, &i);
                if c.divergent() > 0 {
                    return Err(unsupported(o, &i, END_IN_REGION));
                }
                if self.va.is_some() {
                    return Err(unsupported(o, &i, "s_endpgm in a subroutine"));
                }
                self.ends.push(c.snapshot());
                c.s.b.ret()?;
                Ok(false)
            }
            Terminator::Return { pair } => {
                c.at(o, &i);
                if c.divergent() > 0 {
                    return Err(unsupported(o, &i, END_IN_REGION));
                }
                let Some((depth, back)) = self.ret else {
                    return Err(unsupported(o, &i, "s_setpc_b64 outside a subroutine"));
                };
                if self.loops.len() != depth {
                    return Err(unsupported(
                        o,
                        &i,
                        "a return from inside a loop of the subroutine",
                    ));
                }
                check_return(c, o, pair, back)?;
                self.ends.push(c.snapshot());
                let m = self
                    .loops
                    .last()
                    .ok_or(shape("a return without its call"))?
                    .merge;
                c.s.b.branch(m)?;
                Ok(false)
            }
            Terminator::Call { ret, target, next } => {
                c.at(o, &i);
                self.call(c, o, &i, b, ret, target, next)?;
                Ok(true)
            }
            Terminator::Branch { .. } => Err(shape("a conditional branch outside a selection")),
        }
    }

    fn selection(
        &mut self,
        c: &mut Ctx,
        header: BlockId,
        cnd: Cond,
        taken: &Region,
        fall: &Region,
        has_merge: bool,
    ) -> CResult<bool> {
        self.body(c, header)?;
        let (o, i) = self.last(header)?;
        c.at(o, &i);
        let exit_test = std::mem::take(&mut self.exit_test);
        let (v, way) = cond(c, o, &i, cnd, Some((self.p, header, self.va.is_none())))?;
        let s0 = c.snapshot();
        let (t, f, m) = (c.s.b.id(), c.s.b.id(), c.s.b.id());
        c.s.b.selection_merge(m, SelectionControl::NONE)?;
        c.s.b.branch_conditional(v, t, f, [])?;
        let mut outs = Vec::new();
        let Way::Exec { inactive_taken } = way else {
            // A decision of the wave (rule R-f1): every invocation running this point
            // takes the hardware's arm; no new instance.
            for (lbl, arm, is_taken) in [(t, taken, true), (f, fall, false)] {
                c.s.b.begin_block(Some(lbl))?;
                c.restore(s0.clone());
                if let Way::Kill { live_taken, mask } = way {
                    if live_taken == is_taken {
                        c.flow.wave_nonzero.insert(mask);
                    }
                }
                if self.region(c, arm)? {
                    outs.push(c.snapshot());
                    c.s.b.branch(m)?;
                }
            }
            return self.merge(c, m, has_merge, outs, s0);
        };
        let (inactive, active, li, la) = if inactive_taken {
            (taken, fall, t, f)
        } else {
            (fall, taken, f, t)
        };
        let lp_tag = self.loops.last().and_then(|l| l.tag);
        if exit_test && lp_tag.is_some() && lp_tag == c.frames.last().copied() {
            // Rule R-e: the exit test of a per-lane loop. Lanes outside EXEC leave the loop
            // (and wait at its exit); the others go on in the loop's instance, which no
            // longer holds the lanes that left: masks saved earlier in this iteration may
            // hold them and no longer justify an EXEC write.
            c.s.b.begin_block(Some(li))?;
            c.restore(s0.clone());
            let open = self.region(c, inactive)?;
            if open {
                return Err(shape("an exit test whose break goes on"));
            }
            // Review v2, F1: unlike the arm of an instance (R-h), the active arm of an exit
            // test is the loop's own continuation, not an instance with lanes waiting at a
            // merge: its `continue` (every exit test has one) and a `break` on a value of
            // the loop are decisions of the wave for every invocation still in the loop,
            // and the lanes that left wait at the loop's exit, where every break goes. Only
            // the end of the program would leave them behind; `Emitter::block` refuses it
            // in any instance, and this check repeats it as a defence.
            if exits(self.p, active).end {
                return Err(unsupported(o, &i, ACTIVE_ARM));
            }
            c.s.b.begin_block(Some(la))?;
            c.restore(s0.clone());
            if let Some(tag) = lp_tag {
                c.flow.in_visit.retain(|_, x| *x != tag);
                // Every invocation still here is a lane in EXEC (INV): EXEC = X_L.
                c.flow.exec_kept = Some(tag);
            }
            if self.region(c, active)? {
                outs.push(c.snapshot());
                c.s.b.branch(m)?;
            }
            return self.merge(c, m, has_merge, outs, s0);
        }
        // Rule R-c: lanes outside EXEC go straight to the merge, running nothing.
        if !is_empty(inactive) || !has_merge {
            return Err(unsupported(o, &i, INACTIVE_ARM));
        }
        // Rule R-h: the wave leaves the active arm only at the merge, where the lanes
        // outside EXEC wait.
        let e = exits(self.p, active);
        if e.cont || e.brk || e.end {
            return Err(unsupported(o, &i, ACTIVE_ARM));
        }
        c.s.b.begin_block(Some(li))?;
        c.restore(s0.clone());
        outs.push(c.snapshot());
        c.s.b.branch(m)?;
        c.s.b.begin_block(Some(la))?;
        c.restore(s0.clone());
        c.enter();
        let tag = c.frames.last().copied();
        // The lanes in EXEC take this arm, and only they (INV 1): EXEC = X_A at entry.
        c.flow.exec_kept = tag;
        let open = self.region(c, active);
        c.leave();
        if open? {
            let mut out = c.snapshot();
            if let Some(tag) = tag {
                Ctx::exec_out(&mut out, tag);
            }
            outs.push(out);
            c.s.b.branch(m)?;
        }
        self.merge(c, m, has_merge, outs, s0)
    }

    /// The merge of a selection: the arms' facts joined.
    fn merge(
        &mut self,
        c: &mut Ctx,
        m: Word,
        has_merge: bool,
        outs: Vec<Flow>,
        s0: Flow,
    ) -> CResult<bool> {
        c.s.b.begin_block(Some(m))?;
        if !has_merge {
            if !outs.is_empty() {
                return Err(shape("a selection without a merge whose arm goes on"));
            }
            c.s.b.unreachable()?;
            return Ok(false);
        }
        // With no arm reaching the merge, what follows is unreachable; it is still
        // translated (the region tree places it there).
        let joined = outs
            .iter()
            .skip(1)
            .fold(outs.first().cloned().unwrap_or(s0), |a, b| a.join(b));
        c.restore(joined);
        Ok(true)
    }

    fn lp(
        &mut self,
        c: &mut Ctx,
        header: BlockId,
        body: &Region,
        continue_block: Option<BlockId>,
        merge_block: BlockId,
    ) -> CResult<bool> {
        let key = (self.va, header);
        let entry = c.snapshot();
        let mut assume = match self.hints.flows.get(&key) {
            Some(h) => entry.join(h),
            None => entry.clone(),
        };
        // Uniform VGPRs are not carried into a loop; diverged values of regions inside
        // it come from another iteration. Every other fact of `Flow` is either cleared
        // here or compared by `Flow::covers` at the back edge (review C2), except two that
        // are sound because they are monotone: `definite` (paths from the header only add
        // writes, so the entry set is the join) and `epoch` (bumped here, so no uniform
        // fact of the entry survives).
        // Proof IDs belong to this emission and cannot be loop-carried or
        // retained in retry hints from a previous SPIR-V module.
        assume.fetch_proofs.clear();
        assume.uniform.clear();
        assume.epoch += 1;
        assume.all_active = false;
        // Nor are constants (review C2): a call target rewritten in the body would
        // otherwise keep its entry value on the next iteration.
        assume.consts.clear();
        // Model v2, rule R-e: a per-lane loop's own values from the previous iteration stay
        // readable: every invocation still in the loop ran that iteration's writes, or
        // they were skipped by all of them alike (a decision of the wave).
        let exit_tests = match body {
            Region::Seq(rs) => rs.iter().any(is_exit_test),
            r => is_exit_test(r),
        };
        let latch_exec = match continue_block {
            Some(cb) => inactive_target(self.term(cb)?).is_some(),
            None => false,
        };
        let divergent = exit_tests || latch_exec;
        let tag = c.fresh();
        let mut keep = c.frames.clone();
        if divergent {
            keep.push(tag);
        }
        // Review v2, F3: masks of an earlier visit of an instance in this loop (or of this
        // loop's previous iteration) hold lanes that may have left since. They die here
        // because the header assumes the join with the entry state, which cannot hold a
        // fact of an instance entered later (its tag is fresh): `Flow::join` keeps only
        // the facts both sides have.
        debug_assert!(assume
            .in_visit
            .iter()
            .all(|(r, t)| entry.in_visit.get(r) == Some(t)));
        Ctx::foreignize(&mut assume, &keep);
        let (hdr, first, cont, merge) = (c.s.b.id(), c.s.b.id(), c.s.b.id(), c.s.b.id());
        // Review 8d round 2, B1: the GCN continue block's instructions are translated in a
        // block of the loop body (`latch`), not in the SPIR-V continue construct: a fault's
        // return there would leave the continue construct other than by its back edge,
        // which SPIR-V forbids. The continue target holds only the back edge. A `continue`
        // from inside a selection may only branch to a merge or continue target of the
        // innermost loop, so the body runs in a loop that runs once (as an inlined
        // subroutine does) whose merge is `latch`: a `continue` is a branch to `latch`,
        // and a `break` goes there too, with `flag` set, and on to the loop's merge.
        let once = match continue_block {
            Some(_) => Some((c.s.b.id(), c.s.b.id(), c.s.b.id(), c.s.b.id())),
            None => None,
        };
        let latch = once.map_or(cont, |(_, _, _, l)| l);
        let flag = match once {
            Some(_) if exits(self.p, body).brk => {
                let bt = c.s.t.bool;
                Some(c.s.global(bt, rspirv::spirv::StorageClass::Private))
            }
            _ => None,
        };
        c.s.b.branch(hdr)?;
        c.s.b.begin_block(Some(hdr))?;
        c.s.b.loop_merge(merge, cont, LoopControl::NONE, [])?;
        c.s.b.branch(first)?;
        c.s.b.begin_block(Some(first))?;
        // Review 8d round 3, C2: every iteration starts by reading the wave's fault mark,
        // so after a fault every invocation stops within one iteration of any loop.
        let at = self.start_offset(header)?;
        wave_stop(c, at)?;
        if let Some((ohdr, ofirst, ocont, latch)) = once {
            if let Some(f) = flag {
                let no = c.s.boolc(false);
                c.s.store(f, no)?;
            }
            c.s.b.branch(ohdr)?;
            c.s.b.begin_block(Some(ohdr))?;
            c.s.b.loop_merge(latch, ocont, LoopControl::NONE, [])?;
            c.s.b.branch(ofirst)?;
            c.s.b.begin_block(Some(ofirst))?;
        }
        c.restore(assume.clone());
        if divergent {
            c.enter_with(tag);
        }
        self.loops.push(LoopCtx {
            cont: latch,
            merge,
            cont_states: Vec::new(),
            break_states: Vec::new(),
            tag: divergent.then_some(tag),
            flag,
        });
        let open = self.loop_body(c, body);
        if open? {
            // A body that falls through goes round again (as a `continue`).
            if let Some(l) = self.loops.last_mut() {
                l.cont_states.push(c.snapshot());
            }
            c.s.b.branch(latch)?;
        }
        let mut l = self
            .loops
            .pop()
            .ok_or(shape("a loop without its context"))?;
        if let Some((ohdr, _, ocont, _)) = once {
            // The once-loop's continue target: never reached.
            c.s.b.begin_block(Some(ocont))?;
            c.s.b.branch(ohdr)?;
        }
        c.s.b.begin_block(Some(latch))?;
        if let Some(f) = flag {
            let go = c.s.b.id();
            let bt = c.s.t.bool;
            let b = c.s.load(bt, f)?;
            c.s.b.selection_merge(go, SelectionControl::NONE)?;
            c.s.b.branch_conditional(b, merge, go, [])?;
            c.s.b.begin_block(Some(go))?;
        }
        let at_cont = join_all(&l.cont_states).unwrap_or_else(|| assume.clone());
        c.restore(at_cont);
        let back = match continue_block {
            None => {
                let s = c.snapshot();
                c.s.b.branch(hdr)?;
                s
            }
            Some(cb) => {
                self.body(c, cb)?;
                let (o, i) = self.last(cb)?;
                c.at(o, &i);
                let lbl = |x: BlockId| -> CResult<Word> {
                    if x == header {
                        Ok(cont)
                    } else if x == merge_block {
                        Ok(merge)
                    } else {
                        Err(shape("a continue block that leaves for another block"))
                    }
                };
                let s = match self.term(cb)? {
                    Terminator::Branch {
                        cond: cnd,
                        taken,
                        fall,
                    } => {
                        let (v, way) = cond(c, o, &i, cnd, Some((self.p, cb, self.va.is_none())))?;
                        // Review B4: a lane outside EXEC whose own EXEC test sends it back to
                        // the header goes round for ever. Reachable: a latch block that the
                        // body reaches on two paths (`tests/flow_regress.rs`, F2).
                        if let Way::Exec { inactive_taken } = way {
                            let to = if inactive_taken { taken } else { fall };
                            if to == header {
                                return Err(unsupported(
                                    o,
                                    &i,
                                    "a per-lane EXEC test on a loop's back edge that lanes \
                                     outside EXEC take (they never leave the loop)",
                                ));
                            }
                        }
                        let (tl, fl) = (lbl(taken)?, lbl(fall)?);
                        let s = c.snapshot();
                        l.break_states.push(s.clone());
                        c.s.b.branch_conditional(v, tl, fl, [])?;
                        s
                    }
                    Terminator::Fall(t) | Terminator::Jump(t) => {
                        let s = c.snapshot();
                        if t != header {
                            l.break_states.push(s.clone());
                        }
                        c.s.b.branch(lbl(t)?)?;
                        s
                    }
                    Terminator::Call { ret, target, next } => {
                        self.call(c, o, &i, cb, ret, target, next)?;
                        let s = c.snapshot();
                        if next != header {
                            l.break_states.push(s.clone());
                        }
                        c.s.b.branch(lbl(next)?)?;
                        s
                    }
                    _ => return Err(CompileError::Shape("a continue block that does not branch")),
                };
                c.s.b.begin_block(Some(cont))?;
                c.s.b.branch(hdr)?;
                s
            }
        };
        if divergent {
            c.leave();
            // Rule R-f2: EXEC written in the loop keeps an exact bit in every lane.
            for s in l.break_states.iter_mut() {
                Ctx::exec_out(s, tag);
            }
        }
        if !assume.covers(&back) {
            self.hints.flows.insert(key, assume.join(&back));
            self.retry = true;
        }
        c.s.b.begin_block(Some(merge))?;
        let after = join_all(&l.break_states).unwrap_or(assume);
        c.restore(after);
        Ok(true)
    }

    /// A loop body: its top-level selections are where exit tests may stand (rule R-e).
    fn loop_body(&mut self, c: &mut Ctx, body: &Region) -> CResult<bool> {
        let items: &[Region] = match body {
            Region::Seq(rs) => rs,
            r => std::slice::from_ref(r),
        };
        for x in items {
            self.exit_test = is_exit_test(x);
            let open = self.region(c, x);
            self.exit_test = false;
            if !open? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `s_swappc_b64 s[ret:ret+1], s[target:target+1]`: "D.u = PC + 4; PC = S0.u". The
    /// subroutine is the one registered at the target address, inlined here; none is a
    /// runtime fault (the interpreter's NoSubroutine).
    #[allow(clippy::too_many_arguments)]
    fn call(
        &mut self,
        c: &mut Ctx,
        o: usize,
        i: &opgpu_gcn::decode::Instruction,
        b: BlockId,
        ret: u8,
        target: u8,
        next: BlockId,
    ) -> CResult<()> {
        if self.va.is_some() {
            return Err(unsupported(o, i, "a call from a subroutine"));
        }
        if c.divergent() > 0 {
            return Err(unsupported(o, i, "a call under per-lane control flow"));
        }
        let (tl, th) = (StateReg::Sgpr(target), StateReg::Sgpr(target + 1));
        let to = c.control64(tl, th)?;
        let base = c.code_va(o)?;
        let u64 = c.s.u64();
        let start = self
            .p
            .blocks
            .get(next)
            .ok_or(shape("a call whose next block is outside the program"))?
            .start;
        let k = c.s.u64c(4 * start as u64);
        let back = c.s.add(u64, base, k)?;
        c.set64(StateReg::Sgpr(ret), StateReg::Sgpr(ret + 1), back)?;
        c.done();
        // A target known when the module is built (`s_mov_b32` of constants) inlines only
        // its subroutine; otherwise every registered one is a candidate, at most
        // MAX_CANDIDATES (review R6: calls x subroutines x size).
        let known = if c.abi.dynamic_subroutines() {
            None
        } else {
            match (c.flow.consts.get(&tl), c.flow.consts.get(&th)) {
                (Some(&a), Some(&b)) => Some(u64::from(a) | u64::from(b) << 32),
                _ => None,
            }
        };
        let subs: Vec<(u64, &Program)> = self
            .subs
            .iter()
            .filter(|(v, _)| known.is_none_or(|k| k == **v))
            .map(|(v, p)| (*v, p))
            .collect();
        if subs.len() > MAX_CANDIDATES {
            return Err(unsupported(
                o,
                i,
                "a call whose target is not known when the module is built, with more \
                 subroutines registered than are inlined as candidates",
            ));
        }
        let mut outs = Vec::new();
        let mut merges = Vec::new();
        let _ = b;
        for (va, sub) in subs {
            // The return address is checked when the subroutine returns (as the
            // interpreter does), not by `cfg::check_call` here.
            let kva = c
                .abi
                .subroutine_va(&mut c.s, va)
                .map_err(crate::regs::abi(Some(o)))?;
            let hit = c.s.cmp(Op::IEqual, to, kva)?;
            let (t, f, m) = (c.s.b.id(), c.s.b.id(), c.s.b.id());
            c.s.b.selection_merge(m, SelectionControl::NONE)?;
            c.s.b.branch_conditional(hit, t, f, [])?;
            c.s.b.begin_block(Some(t))?;
            let s0 = c.snapshot();
            outs.push(self.inline(c, va, sub, back)?);
            // C2: and after every inlined subroutine.
            wave_stop(c, o)?;
            c.s.b.branch(m)?;
            c.s.b.begin_block(Some(f))?;
            c.restore(s0);
            merges.push(m);
        }
        let none = c.s.boolc(true);
        c.fault_stop(Fault::NoSubroutine, o, none)?;
        let not_called = c.snapshot();
        for m in merges.into_iter().rev() {
            c.s.b.branch(m)?;
            c.s.b.begin_block(Some(m))?;
        }
        // The no-match arm unconditionally faults and returns. It cannot
        // contribute register facts to the continuation: doing so makes a
        // fetch subroutine's newly initialized VGPRs appear undefined.
        let joined = join_all(&outs).unwrap_or(not_called);
        c.restore(joined);
        Ok(())
    }

    /// The subroutine's region tree inside a loop that runs once: its return is a
    /// `break`, structured from any depth of its selections.
    fn inline(&mut self, c: &mut Ctx, va: u64, sub: &Program, back: Word) -> CResult<Flow> {
        c.s.shape.inlined_subroutines += 1;
        let mut e = Emitter::new(sub, Some(va), self.subs, self.hints);
        // A single block with a terminal return has no early exit to structure.
        // Do not wrap straight-line fetch code in a synthetic loop: after Metal
        // inlining even a once-only loop can invoke costly loop optimization.
        if let [block] = sub.blocks.as_slice() {
            if let Terminator::Return { pair } = block.term {
                let saved = c.prog_va.replace(va);
                let result = (|| {
                    e.body(c, 0)?;
                    let (o, i) = e.last(0)?;
                    c.at(o, &i);
                    if c.divergent() > 0 {
                        return Err(unsupported(o, &i, END_IN_REGION));
                    }
                    check_return(c, o, pair, back)?;
                    Ok(c.snapshot())
                })();
                c.prog_va = saved;
                return result;
            }
        }
        let (hdr, first, cont, merge) = (c.s.b.id(), c.s.b.id(), c.s.b.id(), c.s.b.id());
        c.s.b.branch(hdr)?;
        c.s.b.begin_block(Some(hdr))?;
        c.s.b.loop_merge(merge, cont, LoopControl::NONE, [])?;
        c.s.b.branch(first)?;
        c.s.b.begin_block(Some(first))?;
        e.loops.push(LoopCtx {
            cont,
            merge,
            cont_states: Vec::new(),
            break_states: Vec::new(),
            tag: None,
            flag: None,
        });
        e.ret = Some((1, back));
        let saved = c.prog_va.replace(va);
        let open = e.program(c);
        c.prog_va = saved;
        if open? {
            return Err(CompileError::Shape("a subroutine that does not return"));
        }
        c.s.b.begin_block(Some(cont))?;
        c.s.b.branch(hdr)?;
        c.s.b.begin_block(Some(merge))?;
        self.retry |= e.retry;
        let out =
            join_all(&e.ends).ok_or(CompileError::Shape("a subroutine that does not return"))?;
        c.restore(out.clone());
        Ok(out)
    }
}

/// The interpreter's BadReturn check, shared by structured and straight-line
/// inlining. Fast lowering must still validate the actual runtime return pair.
fn check_return(c: &mut Ctx, o: usize, pair: u8, back: Word) -> CResult<()> {
    let to = c.control64(StateReg::Sgpr(pair), StateReg::Sgpr(pair + 1))?;
    let bad = c.s.cmp(Op::INotEqual, to, back)?;
    c.fault_stop(Fault::BadReturn, o, bad)?;
    c.done();
    Ok(())
}

/// Stop this invocation with [`Fault::Wave`] when the wave's fault mark is set (review 8d
/// round 3, C2). Not a fact for [`Flow::lane_fault`]: the mark is set only by a fault, and
/// the research note proves that the barriers of rule R-M7 stay met.
fn wave_stop(c: &mut Ctx, o: usize) -> CResult<()> {
    let f = c
        .abi
        .wave_faulted(&mut c.s)
        .map_err(crate::regs::abi(Some(o)))?;
    c.fault_stop(Fault::Wave, o, f)
}

fn join_all(fs: &[Flow]) -> Option<Flow> {
    let first = fs.first()?.clone();
    Some(fs[1..].iter().fold(first, |a, b| a.join(b)))
}

/// How the invocations of a wave take a branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// All alike: the wave's condition.
    Wave,
    /// All alike, to the `T != 0` side of a W3 branch (`scc_mask.rs`), the taken arm when
    /// `live_taken`; that arm starts with the tested mask `T` in [`Flow::wave_nonzero`].
    Kill { live_taken: bool, mask: StateReg },
    /// By this lane's EXEC bit (model v2: the lanes outside EXEC wait at the merge); a
    /// lane outside EXEC takes the taken arm when `inactive_taken`.
    Exec { inactive_taken: bool },
}

/// The condition of `s_cbranch_*` as a `bool`, and how the invocations take it (module
/// docs).
pub(crate) fn cond(
    c: &mut Ctx,
    o: usize,
    i: &opgpu_gcn::decode::Instruction,
    cnd: Cond,
    at: Option<(&Program, BlockId, bool)>,
) -> CResult<(Word, Way)> {
    // A branch reads its condition like a vector instruction: a diverged value only
    // inside the region instance that wrote it.
    c.scalar_consumer = false;
    let outside = |c: &Ctx, r: StateReg| !c.vector_readable(r);
    let bt = c.s.t.bool;
    let (lo, hi) = match cnd {
        Cond::Scc0 | Cond::Scc1 => {
            if c.spread(StateReg::Scc) == Spread::Any {
                // "T != 0" for a per-lane mask T (W3): every invocation takes the T != 0
                // side when lanes of quads with T = 0 have no effect after the branch on
                // either side (`scc_mask.rs`). Under per-lane control flow the lanes
                // waiting outside the region would end with the wave as well.
                if c.divergent() != 0 {
                    return Err(unsupported(o, i, crate::scc_mask::IN_REGION));
                }
                let (p, b, main) = at.ok_or_else(|| unsupported(o, i, crate::scc_mask::W3))?;
                // The ABI's draw-time scalar-load proofs name main-program offsets only.
                let abi = &*c.abi;
                crate::scc_mask::admit(p, b, &|at| main && abi.scalar_load_mapped(at))
                    .map_err(|why| unsupported(o, i, why))?;
                let live_taken = cnd == Cond::Scc1;
                // The tested mask is not 0 on the T != 0 side in every wave with an
                // effect there (`Flow::wave_nonzero`); a diverged one is not a wave value.
                let way = match crate::scc_mask::tested_at_branch(p, b) {
                    Some(lo)
                        if crate::regs::pair_hi(lo)
                            .is_some_and(|hi| !c.diverged(lo) && !c.diverged(hi)) =>
                    {
                        Way::Kill {
                            live_taken,
                            mask: lo,
                        }
                    }
                    _ => Way::Wave,
                };
                return Ok((c.s.boolc(live_taken), way));
            }
            if outside(c, StateReg::Scc) {
                return Err(unsupported(
                    o,
                    i,
                    "a branch on SCC written under per-lane control flow, outside that region \
                     (H-pas, not proven)",
                ));
            }
            // Not diverged, or diverged in an instance being translated: the hardware's
            // value in every invocation running this point (rule R-f1).
            let way = Way::Wave;
            let v = c.get(StateReg::Scc)?;
            let set = c.s.nz(v)?;
            let r = if cnd == Cond::Scc1 {
                set
            } else {
                c.s.op1(Op::LogicalNot, bt, set)?
            };
            return Ok((r, way));
        }
        Cond::Execz | Cond::Execnz => (StateReg::Exec(Half::Lo), StateReg::Exec(Half::Hi)),
        Cond::Vccz | Cond::Vccnz => (StateReg::Vcc(Half::Lo), StateReg::Vcc(Half::Hi)),
    };
    if outside(c, lo) || outside(c, hi) {
        return Err(unsupported(
            o,
            i,
            "a branch on EXEC or VCC written under per-lane control flow, outside that region \
             (H-pas, not proven)",
        ));
    }
    // Rule R-f1: a wave-wide value, or one written in an instance being translated, is the
    // hardware's value in every invocation running this point.
    let wave = c.spread(lo) == Spread::Wave && c.spread(hi) == Spread::Wave;
    let zero_test = matches!(cnd, Cond::Execz | Cond::Vccz);
    if wave {
        // The wave's condition: the whole 64-bit register (guide chapter 12, SOPP).
        let v = c.get64(lo, hi)?;
        let nz = c.s.nz64(v)?;
        let r = if zero_test {
            c.s.op1(Op::LogicalNot, bt, nz)?
        } else {
            nz
        };
        return Ok((r, Way::Wave));
    }
    if matches!(cnd, Cond::Vccz | Cond::Vccnz) {
        // Review Q: the fact is kept on the low half and ends with a write of either half
        // (`Ctx::set`); both halves were written by the one `s_and_b64` that made it, so
        // they carry the same divergence tag, checked here as well. `!diverged(hi)` alone
        // is not the test: VCC written in a per-lane region is always diverged there.
        if !c.flow.exec_and.contains(&lo) || c.flow.diverged.get(&lo) != c.flow.diverged.get(&hi) {
            return Err(unsupported(
                o,
                i,
                "s_cbranch_vcc* on a VCC not proven uniform (decision O-3)",
            ));
        }
        // VCC = EXEC AND a value U that is 0 or all ones (a wave-wide value, never a
        // diverged one): "VCC != 0" is "U is all ones and some lane is in EXEC". The
        // second half holds where the AND ran (`salu.rs`, review C4): in an arm that only
        // lanes in EXEC take, with EXEC unchanged since its entry, so the answer is exact
        // for every invocation that ran it (H-pas: its own EXEC bit is the hardware's).
        let var = c.shadow(lo);
        let u32 = c.s.t.u32;
        let v = c.s.load(u32, var)?;
        let set = c.s.nz(v)?;
        let r = if zero_test {
            c.s.op1(Op::LogicalNot, bt, set)?
        } else {
            set
        };
        return Ok((r, Way::Wave));
    }
    // H-pas: this lane's EXEC bit.
    let bit = c.lane_bit(o, lo, hi)?;
    let r = if zero_test {
        c.s.op1(Op::LogicalNot, bt, bit)?
    } else {
        bit
    };
    Ok((
        r,
        Way::Exec {
            inactive_taken: zero_test,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{AbiError, ExportSite, Interp, Message, State};
    use crate::regs::Launch;
    use crate::spv::Spv;

    /// An ABI the test never reaches.
    struct Unused;

    impl crate::HostAbi for Unused {
        fn begin(&mut self, _: &mut Spv) -> Result<(), AbiError> {
            unreachable!()
        }
        fn initial(&mut self, _: &mut Spv, _: StateReg) -> Result<Word, AbiError> {
            unreachable!()
        }
        fn lane(&mut self, _: &mut Spv) -> Result<Word, AbiError> {
            unreachable!()
        }
        fn sgpr_allocation(&mut self) -> Result<u32, AbiError> {
            unreachable!()
        }
        fn vgpr_allocation(&mut self) -> Result<u32, AbiError> {
            unreachable!()
        }
        fn initial_mode(&mut self) -> Result<u32, AbiError> {
            unreachable!()
        }
        fn code_va(&mut self, _: &mut Spv) -> Result<Word, AbiError> {
            unreachable!()
        }
        fn export(
            &mut self,
            _: &mut Spv,
            _: &ExportSite,
            _: [Word; 4],
            _: Word,
        ) -> Result<(), AbiError> {
            unreachable!()
        }
        fn interpolate(
            &mut self,
            _: &mut Spv,
            _: &Interp,
        ) -> Result<(Word, Option<Word>), AbiError> {
            unreachable!()
        }
        fn message(
            &mut self,
            _: &mut Spv,
            _: &Message,
            _: Word,
            _: [Word; 2],
        ) -> Result<(), AbiError> {
            unreachable!()
        }
        fn barrier(&mut self, _: &mut Spv, _: usize) -> Result<(), AbiError> {
            unreachable!()
        }
        fn fault(&mut self, _: &mut Spv, _: Fault, _: usize, _: Word) -> Result<(), AbiError> {
            unreachable!()
        }
        fn wave_faulted(&mut self, _: &mut Spv) -> Result<Word, AbiError> {
            unreachable!()
        }
        fn end(&mut self, _: &mut dyn State) -> Result<(), AbiError> {
            unreachable!()
        }
        fn entry(&mut self, _: &mut Spv, _: Word) -> Result<(), AbiError> {
            unreachable!()
        }
    }

    /// Review round 3: the VCC shadow branch refuses halves with different divergence
    /// tags. No program reaches that state (both halves are written by the one
    /// `s_and_b64` that makes the fact, and a write of either half ends it), so the state
    /// is made by hand.
    #[test]
    fn shadow_branch_refuses_halves_of_different_instances() {
        let mut abi = Unused;
        let launch = Launch {
            sgprs: 104,
            vgprs: 256,
            mode: 0xc0,
            nan: crate::NanMode::Gcn,
            initially_active: false,
        };
        let mut c = Ctx::new(Spv::new(), &mut abi, launch);
        let (lo, hi) = (StateReg::Vcc(Half::Lo), StateReg::Vcc(Half::Hi));
        c.enter();
        c.enter();
        let (a, b) = (c.frames[0], c.frames[1]);
        c.flow.exec_and.insert(lo);
        c.mark(lo, Spread::Lane);
        c.mark(hi, Spread::Lane);
        let i = opgpu_gcn::decode(&[0xbf87_0001]).unwrap(); // s_cbranch_vccnz +1
        let refused = |c: &mut Ctx| match cond(c, 0, &i, Cond::Vccnz, None) {
            Err(CompileError::Unsupported { why, .. }) => why,
            r => panic!("{:?}", r.map(|(w, _)| w)),
        };
        c.flow.diverged.insert(lo, a);
        c.flow.diverged.insert(hi, b);
        assert_eq!(
            refused(&mut c),
            "s_cbranch_vcc* on a VCC not proven uniform (decision O-3)"
        );
    }
}
