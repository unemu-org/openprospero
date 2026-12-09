// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Scalar register writes, and which `s_cbranch_scc0/1` test whether a lane mask is empty.
//!
//! GCN expresses divergence with EXEC, never with branches (module [`super`] docs). A
//! compiler skips code nobody needs with a whole-wave test of a lane mask:
//! `s_cbranch_execz`, or an SCC branch after a 64-bit mask operation whose SCC is
//! "result != 0" (LLVM's `kill` lowering: `s_andn2_b64 s[0:1], s[0:1], vcc;
//! s_cbranch_scc0 <all lanes dead>`; ACO's `try_merge_break_with_continue`). A backend that
//! runs one invocation at a time has no wave to test; whether and how it may resolve such a
//! branch is its own decision. This module only states the fact: [`scc_mask_tests`] lists
//! the SCC branches whose SCC is `M != 0` for a mask `M` derived from EXEC.
//!
//! "Derived from EXEC" (rooted), as unemups4 `cfg.rs` defines it: EXEC is rooted;
//! `s_mov_b64 D, S` and `s_wqm_b64 D, S` copy the rooting of `S`; the `s_*_saveexec_b64`
//! destination (the old EXEC) is rooted; `s_and_b64` is rooted if either source is,
//! `s_andn2_b64` if its first source is, `s_or_b64`/`s_xor_b64` if both are. Any other write
//! to a register drops its rooting. SCC is a rooted test after `s_and_b64`, `s_andn2_b64`,
//! `s_or_b64`, `s_xor_b64` or `s_wqm_b64` with a rooted result ("SCC = 1 if result is
//! non-zero", ISA guide chapter 12) and after `s_*_saveexec_b64` (SCC is "new EXEC != 0");
//! any other SALU instruction that writes SCC ends it. The analysis is a forward dataflow
//! over the whole CFG, loops included; a fact holds at a block only if it holds on every
//! path into it.

use super::{BlockId, Cond, Program, Terminator};
use crate::decode::{Body, Format, Instruction};
use crate::disasm::widths;
use crate::operand::Operand;

/// Scalar state an instruction may write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Writes {
    /// Bit `c`: the scalar register with operand code `c` (0-103 SGPRs, 104/105
    /// `flat_scratch`, 106/107 VCC, 108-123 TBA/TMA/TTMP, 124 M0, 126/127 EXEC).
    pub regs: u128,
    /// SCC.
    pub scc: bool,
}

/// SALU instructions that do not write SCC: the ISA guide's chapter 12 descriptions of these
/// do not mention SCC, and `s_cmov*`/`s_cselect*` only read it.
const SCC_KEPT: &[&str] = &[
    "s_bfm_b32",
    "s_bfm_b64",
    "s_bitset0_b32",
    "s_bitset0_b64",
    "s_bitset1_b32",
    "s_bitset1_b64",
    "s_brev_b32",
    "s_brev_b64",
    "s_cbranch_g_fork",
    "s_cbranch_i_fork",
    "s_cbranch_join",
    "s_cmov_b32",
    "s_cmov_b64",
    "s_cmovk_i32",
    "s_cselect_b32",
    "s_cselect_b64",
    "s_ff0_i32_b32",
    "s_ff0_i32_b64",
    "s_ff1_i32_b32",
    "s_ff1_i32_b64",
    "s_flbit_i32",
    "s_flbit_i32_b32",
    "s_flbit_i32_b64",
    "s_flbit_i32_i64",
    "s_getpc_b64",
    "s_getreg_b32",
    "s_mov_b32",
    "s_mov_b64",
    "s_movk_i32",
    "s_movreld_b32",
    "s_movreld_b64",
    "s_movrels_b32",
    "s_movrels_b64",
    "s_mul_i32",
    "s_rfe_b64",
    "s_setpc_b64",
    "s_setreg_b32",
    "s_setreg_imm32_b32",
    "s_sext_i32_i16",
    "s_sext_i32_i8",
    "s_swappc_b64",
];

/// SALU instructions without a scalar destination register.
const NO_SDST: &[&str] = &[
    "s_setpc_b64",
    "s_rfe_b64",
    "s_cbranch_join",
    "s_setreg_b32",
    "s_setreg_imm32_b32",
    "s_cbranch_i_fork",
    "s_dcache_inv",
    "s_dcache_inv_vol",
];

/// VOP2 instructions with an implicit VCC carry-out (ISA guide 3.9: "VCC is also set for
/// selected integer ALU operations (carry-out)").
const VCC_CARRY: &[&str] = &[
    "v_add_i32",
    "v_sub_i32",
    "v_subrev_i32",
    "v_addc_u32",
    "v_subb_u32",
    "v_subbrev_u32",
];

/// Operand code of a scalar register operand.
fn code(o: Operand) -> Option<u32> {
    Some(match o {
        Operand::Sgpr(n) => u32::from(n),
        Operand::FlatScratchLo => 104,
        Operand::FlatScratchHi => 105,
        Operand::VccLo => 106,
        Operand::VccHi => 107,
        Operand::TbaLo => 108,
        Operand::TbaHi => 109,
        Operand::TmaLo => 110,
        Operand::TmaHi => 111,
        Operand::Ttmp(k) => 112 + u32::from(k),
        Operand::M0 => 124,
        Operand::ExecLo => 126,
        Operand::ExecHi => 127,
        _ => return None,
    })
}

fn range(c: u32, w: u8) -> u128 {
    (c..(c + u32::from(w)).min(128)).fold(0, |m, r| m | 1 << r)
}

fn mark(regs: &mut u128, o: Operand, w: u8) {
    if let Some(c) = code(o) {
        *regs |= range(c, w);
    }
}

const VCC: u128 = 0b11 << 106;
const EXEC: u128 = 0b11 << 126;
const ALL_SGPRS: u128 = (1 << 104) - 1;
const EVEN: u128 = 0x5555_5555_5555_5555_5555_5555_5555_5555;

/// The scalar registers and SCC that `i` may write.
pub fn scalar_writes(i: &Instruction) -> Writes {
    let name = i.name();
    let mut w = Writes::default();
    let salu_scc = !SCC_KEPT.contains(&name);
    match i.body {
        Body::Sop2 { sdst, .. } => {
            mark(&mut w.regs, sdst, widths::alu(name)[0]);
            w.scc = salu_scc;
        }
        Body::Sop1 { sdst, .. } => {
            if name.starts_with("s_movreld") {
                // Writes SGPR sdst + M0: any SGPR.
                w.regs |= ALL_SGPRS;
            } else if !NO_SDST.contains(&name) {
                mark(&mut w.regs, sdst, widths::alu(name)[0]);
            }
            if name.ends_with("_saveexec_b64") {
                w.regs |= EXEC;
            }
            w.scc = salu_scc;
        }
        Body::Sopk { sdst, .. } => {
            if !NO_SDST.contains(&name) && !name.starts_with("s_cmpk_") {
                mark(&mut w.regs, sdst, 1);
            }
            w.scc = salu_scc;
        }
        Body::Sopc { .. } => w.scc = true,
        Body::Smrd { sdst, .. } => {
            if !NO_SDST.contains(&name) {
                let n = if name == "s_memtime" {
                    2
                } else {
                    widths::mem_data(name)
                };
                mark(&mut w.regs, sdst, n);
            }
        }
        Body::Vop1 { vdst, .. } => mark(&mut w.regs, vdst, 1),
        Body::Vop2 { vdst, .. } => {
            mark(&mut w.regs, vdst, 1);
            if VCC_CARRY.contains(&name) {
                w.regs |= VCC;
            }
        }
        Body::Vopc { .. } => {
            w.regs |= VCC;
            if name.starts_with("v_cmpx_") || name.starts_with("v_cmpsx_") {
                w.regs |= EXEC;
            }
        }
        Body::Vop3 { vdst, sdst, .. } => {
            if i.format == Format::Vop3 && i.op < 256 {
                // A compare: the destination is a scalar pair.
                mark(&mut w.regs, vdst, 2);
                if name.starts_with("v_cmpx_") || name.starts_with("v_cmpsx_") {
                    w.regs |= EXEC;
                }
            } else {
                mark(&mut w.regs, vdst, 1);
            }
            if let Some(s) = sdst {
                mark(&mut w.regs, s, 2);
            }
        }
        _ => {}
    }
    w
}

/// Rooted-mask facts at a program point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Facts {
    /// Bit `c` (even): the pair at operand code `c` holds a rooted mask. EXEC is always
    /// rooted and not tracked.
    pairs: u128,
    /// SCC is `M != 0` for a rooted mask `M`.
    scc: bool,
}

impl Facts {
    fn rooted(&self, o: Operand) -> bool {
        match o {
            Operand::ExecLo => true,
            _ => code(o).is_some_and(|c| c % 2 == 0 && self.pairs >> c & 1 == 1),
        }
    }

    fn set(&mut self, o: Operand, rooted: bool) {
        if let Some(c) = code(o) {
            if c % 2 == 0 && c != 126 && rooted {
                self.pairs |= 1 << c;
            }
        }
    }

    fn step(&mut self, i: &Instruction) {
        let w = scalar_writes(i);
        let name = i.name();
        // What the instruction makes of rooted masks, from the sources before it writes:
        // (destination, rooted, whether SCC is the test of the result).
        let mut def: Option<(Operand, bool, bool)> = None;
        match i.body {
            Body::Sop1 { sdst, ssrc0 } => {
                if name == "s_mov_b64" {
                    def = Some((sdst, self.rooted(ssrc0), false));
                } else if name == "s_wqm_b64" {
                    def = Some((sdst, self.rooted(ssrc0), true));
                } else if name.ends_with("_saveexec_b64") {
                    def = Some((sdst, true, true));
                }
            }
            Body::Sop2 { sdst, ssrc0, ssrc1 } => {
                let (a, b) = (self.rooted(ssrc0), self.rooted(ssrc1));
                let r = match name {
                    "s_and_b64" => Some(a || b),
                    "s_andn2_b64" => Some(a),
                    "s_or_b64" | "s_xor_b64" => Some(a && b),
                    _ => None,
                };
                def = r.map(|r| (sdst, r, true));
            }
            _ => {}
        }
        // Drop every pair (at an even code) a written register belongs to.
        self.pairs &= !((w.regs | w.regs >> 1) & EVEN);
        match def {
            Some((d, r, test)) => {
                self.set(d, r);
                if test {
                    // A rooted result makes SCC its emptiness test; otherwise SCC tests
                    // something else.
                    self.scc = r;
                } else if w.scc {
                    self.scc = false;
                }
            }
            None if w.scc => self.scc = false,
            None => {}
        }
    }

    fn meet(a: Option<Facts>, b: Facts) -> Facts {
        match a {
            None => b,
            Some(a) => Facts {
                pairs: a.pairs & b.pairs,
                scc: a.scc && b.scc,
            },
        }
    }
}

/// Blocks ending in `s_cbranch_scc0/1` whose SCC is `M != 0` for a mask `M` derived from
/// EXEC (module docs), in block order.
pub fn scc_mask_tests(p: &Program) -> Vec<BlockId> {
    let n = p.blocks.len();
    let g = super::Graph::of(p);
    let start = Facts {
        pairs: 0,
        scc: false,
    };
    // Exit facts per block; None: not reached yet (the top of the lattice).
    let mut exit: Vec<Option<Facts>> = vec![None; n];
    let mut changed = true;
    while changed {
        changed = false;
        for &b in &g.rpo {
            // The entry block is also entered when the program starts.
            let mut inn: Option<Facts> = (b == 0).then_some(start);
            for &q in &g.preds[b] {
                if let Some(f) = exit[q] {
                    inn = Some(Facts::meet(inn, f));
                }
            }
            let Some(mut f) = inn else { continue };
            for (_, i) in p.instructions(b) {
                f.step(i);
            }
            if let Terminator::Call { .. } = p.blocks[b].term {
                // The subroutine may write any scalar register and SCC.
                f = start;
            }
            if exit[b] != Some(f) {
                exit[b] = Some(f);
                changed = true;
            }
        }
    }
    (0..n)
        .filter(|&b| {
            matches!(
                p.blocks[b].term,
                Terminator::Branch {
                    cond: Cond::Scc0 | Cond::Scc1,
                    ..
                }
            ) && exit[b].is_some_and(|f| f.scc)
        })
        .collect()
}
