// SPDX-License-Identifier: BSD-2-Clause
//! Structural export fast path and per-guest-invocation export counters.
use super::*;
use opgpu_gcn::{
    cfg::{exec::scalar_writes, Graph, Program, Terminator},
    decode::Body,
};

/// MissingExport fault value of parameter `n` is this plus `n`; 0 is pos0 and
/// `1 + k` is mrtK (`shader_fault::fault_message`).
pub(crate) const PARAM_FAULT_TARGET: u32 = 32;

pub(crate) fn output_slot(target: ExportTarget) -> Option<usize> {
    match target {
        ExportTarget::Pos(0) => Some(0),
        ExportTarget::Mrt(k) if k < 8 => Some(1 + usize::from(k)),
        _ => None,
    }
}

/// PS export targets with an export format, in the pos0/mrt0..7 layout of the
/// counters. Exports are compacted (`mrt_slot`): `mrtK` is the K-th CB slot
/// whose SPI_SHADER_COL_FORMAT nibble is not ZERO, so the formatted targets
/// are `mrt0..mrt(n-1)` for `n` such slots, wherever those slots are.
pub(crate) fn mrt_slots(col_format: u32) -> u16 {
    let n = (0..COLOUR_SLOTS)
        .filter(|&slot| col_format >> (4 * slot) & 15 != 0)
        .count();
    ((1u16 << n) - 1) << 1
}

/// Immutable classification owned by the byte-checked prepared shader. Neither
/// control-flow scans nor export-check setup run on a translation-cache hit.
#[derive(Clone, Copy)]
pub(crate) struct ExportChecks {
    vs: u16,
    ps: u16,
    counted: u16,
    /// Targets with at least one static data export.
    exported: u16,
    /// The program or a callee writes EXEC, so a VS parameter export may run
    /// with its lane out of EXEC (S35 exports): check it per lane.
    exec_writes: bool,
}

/// Exits (`s_endpgm` blocks) of `program`, the input of [`once_on_every_path`].
pub(crate) fn exits(program: &Program) -> Vec<usize> {
    program
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(b, block)| matches!(block.term, Terminator::End).then_some(b))
        .collect()
}

/// Block `b` runs exactly once on every entry-to-`s_endpgm` path: it
/// dominates every exit and lies on no cycle. A sole export in the entry's
/// sequential flow (including a common tail after selections) cannot be
/// skipped by any exit. No SCC/VCC/EXEC values are inferred.
pub(crate) fn once_on_every_path(graph: &Graph, exits: &[usize], b: usize) -> bool {
    if exits.is_empty() || !exits.iter().all(|&end| graph.dominates(b, end)) {
        return false;
    }
    // A back edge elsewhere does not matter; only a cycle through
    // this block can repeat it. This also handles backward layout.
    let mut seen = vec![false; graph.succs.len()];
    let mut pending = graph.succs[b].clone();
    while let Some(next) = pending.pop() {
        if next == b {
            return false;
        }
        if !seen[next] {
            seen[next] = true;
            pending.extend_from_slice(&graph.succs[next]);
        }
    }
    true
}

/// Every parameter export of a VS with branches runs exactly once on every
/// path (S35 exports). UE4 VS on the PS4 compiler export all parameters in
/// the final block after whole-wave or EXEC-skip selections; the PA then
/// reads each lane's single write. Whether the lane is in EXEC at that
/// export is checked per lane by the compiled shader when EXEC can change.
pub(crate) fn parameter_exports_once(program: &Program) -> bool {
    let graph = Graph::of(program);
    let exits = exits(program);
    program.blocks.iter().enumerate().all(|(b, block)| {
        !program.insts[block.insts.clone()].iter().any(|(_, i)| {
            matches!(
                i.body,
                Body::Exp {
                    target: ExportTarget::Param(_),
                    ..
                }
            )
        }) || once_on_every_path(&graph, &exits, b)
    })
}
impl ExportChecks {
    pub(crate) fn new(program: &Program, subs: &std::collections::BTreeMap<u64, Program>) -> Self {
        let mut counts = [0; 9];
        for p in std::iter::once(program).chain(subs.values()) {
            for (_, i) in &p.insts {
                if let Body::Exp { target, en, .. } = i.body {
                    if en != 0 {
                        if let Some(k) = output_slot(target) {
                            counts[k] += 1;
                        }
                    }
                }
            }
        }
        let graph = Graph::of(program);
        let exits = exits(program);
        let writes_exec =
            |i: &opgpu_gcn::decode::Instruction| scalar_writes(i).regs & (3 << 126) != 0;
        let callees_keep_exec = subs
            .values()
            .all(|p| !p.insts.iter().any(|(_, i)| writes_exec(i)));
        let forward = program
            .blocks
            .iter()
            .enumerate()
            .all(|(b, block)| block.term.successors().iter().all(|&next| next > b));
        let mut result = Self {
            vs: 0x1ff,
            ps: 0x1ff,
            counted: 0,
            exported: (0..9).fold(0u16, |m, k| m | (u16::from(counts[k] != 0) << k)),
            exec_writes: !callees_keep_exec || program.insts.iter().any(|(_, i)| writes_exec(i)),
        };
        for (k, count) in counts.into_iter().enumerate() {
            if count == 0 {
                // Static admission refuses a required target without an export; an
                // MRT slot without an attachment needs none and is not checked.
                continue;
            }
            let at = program.insts.iter().position(|(_, i)| {
                matches!(i.body, Body::Exp { target, en, .. }
                    if en != 0 && output_slot(target) == Some(k))
            });
            let unconditional = at.is_some_and(|at| {
                let b = program
                    .blocks
                    .iter()
                    .position(|block| block.insts.contains(&at))
                    .unwrap();
                once_on_every_path(&graph, &exits, b)
            });
            if count > 1 || !unconditional {
                result.counted |= 1 << k;
                continue;
            }
            let at = at.unwrap();
            if !callees_keep_exec {
                continue;
            }
            // Single unconditional exports need no numeric counter. Keep only
            // lane-validity bookkeeping if EXEC can change across that export.
            let no_exec_writes = !program.insts.iter().any(|(_, i)| writes_exec(i));
            if no_exec_writes
                || (forward && !program.insts[..at].iter().any(|(_, i)| writes_exec(i)))
            {
                result.vs &= !(1 << k);
            }
            if no_exec_writes
                || (forward && !program.insts[at + 1..].iter().any(|(_, i)| writes_exec(i)))
            {
                result.ps &= !(1 << k);
            }
        }
        result
    }
}

impl GraphicsAbi {
    pub(super) fn prepare_export_checks(
        &mut self,
        program: &Program,
        subs: &std::collections::BTreeMap<u64, Program>,
    ) {
        let plan = self
            .export_checks
            .unwrap_or_else(|| ExportChecks::new(program, subs));
        // An MRT slot without an attachment may have no export at all (draw
        // admission, `colour::mrt_export_requirement`): only targets the
        // program exports are checked. Single-target and VS outputs always are.
        self.checked_exports = if self.shader.stage == Stage::Vs {
            plan.vs & 1
        } else if self.is_mrt() {
            plan.ps & mrt_slots(self.col_format) & plan.exported
        } else {
            plan.ps & mrt_slots(self.col_format)
        };
        self.counted_exports = plan.counted & self.checked_exports;
        self.parameter_lanes = self.shader.stage == Stage::Vs && plan.exec_writes;
    }

    pub(super) fn count_export(&self, s: &mut Spv, target: ExportTarget, live: Word) -> R<()> {
        let Some(k) = output_slot(target) else {
            return Ok(());
        };
        let var = self.export_counts[k];
        if var == 0 {
            let seen = self.export_seen[k];
            if seen != 0 {
                // A sole straight-line export cannot duplicate. Retain only
                // its lane validity if EXEC can change across that export.
                s.store(seen, live)?;
            }
            return Ok(());
        }
        let count = s.load(s.t.u32, var)?;
        let two = s.u32c(2);
        let below_two = s.cmp(Op::ULessThan, count, two)?;
        let increment = s.op2(Op::LogicalAnd, s.t.bool, live, below_two)?;
        let one = s.u32c(1);
        let next = s.add(s.t.u32, count, one)?;
        let next = s.select(s.t.u32, increment, next, count)?;
        s.store(var, next)?;
        Ok(())
    }

    pub(super) fn check_exports(&mut self, state: &mut dyn State) -> R<()> {
        if self.checked_exports == 0 {
            return Ok(());
        }
        let live = if self.shader.stage == Stage::Ps {
            // State keeps each lane's own mask bit even for per-lane EXEC.
            let lo = state.load(StateReg::Exec(Half::Lo))?;
            let hi = state.load(StateReg::Exec(Half::Hi))?;
            let s = state.spv();
            let exec = s.pack(lo, hi)?;
            let lane = self.lane(s)?;
            let mask = s.u32c(63);
            let lane = s.and(s.t.u32, lane, mask)?;
            let wide = s.u64();
            let shifted = s.shr(wide, exec, lane)?;
            let one = s.u64c(1);
            let bit = s.and(wide, shifted, one)?;
            s.nz64(bit)?
        } else {
            // VS has no discard exemption: a missing position always faults.
            state.spv().boolc(true)
        };
        let s = state.spv();
        if self.shader.stage == Stage::Ps {
            let exported = s.load(s.t.bool, self.exported)?;
            let valid = s.op2(Op::LogicalAnd, s.t.bool, exported, live)?;
            s.store(self.exported, valid)?;
        }
        let mut required = live;
        if self.helper != 0 {
            let helper = s.load(s.t.bool, self.helper)?;
            let real = s.op1(Op::LogicalNot, s.t.bool, helper)?;
            required = s.op2(Op::LogicalAnd, s.t.bool, required, real)?;
        }
        // A prior fault can return before the guest end state is meaningful.
        let pending = s.load(s.t.u32, self.pending_faults)?;
        let zero = s.u32c(0);
        let clean = s.cmp(Op::IEqual, pending, zero)?;
        required = s.op2(Op::LogicalAnd, s.t.bool, required, clean)?;
        for k in 0..9 {
            let var = self.export_counts[k];
            let seen = self.export_seen[k];
            if var == 0 && seen == 0 {
                continue;
            }
            let count = if var != 0 {
                Some(s.load(s.t.u32, var)?)
            } else {
                None
            };
            let missing = if let Some(count) = count {
                s.cmp(Op::IEqual, count, zero)?
            } else {
                let exported = s.load(s.t.bool, seen)?;
                s.op1(Op::LogicalNot, s.t.bool, exported)?
            };
            let missing = s.op2(Op::LogicalAnd, s.t.bool, required, missing)?;
            let target = s.u32c(k as u32);
            self.fault_value(s, Fault::MissingExport, 0, missing, target)?;
            if let Some(count) = count {
                let one = s.u32c(1);
                let duplicate = s.cmp(Op::UGreaterThan, count, one)?;
                let duplicate = s.op2(Op::LogicalAnd, s.t.bool, required, duplicate)?;
                self.fault_value(s, Fault::DuplicateExport, 0, duplicate, target)?;
                // Corner wrappers execute several guest vertices per invocation.
                s.store(var, zero)?;
            } else {
                let no = s.boolc(false);
                s.store(seen, no)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "shader_exports_tests.rs"]
mod tests;
