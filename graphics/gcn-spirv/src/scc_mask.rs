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
//!   Exception, an accepted gap (ADR-019 amendment 2026-12-09, "reads of killed quads
//!   (W3)"): a dead lane may be in EXEC at a vector memory read ([`killed_quad_read`])
//!   or a fault-checked ALU operation (`v_div_scale_f32`). Its value reaches no output,
//!   because exports, stores, atomics, LDS and FLAT still need EXEC 0; a host fault
//!   there fails the draw by name, where the hardware may have skipped the wave.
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

use crate::abi::{Half, StateReg};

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
/// The refusal for an effect that a lane of an empty quad may have after the branch
/// (runtime diagnostics match on it).
pub const OBSERVED: &str = "SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an \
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
    if i.name() == "?" {
        return EVEN;
    }
    let w = if modelled(i) {
        scalar_writes(i).regs
    } else {
        u128::MAX
    };
    // Include every definition we model, independently of the shared summary.
    let implicit_exec = compare(i).is_some_and(|(_, x)| x) || saveexec(i.name());
    let w = w | if implicit_exec { 3u128 << EXEC } else { 0 };
    (w | w >> 1) & EVEN
}

/// Vector ALU operations whose only destination is the VGPR(s) named by `vdst` (GCN2
/// VOP1, VOP2 and VOP3-only opcodes; the `_e64` forms decode to the same names). None of
/// them has a scalar destination, an implicit VCC/EXEC/M0 write (the VOP2 carry
/// operations, VOP3b, `v_readlane`/`v_readfirstlane` and the compares are modelled
/// separately), a fault in the module (`v_div_scale_*`/`v_div_fmas_*` are excluded), or
/// a register indexed by M0 (`v_movrel*`). F64 operations are left out: the translator
/// refuses them. Closed set, checked against the opcode tables by a unit test.
pub(crate) const VGPR_ONLY: &[&str] = &[
    // VOP1
    "v_cvt_f32_i32",
    "v_cvt_f32_u32",
    "v_cvt_u32_f32",
    "v_cvt_i32_f32",
    "v_cvt_f16_f32",
    "v_cvt_f32_f16",
    "v_cvt_rpi_i32_f32",
    "v_cvt_flr_i32_f32",
    "v_cvt_off_f32_i4",
    "v_cvt_f32_ubyte0",
    "v_cvt_f32_ubyte1",
    "v_cvt_f32_ubyte2",
    "v_cvt_f32_ubyte3",
    "v_fract_f32",
    "v_trunc_f32",
    "v_ceil_f32",
    "v_rndne_f32",
    "v_floor_f32",
    "v_exp_f32",
    "v_log_clamp_f32",
    "v_log_f32",
    "v_rcp_clamp_f32",
    "v_rcp_legacy_f32",
    "v_rcp_iflag_f32",
    "v_rsq_clamp_f32",
    "v_rsq_legacy_f32",
    "v_sqrt_f32",
    "v_sin_f32",
    "v_cos_f32",
    "v_bfrev_b32",
    "v_ffbh_u32",
    "v_ffbl_b32",
    "v_ffbh_i32",
    "v_frexp_exp_i32_f32",
    "v_frexp_mant_f32",
    "v_log_legacy_f32",
    "v_exp_legacy_f32",
    // VOP2
    "v_mac_legacy_f32",
    "v_mul_legacy_f32",
    "v_mul_i32_i24",
    "v_mul_hi_i32_i24",
    "v_mul_u32_u24",
    "v_mul_hi_u32_u24",
    "v_min_legacy_f32",
    "v_max_legacy_f32",
    "v_min_i32",
    "v_max_i32",
    "v_min_u32",
    "v_max_u32",
    "v_lshr_b32",
    "v_lshrrev_b32",
    "v_ashr_i32",
    "v_ashrrev_i32",
    "v_lshl_b32",
    "v_lshlrev_b32",
    "v_bfm_b32",
    "v_bcnt_u32_b32",
    "v_mbcnt_lo_u32_b32",
    "v_mbcnt_hi_u32_b32",
    "v_ldexp_f32",
    "v_cvt_pkaccum_u8_f32",
    "v_cvt_pknorm_i16_f32",
    "v_cvt_pknorm_u16_f32",
    "v_cvt_pkrtz_f16_f32",
    "v_cvt_pk_u16_u32",
    "v_cvt_pk_i16_i32",
    // VOP3 only
    "v_mad_legacy_f32",
    "v_mad_i32_i24",
    "v_mad_u32_u24",
    "v_cubeid_f32",
    "v_cubesc_f32",
    "v_cubetc_f32",
    "v_cubema_f32",
    "v_bfe_u32",
    "v_bfe_i32",
    "v_bfi_b32",
    "v_lerp_u8",
    "v_alignbit_b32",
    "v_alignbyte_b32",
    "v_min3_f32",
    "v_min3_i32",
    "v_min3_u32",
    "v_max3_f32",
    "v_max3_i32",
    "v_max3_u32",
    "v_med3_f32",
    "v_med3_i32",
    "v_med3_u32",
    "v_sad_u8",
    "v_sad_hi_u8",
    "v_sad_u16",
    "v_sad_u32",
    "v_cvt_pk_u8_f32",
    "v_div_fixup_f32",
    "v_mul_lo_u32",
    "v_mul_hi_u32",
    "v_mul_lo_i32",
    "v_mul_hi_i32",
    "v_msad_u8",
];

/// 32-bit scalar ALU operations whose only effects are their SGPR destination and SCC,
/// both given by `scalar_writes` (`widths::alu`). SCC after the branch is not a fact of
/// this proof. Closed set.
const SALU32: &[&str] = &[
    // SOP2
    "s_add_i32",
    "s_sub_i32",
    "s_addc_u32",
    "s_subb_u32",
    "s_min_i32",
    "s_min_u32",
    "s_max_i32",
    "s_max_u32",
    "s_cselect_b32",
    "s_and_b32",
    "s_or_b32",
    "s_xor_b32",
    "s_andn2_b32",
    "s_orn2_b32",
    "s_nand_b32",
    "s_nor_b32",
    "s_xnor_b32",
    "s_lshl_b32",
    "s_lshr_b32",
    "s_ashr_i32",
    "s_bfm_b32",
    "s_bfe_u32",
    "s_bfe_i32",
    "s_absdiff_i32",
    // SOP1
    "s_not_b32",
    "s_brev_b32",
    "s_bcnt0_i32_b32",
    "s_bcnt1_i32_b32",
    "s_ff0_i32_b32",
    "s_ff1_i32_b32",
    "s_flbit_i32_b32",
    "s_flbit_i32",
    "s_sext_i32_i8",
    "s_sext_i32_i16",
    "s_abs_i32",
    // SOPK
    "s_movk_i32",
    "s_cmovk_i32",
    "s_addk_i32",
    "s_mulk_i32",
];

/// Scalar compares whose only effect is SCC (`scalar_writes`: no SGPR for `s_cmpk_*`
/// and SOPC). SCC after the branch is not a fact of this proof. Closed set.
const SCC_ONLY: &[&str] = &[
    "s_cmpk_eq_i32",
    "s_cmpk_lg_i32",
    "s_cmpk_gt_i32",
    "s_cmpk_ge_i32",
    "s_cmpk_lt_i32",
    "s_cmpk_le_i32",
    "s_cmpk_eq_u32",
    "s_cmpk_lg_u32",
    "s_cmpk_gt_u32",
    "s_cmpk_ge_u32",
    "s_cmpk_lt_u32",
    "s_cmpk_le_u32",
    "s_bitcmp0_b32",
    "s_bitcmp1_b32",
    "s_bitcmp0_b64",
    "s_bitcmp1_b64",
];

/// Whether `i` is inside the closed effect model ([`clobbers`]).
fn modelled(i: &Instruction) -> bool {
    let name = i.name();
    if name == "?" {
        return false;
    }
    match i.body {
        Body::Sop1 { .. } => {
            saveexec(name)
                || SALU32.contains(&name)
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
        Body::Sop2 { .. } => {
            SALU32.contains(&name)
                || matches!(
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
                )
        }
        Body::Sopc { .. } => {
            SCC_ONLY.contains(&name)
                || matches!(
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
                )
        }
        Body::Sopk { .. } => SALU32.contains(&name) || SCC_ONLY.contains(&name),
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
                || i.format != Format::Vopc && VGPR_ONLY.contains(&name)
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
    }
}

/// Vector memory reads that a lane of a fully killed quad may run on the host (ADR-019
/// amendment 2026-12-09, "reads of killed quads (W3)"): image sample, load and gather,
/// and buffer and typed-buffer loads. Their only effect is the lane's VGPRs; a host fault
/// in them fails the draw by name. A buffer load with LDS set writes LDS and stays out.
/// Stores, atomics, `image_get_resinfo`/`image_get_lod`, LDS, FLAT and exports are not
/// reads of this kind and keep the EXEC-0 requirement. Closed set.
pub(crate) fn killed_quad_read(i: &Instruction) -> bool {
    let name = i.name();
    match i.body {
        Body::Mimg { .. } if i.format == Format::Mimg => {
            matches!(
                name,
                "image_load"
                    | "image_load_mip"
                    | "image_load_pck"
                    | "image_load_pck_sgn"
                    | "image_load_mip_pck"
                    | "image_load_mip_pck_sgn"
            ) || name.starts_with("image_sample")
                || name.starts_with("image_gather4")
        }
        Body::Buffer { lds, .. } if i.format == Format::Mubuf => {
            !lds && matches!(
                name,
                "buffer_load_format_x"
                    | "buffer_load_format_xy"
                    | "buffer_load_format_xyz"
                    | "buffer_load_format_xyzw"
                    | "buffer_load_ubyte"
                    | "buffer_load_sbyte"
                    | "buffer_load_ushort"
                    | "buffer_load_sshort"
                    | "buffer_load_dword"
                    | "buffer_load_dwordx2"
                    | "buffer_load_dwordx3"
                    | "buffer_load_dwordx4"
            )
        }
        Body::Buffer { .. } if i.format == Format::Mtbuf => matches!(
            name,
            "tbuffer_load_format_x"
                | "tbuffer_load_format_xy"
                | "tbuffer_load_format_xyz"
                | "tbuffer_load_format_xyzw"
        ),
        _ => false,
    }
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
    /// The dead lanes are single lanes ([`outside_exec_stays_out`]), not whole quads: the
    /// WQM of a mask that is 0 in them need not be.
    lanes: bool,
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
            lanes: self.lanes || o.lanes,
        }
    }

    /// One instruction; an error if it may let a dead lane have an effect.
    fn step(&mut self, i: &Instruction) -> Result<(), &'static str> {
        let name = i.name();
        match i.format {
            // A read of a fully killed quad's lane is an accepted gap (ADR-019
            // amendment 2026-12-09); every other access needs EXEC 0 in that lane.
            Format::Exp
            | Format::Mubuf
            | Format::Mtbuf
            | Format::Mimg
            | Format::Ds
            | Format::Flat
                if !self.exec() && !killed_quad_read(i) =>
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
                "s_wqm_b64" => defs[0] = (pair(sdst), self.has(ssrc0) && !self.lanes, false),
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
    check(p, b, mapped, None, None)
}

/// Whether the lanes outside EXEC just before instruction `at` of block `b` (an index
/// into [`Program::instructions`]) stay outside EXEC up to the end of the program on
/// every path (research note `s35-views-undef.md`). Then nothing a lane among them holds
/// at that point is observed: a vector instruction writes and exports only lanes in
/// EXEC, and a lane outside EXEC contributes no VGPR value to any scalar mask (a compare
/// writes 0 there; a VOP3b carry-out bit, whatever the hardware writes for it, is not
/// computed from that lane's VGPRs), so no scalar value, branch, export or memory
/// access depends on such a lane's VGPRs, and the module has no other cross-lane
/// read of a VGPR (`v_readlane_b32` and the like are refused; a derivative over a quad
/// with a member outside EXEC fails the draw by name, `Fault::ImageQuad`).
///
/// The same forward dataflow as [`admit`], with the dead lanes being those outside
/// EXEC at `at` (single lanes, so `s_wqm_b64` ends the fact), but stricter: EXEC must
/// be 0 in them before every instruction reachable from `at`, not only at accesses, so
/// that no dead lane ever runs again. It starts with EXEC and the registers that hold a
/// copy of it on every path from the program's entry ([`copies`]). A call, return, message or
/// cross-lane operation on the way gives false. Loops need no special case: the facts
/// only shrink until they are stable, and each visit of `at` starts the proof again.
pub(crate) fn outside_exec_stays_out(p: &Program, w: &Whole, b: BlockId, at: usize) -> bool {
    let insts = p.instructions(b);
    if at >= insts.len() {
        return false;
    }
    let g = &w.graph;
    let Some(mut same) = w.copies.get(b).cloned().flatten() else {
        return false;
    };
    for (_, i) in &insts[..at] {
        same = copy_step(&same, i);
    }
    let exec = same.iter().copied().find(|c| c >> EXEC & 1 == 1);
    let z = Dead {
        zero: exec.unwrap_or(0) | 1 << EXEC,
        killed: 0,
        kill: None,
        lanes: true,
    };
    let run = |f: &mut Dead, code: &[(usize, Instruction)]| {
        code.iter().all(|(_, i)| {
            f.exec()
                && !matches!(
                    i.name(),
                    "v_readlane_b32" | "v_readfirstlane_b32" | "v_writelane_b32"
                )
                && !(i.format == Format::Ds
                    && (i.name().contains("swizzle") || i.name().contains("permute")))
                && f.step(i).is_ok()
        })
    };
    let ends = |x: BlockId| {
        matches!(
            p.blocks[x].term,
            Terminator::Call { .. } | Terminator::Return { .. }
        )
    };
    let mut f = z;
    if ends(b) || !run(&mut f, &insts[at..]) {
        return false;
    }
    let mut entry: Vec<Option<Dead>> = vec![None; p.blocks.len()];
    let mut work = Vec::new();
    let reach = |entry: &mut Vec<Option<Dead>>, work: &mut Vec<BlockId>, s: BlockId, f: Dead| {
        let n = match entry[s] {
            None => f,
            Some(e) => e.meet(f),
        };
        if entry[s] != Some(n) {
            entry[s] = Some(n);
            work.push(s);
        }
    };
    for &s in &g.succs[b] {
        reach(&mut entry, &mut work, s, f);
    }
    while let Some(x) = work.pop() {
        let Some(mut f) = entry[x] else {
            continue;
        };
        if ends(x) || !run(&mut f, p.instructions(x)) {
            return false;
        }
        for &s in &g.succs[x] {
            reach(&mut entry, &mut work, s, f);
        }
    }
    true
}

/// The program-wide facts [`outside_exec_stays_out`] starts from, computed once per
/// translation: the CFG and the EXEC copies at each block's start ([`copies`]).
pub(crate) struct Whole {
    graph: Graph,
    copies: Vec<Option<Vec<u128>>>,
}

impl Whole {
    pub(crate) fn of(p: &Program) -> Self {
        let graph = Graph::of(p);
        let copies = copies(p, &graph);
        Whole { graph, copies }
    }
}

/// Classes of 64-bit registers (bit: low-half operand code) known to hold the same
/// value, after `i`, given those before it. `s_mov_b64 d, s` puts `d` in the class of `s`;
/// a `*_saveexec_b64` puts its destination in the class of the old EXEC; any other write
/// takes a register out of its class. Sorted, disjoint, each with two members or more.
fn copy_step(same: &[u128], i: &Instruction) -> Vec<u128> {
    let class = |r: u32| {
        same.iter()
            .copied()
            .find(|c| c >> r & 1 == 1)
            .unwrap_or(1 << r)
    };
    let joined = match i.body {
        Body::Sop1 { sdst, ssrc0 } if i.name() == "s_mov_b64" => {
            pair(sdst).zip(pair(ssrc0)).map(|(d, s)| (d, class(s)))
        }
        Body::Sop1 { sdst, .. } if saveexec(i.name()) => pair(sdst).map(|d| (d, class(EXEC))),
        _ => None,
    };
    let gone = clobbers(i);
    let mut out: Vec<u128> = same.iter().map(|c| c & !gone).collect();
    if let Some((d, c)) = joined {
        let c = c & !gone | 1 << d;
        for o in &mut out {
            *o &= !c;
        }
        out.push(c);
    }
    out.retain(|c| c.count_ones() >= 2);
    out.sort_unstable();
    out
}

/// [`copy_step`] at the start of each block on every path from the program's entry
/// (`None`: unreachable).
fn copies(p: &Program, g: &Graph) -> Vec<Option<Vec<u128>>> {
    let mut entry: Vec<Option<Vec<u128>>> = vec![None; p.blocks.len()];
    if p.blocks.is_empty() {
        return entry;
    }
    entry[0] = Some(Vec::new());
    let mut work = vec![0];
    while let Some(x) = work.pop() {
        let Some(mut f) = entry[x].clone() else {
            continue;
        };
        for (_, i) in p.instructions(x) {
            f = copy_step(&f, i);
        }
        for &s in &g.succs[x] {
            let n = match &entry[s] {
                None => f.clone(),
                Some(e) => {
                    let mut m: Vec<u128> = e
                        .iter()
                        .flat_map(|a| f.iter().map(move |b| a & b))
                        .filter(|c| c.count_ones() >= 2)
                        .collect();
                    m.sort_unstable();
                    m
                }
            };
            if entry[s].as_ref() != Some(&n) {
                entry[s] = Some(n);
                work.push(s);
            }
        }
    }
    entry
}

/// The 64-bit register `T` (its low half) whose `T != 0` the per-lane SCC at the end of
/// block `b` tests, when `T` still holds that value at the branch: nothing after the
/// SCC's writer in the block writes either half. On the `T != 0` side, `T` is then not 0
/// in every wave the hardware sends there ([`crate::regs::Flow::wave_nonzero`]). `None`:
/// no such register (the branch keeps its translation; only this fact is missing).
pub(crate) fn tested_at_branch(p: &Program, b: BlockId) -> Option<StateReg> {
    let insts = p.instructions(b);
    let body = &insts[..insts.len().saturating_sub(1)];
    let at = body.iter().rposition(|(_, i)| scalar_writes(i).scc)?;
    let t = tested(&body[at].1)?;
    if body[at + 1..]
        .iter()
        .any(|(_, i)| clobbers(i) >> t & 1 == 1)
    {
        return None;
    }
    match t {
        EXEC => Some(StateReg::Exec(Half::Lo)),
        VCC => Some(StateReg::Vcc(Half::Lo)),
        n if n < 104 => u8::try_from(n).ok().map(StateReg::Sgpr),
        _ => None,
    }
}

/// [`admit`]; with `unproven`, every scalar memory access after the branch without a
/// proof is listed there (dword offsets) instead of ending the check.
fn check(
    p: &Program,
    b: BlockId,
    mapped: &dyn Fn(usize) -> bool,
    mut unproven: Option<&mut Vec<usize>>,
    mut refused_at: Option<&mut Option<usize>>,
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
        lanes: false,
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
    for &(o, ref i) in &body[at + 1..] {
        if let Err(e) = z.step(i) {
            if let Some(r) = refused_at.as_deref_mut() {
                *r = Some(o);
            }
            return Err(e);
        }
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
            if let Err(e) = f.step(i) {
                if let Some(r) = refused_at.as_deref_mut() {
                    *r = Some(o);
                }
                return Err(e);
            }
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
    let _ = check(p, b, mapped, Some(&mut v), None);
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

/// For a per-lane SCC branch at dword `branch` refused with [`OBSERVED`]: the access at
/// which a lane of an empty quad may be in EXEC (`observed_dw=<dword> <name>`), and the
/// instructions after the SCC producer outside the closed effect model, which end every
/// dead-lane fact (`unmodelled=N [<dword> <name>]...`, at most eight). None when
/// `branch` does not end a block or the check does not end with this refusal.
/// Diagnostics only; no instruction bytes.
pub fn observed_access(
    p: &Program,
    branch: usize,
    mapped: &dyn Fn(usize) -> bool,
) -> Option<String> {
    let b = (0..p.blocks.len()).find(|&b| {
        p.instructions(b)
            .last()
            .is_some_and(|(o, i)| *o == branch && i.format == Format::Sopp)
    })?;
    let mut at = None;
    let mut loads = Vec::new();
    if check(p, b, mapped, Some(&mut loads), Some(&mut at)) != Err(OBSERVED) {
        return None;
    }
    let o = at?;
    let k = p.insts.binary_search_by_key(&o, |(x, _)| *x).ok()?;
    let mut text = format!(" observed_dw={o} {}", p.insts[k].1.name());
    // The branch's own block from the SCC producer on, then every block after it.
    let g = Graph::of(p);
    let mut seen = vec![false; p.blocks.len()];
    let mut stack = g.succs[b].clone();
    while let Some(x) = stack.pop() {
        if !std::mem::replace(&mut seen[x], true) {
            stack.extend(g.succs[x].iter().copied());
        }
    }
    let insts = p.instructions(b);
    let from = insts
        .iter()
        .rposition(|(_, i)| scalar_writes(i).scc)
        .unwrap_or(0);
    let mut unmodelled: Vec<(usize, &str)> = insts[from..]
        .iter()
        .chain(
            (0..p.blocks.len())
                .filter(|&x| seen[x])
                .flat_map(|x| p.instructions(x)),
        )
        .filter(|(_, i)| !modelled(i))
        .map(|(o, i)| (*o, i.name()))
        .collect();
    unmodelled.sort_unstable();
    unmodelled.dedup();
    text.push_str(&format!(" unmodelled={}", unmodelled.len()));
    for (o, name) in unmodelled.iter().take(8) {
        text.push_str(&format!(" [{o} {name}]"));
    }
    Some(text)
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
            let _ = check(p, b, &|_| false, Some(&mut unproven), None);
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

    /// The closed lists name real GCN2 opcodes of the right encodings, and none of the
    /// forms with a scalar write, a fault or an M0-indexed register.
    #[test]
    fn closed_effect_lists_are_table_opcodes_without_scalar_writes() {
        use opgpu_gcn::opcodes::{SOP1, SOP2, SOPK, VOP1, VOP2, VOP3, VOP3B};
        let has = |t: &[(u16, &str)], n: &str| t.iter().any(|&(_, x)| x == n);
        let scalar = [
            "v_readlane_b32",
            "v_readfirstlane_b32",
            "v_writelane_b32",
            "v_add_i32",
            "v_sub_i32",
            "v_subrev_i32",
            "v_addc_u32",
            "v_subb_u32",
            "v_subbrev_u32",
            "v_div_scale_f32",
            "v_div_fmas_f32",
            "v_movreld_b32",
            "v_movrels_b32",
            "v_movrelsd_b32",
        ];
        for &n in VGPR_ONLY {
            assert!(has(VOP1, n) || has(VOP2, n) || has(VOP3, n), "{n}");
            assert!(!scalar.contains(&n) && !n.contains("f64") && !n.starts_with("v_cmp"));
            let ops: Vec<u16> = VOP3.iter().filter(|e| e.1 == n).map(|e| e.0).collect();
            assert!(ops.iter().all(|o| !VOP3B.contains(o)), "{n}");
        }
        use opgpu_gcn::opcodes::SOPC;
        for &n in SCC_ONLY {
            assert!(has(SOPK, n) || has(SOPC, n), "{n}");
            assert!(n.starts_with("s_cmpk_") || n.starts_with("s_bitcmp"));
        }
        for &n in SALU32 {
            assert!(has(SOP1, n) || has(SOP2, n) || has(SOPK, n), "{n}");
            assert!(!n.contains("64") && !n.contains("exec") && !n.contains("reg"));
            assert!(!n.starts_with("s_movre") && !n.contains("fork") && !n.contains("pc"));
        }
    }

    /// The accepted killed-quad reads are exactly the image sample/load/gather and the
    /// buffer and typed-buffer loads without LDS; every store, atomic, query, LDS, FLAT
    /// and export opcode keeps the EXEC-0 requirement.
    #[test]
    fn killed_quad_reads_are_exactly_the_accepted_reads() {
        let templates = [
            (Format::Mimg, 0xf080_0f00u32, 0x0000_0302u32), // image_sample
            (Format::Mubuf, 0xe030_1000, 0x8001_0203),      // buffer_load_dword offen
            (Format::Mtbuf, 0xea20_1000, 0x8001_0203),      // tbuffer_load_format_x
            (Format::Ds, 0xd834_0000, 0x0000_0203),         // ds_write_b32
            (Format::Flat, 0xdc30_0000, 0x0200_0003),       // flat_load_dword
            (Format::Exp, 0xf800_180f, 0x0101_0101),        // exp
        ];
        let mut admitted = 0;
        for (format, w0, w1) in templates {
            let base = opgpu_gcn::decode::decode(&[w0, w1]).unwrap();
            assert_eq!(base.format, format);
            for &(op, name) in format.table() {
                let mut i = base;
                i.op = op;
                assert_eq!(i.name(), name);
                let read = name.starts_with("image_sample")
                    || name.starts_with("image_gather4")
                    || name.starts_with("image_load")
                    || name.starts_with("buffer_load_")
                    || name.starts_with("tbuffer_load_");
                assert_eq!(killed_quad_read(&i), read, "{name}");
                admitted += usize::from(read);
                if let Body::Buffer { ref mut lds, .. } = i.body {
                    if format == Format::Mubuf {
                        *lds = true;
                        assert!(!killed_quad_read(&i), "{name} lds");
                    }
                }
            }
        }
        // 6 image loads, 40 samples, 24 gathers (Sea Islands), 12 buffer, 4 typed loads.
        assert_eq!(admitted, 6 + 40 + 24 + 12 + 4);
    }

    /// Decoded VGPR-only operations (both encodings) have no scalar write and keep facts.
    #[test]
    fn vgpr_only_operations_keep_every_fact() {
        for words in [
            &[0x7e00_4f00u32][..],           // v_log_f32 v0, v0
            &[0x7e00_4b00][..],              // v_exp_f32 v0, v0
            &[0x5e00_0300][..],              // v_cvt_pkrtz_f16_f32 v0, v0, v1
            &[0xd34e_0000, 0x0002_0300][..], // v_log_f32_e64 v0, v0
            &[0xd2a2_0000, 0x0406_0300][..], // v_min3_f32 v0, v0, v1, v1
        ] {
            let i = opgpu_gcn::decode::decode(words).unwrap();
            assert!(modelled(&i), "{}", i.name());
            assert_eq!(clobbers(&i), 0, "{}", i.name());
        }
        // An unfamiliar or excluded operation still ends every fact.
        let fmas = opgpu_gcn::decode::decode(&[0xd2de_0000, 0x0406_0300]).unwrap();
        assert_eq!(fmas.name(), "v_div_fmas_f32");
        assert_eq!(clobbers(&fmas), EVEN);
    }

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
                lanes: false,
            };
            d.step(&i).unwrap();
            assert_eq!(
                d,
                Dead {
                    zero: 0,
                    killed: 0,
                    kill: None,
                    lanes: false,
                },
                "{i:?}"
            );
        }
    }

    /// [`outside_exec_stays_out`] at the instruction at dword `at` of `words`, with the
    /// names of the instructions checked against the authored encodings.
    fn stays(words: &[u32], names: &[&str], at: usize) -> bool {
        let p = Program::build(words, opgpu_gcn::cfg::Kind::Shader).unwrap();
        let got: Vec<&str> = p.insts.iter().map(|(_, i)| i.name()).collect();
        assert_eq!(got, names, "{words:x?}");
        let w = Whole::of(&p);
        let b = p
            .blocks
            .iter()
            .position(|b| (b.start..b.end).contains(&at))
            .unwrap();
        let i = p
            .instructions(b)
            .iter()
            .position(|(o, _)| *o == at)
            .unwrap();
        outside_exec_stays_out(&p, &w, b, i)
    }

    const COPY: u32 = 0xbe82_047e; // s_mov_b64 s[2:3], exec
    const WRITE: u32 = 0x7e12_0200; // v_mov_b32 v9, s0
    const END: u32 = 0xbf81_0000; // s_endpgm
    const RESTORE: u32 = 0xbefe_0402; // s_mov_b64 exec, s[2:3]
    const ALL: u32 = 0xbefe_04c1; // s_mov_b64 exec, -1

    /// Review nit 2 of port/s35-views-undef: the write in a loop (admitted while EXEC
    /// never widens, refused when the loop body sets all lanes), a cross-lane read or a
    /// call after the write, a join where only one path keeps the copy of EXEC that is
    /// restored later, and `v_cmpx` narrowing before and after the write.
    #[test]
    fn lanes_outside_exec_stay_out_only_without_widening_cross_lane_reads_or_calls() {
        // s_mov_b32 s8, 3; loop: write; s_sub_u32 s8, s8, 1; s_cmp_lg_u32 s8, 0;
        // s_cbranch_scc1 loop; [s_mov_b64 exec, -1 in the body]; s_endpgm.
        let lp = [
            "s_mov_b32",
            "v_mov_b32",
            "s_sub_u32",
            "s_cmp_lg_u32",
            "s_cbranch_scc1",
        ];
        let mut names = lp.to_vec();
        names.push("s_endpgm");
        assert!(stays(
            &[
                0xbe88_0383,
                WRITE,
                0x8088_8108,
                0xbf07_8008,
                0xbf85_fffc,
                END
            ],
            &names,
            1
        ));
        let mut names = lp[..4].to_vec();
        names.extend(["s_mov_b64", "s_cbranch_scc1", "s_endpgm"]);
        assert!(!stays(
            &[
                0xbe88_0383,
                WRITE,
                0x8088_8108,
                0xbf07_8008,
                ALL,
                0xbf85_fffb,
                END
            ],
            &names,
            1
        ));
        // v_readlane_b32 s4, v1, 0 and ds_swizzle_b32 v5, v1 read other lanes' VGPRs.
        assert!(!stays(
            &[WRITE, 0xd202_0004, 0x0001_0101, END],
            &["v_mov_b32", "v_readlane_b32", "s_endpgm"],
            0
        ));
        assert!(!stays(
            &[WRITE, 0xd8d4_0000, 0x0500_0001, END],
            &["v_mov_b32", "ds_swizzle_b32", "s_endpgm"],
            0
        ));
        // Control: the same programs with the cross-lane operation left out.
        assert!(stays(&[WRITE, END], &["v_mov_b32", "s_endpgm"], 0));
        // s_swappc_b64 s[4:5], s[6:7] after the write: a call.
        let p = Program::build(&[WRITE, 0xbe84_2106, END], opgpu_gcn::cfg::Kind::Shader).unwrap();
        assert!(matches!(p.blocks[0].term, Terminator::Call { .. }), "{:?}", p.blocks[0].term);
        assert!(!outside_exec_stays_out(&p, &Whole::of(&p), 0, 0));
        // Copy of EXEC, s_cmp_eq_u32 s0, 0; s_cbranch_scc1 +1; [s_mov_b64 s[2:3], -1 |
        // s_nop]; join: write; s_mov_b64 exec, s[2:3]; s_endpgm. The restore keeps the
        // lanes out only when the copy holds on both paths to the join.
        let join = |middle: u32, name: &'static str| {
            stays(
                &[COPY, 0xbf06_8000, 0xbf85_0001, middle, WRITE, RESTORE, END],
                &[
                    "s_mov_b64",
                    "s_cmp_eq_u32",
                    "s_cbranch_scc1",
                    name,
                    "v_mov_b32",
                    "s_mov_b64",
                    "s_endpgm",
                ],
                4,
            )
        };
        assert!(join(0xbf80_0000, "s_nop"));
        assert!(!join(0xbe82_04c1, "s_mov_b64"));
        // v_cmpx_gt_f32 vcc, 0, v0 narrows EXEC (and writes 0 in lanes outside it),
        // before and after the write; s_mov_b64 exec, -1 after it is refused.
        let cmpx = 0x7c28_0080;
        assert!(stays(
            &[cmpx, WRITE, END],
            &["v_cmpx_gt_f32", "v_mov_b32", "s_endpgm"],
            1
        ));
        assert!(stays(
            &[WRITE, cmpx, END],
            &["v_mov_b32", "v_cmpx_gt_f32", "s_endpgm"],
            0
        ));
        assert!(!stays(
            &[WRITE, cmpx, ALL, END],
            &["v_mov_b32", "v_cmpx_gt_f32", "s_mov_b64", "s_endpgm"],
            0
        ));
    }
}
