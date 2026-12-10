// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! The PS ANCILLARY input VGPR (`SPI_PS_INPUT_ENA.ANCILLARY_ENA`, S35 ln30,
//! `docs/research/s35-ps-ancillary.md`).
//!
//! GFX7 packs it as render-target array index [26:16], iterated sample number
//! [11:8] and primitive type [1:0] (CIK 3D register reference, SPI_PS_INPUT_ENA;
//! Mesa `ac_nir_lower_intrinsics_to_args.c` unpacks `load_layer_id` from bit 16
//! and `load_sample_id` from bits 8..11). The host can supply only the layer
//! exactly (the fragment `Layer` input of a layered GS copy draw), so the input
//! is admitted only when the program can observe no other bit.
use opgpu_gcn::cfg::Program;
use opgpu_gcn::decode::{Body, Instruction};
use opgpu_gcn::disasm::widths;
use opgpu_gcn::Operand;

/// Whether `program` observes only bits [26:16] of the initial value of `v`.
///
/// Proven only in the shape every program seen extracting the index has (S35
/// ln30, research note): in the entry block, before
/// any EXEC write other than `s_wqm_b64 exec, exec` (so every launch lane runs
/// it), every instruction that touches `v` is `v_bfe_u32 d, v, 16, w` with
/// `w <= 11` (no modifiers), until a full VALU write of `v` replaces the value
/// (that write may be the extract itself). Anything else, including an entry
/// block that ends first, is not proven.
pub(crate) fn ancillary_layer_only(program: &Program, v: u8) -> bool {
    let Some(entry) = program.blocks.first() else {
        return false;
    };
    for (_, i) in &program.insts[entry.insts.clone()] {
        let name = i.name();
        // `s_wqm_b64 exec, exec` only adds lanes: every launch lane still runs the
        // extract and the write that replaces the value.
        let widen = name == "s_wqm_b64"
            && matches!(
                i.body,
                Body::Sop1 {
                    sdst: Operand::ExecLo,
                    ssrc0: Operand::ExecLo
                }
            );
        if !widen && opgpu_gcn::cfg::exec::scalar_writes(i).regs & (3 << 126) != 0
            || name.starts_with("v_cmpx")
            || name.starts_with("v_cmpsx")
        {
            return false;
        }
        if let Some(dst) = layer_extract(i, v) {
            if dst == v {
                return true;
            }
            continue;
        }
        match touches(i, v) {
            Touch::None => {}
            Touch::Replaces => return true,
            Touch::Other => return false,
        }
    }
    false
}

/// `v_bfe_u32 d, v, 16, w` with `1 <= w <= 11` and no modifiers: its destination.
fn layer_extract(i: &Instruction, v: u8) -> Option<u8> {
    match i.body {
        Body::Vop3 {
            vdst: Operand::Vgpr(d),
            sdst: None,
            src: [Operand::Vgpr(a), Operand::Int(16), Operand::Int(w)],
            abs: 0,
            neg: 0,
            clamp: false,
            omod: 0,
        } if i.name() == "v_bfe_u32" && a == v && (1..=11).contains(&w) => Some(d),
        _ => None,
    }
}

enum Touch {
    /// `v` is neither read nor written.
    None,
    /// A VALU instruction writes all of `v` in every active lane and reads no
    /// part of it.
    Replaces,
    /// Any other reference, or one that cannot be classified.
    Other,
}

fn touches(i: &Instruction, v: u8) -> Touch {
    let name = i.name();
    // `v_movrel*` address the VGPR at the named register plus M0 (guide 6.2.4): neither
    // the register read nor the one written is known here.
    if name.starts_with("v_movrel") {
        return Touch::Other;
    }
    let [d, a, b, c] = widths::alu(name);
    let has = |o: Operand, w: u8| matches!(o, Operand::Vgpr(r) if r <= v && v < r.saturating_add(w.max(1)));
    // A memory, export or interpolation instruction whose VGPR fields come near `v`
    // (16 registers cover every address and data span) is not classified.
    let near = |r: u8| r <= v && v - r < 16;
    let (dst, reads) = match i.body {
        Body::Sop1 { .. }
        | Body::Sop2 { .. }
        | Body::Sopc { .. }
        | Body::Sopk { .. }
        | Body::Sopp { .. }
        | Body::Smrd { .. } => return Touch::None,
        Body::Vop1 { vdst, src0 } => (Some((vdst, d)), has(src0, a)),
        Body::Vop2 {
            vdst, src0, vsrc1, ..
        } => (Some((vdst, d)), has(src0, a) || has(vsrc1, b)),
        Body::Vopc { src0, vsrc1 } => (None, has(src0, a) || has(vsrc1, b)),
        // A compare's destination is a scalar mask, never `v`.
        Body::Vop3 { vdst, src, .. } => (
            Some((vdst, d)),
            has(src[0], a) || has(src[1], b) || has(src[2], c),
        ),
        Body::Vintrp { vdst, vsrc, .. } => {
            // `v_interp_p2_f32` accumulates into its destination.
            if vsrc == v || (vdst == v && name == "v_interp_p2_f32") {
                return Touch::Other;
            }
            return if vdst == v {
                Touch::Replaces
            } else {
                Touch::None
            };
        }
        Body::Ds {
            addr,
            data0,
            data1,
            vdst,
            ..
        } => {
            return if [addr, data0, data1, vdst].iter().any(|&r| near(r)) {
                Touch::Other
            } else {
                Touch::None
            };
        }
        Body::Buffer { vaddr, vdata, .. } | Body::Mimg { vaddr, vdata, .. } => {
            return if near(vaddr) || near(vdata) {
                Touch::Other
            } else {
                Touch::None
            };
        }
        Body::Exp { vsrc, .. } => {
            return if vsrc.contains(&v) {
                Touch::Other
            } else {
                Touch::None
            };
        }
        Body::Flat {
            addr, data, vdst, ..
        } => {
            return if [addr, data, vdst].iter().any(|&r| near(r)) {
                Touch::Other
            } else {
                Touch::None
            };
        }
    };
    // `v_mac_*` also reads its destination; lane writes write one lane.
    let reads_dst = name.starts_with("v_mac") || name.contains("lane");
    match dst {
        Some((o, w)) if has(o, w) => {
            if !reads && !reads_dst && o == Operand::Vgpr(v) && w == 1 {
                Touch::Replaces
            } else {
                Touch::Other
            }
        }
        _ if reads => Touch::Other,
        _ => Touch::None,
    }
}

#[cfg(test)]
mod tests {
    use super::ancillary_layer_only;
    use opgpu_gcn::cfg::{Kind, Program};

    // Hand-assembled gfx701 words (llvm-mc -mcpu=gfx701).
    const EXTRACT_V2: [u32; 2] = [0xd290_0002, 0x022d_2102]; // v_bfe_u32 v2, v2, 16, 11
    const EXTRACT_V0: [u32; 2] = [0xd290_0000, 0x022d_2102]; // v_bfe_u32 v0, v2, 16, 11
    const SAMPLE_ID: [u32; 2] = [0xd290_0002, 0x0211_1102]; // v_bfe_u32 v2, v2, 8, 4
    const WIDE: [u32; 2] = [0xd290_0002, 0x0231_2102]; // v_bfe_u32 v2, v2, 16, 12
    const CVT_V2_V0: u32 = 0x7e04_0d00; // v_cvt_f32_u32 v2, v0
    const WQM: u32 = 0xbefe_0a7e; // s_wqm_b64 exec, exec
    const NARROW: u32 = 0x87fe_047e; // s_and_b64 exec, exec, s[4:5]
    const MOV_V4_V2: u32 = 0x7e08_0302; // v_mov_b32 v4, v2
    const MAC_V2: u32 = 0x3e04_0300; // v_mac_f32 v2, v0, v1
    const ADD_V2: u32 = 0x0604_0102; // v_add_f32 v2, v2, v0
    const P1_V2: u32 = 0xc808_0000; // v_interp_p1_f32 v2, v0, attr0.x
    const P2_V2: u32 = 0xc809_0001; // v_interp_p2_f32 v2, v1, attr0.x
    const END: u32 = 0xbf81_0000;
    const M0_2: u32 = 0xbefc_0382; // s_mov_b32 m0, 2
    const MOVRELS_V4_V0: u32 = 0x7e08_8700; // v_movrels_b32 v4, v0 (reads v[0 + M0])
    const MOVRELSD_V4_V0: u32 = 0x7e08_8900; // v_movrelsd_b32 v4, v0
    const MOVRELD_V2_V5: u32 = 0x7e04_8505; // v_movreld_b32 v2, v5 (writes v[2 + M0])

    fn proven(code: &[u32]) -> bool {
        let mut code = code.to_vec();
        code.push(END);
        ancillary_layer_only(&Program::build(&code, Kind::Shader).unwrap(), 2)
    }

    #[test]
    fn the_render_target_index_extract_is_proven() {
        assert!(proven(&EXTRACT_V2));
        assert!(proven(&[WQM, EXTRACT_V2[0], EXTRACT_V2[1]]));
        // Extract into another VGPR, then a full write replaces v2.
        assert!(proven(&[EXTRACT_V0[0], EXTRACT_V0[1], CVT_V2_V0]));
        assert!(proven(&[EXTRACT_V0[0], EXTRACT_V0[1], P1_V2]));
    }

    #[test]
    fn any_other_observation_of_the_word_is_not_proven() {
        // A plain read, the sample number, more than the 11 index bits.
        assert!(!proven(&[MOV_V4_V2]));
        assert!(!proven(&SAMPLE_ID));
        assert!(!proven(&WIDE));
        // The value stays in v2 to the end of the entry block.
        assert!(!proven(&EXTRACT_V0));
        // Writes that also read v2.
        assert!(!proven(&[EXTRACT_V0[0], EXTRACT_V0[1], MAC_V2]));
        assert!(!proven(&[EXTRACT_V0[0], EXTRACT_V0[1], ADD_V2]));
        assert!(!proven(&[EXTRACT_V0[0], EXTRACT_V0[1], P2_V2]));
        // A narrowed EXEC: lanes outside it would keep the raw word.
        assert!(!proven(&[NARROW, EXTRACT_V2[0], EXTRACT_V2[1]]));
        // M0-relative VGPR access (review 1): `v_movrels*` reads v[0 + M0] = v2, and
        // `v_movreld` with base v2 writes v[2 + M0], leaving v2 to a later reader.
        assert!(!proven(&[
            M0_2,
            MOVRELS_V4_V0,
            EXTRACT_V2[0],
            EXTRACT_V2[1]
        ]));
        assert!(!proven(&[
            M0_2,
            MOVRELSD_V4_V0,
            EXTRACT_V2[0],
            EXTRACT_V2[1]
        ]));
        assert!(!proven(&[M0_2, MOVRELD_V2_V5, MOV_V4_V2]));
    }
}
