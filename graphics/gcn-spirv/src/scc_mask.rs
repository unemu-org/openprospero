// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! `s_cbranch_scc0/1` on the SCC of a per-lane mask (design note W3, op-3yj.3; research
//! note `docs/research/s35-scc-mask.md`).
//!
//! A 64-bit bitwise operation on a per-lane mask sets SCC = "T != 0" for its result `T`
//! (the new EXEC for `s_*_saveexec_b64`): a whole-wave reduction one invocation per lane
//! cannot compute. The branch is still translated exactly when the side the wave takes for
//! `T != 0` can stand for both sides:
//!
//! * A lane whose quad has a bit of `T` set is in a wave with `T != 0` (a quad never spans
//!   two waves), so the hardware takes the `T != 0` side for it.
//! * The other lanes are those of quads with `T` = 0 in all four lanes ("dead" lanes). The
//!   hardware takes either side for them, by the other quads of their wave. This module
//!   proves that a dead lane has no effect after the branch on any path: at every export,
//!   vector memory or LDS access reachable from the branch, its EXEC bit is 0. Its outcome
//!   is then the same on both sides (no data, no valid-mask bit: a killed pixel).
//!   All reachable cycles are refused (termination for an all-dead wave has not been
//!   proven). A scalar load is not masked by EXEC: one after the branch is admitted only
//!   when it cannot fault in a wave the hardware would have sent to the other side (see
//!   below, research note `docs/research/s35-scc-smem.md`).
//!
//! Every invocation then takes the `T != 0` side (`flow::cond`). This is LLVM's `kill`
//! lowering (`s_andn2_b64 live, live, vcc; s_cbranch_scc0 <exit>; s_wqm_b64 exec, live`),
//! whose exit block only ends the wave with `s_mov_b64 exec, 0` and a null export.
//!
//! The proof is a forward dataflow over the CFG reachable from the branch. Its fact is the
//! set of 64-bit registers whose bit is 0 in every dead lane. It starts with `T` and
//! follows the ISA's per-lane algebra: `s_and_b64` keeps the fact if either source has it,
//! `s_andn2_b64` if its first source has it, `s_or_b64`/`s_xor_b64`/`s_cselect_b64` if
//! both have it, `s_mov_b64` and `s_wqm_b64` copy it (WQM of a dead quad is 0), a vector
//! compare's mask has it when EXEC has it (lanes outside EXEC write 0, guide 3.9), and
//! `s_mov_b64 x, 0` makes it. Any other write ends it. Paths meet by intersection.
//!
//! LLVM's kill outside WQM updates EXEC with the kill mask, not from the live mask:
//! `s_andn2_b64 live, live, vcc; s_cbranch_scc0 <exit>; s_andn2_b64 exec, exec, vcc`. For
//! `T = A & ~B` a dead lane has `A` = 0 or `B` = 1, so a register known to be a subset of
//! `A` at the test ([`subsets`], from the program's entry) has a bit only where `B` has
//! one, while `B` is unchanged: a second fact ("killed"). `s_andn2_b64 x, y, B` of such a
//! `y` is 0 in every dead lane.
//!
//! A scalar load after the branch runs, on the host, in every invocation that reaches it,
//! including those of a wave whose lanes are all dead and which the hardware sends to
//! the `T == 0` side. Its value only feeds work of dead lanes (EXEC 0 at every effect,
//! acyclic scalar control flow, further loads that need the same proof), so it is
//! harmless exactly when it cannot fault. That is proven in one of two ways:
//!
//! * Covered: on every path from the program's entry, this invocation already ran a
//!   scalar load of the same form from the same base registers (and offset register),
//!   unchanged since, whose words include all of this load's words ([`Load`]). That load
//!   did not fault (a fault stops the invocation), and the MAP does not change during a
//!   draw, so neither can this one. Facts flow through the CFG like [`subsets`].
//! * Draw-validated: [`HostAbi::scalar_load_mapped`](crate::HostAbi::scalar_load_mapped)
//!   says the host resolved the load's address from the draw's own inputs and read every
//!   word of it before the draw.
//!
//! Named refusals: the SCC was written in another block, the branch is in a loop, a call,
//! return, message, unproven scalar memory access or downstream loop is reachable, an export ran
//! before the branch (the valid mask could already hold the lane), or some reachable
//! access may run with a dead lane in EXEC.

use opgpu_gcn::cfg::{exec::scalar_writes, BlockId, Graph, Program, Terminator};
use opgpu_gcn::decode::{Body, Format, Instruction, SmrdOffset};
use opgpu_gcn::disasm::widths::mem_data;
use opgpu_gcn::Operand;

/// The refusal when SCC was not written in the branch's block by a 64-bit bitwise
/// operation (the old W3 refusal).
pub(crate) const W3: &str = "SCC of a per-lane mask (a whole-wave reduction; design note W3)";
const IN_LOOP: &str = "SCC of a per-lane mask at a branch in a loop (design note W3)";
const AFTER_LOOP: &str =
    "SCC of a per-lane mask: a loop after the branch has unproven termination (design note W3)";
/// The refusal for a scalar memory access after the branch without a proof that it
/// cannot fault (runtime diagnostics match on it).
pub const SCALAR_MEMORY: &str =
    "SCC of a per-lane mask: a scalar memory access after the branch may fault with EXEC zero (design note W3)";
const REGISTER_SPAN: &str =
    "SCC of a per-lane mask: scalar load base register span out of range (design note W3)";
const CALL: &str =
    "SCC of a per-lane mask: a call, return or message after the branch (design note W3)";
const EXPORTED: &str = "SCC of a per-lane mask: an export before the branch (design note W3)";
const OBSERVED: &str = "SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an \
                        export or memory access after the branch (design note W3)";
/// The refusal under per-lane control flow (`flow::cond`).
pub(crate) const IN_REGION: &str =
    "SCC of a per-lane mask under per-lane control flow (design note W3)";

const EXEC: u32 = 126;
const VCC: u32 = 106;
const EVEN: u128 = 0x5555_5555_5555_5555_5555_5555_5555_5555;

/// Closed set: an unfamiliar opcode must not acquire the semantics of a save-EXEC
/// instruction just because its name shares a suffix.
fn saveexec(name: &str) -> bool {
    matches!(
        name,
        "s_and_saveexec_b64"
            | "s_or_saveexec_b64"
            | "s_xor_saveexec_b64"
            | "s_andn2_saveexec_b64"
            | "s_orn2_saveexec_b64"
            | "s_nand_saveexec_b64"
            | "s_nor_saveexec_b64"
            | "s_xnor_saveexec_b64"
    )
}

/// The compare families whose scalar effects and inactive-lane zeroing we model.
/// Return (destination, writes EXEC). Do not infer this from an opcode range alone.
fn compare(i: &Instruction) -> Option<(Operand, bool)> {
    let name = i.name();
    let (tail, x) = if let Some(t) = name.strip_prefix("v_cmpsx_") {
        (t, true)
    } else if let Some(t) = name.strip_prefix("v_cmpx_") {
        (t, true)
    } else if let Some(t) = name.strip_prefix("v_cmps_") {
        (t, false)
    } else {
        (name.strip_prefix("v_cmp_")?, false)
    };
    let (pred, ty) = tail.rsplit_once('_')?;
    if !matches!(ty, "f32" | "f64" | "i32" | "u32" | "i64" | "u64")
        || !matches!(
            pred,
            "f" | "lt"
                | "eq"
                | "le"
                | "gt"
                | "lg"
                | "ge"
                | "o"
                | "u"
                | "nge"
                | "nlg"
                | "ngt"
                | "nle"
                | "neq"
                | "nlt"
                | "tru"
                | "class"
        )
    {
        return None;
    }
    match i.body {
        Body::Vopc { .. } if i.format == Format::Vopc => Some((Operand::VccLo, x)),
        Body::Vop3 { vdst, .. } if i.format == Format::Vop3 && i.op < 256 => Some((vdst, x)),
        _ => None,
    }
}

/// Pairs clobbered by an instruction. Scalar effects are opt-in: for an instruction
/// outside this closed model, forget *all* facts, including the kill-mask identity.
/// This deliberately does not trust an empty `scalar_writes` summary as proof that an
/// unfamiliar opcode preserves scalar state. New opcode forms can only lose proofs.
fn clobbers(i: &Instruction) -> u128 {
    let name = i.name();
    if name == "?" {
        return EVEN;
    }
    let known = match i.body {
        Body::Sop1 { .. } => {
            saveexec(name)
                || matches!(
                    name,
                    "s_mov_b64"
                        | "s_wqm_b64"
                        | "s_cmov_b64"
                        | "s_not_b64"
                        | "s_mov_b32"
                        | "s_cmov_b32"
                        | "s_movreld_b32"
                        | "s_movreld_b64"
                )
        }
        Body::Sop2 { .. } => matches!(
            name,
            "s_and_b64"
                | "s_andn2_b64"
                | "s_or_b64"
                | "s_xor_b64"
                | "s_cselect_b64"
                | "s_orn2_b64"
                | "s_nand_b64"
                | "s_nor_b64"
                | "s_xnor_b64"
                | "s_add_u32"
                | "s_sub_u32"
                | "s_mul_i32"
        ),
        Body::Sopc { .. } => matches!(
            name,
            "s_cmp_eq_i32"
                | "s_cmp_lg_i32"
                | "s_cmp_gt_i32"
                | "s_cmp_ge_i32"
                | "s_cmp_lt_i32"
                | "s_cmp_le_i32"
                | "s_cmp_eq_u32"
                | "s_cmp_lg_u32"
                | "s_cmp_gt_u32"
                | "s_cmp_ge_u32"
                | "s_cmp_lt_u32"
                | "s_cmp_le_u32"
        ),
        Body::Sopp { .. } => matches!(
            name,
            "s_nop"
                | "s_endpgm"
                | "s_branch"
                | "s_cbranch_scc0"
                | "s_cbranch_scc1"
                | "s_cbranch_vccz"
                | "s_cbranch_vccnz"
                | "s_cbranch_execz"
                | "s_cbranch_execnz"
                | "s_waitcnt"
        ),
        Body::Smrd { .. } => matches!(
            name,
            "s_load_dword"
                | "s_load_dwordx2"
                | "s_load_dwordx4"
                | "s_load_dwordx8"
                | "s_load_dwordx16"
                | "s_buffer_load_dword"
                | "s_buffer_load_dwordx2"
                | "s_buffer_load_dwordx4"
                | "s_buffer_load_dwordx8"
                | "s_buffer_load_dwordx16"
                | "s_memtime"
                | "s_dcache_inv"
                | "s_dcache_inv_vol"
        ),
        Body::Vopc { .. } => compare(i).is_some(),
        Body::Vop1 { .. } | Body::Vop2 { .. } | Body::Vop3 { .. } => {
            compare(i).is_some()
                || matches!(
                    name,
                    "v_nop"
                        | "v_mov_b32"
                        | "v_readfirstlane_b32"
                        | "v_readlane_b32"
                        | "v_writelane_b32"
                        | "v_add_i32"
                        | "v_sub_i32"
                        | "v_subrev_i32"
                        | "v_addc_u32"
                        | "v_subb_u32"
                        | "v_subbrev_u32"
                        | "v_div_scale_f32"
                        | "v_cndmask_b32"
                        | "v_add_f32"
                        | "v_sub_f32"
                        | "v_subrev_f32"
                        | "v_mul_f32"
                        | "v_mac_f32"
                        | "v_mad_f32"
                        | "v_madmk_f32"
                        | "v_madak_f32"
                        | "v_fma_f32"
                        | "v_min_f32"
                        | "v_max_f32"
                        | "v_rcp_f32"
                        | "v_rsq_f32"
                        | "v_and_b32"
                        | "v_or_b32"
                        | "v_xor_b32"
                        | "v_not_b32"
                )
        }
        // These formats have no scalar destination or implicit scalar write. Their
        // accesses are checked before applying effects in Dead::step.
        Body::Vintrp { .. }
        | Body::Ds { .. }
        | Body::Buffer { .. }
        | Body::Mimg { .. }
        | Body::Exp { .. }
        | Body::Flat { .. } => true,
        _ => false,
    };
    let w = if known {
        scalar_writes(i).regs
    } else {
        u128::MAX
    };
    // Include every definition we model, independently of the shared summary.
    let implicit_exec = compare(i).is_some_and(|(_, x)| x) || saveexec(name);
    let w = w | if implicit_exec { 3u128 << EXEC } else { 0 };
    (w | w >> 1) & EVEN
}

/// The operand code of the low half of a 64-bit scalar operand.
fn pair(o: Operand) -> Option<u32> {
    match o {
        Operand::Sgpr(n) if n % 2 == 0 && n < 104 => Some(u32::from(n)),
        Operand::VccLo => Some(VCC),
        Operand::ExecLo => Some(EXEC),
        _ => None,
    }
}

fn zero(o: Operand) -> bool {
    matches!(o, Operand::Int(0) | Operand::Literal(0))
}

/// The 64-bit bitwise operations that set SCC = "result != 0" (`mask::BITWISE` without the
/// moves and selects, which keep SCC), and the register whose emptiness SCC tests.
fn tested(i: &Instruction) -> Option<u32> {
    let name = i.name();
    match i.body {
        Body::Sop1 { .. } if saveexec(name) => Some(EXEC),
        Body::Sop1 { sdst, .. } if matches!(name, "s_not_b64" | "s_wqm_b64") => pair(sdst),
        Body::Sop2 { sdst, .. }
            if matches!(
                name,
                "s_and_b64"
                    | "s_or_b64"
                    | "s_xor_b64"
                    | "s_andn2_b64"
                    | "s_orn2_b64"
                    | "s_nand_b64"
                    | "s_nor_b64"
                    | "s_xnor_b64"
            ) =>
        {
            pair(sdst)
        }
        _ => None,
    }
}

/// What is known about dead lanes (bit: low-half operand code of a 64-bit register).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dead {
    /// Registers whose bit is 0 in every dead lane.
    zero: u128,
    /// Registers whose bit is set in a dead lane only where the kill mask's is
    /// (module docs); empty when there is none.
    killed: u128,
    /// The kill mask `B` of `T = A & ~B`, while it is unchanged.
    kill: Option<u32>,
}

impl Dead {
    fn has(self, o: Operand) -> bool {
        pair(o).is_some_and(|c| self.zero >> c & 1 == 1) || zero(o)
    }

    /// Set only where the kill mask is, in a dead lane (0 is a subset of anything).
    fn sub(self, o: Operand) -> bool {
        self.has(o) || pair(o).is_some_and(|c| self.killed >> c & 1 == 1)
    }

    fn exec(self) -> bool {
        self.zero >> EXEC & 1 == 1
    }

    fn exec_sub(self) -> bool {
        self.exec() || self.killed >> EXEC & 1 == 1
    }

    fn meet(self, o: Dead) -> Dead {
        Dead {
            zero: self.zero & o.zero,
            killed: if self.kill == o.kill {
                self.killed & o.killed
            } else {
                0
            },
            kill: if self.kill == o.kill { self.kill } else { None },
        }
    }

    /// One instruction; an error if it may let a dead lane have an effect.
    fn step(&mut self, i: &Instruction) -> Result<(), &'static str> {
        let name = i.name();
        match i.format {
            Format::Exp
            | Format::Mubuf
            | Format::Mtbuf
            | Format::Mimg
            | Format::Ds
            | Format::Flat
                if !self.exec() =>
            {
                return Err(OBSERVED)
            }
            Format::Sopp if name.starts_with("s_sendmsg") || name == "s_ttracedata" => {
                return Err(CALL)
            }
            _ => {}
        }
        // (destination, zero in dead lanes, set only with the kill mask in dead lanes).
        let mut defs: [(Option<u32>, bool, bool); 2] = [(None, false, false); 2];
        let cmp = compare(i);
        match i.body {
            Body::Sop1 { sdst, ssrc0 } => match name {
                "s_mov_b64" => defs[0] = (pair(sdst), self.has(ssrc0), self.sub(ssrc0)),
                // WQM of a dead quad is 0; the kill mask is per lane, so `killed` ends.
                "s_wqm_b64" => defs[0] = (pair(sdst), self.has(ssrc0), false),
                "s_cmov_b64" => {
                    defs[0] = (
                        pair(sdst),
                        self.has(sdst) && self.has(ssrc0),
                        self.sub(sdst) && self.sub(ssrc0),
                    )
                }
                _ if saveexec(name) => {
                    let (s, e) = (self.has(ssrc0), self.exec());
                    let (sk, ek) = (self.sub(ssrc0), self.exec_sub());
                    let (new, newk) = match name {
                        "s_and_saveexec_b64" => (s || e, sk || ek),
                        "s_andn2_saveexec_b64" => (s, sk),
                        "s_or_saveexec_b64" | "s_xor_saveexec_b64" => (s && e, sk && ek),
                        _ => (false, false),
                    };
                    defs = [(pair(sdst), e, ek), (Some(EXEC), new, newk)];
                }
                _ => {}
            },
            Body::Sop2 { sdst, ssrc0, ssrc1 } => {
                let (a, b) = (self.has(ssrc0), self.has(ssrc1));
                let (ak, bk) = (self.sub(ssrc0), self.sub(ssrc1));
                // `y & ~B` of a `y` set only with `B`: 0 in every dead lane.
                let unkill = self.kill.is_some() && pair(ssrc1) == self.kill && ak;
                let (r, k) = match name {
                    "s_and_b64" => (a || b, ak || bk),
                    "s_andn2_b64" => (a || unkill, ak),
                    "s_or_b64" | "s_xor_b64" | "s_cselect_b64" => (a && b, ak && bk),
                    _ => (false, false),
                };
                defs[0] = (pair(sdst), r, k);
            }
            // A modelled compare zeroes inactive lanes and CMPX also writes EXEC.
            _ if cmp.is_some() => {
                let (d, x) = cmp.unwrap();
                defs[0] = (pair(d), self.exec(), self.exec_sub());
                if x {
                    defs[1] = (Some(EXEC), self.exec(), self.exec_sub());
                }
            }
            _ => {}
        }
        let gone = clobbers(i);
        self.zero &= !gone;
        self.killed &= !gone;
        if self.kill.is_some_and(|b| gone >> b & 1 == 1) {
            self.kill = None;
            self.killed = 0;
        }
        for (d, yes, k) in defs {
            if let Some(c) = d {
                if yes {
                    self.zero |= 1 << c;
                }
                if k && self.kill.is_some() {
                    self.killed |= 1 << c;
                }
            }
        }
        Ok(())
    }
}

/// Whether every invocation may take the `T != 0` side of the `s_cbranch_scc*` that ends
/// block `b` (module docs). `Err` is the named refusal. `mapped(offset)`: the ABI's
/// draw-time proof that the scalar load at that dword offset cannot fault.
pub(crate) fn admit(
    p: &Program,
    b: BlockId,
    mapped: &dyn Fn(usize) -> bool,
) -> Result<(), &'static str> {
    check(p, b, mapped, None)
}

/// [`admit`]; with `unproven`, every scalar memory access after the branch without a
/// proof is listed there (dword offsets) instead of ending the check.
fn check(
    p: &Program,
    b: BlockId,
    mapped: &dyn Fn(usize) -> bool,
    mut unproven: Option<&mut Vec<usize>>,
) -> Result<(), &'static str> {
    let insts = p.instructions(b);
    let body = &insts[..insts.len().saturating_sub(1)];
    // The SCC the branch reads: the last SCC write of the block.
    let at = body
        .iter()
        .rposition(|(_, i)| scalar_writes(i).scc)
        .ok_or(W3)?;
    let t = tested(&body[at].1).ok_or(W3)?;
    let g = Graph::of(p);
    // Blocks reachable from the branch; the branch's block among them is a loop.
    let mut seen = vec![false; p.blocks.len()];
    let mut stack = g.succs[b].clone();
    while let Some(x) = stack.pop() {
        if !std::mem::replace(&mut seen[x], true) {
            stack.extend(g.succs[x].iter().copied());
        }
    }
    if seen[b] {
        return Err(IN_LOOP);
    }
    // Every reachable cycle contains a DFS retreating edge. A cycle need not return to
    // this branch: an all-dead wave may otherwise enter a scalar loop it would skip on
    // hardware. Check both sides, as for effects below; neither has a termination proof.
    if g.retreating.iter().any(|&(from, _)| seen[from]) {
        return Err(AFTER_LOOP);
    }
    // No export before the branch: a lane's valid-mask bit is decided by exports after it.
    let mut before = vec![false; p.blocks.len()];
    let mut stack = vec![b];
    while let Some(x) = stack.pop() {
        if !std::mem::replace(&mut before[x], true) {
            stack.extend(g.preds[x].iter().copied());
        }
    }
    let exported = (0..p.blocks.len())
        .filter(|&x| before[x])
        .flat_map(|x| p.instructions(x))
        .any(|(_, i)| i.format == Format::Exp);
    if exported {
        return Err(EXPORTED);
    }
    let mut z = Dead {
        zero: 1 << t,
        killed: 0,
        kill: None,
    };
    if let (
        "s_andn2_b64",
        Body::Sop2 {
            sdst, ssrc0, ssrc1, ..
        },
    ) = (body[at].1.name(), body[at].1.body)
    {
        // T = A & ~B: in a dead lane, every subset of the old A is set only with B.
        if let (Some(a), Some(kb)) = (pair(ssrc0), pair(ssrc1)) {
            let sets = subsets(p, &g, b, at);
            let d = pair(sdst);
            if kb != a && Some(kb) != d {
                let mut k = if Some(a) == d { 0 } else { 1u128 << a };
                for &(x, y) in &sets {
                    if y == a && x != kb && Some(x) != d {
                        k |= 1 << x;
                    }
                }
                z.kill = Some(kb);
                z.killed = k;
            }
        }
    }
    for (_, i) in &body[at + 1..] {
        z.step(i)?;
    }
    // Loads every invocation has run at the branch (the whole block `b`).
    let ran = loads(p, &g, b);
    let mut entry: Vec<Option<(Dead, Vec<Load>)>> = vec![None; p.blocks.len()];
    let mut work = Vec::new();
    for &s in &g.succs[b] {
        entry[s] = Some(match entry[s].take() {
            None => (z, ran.clone()),
            Some((e, l)) => (e.meet(z), meet_loads(&l, &ran)),
        });
        work.push(s);
    }
    while let Some(x) = work.pop() {
        let Some((mut f, mut l)) = entry[x].clone() else {
            continue;
        };
        if matches!(
            p.blocks[x].term,
            Terminator::Call { .. } | Terminator::Return { .. }
        ) {
            return Err(CALL);
        }
        for &(o, ref i) in p.instructions(x) {
            // SMRD is wave-scalar: clearing a dead lane's EXEC does not suppress it.
            // Only accesses after the branch are introduced by forcing continuation;
            // each needs a proof that it cannot fault (module docs).
            if i.format == Format::Smrd {
                if load_op(i.name()) && fact_base(i).is_none() {
                    return Err(REGISTER_SPAN);
                }
                let covered = fact(i).is_some_and(|m| l.iter().any(|a| covers(a, &m)));
                if !(covered || load_op(i.name()) && mapped(o)) {
                    match unproven.as_deref_mut() {
                        Some(v) => v.push(o),
                        None => return Err(SCALAR_MEMORY),
                    }
                }
            }
            f.step(i)?;
            load_step(&mut l, i);
        }
        for &s in &g.succs[x] {
            let n = match &entry[s] {
                None => (f, l.clone()),
                Some((e, el)) => (e.meet(f), meet_loads(el, &l)),
            };
            if entry[s].as_ref() != Some(&n) {
                entry[s] = Some(n);
                work.push(s);
            }
        }
    }
    Ok(())
}

/// The dword offsets of the scalar memory accesses after the per-lane SCC branch at dword
/// `branch` that have no proof (module docs), with the facts the proof looked at: the
/// load's base and offset registers and where their values come from (`entry`: the
/// value at wave start, e.g. a user SGPR; `name@dword`: the instruction that wrote it on
/// every path; `mixed`). None when `branch` does not end a block with a branch.
/// Diagnostics only; no instruction bytes.
pub fn unproven_scalar_loads(
    p: &Program,
    branch: usize,
    mapped: &dyn Fn(usize) -> bool,
) -> Option<Vec<(usize, String)>> {
    let b = (0..p.blocks.len()).find(|&b| {
        p.instructions(b)
            .last()
            .is_some_and(|(o, i)| *o == branch && i.format == Format::Sopp)
    })?;
    let mut v = Vec::new();
    // A refusal for another reason after the loads keeps those listed before it.
    let _ = check(p, b, mapped, Some(&mut v));
    let defs = reaching(p);
    Some(
        v.into_iter()
            .map(|o| {
                let k = p.insts.binary_search_by_key(&o, |(x, _)| *x).unwrap();
                let i = &p.insts[k].1;
                let d = &defs[k];
                let src = |r: usize| -> String {
                    match d.get(r).copied().unwrap_or(MIXED) {
                        ENTRY => "entry".into(),
                        MIXED => "mixed".into(),
                        w => {
                            let j = p
                                .insts
                                .binary_search_by_key(&(w as usize), |(x, _)| *x)
                                .unwrap();
                            format!("{}@{w}", p.insts[j].1.name())
                        }
                    }
                };
                let mut text = i.name().to_string();
                if let Body::Smrd { sbase, offset, .. } = i.body {
                    let sbase = usize::from(sbase);
                    let n = if i.name().starts_with("s_buffer_") {
                        4
                    } else {
                        2
                    };
                    let srcs: Vec<String> = (sbase..sbase + n).map(src).collect();
                    let base = if srcs.iter().all(|x| *x == srcs[0]) {
                        srcs[0].clone()
                    } else {
                        srcs.join("|")
                    };
                    text.push_str(&format!(
                        " base=s[{sbase}:{}] base_src={base}",
                        sbase + n - 1
                    ));
                    match offset {
                        SmrdOffset::Imm(k) => text.push_str(&format!(" off=imm:{k}")),
                        SmrdOffset::Literal(k) => text.push_str(&format!(" off=literal:{k}")),
                        SmrdOffset::Sgpr(Operand::Sgpr(r)) => {
                            text.push_str(&format!(" off=s{r} off_src={}", src(usize::from(r))))
                        }
                        SmrdOffset::Sgpr(x) => text.push_str(&format!(" off={x:?}")),
                    }
                }
                (o, text)
            })
            .collect(),
    )
}

/// Scalar loads after a candidate per-lane SCC branch that lack a static cover.
/// Computed with immutable program analysis, so draws with no such loads need no
/// proof collection. An ABI keys only these draw-time proofs.
pub fn scalar_load_sites(p: &Program) -> std::collections::BTreeSet<usize> {
    let mut sites = std::collections::BTreeSet::new();
    for b in 0..p.blocks.len() {
        let insts = p.instructions(b);
        let Some(((_, last), body)) = insts.split_last() else {
            continue;
        };
        if !matches!(last.name(), "s_cbranch_scc0" | "s_cbranch_scc1") {
            continue;
        }
        let writer = body.iter().rev().find(|(_, i)| scalar_writes(i).scc);
        if writer.is_some_and(|(_, i)| tested(i).is_some()) {
            let mut unproven = Vec::new();
            let _ = check(p, b, &|_| false, Some(&mut unproven));
            sites.extend(unproven.into_iter().filter(|o| {
                let k = p.insts.binary_search_by_key(o, |(x, _)| *x).unwrap();
                load_op(p.insts[k].1.name())
            }));
        }
    }
    sites
}

const ENTRY: i64 = -1;
const MIXED: i64 = -2;

/// Per instruction (index into `p.insts`), the writer of each SGPR before it on every
/// path: its dword offset, [`ENTRY`] or [`MIXED`]. Diagnostics only.
fn reaching(p: &Program) -> Vec<Vec<i64>> {
    let g = Graph::of(p);
    let n = p.blocks.len();
    let mut out: Vec<Option<Vec<i64>>> = vec![None; n];
    let mut before = vec![vec![MIXED; 104]; p.insts.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for &x in &g.rpo {
            let mut inn: Option<Vec<i64>> = (x == 0).then(|| vec![ENTRY; 104]);
            for &q in &g.preds[x] {
                if let Some(f) = &out[q] {
                    inn = Some(match inn {
                        None => f.clone(),
                        Some(a) => a
                            .iter()
                            .zip(f)
                            .map(|(&a, &b)| if a == b { a } else { MIXED })
                            .collect(),
                    });
                }
            }
            let Some(mut f) = inn else { continue };
            let range = p.blocks[x].insts.clone();
            for k in range {
                before[k] = f.clone();
                let (o, ref i) = p.insts[k];
                let w = scalar_writes(i).regs;
                for (r, d) in f.iter_mut().enumerate() {
                    if w >> r & 1 == 1 {
                        *d = o as i64;
                    }
                }
            }
            if out[x].as_ref() != Some(&f) {
                out[x] = Some(f);
                changed = true;
            }
        }
    }
    before
}

/// A scalar load that ran: its form, first base SGPR, offset and dwords (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Load {
    buffer: bool,
    base: u8,
    off: Off,
    words: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Off {
    /// A dword offset (IMM or the CI literal; the address adds four times it).
    Imm(u32),
    /// A byte offset in an SGPR.
    Sgpr(u8),
}

/// The scalar loads this proof knows: `mem.rs` gives them the address, range and fault
/// rules the covering argument uses. Closed set.
fn load_op(name: &str) -> bool {
    matches!(
        name,
        "s_load_dword"
            | "s_load_dwordx2"
            | "s_load_dwordx4"
            | "s_load_dwordx8"
            | "s_load_dwordx16"
            | "s_buffer_load_dword"
            | "s_buffer_load_dwordx2"
            | "s_buffer_load_dwordx4"
            | "s_buffer_load_dwordx8"
            | "s_buffer_load_dwordx16"
    )
}

/// A load fact may name only complete SGPR address pairs/quads. In particular,
/// decoded SBASE 126 must never put register 128 into the pair-clobber bitset.
fn fact_base(i: &Instruction) -> Option<std::ops::Range<u32>> {
    let Body::Smrd { sbase, .. } = i.body else {
        return None;
    };
    base_span(sbase, i.name().starts_with("s_buffer_"))
}

fn base_span(base: u8, buffer: bool) -> Option<std::ops::Range<u32>> {
    let start = u32::from(base);
    let end = start.checked_add(if buffer { 4 } else { 2 })?;
    (end <= 104).then_some(start..end)
}

fn fact(i: &Instruction) -> Option<Load> {
    let Body::Smrd { sbase, offset, .. } = i.body else {
        return None;
    };
    let name = i.name();
    if !load_op(name) {
        return None;
    }
    fact_base(i)?;
    let off = match offset {
        SmrdOffset::Imm(k) => Off::Imm(u32::from(k)),
        SmrdOffset::Literal(k) => Off::Imm(k),
        SmrdOffset::Sgpr(Operand::Sgpr(r)) if r < 104 => Off::Sgpr(r),
        SmrdOffset::Sgpr(_) => return None,
    };
    Some(Load {
        buffer: name.starts_with("s_buffer_"),
        base: sbase,
        off,
        words: u32::from(mem_data(name)),
    })
}

/// Whether every word load `b` reads, load `a` read from the same register values.
///
/// `s_load`: the words are at `align4(base + 4 * k) + 4 * j`. For `s_buffer_load` the same
/// V# also gives the same range check, so a word of `b` in range was in range for `a`
/// (and read), and a word out of range reads nothing. An `s_load` start cannot overflow
/// where `a`'s did not: `a`'s first word was mapped, so below 2^40.
fn covers(a: &Load, b: &Load) -> bool {
    a.buffer == b.buffer
        && a.base == b.base
        && match (a.off, b.off) {
            (Off::Imm(x), Off::Imm(y)) => {
                x <= y && u64::from(y) + u64::from(b.words) <= u64::from(x) + u64::from(a.words)
            }
            (Off::Sgpr(r), Off::Sgpr(s)) => r == s && b.words <= a.words,
            _ => false,
        }
}

/// Forget the loads whose base or offset registers instruction `i` may write, then add
/// `i` itself when it is a load that leaves its own address registers intact.
fn load_step(f: &mut Vec<Load>, i: &Instruction) {
    let gone = clobbers(i);
    let keep = |l: &Load| {
        let hit = |r: u32| gone >> (r & !1) & 1 == 1;
        base_span(l.base, l.buffer).is_some_and(|mut span| !span.any(hit))
            && !matches!(l.off, Off::Sgpr(r) if hit(u32::from(r)))
    };
    f.retain(keep);
    if let Some(l) = fact(i).filter(keep) {
        f.push(l);
        f.sort_unstable();
        f.dedup();
    }
}

fn meet_loads(a: &[Load], b: &[Load]) -> Vec<Load> {
    a.iter().copied().filter(|l| b.contains(l)).collect()
}

/// The loads every invocation has run, with unchanged address registers, at the end of
/// block `b`, on every path from the program's entry (as [`subsets`]).
fn loads(p: &Program, g: &Graph, b: BlockId) -> Vec<Load> {
    let n = p.blocks.len();
    let mut out: Vec<Option<Vec<Load>>> = vec![None; n];
    let mut changed = true;
    while changed {
        changed = false;
        for &x in &g.rpo {
            let mut inn: Option<Vec<Load>> = (x == 0).then(Vec::new);
            for &q in &g.preds[x] {
                if let Some(f) = &out[q] {
                    inn = Some(match inn {
                        None => f.clone(),
                        Some(a) => meet_loads(&a, f),
                    });
                }
            }
            let Some(mut f) = inn else { continue };
            for (_, i) in p.instructions(x) {
                load_step(&mut f, i);
            }
            if matches!(p.blocks[x].term, Terminator::Call { .. }) {
                f.clear();
            }
            if out[x].as_ref() != Some(&f) {
                out[x] = Some(f);
                changed = true;
            }
        }
    }
    out[b].clone().unwrap_or_default()
}

/// Subset facts `(x, y)`: every bit of 64-bit register `x` is set in `y` (low-half operand
/// codes), on every path from the program's entry to instruction `at` of block `b`.
fn subsets(p: &Program, g: &Graph, b: BlockId, at: usize) -> Vec<(u32, u32)> {
    let n = p.blocks.len();
    let mut out: Vec<Option<Vec<(u32, u32)>>> = vec![None; n];
    let mut changed = true;
    while changed {
        changed = false;
        for &x in &g.rpo {
            let mut inn: Option<Vec<(u32, u32)>> = (x == 0).then(Vec::new);
            for &q in &g.preds[x] {
                if let Some(f) = &out[q] {
                    inn = Some(match inn {
                        None => f.clone(),
                        Some(a) => a.into_iter().filter(|r| f.contains(r)).collect(),
                    });
                }
            }
            let Some(mut f) = inn else { continue };
            for (_, i) in p.instructions(x) {
                subset_step(&mut f, i);
            }
            if matches!(p.blocks[x].term, Terminator::Call { .. }) {
                f.clear();
            }
            if out[x].as_ref() != Some(&f) {
                out[x] = Some(f);
                changed = true;
            }
        }
    }
    let mut f: Vec<(u32, u32)> = if b == 0 { Some(Vec::new()) } else { None }
        .into_iter()
        .chain(g.preds[b].iter().filter_map(|&q| out[q].clone()))
        .reduce(|a, o| a.into_iter().filter(|r| o.contains(r)).collect())
        .unwrap_or_default();
    for (_, i) in &p.instructions(b)[..at] {
        subset_step(&mut f, i);
    }
    f
}

fn subset_step(f: &mut Vec<(u32, u32)>, i: &Instruction) {
    let name = i.name();
    let gone = clobbers(i);
    // A register the instruction does not write keeps its value and its facts.
    let ok = |r: u32| gone >> r & 1 == 0;
    let mut new: Vec<(u32, u32)> = Vec::new();
    // Destination `d` is a subset of each of `ups` and a superset of each of `downs`
    // (values before the instruction), so of their supersets and subsets that keep
    // their values.
    let mut add = |d: u32, ups: &[u32], downs: &[u32]| {
        for &u in ups {
            if ok(u) {
                new.push((d, u));
            }
            new.extend(
                f.iter()
                    .filter(|&&(x, y)| x == u && ok(y))
                    .map(|&(_, y)| (d, y)),
            );
        }
        for &l in downs {
            if ok(l) {
                new.push((l, d));
            }
            new.extend(
                f.iter()
                    .filter(|&&(x, y)| y == l && ok(x))
                    .map(|&(x, _)| (x, d)),
            );
        }
    };
    let both =
        |a: Operand, b: Operand| -> Vec<u32> { [pair(a), pair(b)].into_iter().flatten().collect() };
    match i.body {
        Body::Sop1 { sdst, ssrc0 } => match (name, pair(sdst), pair(ssrc0)) {
            ("s_mov_b64", Some(d), Some(s)) => add(d, &[s], &[s]),
            ("s_wqm_b64", Some(d), Some(s)) => add(d, &[], &[s]),
            // D = old EXEC; EXEC = S & old EXEC, so EXEC is a subset of D too.
            ("s_and_saveexec_b64", Some(d), s) if d != EXEC => {
                add(d, &[EXEC], &[EXEC]);
                let ups: Vec<u32> = s.into_iter().chain([EXEC]).collect();
                add(EXEC, &ups, &[]);
                new.push((EXEC, d));
            }
            _ => {}
        },
        Body::Sop2 { sdst, ssrc0, ssrc1 } => match (name, pair(sdst)) {
            ("s_and_b64", Some(d)) => add(d, &both(ssrc0, ssrc1), &[]),
            ("s_andn2_b64", Some(d)) => add(d, &pair(ssrc0).into_iter().collect::<Vec<_>>(), &[]),
            ("s_or_b64", Some(d)) => add(d, &[], &both(ssrc0, ssrc1)),
            _ => {}
        },
        // A compare's mask is a subset of unchanged EXEC. A CMPX invalidates
        // *both endpoints* of every old relation involving EXEC, including saved masks.
        _ if compare(i).is_some() && ok(EXEC) => {
            if let Some(d) = compare(i).and_then(|(d, _)| pair(d)) {
                add(d, &[EXEC], &[]);
            }
        }
        _ => {}
    }
    f.retain(|&(x, y)| ok(x) && ok(y));
    f.extend(new.into_iter().filter(|&(x, y)| x != y));
    f.sort_unstable();
    f.dedup();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_facts_bound_every_base_span_before_clobber_shifts() {
        for buffer in [false, true] {
            for base in 0..=u8::MAX {
                let mut i = opgpu_gcn::decode::decode(&[if buffer {
                    0xc214_0100 // s_buffer_load_dword s40, s[0:3], 0
                } else {
                    0xc014_0100 // s_load_dword s40, s[0:1], 0
                }])
                .unwrap();
                let Body::Smrd { ref mut sbase, .. } = i.body else {
                    unreachable!();
                };
                *sbase = base;
                let valid = u32::from(base) + if buffer { 4 } else { 2 } <= 104;
                assert_eq!(fact(&i).is_some(), valid, "{buffer} {base}");
                // This is also run for instructions before the SCC branch by
                // the whole-program must-load analysis.
                let mut facts = Vec::new();
                load_step(&mut facts, &i);
                if !valid {
                    assert!(facts.is_empty());
                }
            }
        }
    }

    #[test]
    fn unknown_effects_forget_all_facts_in_both_analyses() {
        // A decoded instruction newly added to the opcode table may have effects
        // missing from scalar_writes. s_setkill already has an empty summary but
        // is deliberately outside this proof's model. Reserved opcodes exercise
        // the same fallback in each scalar-bearing ALU encoding.
        let mut cases = vec![opgpu_gcn::decode::decode(&[0xbf8b_0001]).unwrap()];
        for words in [
            vec![0xbe82_0400],
            vec![0x8782_0000],
            vec![0xb002_0000],
            vec![0x7e02_0200],
            vec![0x0600_0300],
            vec![0x7c02_0300],
            vec![0xd002_0002, 0x0002_0300],
        ] {
            let mut i = opgpu_gcn::decode::decode(&words).unwrap();
            i.op = u16::MAX;
            cases.push(i);
        }
        for i in cases {
            let mut f = vec![(2, EXEC), (VCC, 2), (4, 6)];
            subset_step(&mut f, &i);
            assert!(f.is_empty(), "{i:?}: {f:?}");
            let mut d = Dead {
                zero: EVEN,
                killed: EVEN,
                kill: Some(VCC),
            };
            d.step(&i).unwrap();
            assert_eq!(
                d,
                Dead {
                    zero: 0,
                    killed: 0,
                    kill: None
                },
                "{i:?}"
            );
        }
    }
}
