// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Disassembly in LLVM's AMDGPU assembler syntax, for debugging and for the LLVM corpus.
//!
//! The text is what `llvm-mc -mcpu=gfx701` prints for the same encoding: `_e32`/`_e64`
//! suffixes, register ranges, modifiers and the symbolic `s_waitcnt`, `s_sendmsg`, `hwreg`
//! and buffer-format operands. Register widths are not encoded in GFX7 instructions; they
//! follow from the instruction (rules in [`widths`]). The one width that has no rule is the
//! MIMG address, which GFX7 hardware takes from the instruction and sampler state; it is
//! printed as [`mimg_addr_dwords`] counts it (a convention, not decoded data).

use std::fmt::Write;

use crate::decode::{Body, ExportTarget, Format, Instruction, SmrdOffset};
use crate::operand::{InlineFloat, Operand};

/// LLVM's spelling of an instruction name: the ISA guide's integer compares `LG` and `TRU`
/// are `ne` and `t` in LLVM.
pub fn llvm_name(name: &str) -> String {
    for (from, to) in [("_lg_", "_ne_"), ("_tru_", "_t_")] {
        if (name.starts_with("v_cmp_") || name.starts_with("v_cmpx_"))
            && name.contains(from)
            && (name.ends_with("_i32")
                || name.ends_with("_i64")
                || name.ends_with("_u32")
                || name.ends_with("_u64"))
        {
            return name.replacen(from, to, 1);
        }
    }
    name.to_string()
}

/// Register widths in dwords of an instruction's operands, from its name.
pub mod widths {
    /// Width of a value of type suffix `t` (`f64`, `i32`, `b64`, ...).
    pub fn of_type(t: &str) -> u8 {
        if t.ends_with("64") {
            2
        } else {
            1
        }
    }

    /// The last `_type` of a name (`v_add_f64` -> `f64`).
    pub fn last_type(name: &str) -> &str {
        name.rsplit('_').next().unwrap_or("")
    }

    /// `(dst, src0, src1, src2)` widths of a scalar or vector ALU instruction.
    pub fn alu(name: &str) -> [u8; 4] {
        let t = of_type(last_type(name));
        if let Some(rest) = name.strip_prefix("v_cvt_") {
            // v_cvt_<dst>_<src>
            let mut it = rest.split('_');
            let d = it.next().unwrap_or("");
            let s = it.next().unwrap_or("");
            let w = |x: &str| if x.ends_with("64") { 2 } else { 1 };
            return [w(d), w(s), 1, 1];
        }
        match name {
            "s_bfe_u64" | "s_bfe_i64" | "s_lshl_b64" | "s_lshr_b64" | "s_ashr_i64" => [2, 2, 1, 1],
            "s_bfm_b64" => [2, 1, 1, 1],
            "s_bitset0_b64" | "s_bitset1_b64" => [2, 1, 1, 1],
            "s_bcnt0_i32_b64" | "s_bcnt1_i32_b64" | "s_ff0_i32_b64" | "s_ff1_i32_b64"
            | "s_flbit_i32_b64" | "s_flbit_i32_i64" => [1, 2, 1, 1],
            "s_bitcmp0_b64" | "s_bitcmp1_b64" => [1, 2, 1, 1],
            "s_cbranch_g_fork" => [1, 2, 2, 1],
            "s_cbranch_join" => [1, 1, 1, 1],
            "v_ldexp_f64" | "v_trig_preop_f64" | "v_lshl_b64" | "v_lshr_b64" | "v_ashr_i64" => {
                [2, 2, 1, 1]
            }
            "v_frexp_exp_i32_f64" => [1, 2, 1, 1],
            "v_cmp_class_f64" | "v_cmpx_class_f64" => [2, 2, 1, 1],
            "v_mad_u64_u32" | "v_mad_i64_i32" => [2, 1, 1, 2],
            "v_qsad_pk_u16_u8" | "v_mqsad_pk_u16_u8" => [2, 2, 1, 2],
            "v_mqsad_u32_u8" => [4, 2, 1, 4],
            "v_div_fixup_f64" | "v_div_fmas_f64" | "v_fma_f64" | "v_div_scale_f64" => [2, 2, 2, 2],
            _ if name.starts_with("v_cmp") => [2, t, t, t],
            _ => [t, t, t, t],
        }
    }

    /// Data dwords of a memory instruction from its name (`dwordx4`, `format_xyz`, `_x2`,
    /// `b64`, `b96`, `b128`).
    pub fn mem_data(name: &str) -> u8 {
        let n = name;
        if n.contains("dwordx16") {
            16
        } else if n.contains("dwordx8") {
            8
        } else if n.contains("dwordx4") || n.ends_with("format_xyzw") || n.ends_with("b128") {
            4
        } else if n.contains("dwordx3") || n.ends_with("format_xyz") || n.ends_with("b96") {
            3
        } else if n.contains("dwordx2")
            || n.ends_with("format_xy")
            || n.ends_with("_x2")
            || n.ends_with("64")
            || n.contains("_b64")
        {
            2
        } else {
            1
        }
    }
}

/// Address dwords printed for a MIMG instruction (see the module docs): two coordinates,
/// plus one for an array slice (`DA`), the mip level of `*_mip`, `_o`, `_b`, `_c`, `_l`,
/// `_cl`, four for `_d`/`_cd` derivatives; `image_get_resinfo` takes the mip level only.
pub fn mimg_addr_dwords(name: &str, da: bool) -> u8 {
    if name == "image_get_resinfo" {
        return 1;
    }
    let mut n = 2 + u8::from(da);
    let parts: Vec<&str> = name.split('_').skip(1).collect();
    for p in &parts[1..] {
        n += match *p {
            "mip" => 1,
            "o" | "b" | "c" | "l" | "cl" => 1,
            "d" | "cd" => 4,
            _ => 0,
        };
    }
    n
}

fn sreg(n: u8, w: u8) -> String {
    if w == 1 {
        format!("s{n}")
    } else {
        format!("s[{}:{}]", n, u16::from(n) + u16::from(w) - 1)
    }
}

fn vreg(n: u8, w: u8) -> String {
    if w == 1 {
        format!("v{n}")
    } else {
        format!("v[{}:{}]", n, u16::from(n) + u16::from(w) - 1)
    }
}

fn float(f: InlineFloat) -> &'static str {
    match f {
        InlineFloat::Half => "0.5",
        InlineFloat::NegHalf => "-0.5",
        InlineFloat::One => "1.0",
        InlineFloat::NegOne => "-1.0",
        InlineFloat::Two => "2.0",
        InlineFloat::NegTwo => "-2.0",
        InlineFloat::Four => "4.0",
        InlineFloat::NegFour => "-4.0",
    }
}

/// An operand of width `w` dwords.
pub fn operand(o: Operand, w: u8) -> String {
    let pair = w == 2;
    match o {
        Operand::Sgpr(n) => sreg(n, w),
        Operand::Vgpr(n) => vreg(n, w),
        Operand::VccLo if pair => "vcc".into(),
        Operand::VccLo => "vcc_lo".into(),
        Operand::VccHi => "vcc_hi".into(),
        Operand::FlatScratchLo if pair => "flat_scratch".into(),
        Operand::FlatScratchLo => "flat_scratch_lo".into(),
        Operand::FlatScratchHi => "flat_scratch_hi".into(),
        Operand::TbaLo if pair => "tba".into(),
        Operand::TbaLo => "tba_lo".into(),
        Operand::TbaHi => "tba_hi".into(),
        Operand::TmaLo if pair => "tma".into(),
        Operand::TmaLo => "tma_lo".into(),
        Operand::TmaHi => "tma_hi".into(),
        Operand::Ttmp(n) if w > 1 => format!("ttmp[{}:{}]", n, n + w - 1),
        Operand::Ttmp(n) => format!("ttmp{n}"),
        Operand::M0 => "m0".into(),
        Operand::ExecLo if pair => "exec".into(),
        Operand::ExecLo => "exec_lo".into(),
        Operand::ExecHi => "exec_hi".into(),
        Operand::Int(i) => i.to_string(),
        Operand::Float(f) => float(f).into(),
        Operand::Vccz => "src_vccz".into(),
        Operand::Execz => "src_execz".into(),
        Operand::Scc => "src_scc".into(),
        Operand::LdsDirect => "src_lds_direct".into(),
        Operand::Literal(v) => format!("{v:#x}"),
    }
}

fn hex16(v: u16) -> String {
    format!("{v:#x}")
}

/// A 16-bit immediate as LLVM prints it: decimal up to 64 (the inline-constant range),
/// hex above.
fn imm16(v: u16) -> String {
    if v <= 64 {
        v.to_string()
    } else {
        hex16(v)
    }
}

/// `s_waitcnt` as LLVM prints it: each counter that is not at its maximum (vmcnt 15,
/// expcnt 7, lgkmcnt 15 on GFX7); bits outside the three fields are ignored, as the hardware
/// does.
fn waitcnt(simm: u16) -> String {
    let vm = simm & 0xF;
    let exp = (simm >> 4) & 0x7;
    let lgkm = (simm >> 8) & 0xF;
    let mut parts = Vec::new();
    if vm != 0xF {
        parts.push(format!("vmcnt({vm})"));
    }
    if exp != 0x7 {
        parts.push(format!("expcnt({exp})"));
    }
    if lgkm != 0xF {
        parts.push(format!("lgkmcnt({lgkm})"));
    }
    if parts.is_empty() {
        return format!("vmcnt({vm}) expcnt({exp}) lgkmcnt({lgkm})");
    }
    parts.join(" ")
}

/// `s_sendmsg` as LLVM prints it: `sendmsg(id, op, stream)` with names where the message
/// defines them, or the raw immediate when bits above [9:0] are set.
fn sendmsg(simm: u16) -> String {
    if simm & !0x3FF != 0 {
        return simm.to_string();
    }
    let msg = simm & 0xF;
    let op = (simm >> 4) & 0x7;
    let stream = (simm >> 8) & 0x3;
    match msg {
        1 if op == 0 && stream == 0 => "sendmsg(MSG_INTERRUPT)".into(),
        2 | 3 if op <= 3 && !(msg == 2 && op == 0) => {
            let m = if msg == 2 { "MSG_GS" } else { "MSG_GS_DONE" };
            let o = ["GS_OP_NOP", "GS_OP_CUT", "GS_OP_EMIT", "GS_OP_EMIT_CUT"][op as usize];
            if op == 0 && stream == 0 {
                format!("sendmsg({m}, {o})")
            } else {
                format!("sendmsg({m}, {o}, {stream})")
            }
        }
        15 if stream == 0 && (1..=4).contains(&op) => {
            let o = [
                "",
                "SYSMSG_OP_ECC_ERR_INTERRUPT",
                "SYSMSG_OP_REG_RD",
                "SYSMSG_OP_HOST_TRAP_ACK",
                "SYSMSG_OP_TTRACE_PC",
            ][op as usize];
            format!("sendmsg(MSG_SYSMSG, {o})")
        }
        _ => format!("sendmsg({msg}, {op}, {stream})"),
    }
}

fn hwreg(simm: u16) -> String {
    let id = simm & 0x3F;
    let off = (simm >> 6) & 0x1F;
    let size = ((simm >> 11) & 0x1F) + 1;
    let name = match id {
        1 => "HW_REG_MODE",
        2 => "HW_REG_STATUS",
        3 => "HW_REG_TRAPSTS",
        4 => "HW_REG_HW_ID",
        5 => "HW_REG_GPR_ALLOC",
        6 => "HW_REG_LDS_ALLOC",
        7 => "HW_REG_IB_STS",
        _ => "",
    };
    let id = if name.is_empty() {
        id.to_string()
    } else {
        name.to_string()
    };
    if off == 0 && size == 32 {
        format!("hwreg({id})")
    } else {
        format!("hwreg({id}, {off}, {size})")
    }
}

const DATA_FMT: [&str; 16] = [
    "BUF_DATA_FORMAT_INVALID",
    "BUF_DATA_FORMAT_8",
    "BUF_DATA_FORMAT_16",
    "BUF_DATA_FORMAT_8_8",
    "BUF_DATA_FORMAT_32",
    "BUF_DATA_FORMAT_16_16",
    "BUF_DATA_FORMAT_10_11_11",
    "BUF_DATA_FORMAT_11_11_10",
    "BUF_DATA_FORMAT_10_10_10_2",
    "BUF_DATA_FORMAT_2_10_10_10",
    "BUF_DATA_FORMAT_8_8_8_8",
    "BUF_DATA_FORMAT_32_32",
    "BUF_DATA_FORMAT_16_16_16_16",
    "BUF_DATA_FORMAT_32_32_32",
    "BUF_DATA_FORMAT_32_32_32_32",
    "BUF_DATA_FORMAT_RESERVED_15",
];

const NUM_FMT: [&str; 8] = [
    "BUF_NUM_FORMAT_UNORM",
    "BUF_NUM_FORMAT_SNORM",
    "BUF_NUM_FORMAT_USCALED",
    "BUF_NUM_FORMAT_SSCALED",
    "BUF_NUM_FORMAT_UINT",
    "BUF_NUM_FORMAT_SINT",
    "BUF_NUM_FORMAT_SNORM_OGL",
    "BUF_NUM_FORMAT_FLOAT",
];

fn mod_src(text: String, abs: bool, neg: bool) -> String {
    match (neg, abs) {
        (false, false) => text,
        (true, false) => format!("-{text}"),
        (false, true) => format!("|{text}|"),
        (true, true) => format!("-|{text}|"),
    }
}

/// VOP3 instructions that print without `_e64` (the VOP3-only opcodes 320..=383).
fn vop3_suffix(op: u16) -> &'static str {
    if (320..384).contains(&op) {
        ""
    } else {
        "_e64"
    }
}

/// Vector instructions with no operands; LLVM prints them without a suffix in either encoding.
const NO_OPERANDS: &[&str] = &["v_nop", "v_clrexcp"];

/// VOP2/VOP1/VOPC instructions with no VOP3 form print without `_e32`.
fn e32_suffix(name: &str) -> &'static str {
    match name {
        "v_readlane_b32"
        | "v_writelane_b32"
        | "v_madmk_f32"
        | "v_madak_f32"
        | "v_readfirstlane_b32"
        | "v_nop" => "",
        _ => "_e32",
    }
}

/// Source count of a VOP2/VOP3 instruction (VOP3 encodes three source fields always).
fn vop_sources(name: &str, format: Format, op: u16) -> usize {
    match format {
        Format::Vop1 => 1,
        Format::Vopc => 2,
        Format::Vop3 if op < 256 => 2,
        Format::Vop3 if op >= 384 => {
            if name == "v_nop" {
                0
            } else {
                1
            }
        }
        Format::Vop3 if op < 320 => match name {
            "v_cndmask_b32" | "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32" => 3,
            _ => 2,
        },
        _ => {
            if name.starts_with("v_mad")
                || name.starts_with("v_fma")
                || name.starts_with("v_bfe")
                || name.starts_with("v_bfi")
                || name.starts_with("v_lerp")
                || name.starts_with("v_alignbit")
                || name.starts_with("v_alignbyte")
                || name.starts_with("v_min3")
                || name.starts_with("v_max3")
                || name.starts_with("v_med3")
                || name.starts_with("v_sad")
                || name.starts_with("v_cube")
                || name.starts_with("v_div_fixup")
                || name.starts_with("v_div_fmas")
                || name.starts_with("v_div_scale")
                || name.starts_with("v_msad")
                || name.starts_with("v_qsad")
                || name.starts_with("v_mqsad")
                || name == "v_cvt_pk_u8_f32"
                || name == "v_mullit_f32"
            {
                3
            } else {
                2
            }
        }
    }
}

/// The instruction in LLVM syntax.
pub fn disasm(i: &Instruction) -> String {
    let name = llvm_name(i.name());
    let mut s = String::new();
    match i.body {
        Body::Sop2 { sdst, ssrc0, ssrc1 } => {
            let [d, a, b, _] = widths::alu(&name);
            if name == "s_cbranch_g_fork" {
                let _ = write!(s, "{name} {}, {}", operand(ssrc0, a), operand(ssrc1, b));
            } else {
                let _ = write!(
                    s,
                    "{name} {}, {}, {}",
                    operand(sdst, d),
                    operand(ssrc0, a),
                    operand(ssrc1, b)
                );
            }
        }
        Body::Sopk {
            sdst,
            simm16,
            imm32,
        } => {
            let _ = match name.as_str() {
                "s_getreg_b32" => write!(s, "{name} {}, {}", operand(sdst, 1), hwreg(simm16)),
                "s_setreg_b32" => write!(s, "{name} {}, {}", hwreg(simm16), operand(sdst, 1)),
                "s_setreg_imm32_b32" => {
                    write!(s, "{name} {}, {:#x}", hwreg(simm16), imm32.unwrap_or(0))
                }
                "s_cbranch_i_fork" => write!(s, "{name} {}, {simm16}", operand(sdst, 2)),
                _ => write!(s, "{name} {}, {}", operand(sdst, 1), hex16(simm16)),
            };
        }
        Body::Sop1 { sdst, ssrc0 } => {
            let [d, a, _, _] = widths::alu(&name);
            let _ = match name.as_str() {
                "s_getpc_b64" => write!(s, "{name} {}", operand(sdst, 2)),
                "s_setpc_b64" | "s_rfe_b64" => write!(s, "{name} {}", operand(ssrc0, 2)),
                "s_cbranch_join" => write!(s, "{name} {}", operand(ssrc0, 1)),
                _ => write!(s, "{name} {}, {}", operand(sdst, d), operand(ssrc0, a)),
            };
        }
        Body::Sopc { ssrc0, ssrc1 } => {
            let [_, a, b, _] = widths::alu(&name);
            if name == "s_setvskip" {
                let _ = write!(s, "{name} {}, {}", operand(ssrc0, 1), operand(ssrc1, 1));
            } else {
                let _ = write!(s, "{name} {}, {}", operand(ssrc0, a), operand(ssrc1, b));
            }
        }
        Body::Sopp { simm16 } => {
            let _ = match name.as_str() {
                "s_endpgm" | "s_barrier" | "s_icache_inv" | "s_ttracedata" if simm16 == 0 => {
                    write!(s, "{name}")
                }
                "s_waitcnt" => write!(s, "{name} {}", waitcnt(simm16)),
                "s_endpgm" => write!(s, "{name} {simm16}"),
                "s_sendmsg" | "s_sendmsghalt" => write!(s, "{name} {}", sendmsg(simm16)),
                _ if name.starts_with("s_branch") || name.starts_with("s_cbranch") => {
                    write!(s, "{name} {}", simm16 as i16)
                }
                _ => write!(s, "{name} {}", imm16(simm16)),
            };
        }
        Body::Smrd {
            sdst,
            sbase,
            offset,
        } => {
            let d = widths::mem_data(&name);
            let b = if name.starts_with("s_buffer") { 4 } else { 2 };
            let off = match offset {
                SmrdOffset::Imm(v) => format!("{v:#x}"),
                SmrdOffset::Sgpr(o) => operand(o, 1),
                SmrdOffset::Literal(v) => format!("{v:#x}"),
            };
            let _ = match name.as_str() {
                "s_memtime" => write!(s, "{name} {}", operand(sdst, 2)),
                "s_dcache_inv" | "s_dcache_inv_vol" => write!(s, "{name}"),
                _ => write!(s, "{name} {}, {}, {off}", operand(sdst, d), sreg(sbase, b)),
            };
        }
        Body::Vop2 {
            vdst,
            src0,
            vsrc1,
            k,
        } => {
            let [d, a, b, _] = widths::alu(&name);
            let sfx = e32_suffix(&name);
            let n = format!("{name}{sfx}");
            let _ = match name.as_str() {
                "v_madmk_f32" => write!(
                    s,
                    "{n} {}, {}, {:#x}, {}",
                    operand(vdst, 1),
                    operand(src0, 1),
                    k.unwrap_or(0),
                    operand(vsrc1, 1)
                ),
                "v_madak_f32" => write!(
                    s,
                    "{n} {}, {}, {}, {:#x}",
                    operand(vdst, 1),
                    operand(src0, 1),
                    operand(vsrc1, 1),
                    k.unwrap_or(0)
                ),
                "v_add_i32" | "v_sub_i32" | "v_subrev_i32" => write!(
                    s,
                    "{n} {}, vcc, {}, {}",
                    operand(vdst, d),
                    operand(src0, a),
                    operand(vsrc1, b)
                ),
                "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32" => write!(
                    s,
                    "{n} {}, vcc, {}, {}, vcc",
                    operand(vdst, d),
                    operand(src0, a),
                    operand(vsrc1, b)
                ),
                "v_cndmask_b32" => write!(
                    s,
                    "{n} {}, {}, {}, vcc",
                    operand(vdst, d),
                    operand(src0, a),
                    operand(vsrc1, b)
                ),
                _ => write!(
                    s,
                    "{n} {}, {}, {}",
                    operand(vdst, d),
                    operand(src0, a),
                    operand(vsrc1, b)
                ),
            };
        }
        Body::Vop1 { .. } | Body::Vop3 { .. } if NO_OPERANDS.contains(&name.as_str()) => {
            s.push_str(&name);
        }
        Body::Vop1 { vdst, src0 } => {
            let [d, a, _, _] = widths::alu(&name);
            let n = format!("{name}{}", e32_suffix(&name));
            let _ = { write!(s, "{n} {}, {}", operand(vdst, d), operand(src0, a)) };
        }
        Body::Vopc { src0, vsrc1 } => {
            let [_, a, b, _] = widths::alu(&name);
            let _ = write!(
                s,
                "{name}_e32 vcc, {}, {}",
                operand(src0, a),
                operand(vsrc1, b)
            );
        }
        Body::Vop3 {
            vdst,
            sdst,
            src,
            abs,
            neg,
            clamp,
            omod,
        } => {
            let w = widths::alu(&name);
            let n = format!("{name}{}", vop3_suffix(i.op));
            let count = vop_sources(&name, Format::Vop3, i.op);
            let mut ops = Vec::new();
            ops.push(operand(vdst, w[0]));
            if let Some(sd) = sdst {
                ops.push(operand(sd, 2));
            }
            for (k, &o) in src.iter().enumerate().take(count) {
                let mut width = w[k + 1];
                if (name == "v_cndmask_b32"
                    || name.starts_with("v_addc")
                    || name.starts_with("v_subb"))
                    && k == 2
                {
                    width = 2;
                }
                ops.push(mod_src(
                    operand(o, width),
                    abs >> k & 1 != 0,
                    neg >> k & 1 != 0,
                ));
            }
            let _ = write!(s, "{n}");
            if !ops.is_empty() {
                let _ = write!(s, " {}", ops.join(", "));
            }
            if clamp {
                s.push_str(" clamp");
            }
            match omod {
                1 => s.push_str(" mul:2"),
                2 => s.push_str(" mul:4"),
                3 => s.push_str(" div:2"),
                _ => {}
            }
        }
        Body::Vintrp {
            vdst,
            vsrc,
            attr,
            chan,
        } => {
            let c = ["x", "y", "z", "w"][usize::from(chan)];
            let src = if name == "v_interp_mov_f32" {
                ["p10", "p20", "p0", "p?"][usize::from(vsrc & 3)].to_string()
            } else {
                vreg(vsrc, 1)
            };
            let _ = write!(s, "{name} {}, {src}, attr{attr}.{c}", vreg(vdst, 1));
        }
        Body::Ds { .. } => disasm_ds(&mut s, &name, &i.body),
        Body::Buffer {
            offset,
            offen,
            idxen,
            glc,
            addr64,
            lds,
            dfmt,
            nfmt,
            vaddr,
            vdata,
            srsrc,
            slc,
            tfe,
            soffset,
        } => {
            let mut d = widths::mem_data(&name);
            if name.contains("cmpswap") {
                d *= 2;
            }
            d += u8::from(tfe);
            let va = match (offen, idxen, addr64) {
                (false, false, false) => "off".to_string(),
                (true, true, _) | (_, _, true) => vreg(vaddr, 2),
                _ => vreg(vaddr, 1),
            };
            if name.starts_with("buffer_wbinvl1") {
                return name;
            }
            let _ = write!(
                s,
                "{name} {}, {va}, {}, {}",
                vreg(vdata, d),
                sreg(srsrc, 4),
                operand(soffset, 1)
            );
            // LLVM leaves out its default format (BUF_DATA_FORMAT_8, BUF_NUM_FORMAT_UNORM).
            if i.format == Format::Mtbuf && (dfmt, nfmt) != (1, 0) {
                let mut parts = Vec::new();
                if dfmt != 1 {
                    parts.push(DATA_FMT[usize::from(dfmt)]);
                }
                if nfmt != 0 {
                    parts.push(NUM_FMT[usize::from(nfmt)]);
                }
                let _ = write!(s, " format:[{}]", parts.join(","));
            }
            if idxen {
                s.push_str(" idxen");
            }
            if offen {
                s.push_str(" offen");
            }
            if addr64 {
                s.push_str(" addr64");
            }
            if offset != 0 {
                let _ = write!(s, " offset:{offset}");
            }
            if glc {
                s.push_str(" glc");
            }
            if slc {
                s.push_str(" slc");
            }
            if lds {
                s.push_str(" lds");
            }
            if tfe {
                s.push_str(" tfe");
            }
        }
        Body::Mimg {
            dmask,
            unorm,
            glc,
            da,
            r128,
            tfe,
            lwe,
            slc,
            vaddr,
            vdata,
            srsrc,
            ssamp,
        } => {
            let mut d = if name.starts_with("image_gather4") {
                4
            } else {
                dmask.count_ones().max(1) as u8
            };
            d += u8::from(tfe);
            let a = mimg_addr_dwords(&name, da);
            let sampled = name.starts_with("image_sample")
                || name.starts_with("image_gather4")
                || name == "image_get_lod";
            let _ = write!(
                s,
                "{name} {}, {}, {}",
                vreg(vdata, d),
                vreg(vaddr, a),
                sreg(srsrc, if r128 { 4 } else { 8 })
            );
            if sampled {
                let _ = write!(s, ", {}", sreg(ssamp, 4));
            }
            let _ = write!(s, " dmask:{dmask:#x}");
            for (on, flag) in [
                (unorm, "unorm"),
                (glc, "glc"),
                (slc, "slc"),
                (r128, "r128"),
                (da, "da"),
                (lwe, "lwe"),
                (tfe, "tfe"),
            ] {
                if on {
                    let _ = write!(s, " {flag}");
                }
            }
        }
        Body::Exp {
            en,
            target,
            compr,
            done,
            vm,
            vsrc,
        } => {
            let t = match target {
                ExportTarget::Mrt(n) => format!("mrt{n}"),
                ExportTarget::MrtZ => "mrtz".into(),
                ExportTarget::Null => "null".into(),
                ExportTarget::Pos(n) => format!("pos{n}"),
                ExportTarget::Param(n) => format!("param{n}"),
            };
            let srcs: Vec<String> = if compr {
                let lo = if en & 3 != 0 {
                    vreg(vsrc[0], 1)
                } else {
                    "off".into()
                };
                let hi = if en & 0xC != 0 {
                    vreg(vsrc[1], 1)
                } else {
                    "off".into()
                };
                vec![lo.clone(), lo, hi.clone(), hi]
            } else {
                (0..4)
                    .map(|k| {
                        if en >> k & 1 != 0 {
                            vreg(vsrc[k], 1)
                        } else {
                            "off".into()
                        }
                    })
                    .collect()
            };
            let _ = write!(s, "exp {t} {}", srcs.join(", "));
            if compr {
                s.push_str(" compr");
            }
            if done {
                s.push_str(" done");
            }
            if vm {
                s.push_str(" vm");
            }
        }
        Body::Flat {
            glc,
            slc,
            addr,
            data,
            tfe,
            vdst,
        } => {
            let mut d = widths::mem_data(&name);
            let store = name.starts_with("flat_store");
            let atomic = name.starts_with("flat_atomic");
            let data_w = if name.contains("cmpswap") { d * 2 } else { d };
            d += u8::from(tfe);
            let _ = if store || (atomic && !glc) {
                write!(s, "{name} {}, {}", vreg(addr, 2), vreg(data, data_w))
            } else if atomic {
                write!(
                    s,
                    "{name} {}, {}, {}",
                    vreg(vdst, d),
                    vreg(addr, 2),
                    vreg(data, data_w)
                )
            } else {
                write!(s, "{name} {}, {}", vreg(vdst, d), vreg(addr, 2))
            };
            if glc {
                s.push_str(" glc");
            }
            if slc {
                s.push_str(" slc");
            }
            if tfe {
                s.push_str(" tfe");
            }
        }
    }
    s
}

/// `ds_swizzle_b32`'s offset in LLVM's `swizzle(...)` form: bit 15 set selects QUAD_PERM
/// (four 2-bit lane selects), clear selects BITMASK_PERM with AND/OR/XOR masks in bits
/// [4:0], [9:5], [14:10]; LLVM names the SWAP, REVERSE and BROADCAST special cases.
fn swizzle(off: u16) -> String {
    if off & 0x8000 != 0 {
        if off & 0x7F00 != 0 {
            return off.to_string();
        }
        let l: Vec<String> = (0..4).map(|i| ((off >> (2 * i)) & 3).to_string()).collect();
        return format!("swizzle(QUAD_PERM,{})", l.join(","));
    }
    let and = off & 0x1F;
    let or = (off >> 5) & 0x1F;
    let xor = (off >> 10) & 0x1F;
    if and == 0x1F && or == 0 && xor.count_ones() == 1 {
        return format!("swizzle(SWAP,{xor})");
    }
    if and == 0x1F && or == 0 && xor > 0 && (xor + 1).is_power_of_two() {
        return format!("swizzle(REVERSE,{})", xor + 1);
    }
    // A bit with both AND and OR set, or XOR without AND, has no BITMASK_PERM letter; print
    // the raw offset (LLVM prints "00000" here, which reassembles to offset 0).
    if and & or != 0 || xor & !and != 0 {
        return off.to_string();
    }
    let group = 0x1F - and + 1;
    if group > 1 && group.is_power_of_two() && or < group && xor == 0 {
        return format!("swizzle(BROADCAST,{group},{or})");
    }
    let s: String = (0..5)
        .rev()
        .map(|b| match (and >> b & 1, or >> b & 1, xor >> b & 1) {
            (0, 0, _) => '0',
            (0, 1, _) => '1',
            (1, _, 0) => 'p',
            (1, _, 1) => 'i',
            _ => '?',
        })
        .collect();
    format!("swizzle(BITMASK_PERM,\"{s}\")")
}

fn disasm_ds(s: &mut String, name: &str, body: &Body) {
    let Body::Ds {
        offset0,
        offset1,
        gds,
        addr,
        data0,
        data1,
        vdst,
    } = *body
    else {
        return;
    };
    let w = widths::mem_data(name);
    let two = name.contains("2st64")
        || name.contains("write2")
        || name.contains("read2")
        || name.contains("wrxchg2");
    let src2 = name.contains("_src2_");
    let rtn = name.contains("_rtn")
        || name.starts_with("ds_read")
        || name.starts_with("ds_swizzle")
        || matches!(name, "ds_consume" | "ds_append" | "ds_ordered_count")
        || name.starts_with("ds_wrxchg");
    let two_data =
        two || name.contains("cmpst") || name.contains("mskor") || name.contains("ds_wrap");
    let no_addr = matches!(
        name,
        "ds_consume"
            | "ds_append"
            | "ds_gws_sema_v"
            | "ds_gws_sema_p"
            | "ds_gws_sema_release_all"
            | "ds_nop"
    );
    let no_data = src2
        || no_addr
        || name.starts_with("ds_read")
        || name.starts_with("ds_swizzle")
        || name.starts_with("ds_gws")
        || name == "ds_ordered_count";
    let mut ops = Vec::new();
    if rtn {
        ops.push(vreg(vdst, if two { w * 2 } else { w }));
    }
    if !no_addr {
        ops.push(vreg(addr, 1));
    }
    if !no_data {
        ops.push(vreg(data0, w));
        if two_data {
            ops.push(vreg(data1, w));
        }
    }
    let _ = write!(s, "{name}");
    if !ops.is_empty() {
        let _ = write!(s, " {}", ops.join(", "));
    }
    if two {
        if offset0 != 0 {
            let _ = write!(s, " offset0:{offset0}");
        }
        if offset1 != 0 {
            let _ = write!(s, " offset1:{offset1}");
        }
    } else {
        let off = u16::from(offset1) << 8 | u16::from(offset0);
        if name == "ds_swizzle_b32" && off != 0 {
            let _ = write!(s, " offset:{}", swizzle(off));
        } else if off != 0 {
            let _ = write!(s, " offset:{off}");
        }
    }
    if gds {
        s.push_str(" gds");
    }
}
