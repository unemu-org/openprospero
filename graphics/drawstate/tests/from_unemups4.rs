// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Tests carried over from unemups4 (commit 6774735): `crates/gnm/src/derive.rs`,
//! `state.rs` (shader-stage derivation) and `pm4/opcodes.rs` (register pins), rewritten
//! against [`DrawState`]. The register values are the ones unemups4 used, several of them
//! measured on the console (Little Nightmares `DB_*`, Celeste pitches).
//!
//! Not carried over: tests of the host mapping (Vulkan formats, pipeline keys, the
//! videoout/offscreen render-target split, sampled-extent heuristics, HLE embedded shader
//! binds). Those belong to the backend and the HLE layer, not to register decoding.

use opgpu_drawstate::regs::reg;
use opgpu_drawstate::state::{derive, DrawKind, DrawPacket, PacketState, Stage, StagesEn};
use opgpu_drawstate::{catalog, DrawState, Missing};
use opgpu_pm4::ShadowRegs;

fn f(v: f32) -> u32 {
    v.to_bits()
}

/// Every register a plain VS+PS draw into one 1920x1080 target needs.
fn complete() -> ShadowRegs {
    let mut r = ShadowRegs::new();
    let mut w = |i: u32, v: u32| {
        r.write(i, [v]).unwrap();
    };
    w(reg::VGT_SHADER_STAGES_EN, 0);
    w(reg::VGT_PRIMITIVE_TYPE, 4);
    for (lo, hi, r1, r2) in [
        (
            reg::SPI_SHADER_PGM_LO_VS,
            reg::SPI_SHADER_PGM_HI_VS,
            reg::SPI_SHADER_PGM_RSRC1_VS,
            reg::SPI_SHADER_PGM_RSRC2_VS,
        ),
        (
            reg::SPI_SHADER_PGM_LO_PS,
            reg::SPI_SHADER_PGM_HI_PS,
            reg::SPI_SHADER_PGM_RSRC1_PS,
            reg::SPI_SHADER_PGM_RSRC2_PS,
        ),
    ] {
        w(lo, 0x0200_0000);
        w(hi, 0);
        w(r1, 0);
        w(r2, 0);
    }
    for (i, v) in [
        (reg::PA_CL_VPORT_XSCALE, f(960.0)),
        (reg::PA_CL_VPORT_XOFFSET, f(960.0)),
        (reg::PA_CL_VPORT_YSCALE, f(540.0)),
        (reg::PA_CL_VPORT_YOFFSET, f(540.0)),
        (reg::PA_CL_VPORT_ZSCALE, f(1.0)),
        (reg::PA_CL_VPORT_ZOFFSET, f(0.0)),
        (reg::PA_CL_VTE_CNTL, 0x43F),
        (reg::PA_CL_CLIP_CNTL, 1 << 19),
        (reg::PA_SC_VPORT_ZMIN_0, f(0.0)),
        (reg::PA_SC_VPORT_ZMAX_0, f(1.0)),
        (reg::PA_SC_MODE_CNTL_0, 0),
        (reg::PA_SC_MODE_CNTL_1, 0),
        (reg::PA_SC_AA_CONFIG, 0),
        (reg::PA_SC_SCREEN_SCISSOR_TL, 0),
        (reg::PA_SC_SCREEN_SCISSOR_BR, 1920 | 1080 << 16),
        (reg::PA_SC_WINDOW_OFFSET, 0),
        (reg::PA_SC_WINDOW_SCISSOR_TL, 1 << 31),
        (reg::PA_SC_WINDOW_SCISSOR_BR, 0x4000_4000),
        (reg::PA_SC_GENERIC_SCISSOR_TL, 1 << 31),
        (reg::PA_SC_GENERIC_SCISSOR_BR, 0x4000_4000),
        (reg::PA_SU_SC_MODE_CNTL, 0),
        (reg::PA_CL_VS_OUT_CNTL, 0),
        (reg::DB_DEPTH_CONTROL, 0),
        (reg::DB_Z_INFO, 0),
        (reg::DB_STENCIL_INFO, 0),
        (reg::DB_RENDER_CONTROL, 0),
        (reg::DB_SHADER_CONTROL, 0),
        (reg::CB_COLOR_CONTROL, 1 << 4),
        (reg::CB_TARGET_MASK, 0xF),
        (reg::CB_SHADER_MASK, 0xF),
        (reg::CB_COLOR0_BASE, 0x0100_0000),
        (reg::CB_COLOR0_PITCH, 239),
        (reg::CB_COLOR0_SLICE, 1920 * 1088 / 64 - 1),
        (reg::CB_COLOR0_VIEW, 0),
        (reg::CB_COLOR0_INFO, 0x0A << 2 | 1 << 11),
        (reg::CB_COLOR0_ATTRIB, 0),
        (reg::CB_BLEND0_CONTROL, 0),
        (reg::SPI_VS_OUT_CONFIG, 0),
        (reg::SPI_SHADER_POS_FORMAT, 4),
        (reg::SPI_PS_INPUT_ENA, 2),
        (reg::SPI_PS_INPUT_ADDR, 2),
        (reg::SPI_PS_IN_CONTROL, 0),
        (reg::SPI_BARYC_CNTL, 0),
        (reg::SPI_SHADER_Z_FORMAT, 0),
        (reg::SPI_SHADER_COL_FORMAT, 4),
    ] {
        w(i, v);
    }
    r
}

fn auto(n: u32) -> DrawPacket {
    DrawPacket {
        kind: DrawKind::Auto,
        count: n,
        initiator: 2,
        predicate: false,
    }
}

fn packets() -> PacketState {
    PacketState {
        num_instances: Some(1),
        ..PacketState::default()
    }
}

fn draw(r: &ShadowRegs) -> DrawState {
    derive(r, &packets(), auto(3))
}

#[test]
fn the_fixture_is_complete() {
    let s = draw(&complete());
    assert!(s.is_complete(), "{:?} {:?}", s.missing, s.unknown);
    assert_eq!(s.targets.len(), 1);
    assert_eq!(
        s.shaders.iter().map(|s| s.stage).collect::<Vec<_>>(),
        [Stage::Vs, Stage::Ps]
    );
}

// derive.rs

#[test]
fn default_state_derives_expected_target_and_viewport() {
    let s = draw(&complete());
    let t = s.targets[0];
    assert_eq!(t.addr(), 0x1_0000_0000);
    assert_eq!((t.pitch_px(), t.height_px()), (1920, 1088));
    assert_eq!((t.format(), t.comp_swap()), (0x0A, 1));
    assert_eq!(s.viewport.rect(), (0.0, 0.0, 1920.0, 1080.0));
}

#[test]
fn pitch_derives_from_cb_color0_pitch_when_programmed() {
    // FMASK_TILE_MAX [30:20] must not leak into TILE_MAX [10:0].
    let mut r = complete();
    r.write(reg::CB_COLOR0_PITCH, [239 | 0x7FF << 20]).unwrap();
    assert_eq!(draw(&r).targets[0].pitch_px(), 1920);
}

#[test]
fn tiled_target_carries_tile_mode_index() {
    // TILE_MODE_INDEX [4:0]; FMASK_TILE_MODE_INDEX [9:5] must not leak.
    let mut r = complete();
    r.write(reg::CB_COLOR0_ATTRIB, [13 | 0b101 << 5]).unwrap();
    assert_eq!(draw(&r).targets[0].tile_mode_index(), 13);
}

#[test]
fn color_view_slice_range_matches_amd_oracle() {
    let mut r = complete();
    for (view, want) in [
        (0x0000_0000, (0, 1)),
        (0x0007_E000, (0, 64)), // LN: SLICE_MAX 0x3f
        (0x0003_E000, (0, 32)), // LN: SLICE_MAX 0x1f
        (3 | 3 << 13, (3, 1)),
        (0x0000_1800, (0, 1)), // the gap at [12:11] is not SLICE_MAX
        (9 | 2 << 13, (9, 1)), // inverted: one slice
    ] {
        r.write(reg::CB_COLOR0_VIEW, [view]).unwrap();
        assert_eq!(draw(&r).targets[0].slices(), want, "{view:#x}");
    }
}

#[test]
fn viewport_flip_encoded_in_signed_height() {
    let mut r = complete();
    r.write(reg::PA_CL_VPORT_YSCALE, [f(-540.0)]).unwrap();
    let (_, y, _, h) = draw(&r).viewport.rect();
    assert_eq!((y, h), (1080.0, -1080.0));
}

#[test]
fn depth_range_is_the_gfx6_z_viewport_transform() {
    let mut r = complete();
    assert_eq!(draw(&r).viewport.depth_range(), (0.0, 1.0));
    r.write(reg::PA_CL_VPORT_ZSCALE, [f(0.5)]).unwrap();
    r.write(reg::PA_CL_VPORT_ZOFFSET, [f(0.5)]).unwrap();
    assert_eq!(draw(&r).viewport.depth_range(), (0.5, 1.0));
}

#[test]
fn depth_range_keeps_a_reversed_z_scale() {
    let mut r = complete();
    r.write(reg::PA_CL_VPORT_ZSCALE, [f(-1.0)]).unwrap();
    r.write(reg::PA_CL_VPORT_ZOFFSET, [f(1.0)]).unwrap();
    assert_eq!(draw(&r).viewport.depth_range(), (1.0, 0.0));
}

#[test]
fn depth_range_without_the_z_terms_is_scale_one_offset_zero() {
    // unemups4 returned the identity range here; with the VTE enables clear the hardware
    // applies scale 1 and offset 0, which over the DX range [0, 1] is the same thing.
    let mut r = complete();
    r.write(reg::PA_CL_VPORT_ZSCALE, [f(0.25)]).unwrap();
    r.write(reg::PA_CL_VTE_CNTL, [0x0F]).unwrap();
    assert_eq!(draw(&r).viewport.depth_range(), (0.0, 1.0));
}

#[test]
fn depth_range_outside_the_dx_clip_volume_is_the_gl_range() {
    // unemups4 returned the identity range for an OpenGL clip space; the register
    // transform maps z_ndc in [-1, 1], so the range is offset -/+ scale.
    let mut r = complete();
    r.write(reg::PA_CL_CLIP_CNTL, [0]).unwrap();
    r.write(reg::PA_CL_VPORT_ZSCALE, [f(0.5)]).unwrap();
    r.write(reg::PA_CL_VPORT_ZOFFSET, [f(0.5)]).unwrap();
    assert_eq!(draw(&r).viewport.depth_range(), (0.0, 1.0));
}

#[test]
fn blend_key_carries_target_write_mask() {
    let mut r = complete();
    r.write(reg::CB_TARGET_MASK, [0x7]).unwrap();
    assert_eq!(draw(&r).targets[0].write_mask, 0x7);
}

#[test]
fn only_cb_normal_mode_lets_a_draw_write_colour() {
    for mode in [0u32, 2, 3, 4, 5] {
        let mut r = complete();
        r.write(reg::CB_COLOR_CONTROL, [mode << 4]).unwrap();
        assert!(draw(&r).targets.is_empty(), "mode {mode}");
    }
}

#[test]
fn color_invalid_is_no_color_target() {
    let mut r = complete();
    r.write(reg::CB_COLOR0_INFO, [0]).unwrap();
    let s = draw(&r);
    assert!(s.targets.is_empty());
    assert!(s.is_complete());
}

#[test]
fn depth_absent_without_surface_even_if_test_enabled() {
    let mut r = complete();
    r.write(reg::DB_DEPTH_CONTROL, [0x2]).unwrap();
    let s = draw(&r);
    assert!(s.depth.depth_test());
    assert_eq!(s.depth.target, None);
}

/// Little Nightmares, real PS4: Z_32_FLOAT at 0x2_19d3_0000, 2048x1152 padded.
fn ln_depth(r: &mut ShadowRegs) {
    for (i, v) in [
        (reg::DB_Z_INFO, 0xa000_0003),
        (reg::DB_Z_WRITE_BASE, 0x0219_d300),
        (reg::DB_Z_READ_BASE, 0x0219_d300),
        (reg::DB_DEPTH_SIZE, 0x0004_78ff),
        (reg::DB_DEPTH_SLICE, 0x0000_8fff),
        (reg::DB_DEPTH_VIEW, 0),
        (reg::DB_DEPTH_INFO, 0),
        (reg::DB_HTILE_DATA_BASE, 0x021a_8700),
    ] {
        r.write(i, [v]).unwrap();
    }
}

#[test]
fn depth_surface_decode_matches_amd_oracle() {
    let mut r = complete();
    ln_depth(&mut r);
    let s = draw(&r);
    let d = s.depth.target.expect("depth target");
    assert_eq!(d.z_format(), 3);
    assert_eq!(d.z_addr(), 0x2_19d3_0000);
    assert_eq!((d.pitch_px(), d.height_px()), (2048, 1152));
    assert!(d.size_consistent());
    assert!(d.htile());
    assert_eq!(u64::from(d.htile_base) << 8, 0x2_1a87_0000);
    assert!(s.is_complete(), "{:?}", s.missing);
}

#[test]
fn a_mismatched_depth_slice_is_reported_not_trusted() {
    // LN presented DB_DEPTH_SIZE 0x48 (584x8) at the same base mid-update; unemups4 then
    // dropped the surface. Here the target keeps its registers and says they disagree.
    let mut r = complete();
    ln_depth(&mut r);
    r.write(reg::DB_DEPTH_SIZE, [0x48]).unwrap();
    assert!(!draw(&r).depth.target.unwrap().size_consistent());
}

#[test]
fn a_depth_only_pass_takes_its_slice_range_from_db_depth_view() {
    let mut r = complete();
    ln_depth(&mut r);
    r.write(reg::CB_COLOR0_INFO, [0]).unwrap();
    r.write(reg::DB_DEPTH_VIEW, [5 << 13]).unwrap();
    let s = draw(&r);
    assert!(s.targets.is_empty());
    assert_eq!(s.depth.target.unwrap().slices(), (0, 6));
}

#[test]
fn depth_bounds_gate_matches_amd_oracle() {
    let mut r = complete();
    ln_depth(&mut r);
    r.write(reg::DB_DEPTH_BOUNDS_MIN, [f(0.25)]).unwrap();
    r.write(reg::DB_DEPTH_BOUNDS_MAX, [f(1.0)]).unwrap();
    r.write(reg::DB_DEPTH_CONTROL, [0x76a]).unwrap();
    let s = draw(&r);
    assert!(s.depth.depth_bounds());
    assert_eq!(s.depth.bounds, (0.25, 1.0));
    r.write(reg::DB_DEPTH_CONTROL, [0x766]).unwrap();
    let s = draw(&r);
    assert!(!s.depth.depth_bounds());
    assert!(s.depth.depth_test() && s.depth.depth_write());
    assert_eq!(s.depth.depth_func(), 6, "FRAG_GEQUAL, reversed Z");
}

// state.rs: shader stages

#[test]
fn derive_bound_shaders_from_pgm_regs() {
    let mut r = complete();
    r.write(reg::SPI_SHADER_PGM_LO_VS, [0x0012_3456]).unwrap();
    r.write(reg::SPI_SHADER_PGM_HI_VS, [0x02]).unwrap();
    r.write(reg::SPI_SHADER_PGM_RSRC1_VS, [0x5 | 1 << 6])
        .unwrap();
    let s = draw(&r);
    let vs = s.shader(Stage::Vs).unwrap();
    assert_eq!(vs.addr, 0x200_1234_5600);
    assert_eq!((vs.vgprs(), vs.sgprs()), (24, 16));
}

#[test]
fn program_address_takes_only_mem_base_from_pgm_hi() {
    // unemups4 shifted the whole PGM_HI word; only MEM_BASE [7:0] is address.
    assert_eq!(
        opgpu_drawstate::state::program_addr(0x10, 0xFFFF_FF01),
        0x100_0000_1000
    );
}

#[test]
fn fetch_addr_assembles_sgpr_pair_low_word_first() {
    let mut r = complete();
    r.write(reg::SPI_SHADER_PGM_RSRC2_VS, [2 << 1]).unwrap();
    r.write(reg::SPI_SHADER_USER_DATA_VS_0, [0xDEAD_0000, 0x0000_0002])
        .unwrap();
    let s = draw(&r);
    let vs = s.shader(Stage::Vs).unwrap();
    assert_eq!(vs.user_sgprs(), 2);
    assert_eq!(vs.user_pointer(0), Some(0x2_DEAD_0000));
    assert!(s.is_complete());
}

#[test]
fn derive_requires_both_address_halves() {
    let mut r = complete();
    let mut fresh = ShadowRegs::new();
    for (i, v) in r.iter(opgpu_pm4::Window::Sh).collect::<Vec<_>>() {
        if i != reg::SPI_SHADER_PGM_HI_VS {
            fresh.write(i, [v]).unwrap();
        }
    }
    for w in [opgpu_pm4::Window::Context, opgpu_pm4::Window::Uconfig] {
        for (i, v) in r.iter(w).collect::<Vec<_>>() {
            fresh.write(i, [v]).unwrap();
        }
    }
    r = fresh;
    let s = draw(&r);
    assert_eq!(s.missing, vec![Missing::Reg(reg::SPI_SHADER_PGM_HI_VS)]);
}

#[test]
fn derive_ps_carries_spi_ps_input_cntl_routing() {
    let mut r = complete();
    r.write(reg::SPI_PS_IN_CONTROL, [2]).unwrap();
    r.write(reg::SPI_PS_INPUT_CNTL_0, [3, 0x2 | 2 << 8])
        .unwrap();
    let s = draw(&r);
    assert_eq!(s.io.ps_inputs(), 2);
    assert_eq!((s.io.ps_input_offset(0), s.io.ps_input_offset(1)), (3, 2));
    assert!(s.is_complete());
    // One more interpolant than programmed: SPI_PS_INPUT_CNTL_2 is missing.
    r.write(reg::SPI_PS_IN_CONTROL, [3]).unwrap();
    assert_eq!(
        draw(&r).missing,
        vec![Missing::Reg(reg::SPI_PS_INPUT_CNTL_0 + 2)]
    );
}

#[test]
fn geometry_pipeline_from_vgt_shader_stages_en() {
    // GS on, ES real, VS = copy shader (unemups4 vgt_stages).
    let s = StagesEn(2 << 3 | 1 << 5 | 2 << 6);
    assert!(s.gs());
    assert_eq!((s.es(), s.vs()), (2, 2));
    assert_eq!(s.active(), [Stage::Es, Stage::Gs, Stage::Vs, Stage::Ps]);
}

// opcodes.rs: register pins

#[test]
fn register_indices_match_mesa_byte_addresses() {
    for (i, byte) in [
        (reg::PA_CL_VPORT_XSCALE, 164924),
        (reg::PA_CL_VPORT_XOFFSET, 164928),
        (reg::PA_CL_VPORT_YSCALE, 164932),
        (reg::PA_CL_VPORT_YOFFSET, 164936),
        (reg::PA_CL_VPORT_ZSCALE, 164940),
        (reg::PA_CL_VPORT_ZOFFSET, 164944),
        (reg::PA_CL_CLIP_CNTL, 165904),
        (reg::PA_CL_VTE_CNTL, 165912),
        (reg::VGT_INDX_OFFSET, 164872),
        (reg::SPI_SHADER_PGM_LO_PS, 0xB020),
        (reg::SPI_SHADER_PGM_LO_VS, 0xB120),
        (reg::SPI_SHADER_PGM_LO_GS, 0xB220),
        (reg::SPI_SHADER_PGM_LO_ES, 0xB320),
        (reg::SPI_SHADER_USER_DATA_GS_0, 0xB230),
        (reg::SPI_SHADER_USER_DATA_ES_0, 0xB330),
        (reg::VGT_PRIMITIVE_TYPE, 0x30908),
        (reg::VGT_SHADER_STAGES_EN, 0x28B54),
        (reg::VGT_GSVS_RING_ITEMSIZE, 0x28AB0),
        (reg::VGT_GS_MAX_VERT_OUT, 0x28B38),
    ] {
        assert_eq!(i, byte / 4, "{:?}", catalog::name(i));
    }
}

#[test]
fn reg_name_resolves_scalar_and_indexed_registers() {
    assert_eq!(catalog::name(reg::CB_COLOR0_BASE), Some("CB_COLOR0_BASE"));
    assert_eq!(
        catalog::name(reg::SPI_PS_INPUT_CNTL_0 + 31),
        Some("SPI_PS_INPUT_CNTL_31")
    );
    assert_eq!(
        catalog::name(reg::SPI_SHADER_USER_DATA_VS_0 + 15),
        Some("SPI_SHADER_USER_DATA_VS_15")
    );
    assert_eq!(
        catalog::name(0xA000 + 0x1FFF),
        None,
        "no guess for an unnamed index"
    );
}

/// `DrawState::launch` (port 8-0): the launch of the fixture's VS and PS, and the named
/// errors for a register the launch needs and the stage does not have.
#[test]
fn draw_state_launch() {
    use opgpu_drawstate::launch::{LaunchError, PsInput, SgprInput, VgprInput};
    let s = draw(&complete());
    let vs = s.launch(Stage::Vs).unwrap();
    assert_eq!(vs.vgprs, vec![(0, VgprInput::VertexId)]);
    let ps = s.launch(Stage::Ps).unwrap();
    assert_eq!(ps.sgprs, vec![(0, SgprInput::PrimMask)]);
    assert_eq!(
        ps.vgpr(VgprInput::Ps {
            input: PsInput::PerspCenter,
            component: 1
        }),
        Some(1)
    );
    assert_eq!(s.launch(Stage::Gs), Err(LaunchError::Inactive(Stage::Gs)));

    // VGPR_COMP_CNT 2 makes v2 depend on VGT_PRIMITIVEID_EN, which the fixture lacks: v2
    // is ambiguous, the launch still decodes.
    let mut r = complete();
    r.write(reg::SPI_SHADER_PGM_RSRC1_VS, [2 << 24]).unwrap();
    let vs = draw(&r).launch(Stage::Vs).unwrap();
    assert_eq!(vs.vgpr(VgprInput::PrimitiveIdOrInstanceStep1), Some(2));
    assert_eq!(vs.ambiguous.len(), 1);
    assert_eq!(vs.ambiguous[0].missing, reg::VGT_PRIMITIVEID_EN);
    r.write(reg::VGT_PRIMITIVEID_EN, [1]).unwrap();
    assert_eq!(
        draw(&r)
            .launch(Stage::Vs)
            .unwrap()
            .vgpr(VgprInput::PrimitiveId),
        Some(2)
    );

    // VS_EN = VS_STAGE_DS: the VS stage runs a domain shader.
    let mut r = complete();
    r.write(reg::VGT_SHADER_STAGES_EN, [1 << 6]).unwrap();
    assert_eq!(draw(&r).launch(Stage::Vs), Err(LaunchError::DomainShader));

    // VS_EN = VS_STAGE_COPY_SHADER (with the GS on): the GS copy shader.
    let mut r = complete();
    r.write(reg::VGT_SHADER_STAGES_EN, [2 << 6]).unwrap();
    assert_eq!(draw(&r).launch(Stage::Vs), Err(LaunchError::CopyShader));
}

/// `USER_SGPR` above 16 names user data no register holds: listed as `Missing::UserData`,
/// with the 16 words that exist (port 8-0 review; was a silent clamp).
#[test]
fn user_sgpr_beyond_the_user_data_registers() {
    use opgpu_drawstate::Missing;
    let mut r = complete();
    for i in 0..16 {
        r.write(reg::SPI_SHADER_USER_DATA_VS_0 + i, [i]).unwrap();
    }
    r.write(reg::SPI_SHADER_PGM_RSRC2_VS, [20 << 1]).unwrap();
    let s = draw(&r);
    assert_eq!(
        s.missing,
        vec![Missing::UserData {
            rsrc2: reg::SPI_SHADER_PGM_RSRC2_VS,
            count: 20
        }]
    );
    assert!(!s.is_complete());
    let vs = s.shader(Stage::Vs).unwrap();
    assert_eq!(vs.user_data, (0..16).collect::<Vec<u32>>());
    assert_eq!(
        s.missing[0].name(),
        "SPI_SHADER_PGM_RSRC2_VS.USER_SGPR = 20: user data beyond 16 registers"
    );
    r.write(reg::SPI_SHADER_PGM_RSRC2_VS, [16 << 1]).unwrap();
    assert!(draw(&r).is_complete());
}
