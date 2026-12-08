// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The draw state a GFX7 draw packet runs with, derived from the shadow registers.
//!
//! [`derive()`] reads a [`ShadowRegs`] and the draw's packet state and returns a
//! [`DrawState`]: shader stages as GPU VAs with their resource words and user SGPRs,
//! viewport, scissors, raster, depth/stencil, blend and the colour and depth targets.
//! Values are kept as register words with typed accessors; nothing is translated to a
//! host API here.
//!
//! A register the draw needs but the shadow has never seen is listed in
//! [`DrawState::missing`] and reads as zero in the snapshot. Most of those are registers
//! the game leaves at the CP's clear-state value, which the shadow does not know yet
//! (`docs/research/port-pm4.md`). A field holding a value outside its gfx7.json enum is
//! listed in [`DrawState::unknown`].

use opgpu_pm4::ShadowRegs;

use crate::catalog::{
    self, cb_blend_control, cb_color, spi_ps_input_cntl, COLOR_TARGETS, PS_INPUT_SLOTS,
    USER_DATA_SLOTS,
};
use crate::regs::{enums, fields as f, reg};

/// A hardware shader stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Local shader (tessellation input).
    Ls,
    /// Hull shader.
    Hs,
    /// Export shader (feeds the GS).
    Es,
    /// Geometry shader.
    Gs,
    /// The VS hardware stage (a vertex shader, a domain shader or the GS copy shader).
    Vs,
    /// Pixel shader.
    Ps,
}

/// Program and resource registers of one stage: `SPI_SHADER_PGM_{LO,HI,RSRC1,RSRC2}_*`
/// and `SPI_SHADER_USER_DATA_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageRegs {
    /// `PGM_LO`.
    pub pgm_lo: u32,
    /// `PGM_HI`.
    pub pgm_hi: u32,
    /// `PGM_RSRC1`.
    pub rsrc1: u32,
    /// `PGM_RSRC2`.
    pub rsrc2: u32,
    /// First `USER_DATA` register.
    pub user_data_0: u32,
}

impl Stage {
    /// All stages in pipeline order.
    pub const ALL: [Stage; 6] = [
        Stage::Ls,
        Stage::Hs,
        Stage::Es,
        Stage::Gs,
        Stage::Vs,
        Stage::Ps,
    ];

    /// The stage's registers.
    pub const fn regs(self) -> StageRegs {
        let (pgm_lo, pgm_hi, rsrc1, rsrc2, user_data_0) = match self {
            Stage::Ls => (
                reg::SPI_SHADER_PGM_LO_LS,
                reg::SPI_SHADER_PGM_HI_LS,
                reg::SPI_SHADER_PGM_RSRC1_LS,
                reg::SPI_SHADER_PGM_RSRC2_LS,
                reg::SPI_SHADER_USER_DATA_LS_0,
            ),
            Stage::Hs => (
                reg::SPI_SHADER_PGM_LO_HS,
                reg::SPI_SHADER_PGM_HI_HS,
                reg::SPI_SHADER_PGM_RSRC1_HS,
                reg::SPI_SHADER_PGM_RSRC2_HS,
                reg::SPI_SHADER_USER_DATA_HS_0,
            ),
            Stage::Es => (
                reg::SPI_SHADER_PGM_LO_ES,
                reg::SPI_SHADER_PGM_HI_ES,
                reg::SPI_SHADER_PGM_RSRC1_ES,
                reg::SPI_SHADER_PGM_RSRC2_ES,
                reg::SPI_SHADER_USER_DATA_ES_0,
            ),
            Stage::Gs => (
                reg::SPI_SHADER_PGM_LO_GS,
                reg::SPI_SHADER_PGM_HI_GS,
                reg::SPI_SHADER_PGM_RSRC1_GS,
                reg::SPI_SHADER_PGM_RSRC2_GS,
                reg::SPI_SHADER_USER_DATA_GS_0,
            ),
            Stage::Vs => (
                reg::SPI_SHADER_PGM_LO_VS,
                reg::SPI_SHADER_PGM_HI_VS,
                reg::SPI_SHADER_PGM_RSRC1_VS,
                reg::SPI_SHADER_PGM_RSRC2_VS,
                reg::SPI_SHADER_USER_DATA_VS_0,
            ),
            Stage::Ps => (
                reg::SPI_SHADER_PGM_LO_PS,
                reg::SPI_SHADER_PGM_HI_PS,
                reg::SPI_SHADER_PGM_RSRC1_PS,
                reg::SPI_SHADER_PGM_RSRC2_PS,
                reg::SPI_SHADER_USER_DATA_PS_0,
            ),
        };
        StageRegs {
            pgm_lo,
            pgm_hi,
            rsrc1,
            rsrc2,
            user_data_0,
        }
    }
}

/// One active shader stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shader {
    /// The stage.
    pub stage: Stage,
    /// GPU VA of the program: `(PGM_HI.MEM_BASE << 32 | PGM_LO) << 8`.
    pub addr: u64,
    /// `PGM_RSRC1`.
    pub rsrc1: u32,
    /// `PGM_RSRC2`.
    pub rsrc2: u32,
    /// The `USER_SGPR` user-data words the stage starts with (`RSRC2.USER_SGPR` of them, at
    /// most 16; a larger count is [`Missing::UserData`]).
    pub user_data: Vec<u32>,
}

impl Shader {
    /// VGPRs allocated: `(RSRC1.VGPRS + 1) * 4`.
    pub fn vgprs(&self) -> u32 {
        (f::spi_shader_pgm_rsrc1_vs::VGPRS.get(self.rsrc1) + 1) * 4
    }
    /// SGPRs allocated: `(RSRC1.SGPRS + 1) * 8`.
    pub fn sgprs(&self) -> u32 {
        (f::spi_shader_pgm_rsrc1_vs::SGPRS.get(self.rsrc1) + 1) * 8
    }
    /// User SGPRs: `RSRC2.USER_SGPR` (bits 5:1 in every stage's `RSRC2`).
    pub fn user_sgprs(&self) -> u32 {
        f::spi_shader_pgm_rsrc2_vs::USER_SGPR.get(self.rsrc2)
    }
    /// The 64-bit value in user SGPRs `slot` and `slot + 1` (low word first).
    pub fn user_pointer(&self, slot: usize) -> Option<u64> {
        let lo = *self.user_data.get(slot)?;
        let hi = *self.user_data.get(slot + 1)?;
        Some(u64::from(hi) << 32 | u64::from(lo))
    }
}

/// Program address from `PGM_LO`/`PGM_HI`. Only `PGM_HI.MEM_BASE` (bits 7:0) are address
/// bits; the address is in 256-byte units.
pub fn program_addr(pgm_lo: u32, pgm_hi: u32) -> u64 {
    let hi = f::spi_shader_pgm_hi_vs::MEM_BASE.get(pgm_hi);
    (u64::from(hi) << 32 | u64::from(pgm_lo)) << 8
}

/// The `VGT_SHADER_STAGES_EN` selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StagesEn(pub u32);

impl StagesEn {
    /// `LS_EN` (0 off, 1 on, 2 the LS runs on the CS pipe).
    pub fn ls(self) -> u32 {
        f::vgt_shader_stages_en::LS_EN.get(self.0)
    }
    /// `HS_EN`.
    pub fn hs(self) -> bool {
        f::vgt_shader_stages_en::HS_EN.is_set(self.0)
    }
    /// `ES_EN` (0 off, 1 the ES feeds the DS, 2 real ES).
    pub fn es(self) -> u32 {
        f::vgt_shader_stages_en::ES_EN.get(self.0)
    }
    /// `GS_EN`.
    pub fn gs(self) -> bool {
        f::vgt_shader_stages_en::GS_EN.is_set(self.0)
    }
    /// `VS_EN`: `VS_STAGE_REAL`, `VS_STAGE_DS` or `VS_STAGE_COPY_SHADER`.
    pub fn vs(self) -> u32 {
        f::vgt_shader_stages_en::VS_EN.get(self.0)
    }
    /// The stages that run, in pipeline order. VS and PS always do.
    pub fn active(self) -> Vec<Stage> {
        let mut v = Vec::new();
        if self.ls() != 0 {
            v.push(Stage::Ls);
        }
        if self.hs() {
            v.push(Stage::Hs);
        }
        if self.es() != 0 {
            v.push(Stage::Es);
        }
        if self.gs() {
            v.push(Stage::Gs);
        }
        v.push(Stage::Vs);
        v.push(Stage::Ps);
        v
    }
}

/// How the draw reads its vertices, from the draw packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawKind {
    /// `DRAW_INDEX_AUTO`: `count` vertices, no index buffer.
    Auto,
    /// `DRAW_INDEX_2`: indices at `index_addr`.
    Index2 {
        /// GPU VA of the first index.
        index_addr: u64,
        /// Index buffer size in indices.
        max_size: u32,
    },
    /// `DRAW_INDEX_OFFSET_2`: indices at `INDEX_BASE + offset * index size`.
    IndexOffset2 {
        /// First index, in indices.
        offset: u32,
        /// Index buffer size in indices.
        max_size: u32,
    },
    /// `DRAW_INDIRECT` / `DRAW_INDEX_INDIRECT`: arguments at `SET_BASE + data_offset`.
    Indirect {
        /// Whether the draw is indexed.
        indexed: bool,
        /// Byte offset from the `SET_BASE` address.
        data_offset: u32,
    },
}

/// The draw packet and the packet-set state it depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Draw {
    /// The packet kind.
    pub kind: DrawKind,
    /// Vertex or index count (0 for indirect draws).
    pub count: u32,
    /// `VGT_DRAW_INITIATOR` word.
    pub initiator: u32,
    /// Header predicate bit.
    pub predicate: bool,
    /// Effective `NUM_INSTANCES` count (a packet value of zero means one).
    pub instances: u32,
    /// `INDEX_TYPE` packet value (`VGT_DMA_INDEX_TYPE`), for indexed draws.
    pub index_type: u32,
    /// `INDEX_BASE` packet value, for `DRAW_INDEX_OFFSET_2`.
    pub index_base: u64,
    /// `SET_BASE` address, for indirect draws.
    pub indirect_base: u64,
}

impl Draw {
    /// Whether the draw reads an index buffer.
    pub fn indexed(&self) -> bool {
        match self.kind {
            DrawKind::Auto => false,
            DrawKind::Index2 { .. } | DrawKind::IndexOffset2 { .. } => true,
            DrawKind::Indirect { indexed, .. } => indexed,
        }
    }

    /// Index size in bytes from `INDEX_TYPE` (0 = 16-bit, 1 = 32-bit).
    pub fn index_bytes(&self) -> u32 {
        match f::vgt_dma_index_type::INDEX_TYPE.get(self.index_type) {
            enums::vgt_index_type_mode::VGT_INDEX_32 => 4,
            _ => 2,
        }
    }

    /// GPU VA of the first index the draw reads.
    pub fn first_index_addr(&self) -> Option<u64> {
        match self.kind {
            DrawKind::Index2 { index_addr, .. } => Some(index_addr),
            DrawKind::IndexOffset2 { offset, .. } => {
                Some(self.index_base + u64::from(offset) * u64::from(self.index_bytes()))
            }
            _ => None,
        }
    }
}

/// Viewport 0: `PA_CL_VPORT_*` as floats plus the enables that apply them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// `PA_CL_VPORT_XSCALE`.
    pub xscale: f32,
    /// `PA_CL_VPORT_XOFFSET`.
    pub xoffset: f32,
    /// `PA_CL_VPORT_YSCALE`.
    pub yscale: f32,
    /// `PA_CL_VPORT_YOFFSET`.
    pub yoffset: f32,
    /// `PA_CL_VPORT_ZSCALE`.
    pub zscale: f32,
    /// `PA_CL_VPORT_ZOFFSET`.
    pub zoffset: f32,
    /// `PA_CL_VTE_CNTL`.
    pub vte_cntl: u32,
    /// `PA_CL_CLIP_CNTL`.
    pub clip_cntl: u32,
    /// `PA_SC_VPORT_ZMIN_0`.
    pub zmin: f32,
    /// `PA_SC_VPORT_ZMAX_0`.
    pub zmax: f32,
}

impl Viewport {
    /// `screen = offset + scale * ndc` per axis, with each term applied only when its
    /// `PA_CL_VTE_CNTL` enable is set (Mesa `ac_guardband.c` programs the same pair).
    fn axis(scale: f32, scale_on: bool, offset: f32, offset_on: bool) -> (f32, f32) {
        (
            if scale_on { scale } else { 1.0 },
            if offset_on { offset } else { 0.0 },
        )
    }

    /// The pixel rectangle `(x, y, width, height)`: the `ndc = -1` edge and the signed
    /// span to `ndc = +1`. A negative height is a Y flip.
    pub fn rect(&self) -> (f32, f32, f32, f32) {
        use f::pa_cl_vte_cntl as v;
        let (xs, xo) = Self::axis(
            self.xscale,
            v::VPORT_X_SCALE_ENA.is_set(self.vte_cntl),
            self.xoffset,
            v::VPORT_X_OFFSET_ENA.is_set(self.vte_cntl),
        );
        let (ys, yo) = Self::axis(
            self.yscale,
            v::VPORT_Y_SCALE_ENA.is_set(self.vte_cntl),
            self.yoffset,
            v::VPORT_Y_OFFSET_ENA.is_set(self.vte_cntl),
        );
        (xo - xs, yo - ys, 2.0 * xs, 2.0 * ys)
    }

    /// `(near, far)`: `z = offset + scale * z_ndc` at the clip-space Z range
    /// `PA_CL_CLIP_CNTL.DX_CLIP_SPACE_DEF` selects (`[0, 1]` when set, `[-1, 1]` when
    /// clear).
    pub fn depth_range(&self) -> (f32, f32) {
        use f::pa_cl_vte_cntl as v;
        let (zs, zo) = Self::axis(
            self.zscale,
            v::VPORT_Z_SCALE_ENA.is_set(self.vte_cntl),
            self.zoffset,
            v::VPORT_Z_OFFSET_ENA.is_set(self.vte_cntl),
        );
        if f::pa_cl_clip_cntl::DX_CLIP_SPACE_DEF.is_set(self.clip_cntl) {
            (zo, zo + zs)
        } else {
            (zo - zs, zo + zs)
        }
    }
}

/// A scissor rectangle `[tl, br)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    /// Left.
    pub x0: u32,
    /// Top.
    pub y0: u32,
    /// Right (exclusive).
    pub x1: u32,
    /// Bottom (exclusive).
    pub y1: u32,
}

impl Rect {
    fn from_tl_br(
        tl: u32,
        br: u32,
        x: crate::Field,
        y: crate::Field,
        bx: crate::Field,
        by: crate::Field,
    ) -> Self {
        Rect {
            x0: x.get(tl),
            y0: y.get(tl),
            x1: bx.get(br),
            y1: by.get(br),
        }
    }

    /// The overlap of two rectangles (empty when they do not meet).
    pub fn intersect(self, o: Rect) -> Rect {
        let r = Rect {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        };
        if r.x1 <= r.x0 || r.y1 <= r.y0 {
            Rect::default()
        } else {
            r
        }
    }
}

/// The scan converter's scissors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scissors {
    /// `PA_SC_SCREEN_SCISSOR_TL/BR`.
    pub screen: Rect,
    /// `PA_SC_WINDOW_SCISSOR_TL/BR`.
    pub window: Rect,
    /// `PA_SC_GENERIC_SCISSOR_TL/BR`.
    pub generic: Rect,
    /// `PA_SC_VPORT_SCISSOR_0_TL/BR`.
    pub viewport: Rect,
    /// `PA_SC_WINDOW_OFFSET` (X, Y).
    pub window_offset: (i16, i16),
    /// `PA_SC_MODE_CNTL_0.VPORT_SCISSOR_ENABLE`.
    pub viewport_enable: bool,
}

/// Rasterizer words.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Raster {
    /// `PA_SU_SC_MODE_CNTL` (cull, front face, polygon mode, offset enables).
    pub su_sc_mode_cntl: u32,
    /// `PA_SU_POLY_OFFSET_{FRONT,BACK}_{SCALE,OFFSET}`.
    pub poly_offset: [f32; 4],
    /// `PA_SU_POLY_OFFSET_DB_FMT_CNTL`.
    pub poly_offset_db_fmt_cntl: u32,
    /// `PA_SC_MODE_CNTL_0`.
    pub sc_mode_cntl_0: u32,
    /// `PA_SC_MODE_CNTL_1`.
    pub sc_mode_cntl_1: u32,
    /// `PA_SC_AA_CONFIG`.
    pub aa_config: u32,
    /// `PA_CL_VS_OUT_CNTL`.
    pub vs_out_cntl: u32,
}

impl Raster {
    /// `CULL_FRONT`.
    pub fn cull_front(&self) -> bool {
        f::pa_su_sc_mode_cntl::CULL_FRONT.is_set(self.su_sc_mode_cntl)
    }
    /// `CULL_BACK`.
    pub fn cull_back(&self) -> bool {
        f::pa_su_sc_mode_cntl::CULL_BACK.is_set(self.su_sc_mode_cntl)
    }
    /// `FACE`: front faces are clockwise when set.
    pub fn front_cw(&self) -> bool {
        f::pa_su_sc_mode_cntl::FACE.is_set(self.su_sc_mode_cntl)
    }
}

/// A colour target, `CB_COLOR<n>_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorTarget {
    /// Target slot 0..=7.
    pub slot: u8,
    /// `CB_COLOR<n>_BASE` (256-byte units).
    pub base: u32,
    /// `CB_COLOR<n>_PITCH`.
    pub pitch: u32,
    /// `CB_COLOR<n>_SLICE`.
    pub slice: u32,
    /// `CB_COLOR<n>_VIEW`.
    pub view: u32,
    /// `CB_COLOR<n>_INFO`.
    pub info: u32,
    /// `CB_COLOR<n>_ATTRIB`.
    pub attrib: u32,
    /// `CB_BLEND<n>_CONTROL`.
    pub blend: u32,
    /// `CB_TARGET_MASK` nibble for this target (R, G, B, A in bits 0..3).
    pub write_mask: u8,
}

impl ColorTarget {
    /// GPU VA of the surface.
    pub fn addr(&self) -> u64 {
        u64::from(self.base) << 8
    }
    /// Padded pitch in pixels: `(PITCH.TILE_MAX + 1) * 8`.
    pub fn pitch_px(&self) -> u32 {
        (f::cb_color0_pitch::TILE_MAX.get(self.pitch) + 1) * 8
    }
    /// Pixels per slice: `(SLICE.TILE_MAX + 1) * 64`.
    pub fn slice_px(&self) -> u64 {
        (u64::from(f::cb_color0_slice::TILE_MAX.get(self.slice)) + 1) * 64
    }
    /// Padded height in rows: slice pixels / pitch.
    pub fn height_px(&self) -> u32 {
        (self.slice_px() / u64::from(self.pitch_px())) as u32
    }
    /// `(first slice, slice count)` from `VIEW` (`SLICE_MAX` is inclusive).
    pub fn slices(&self) -> (u32, u32) {
        slice_range(
            f::cb_color0_view::SLICE_START.get(self.view),
            f::cb_color0_view::SLICE_MAX.get(self.view),
        )
    }
    /// `INFO.FORMAT` (`ColorFormat`).
    pub fn format(&self) -> u32 {
        f::cb_color0_info::FORMAT.get(self.info)
    }
    /// `INFO.NUMBER_TYPE` (`SurfaceNumber`).
    pub fn number_type(&self) -> u32 {
        f::cb_color0_info::NUMBER_TYPE.get(self.info)
    }
    /// `INFO.COMP_SWAP` (`SurfaceSwap`).
    pub fn comp_swap(&self) -> u32 {
        f::cb_color0_info::COMP_SWAP.get(self.info)
    }
    /// `ATTRIB.TILE_MODE_INDEX`: slot in the GB_TILE_MODE table (`opgpu-tiling`).
    pub fn tile_mode_index(&self) -> u32 {
        f::cb_color0_attrib::TILE_MODE_INDEX.get(self.attrib)
    }
    /// Effective blending: `CB_BLEND<n>_CONTROL.ENABLE`, unless
    /// `CB_COLOR<n>_INFO.BLEND_BYPASS` disables it.
    pub fn blend_enabled(&self) -> bool {
        f::cb_blend0_control::ENABLE.is_set(self.blend)
            && !f::cb_color0_info::BLEND_BYPASS.is_set(self.info)
    }
}

/// Whether a `CB_BLEND<n>_CONTROL` word uses one of the constant-colour blend factors.
pub fn uses_blend_constant(blend: u32) -> bool {
    use enums::blend_op as b;
    use f::cb_blend0_control as c;
    [
        c::COLOR_SRCBLEND,
        c::COLOR_DESTBLEND,
        c::ALPHA_SRCBLEND,
        c::ALPHA_DESTBLEND,
    ]
    .iter()
    .any(|fd| {
        matches!(
            fd.get(blend),
            b::BLEND_CONSTANT_COLOR
                | b::BLEND_ONE_MINUS_CONSTANT_COLOR
                | b::BLEND_CONSTANT_ALPHA
                | b::BLEND_ONE_MINUS_CONSTANT_ALPHA
        )
    })
}

/// `(first, count)` of an inclusive `[start, max]` slice range; a reversed range is one
/// slice.
fn slice_range(start: u32, max: u32) -> (u32, u32) {
    (start, max.saturating_sub(start) + 1)
}

/// The depth/stencil target, `DB_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DepthTarget {
    /// `DB_Z_INFO`.
    pub z_info: u32,
    /// `DB_STENCIL_INFO`.
    pub stencil_info: u32,
    /// `DB_DEPTH_INFO`.
    pub depth_info: u32,
    /// `DB_Z_READ_BASE` (256-byte units).
    pub z_read_base: u32,
    /// `DB_Z_WRITE_BASE`.
    pub z_write_base: u32,
    /// `DB_STENCIL_READ_BASE`.
    pub stencil_read_base: u32,
    /// `DB_STENCIL_WRITE_BASE`.
    pub stencil_write_base: u32,
    /// `DB_DEPTH_SIZE`.
    pub size: u32,
    /// `DB_DEPTH_SLICE`.
    pub slice: u32,
    /// `DB_DEPTH_VIEW`.
    pub view: u32,
    /// `DB_HTILE_DATA_BASE` (256-byte units).
    pub htile_base: u32,
}

impl DepthTarget {
    /// `DB_Z_INFO.FORMAT` (`ZFormat`).
    pub fn z_format(&self) -> u32 {
        f::db_z_info::FORMAT.get(self.z_info)
    }
    /// `DB_STENCIL_INFO.FORMAT` (`StencilFormat`).
    pub fn stencil_format(&self) -> u32 {
        f::db_stencil_info::FORMAT.get(self.stencil_info)
    }
    /// GPU VA the depth plane is written to.
    pub fn z_addr(&self) -> u64 {
        u64::from(self.z_write_base) << 8
    }
    /// Padded pitch in pixels: `(PITCH_TILE_MAX + 1) * 8`.
    pub fn pitch_px(&self) -> u32 {
        (f::db_depth_size::PITCH_TILE_MAX.get(self.size) + 1) * 8
    }
    /// Padded height in rows: `(HEIGHT_TILE_MAX + 1) * 8`.
    pub fn height_px(&self) -> u32 {
        (f::db_depth_size::HEIGHT_TILE_MAX.get(self.size) + 1) * 8
    }
    /// Whether `DB_DEPTH_SLICE.SLICE_TILE_MAX` agrees with `DB_DEPTH_SIZE`
    /// (`pitch * height / 64 - 1`; both come from one surface in Mesa `ac_descriptors.c`).
    pub fn size_consistent(&self) -> bool {
        let px = u64::from(self.pitch_px()) * u64::from(self.height_px());
        u64::from(f::db_depth_slice::SLICE_TILE_MAX.get(self.slice)) + 1 == px / 64
    }
    /// `(first slice, slice count)` from `DB_DEPTH_VIEW`.
    pub fn slices(&self) -> (u32, u32) {
        slice_range(
            f::db_depth_view::SLICE_START.get(self.view),
            f::db_depth_view::SLICE_MAX.get(self.view),
        )
    }
    /// `DB_Z_INFO.TILE_MODE_INDEX`.
    pub fn tile_mode_index(&self) -> u32 {
        f::db_z_info::TILE_MODE_INDEX.get(self.z_info)
    }
    /// `DB_Z_INFO.TILE_SURFACE_ENABLE`: HTILE in use.
    pub fn htile(&self) -> bool {
        f::db_z_info::TILE_SURFACE_ENABLE.is_set(self.z_info)
    }
}

/// Depth, stencil and the DB control words.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthStencil {
    /// `DB_DEPTH_CONTROL`.
    pub depth_control: u32,
    /// `DB_STENCIL_CONTROL`.
    pub stencil_control: u32,
    /// `DB_STENCILREFMASK`.
    pub stencil_ref_mask: u32,
    /// `DB_STENCILREFMASK_BF`.
    pub stencil_ref_mask_bf: u32,
    /// `DB_RENDER_CONTROL`.
    pub render_control: u32,
    /// `DB_SHADER_CONTROL`.
    pub shader_control: u32,
    /// `DB_DEPTH_BOUNDS_MIN/MAX`.
    pub bounds: (f32, f32),
    /// `DB_DEPTH_CLEAR`.
    pub depth_clear: f32,
    /// `DB_STENCIL_CLEAR`.
    pub stencil_clear: u32,
    /// The target, when `DB_Z_INFO` or `DB_STENCIL_INFO` names a format.
    pub target: Option<DepthTarget>,
}

impl DepthStencil {
    /// `Z_ENABLE`.
    pub fn depth_test(&self) -> bool {
        f::db_depth_control::Z_ENABLE.is_set(self.depth_control)
    }
    /// `Z_WRITE_ENABLE`.
    pub fn depth_write(&self) -> bool {
        f::db_depth_control::Z_WRITE_ENABLE.is_set(self.depth_control)
    }
    /// `ZFUNC` (`CompareFrag`).
    pub fn depth_func(&self) -> u32 {
        f::db_depth_control::ZFUNC.get(self.depth_control)
    }
    /// `STENCIL_ENABLE`.
    pub fn stencil_test(&self) -> bool {
        f::db_depth_control::STENCIL_ENABLE.is_set(self.depth_control)
    }
    /// `DEPTH_BOUNDS_ENABLE`.
    pub fn depth_bounds(&self) -> bool {
        f::db_depth_control::DEPTH_BOUNDS_ENABLE.is_set(self.depth_control)
    }
}

/// Colour blending and output masks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blend {
    /// `CB_COLOR_CONTROL`.
    pub color_control: u32,
    /// `CB_TARGET_MASK`.
    pub target_mask: u32,
    /// `CB_SHADER_MASK`.
    pub shader_mask: u32,
    /// `CB_BLEND_{RED,GREEN,BLUE,ALPHA}`.
    pub constant: [f32; 4],
}

impl Blend {
    /// `CB_COLOR_CONTROL.MODE` (`CBMode`). Only `CB_NORMAL` draws through the shader.
    pub fn mode(&self) -> u32 {
        f::cb_color_control::MODE.get(self.color_control)
    }
}

/// Shader input/output plumbing between VS, PS and the colour/depth exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShaderIo {
    /// `SPI_VS_OUT_CONFIG`.
    pub vs_out_config: u32,
    /// `SPI_SHADER_POS_FORMAT`.
    pub pos_format: u32,
    /// `SPI_PS_INPUT_ENA`.
    pub ps_input_ena: u32,
    /// `SPI_PS_INPUT_ADDR`.
    pub ps_input_addr: u32,
    /// `SPI_PS_IN_CONTROL`.
    pub ps_in_control: u32,
    /// `SPI_BARYC_CNTL`.
    pub baryc_cntl: u32,
    /// `SPI_SHADER_Z_FORMAT`.
    pub z_format: u32,
    /// `SPI_SHADER_COL_FORMAT`.
    pub col_format: u32,
    /// `SPI_PS_INPUT_CNTL_0..31`; only the first `NUM_INTERP` are required.
    pub ps_input_cntl: [u32; PS_INPUT_SLOTS],
    /// `VGT_PRIMITIVEID_EN`; required only when the VS launch loads `v2`
    /// (`SPI_SHADER_PGM_RSRC1_VS.VGPR_COMP_CNT` >= 2), which it selects ([`crate::launch`]).
    pub primitive_id_en: u32,
}

impl ShaderIo {
    /// VS export parameters: `SPI_VS_OUT_CONFIG.VS_EXPORT_COUNT + 1`.
    pub fn vs_exports(&self) -> u32 {
        f::spi_vs_out_config::VS_EXPORT_COUNT.get(self.vs_out_config) + 1
    }
    /// PS interpolated inputs: `SPI_PS_IN_CONTROL.NUM_INTERP`.
    pub fn ps_inputs(&self) -> u32 {
        f::spi_ps_in_control::NUM_INTERP.get(self.ps_in_control)
    }
    /// `SPI_PS_INPUT_CNTL_<slot>.OFFSET`: which VS parameter PS input `slot` reads.
    pub fn ps_input_offset(&self, slot: usize) -> u32 {
        f::spi_ps_input_cntl_0::OFFSET.get(self.ps_input_cntl[slot])
    }
}

/// Geometry and tessellation stage parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeometryRegs {
    /// `VGT_GS_MODE`.
    pub gs_mode: u32,
    /// `VGT_GS_OUT_PRIM_TYPE`.
    pub gs_out_prim_type: u32,
    /// `VGT_GS_MAX_VERT_OUT`.
    pub gs_max_vert_out: u32,
    /// `VGT_GS_INSTANCE_CNT`.
    pub gs_instance_cnt: u32,
    /// `VGT_ESGS_RING_ITEMSIZE`.
    pub esgs_ring_itemsize: u32,
    /// `VGT_GSVS_RING_ITEMSIZE`.
    pub gsvs_ring_itemsize: u32,
    /// `VGT_GS_VERT_ITEMSIZE`.
    pub gs_vert_itemsize: u32,
    /// `VGT_LS_HS_CONFIG`.
    pub ls_hs_config: u32,
    /// `VGT_TF_PARAM`.
    pub tf_param: u32,
}

/// Something the draw needs that the state does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Missing {
    /// A register never written since the last `CLEAR_STATE` (or ever).
    Reg(u32),
    /// A packet-set value (`INDEX_TYPE`, `INDEX_BASE`, `NUM_INSTANCES`, `SET_BASE`).
    Packet(&'static str),
    /// User-data words a stage's `PGM_RSRC2.USER_SGPR` asks for beyond the 16
    /// `SPI_SHADER_USER_DATA_*` registers: no register holds them.
    UserData {
        /// Dword index of the stage's `PGM_RSRC2`.
        rsrc2: u32,
        /// `USER_SGPR`.
        count: u32,
    },
}

impl Missing {
    /// The register or packet name.
    pub fn name(&self) -> String {
        match *self {
            Missing::Reg(i) => catalog::name(i)
                .map(str::to_string)
                .unwrap_or_else(|| format!("reg {i:#x}")),
            Missing::Packet(p) => format!("{p} (packet)"),
            Missing::UserData { rsrc2, count } => format!(
                "{}.USER_SGPR = {count}: user data beyond {USER_DATA_SLOTS} registers",
                catalog::name(rsrc2).unwrap_or("PGM_RSRC2")
            ),
        }
    }
}

/// A field value outside its gfx7.json enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UnknownValue {
    /// Register dword index.
    pub reg: u32,
    /// Field name.
    pub field: &'static str,
    /// The value.
    pub value: u32,
}

/// Everything a draw runs with.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawState {
    /// The draw packet.
    pub draw: Draw,
    /// `VGT_SHADER_STAGES_EN`.
    pub stages_en: StagesEn,
    /// Active stages in pipeline order.
    pub shaders: Vec<Shader>,
    /// `VGT_PRIMITIVE_TYPE.PRIM_TYPE` (`VGT_DI_PRIM_TYPE`).
    pub primitive_type: u32,
    /// `VGT_INDX_OFFSET` (added to every index).
    pub index_offset: u32,
    /// Primitive restart index when `VGT_MULTI_PRIM_IB_RESET_EN` is set.
    pub restart_index: Option<u32>,
    /// Geometry and tessellation parameters (zero when those stages are off).
    pub geometry: GeometryRegs,
    /// Viewport 0.
    pub viewport: Viewport,
    /// Scissors.
    pub scissors: Scissors,
    /// Rasterizer.
    pub raster: Raster,
    /// Depth and stencil.
    pub depth: DepthStencil,
    /// Blend.
    pub blend: Blend,
    /// Colour targets the draw writes (`CB_TARGET_MASK` nibble non-zero and
    /// `CB_COLOR_CONTROL.MODE` = `CB_NORMAL`).
    pub targets: Vec<ColorTarget>,
    /// VS/PS interface.
    pub io: ShaderIo,
    /// The PS is bound at address 0 (GNM's null pixel shader); its I/O registers are not
    /// required.
    pub null_ps: bool,
    /// Registers and packet values the draw needs and the state lacks, sorted.
    pub missing: Vec<Missing>,
    /// Field values outside their enums.
    pub unknown: Vec<UnknownValue>,
}

impl DrawState {
    /// Nothing missing, nothing unknown.
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty() && self.unknown.is_empty()
    }

    /// The shader running `stage`, if active.
    pub fn shader(&self, stage: Stage) -> Option<&Shader> {
        self.shaders.iter().find(|s| s.stage == stage)
    }
}

/// Packet-set values a draw depends on (they are not registers in the shadow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PacketState {
    /// Last `INDEX_TYPE`.
    pub index_type: Option<u32>,
    /// Last `INDEX_BASE`.
    pub index_base: Option<u64>,
    /// Last `INDEX_BUFFER_SIZE`.
    pub index_buffer_size: Option<u32>,
    /// Last `NUM_INSTANCES`.
    pub num_instances: Option<u32>,
    /// Last `SET_BASE` with index 1 (draw/dispatch arguments).
    pub indirect_base: Option<u64>,
}

struct Reader<'a> {
    regs: &'a ShadowRegs,
    missing: Vec<Missing>,
    unknown: Vec<UnknownValue>,
}

impl Reader<'_> {
    /// A register the draw needs; zero and recorded as missing when unwritten.
    fn req(&mut self, index: u32) -> u32 {
        match self.regs.get(index) {
            Some(v) => {
                self.check(index, v);
                v
            }
            None => {
                self.missing.push(Missing::Reg(index));
                0
            }
        }
    }

    fn req_f(&mut self, index: u32) -> f32 {
        f32::from_bits(self.req(index))
    }

    /// A register read only when `needed`; zero otherwise.
    fn when(&mut self, needed: bool, index: u32) -> u32 {
        if needed {
            self.req(index)
        } else {
            self.regs.get(index).unwrap_or(0)
        }
    }

    fn check(&mut self, index: u32, v: u32) {
        if let Some(fields) = catalog::fields(index) {
            for fd in fields {
                let x = fd.get(v);
                if fd.is_unknown_value(x) {
                    self.unknown.push(UnknownValue {
                        reg: index,
                        field: fd.name,
                        value: x,
                    });
                }
            }
        }
    }

    fn packet<T>(&mut self, v: Option<T>, name: &'static str) -> Option<T> {
        if v.is_none() {
            self.missing.push(Missing::Packet(name));
        }
        v
    }
}

/// The draw-packet half of a draw, from an `Op`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawPacket {
    /// Kind and its addresses.
    pub kind: DrawKind,
    /// Count.
    pub count: u32,
    /// `VGT_DRAW_INITIATOR`.
    pub initiator: u32,
    /// Header predicate bit.
    pub predicate: bool,
}

impl DrawPacket {
    /// The draw described by a Type-3 packet, or `None` for any other packet.
    pub fn from_op(header: opgpu_pm4::Header, op: &opgpu_pm4::Op<'_>) -> Option<Self> {
        use opgpu_pm4::Op;
        let (kind, count, initiator) = match *op {
            Op::DrawIndexAuto { count, initiator } => (DrawKind::Auto, count, initiator),
            Op::DrawIndex2 {
                max_size,
                index_addr,
                count,
                initiator,
            } => (
                DrawKind::Index2 {
                    index_addr,
                    max_size,
                },
                count,
                initiator,
            ),
            Op::DrawIndexOffset2 {
                max_size,
                offset,
                count,
                initiator,
            } => (
                DrawKind::IndexOffset2 { offset, max_size },
                count,
                initiator,
            ),
            Op::DrawIndirect {
                indexed,
                data_offset,
                initiator,
                ..
            } => (
                DrawKind::Indirect {
                    indexed,
                    data_offset,
                },
                0,
                initiator,
            ),
            _ => return None,
        };
        Some(DrawPacket {
            kind,
            count,
            initiator,
            predicate: header.predicate(),
        })
    }
}

/// Derive the state `draw` runs with from `regs` and the packet-set values.
pub fn derive(regs: &ShadowRegs, packets: &PacketState, draw: DrawPacket) -> DrawState {
    let mut r = Reader {
        regs,
        missing: Vec::new(),
        unknown: Vec::new(),
    };

    let mut d = Draw {
        kind: draw.kind,
        count: draw.count,
        initiator: draw.initiator,
        predicate: draw.predicate,
        instances: 1,
        index_type: 0,
        index_base: 0,
        indirect_base: 0,
    };
    d.instances = r
        .packet(packets.num_instances, "NUM_INSTANCES")
        .unwrap_or(1)
        .max(1);
    // READ: AMD Southern Islands programming guide, 2.5.14 NUM_INSTANCES:
    // zero is treated as one. Normalize here for every draw consumer; packet
    // state remains raw for captures. shadPS4's VgtNumInstances agrees:
    // https://docs.amd.com/api/khub/documents/4PO~rq7sSJAnJnJ8mFQ3HQ/content
    // https://github.com/shadps4-emu/shadPS4/blob/main/src/video_core/amdgpu/regs_vertex.h
    if d.indexed() {
        d.index_type = r.packet(packets.index_type, "INDEX_TYPE").unwrap_or(0);
    }
    if matches!(d.kind, DrawKind::IndexOffset2 { .. }) {
        d.index_base = r.packet(packets.index_base, "INDEX_BASE").unwrap_or(0);
    }
    if matches!(d.kind, DrawKind::Indirect { .. }) {
        d.indirect_base = r.packet(packets.indirect_base, "SET_BASE").unwrap_or(0);
    }

    let stages_en = StagesEn(r.req(reg::VGT_SHADER_STAGES_EN));
    let mut shaders = Vec::new();
    for stage in stages_en.active() {
        let sr = stage.regs();
        let pgm_lo = r.req(sr.pgm_lo);
        let pgm_hi = r.req(sr.pgm_hi);
        let rsrc1 = r.req(sr.rsrc1);
        let rsrc2 = r.req(sr.rsrc2);
        let count = f::spi_shader_pgm_rsrc2_vs::USER_SGPR.get(rsrc2);
        if count as usize > USER_DATA_SLOTS {
            r.missing.push(Missing::UserData {
                rsrc2: sr.rsrc2,
                count,
            });
        }
        let n = (count as usize).min(USER_DATA_SLOTS);
        let user_data = (0..n).map(|i| r.req(sr.user_data_0 + i as u32)).collect();
        shaders.push(Shader {
            stage,
            addr: program_addr(pgm_lo, pgm_hi),
            rsrc1,
            rsrc2,
            user_data,
        });
    }

    let null_ps = shaders.iter().any(|s| s.stage == Stage::Ps && s.addr == 0);
    let primitive_type = f::vgt_primitive_type::PRIM_TYPE.get(r.req(reg::VGT_PRIMITIVE_TYPE));
    let (index_offset, restart_index) = if d.indexed() {
        let off = r.req(reg::VGT_INDX_OFFSET);
        let en =
            f::vgt_multi_prim_ib_reset_en::RESET_EN.is_set(r.req(reg::VGT_MULTI_PRIM_IB_RESET_EN));
        (off, en.then(|| r.req(reg::VGT_MULTI_PRIM_IB_RESET_INDX)))
    } else {
        (0, None)
    };

    let gs = stages_en.gs();
    let tess = stages_en.hs();
    let geometry = GeometryRegs {
        gs_mode: r.when(gs, reg::VGT_GS_MODE),
        gs_out_prim_type: r.when(gs, reg::VGT_GS_OUT_PRIM_TYPE),
        gs_max_vert_out: r.when(gs, reg::VGT_GS_MAX_VERT_OUT),
        gs_instance_cnt: r.when(gs, reg::VGT_GS_INSTANCE_CNT),
        esgs_ring_itemsize: r.when(gs, reg::VGT_ESGS_RING_ITEMSIZE),
        gsvs_ring_itemsize: r.when(gs, reg::VGT_GSVS_RING_ITEMSIZE),
        gs_vert_itemsize: r.when(gs, reg::VGT_GS_VERT_ITEMSIZE),
        ls_hs_config: r.when(tess, reg::VGT_LS_HS_CONFIG),
        tf_param: r.when(tess, reg::VGT_TF_PARAM),
    };

    let viewport = Viewport {
        xscale: r.req_f(reg::PA_CL_VPORT_XSCALE),
        xoffset: r.req_f(reg::PA_CL_VPORT_XOFFSET),
        yscale: r.req_f(reg::PA_CL_VPORT_YSCALE),
        yoffset: r.req_f(reg::PA_CL_VPORT_YOFFSET),
        zscale: r.req_f(reg::PA_CL_VPORT_ZSCALE),
        zoffset: r.req_f(reg::PA_CL_VPORT_ZOFFSET),
        vte_cntl: r.req(reg::PA_CL_VTE_CNTL),
        clip_cntl: r.req(reg::PA_CL_CLIP_CNTL),
        zmin: r.req_f(reg::PA_SC_VPORT_ZMIN_0),
        zmax: r.req_f(reg::PA_SC_VPORT_ZMAX_0),
    };

    let sc_mode_cntl_0 = r.req(reg::PA_SC_MODE_CNTL_0);
    let tl = f::pa_sc_screen_scissor_tl::TL_X;
    let screen = {
        let a = r.req(reg::PA_SC_SCREEN_SCISSOR_TL);
        let b = r.req(reg::PA_SC_SCREEN_SCISSOR_BR);
        Rect::from_tl_br(
            a,
            b,
            tl,
            f::pa_sc_screen_scissor_tl::TL_Y,
            f::pa_sc_screen_scissor_br::BR_X,
            f::pa_sc_screen_scissor_br::BR_Y,
        )
    };
    let generic_rect = |r: &mut Reader<'_>, t: u32, b: u32| {
        let a = r.req(t);
        let c = r.req(b);
        Rect::from_tl_br(
            a,
            c,
            f::pa_sc_generic_scissor_tl::TL_X,
            f::pa_sc_generic_scissor_tl::TL_Y,
            f::pa_sc_cliprect_0_br::BR_X,
            f::pa_sc_cliprect_0_br::BR_Y,
        )
    };
    let window = generic_rect(
        &mut r,
        reg::PA_SC_WINDOW_SCISSOR_TL,
        reg::PA_SC_WINDOW_SCISSOR_BR,
    );
    let generic = generic_rect(
        &mut r,
        reg::PA_SC_GENERIC_SCISSOR_TL,
        reg::PA_SC_GENERIC_SCISSOR_BR,
    );
    let vport_on = f::pa_sc_mode_cntl_0::VPORT_SCISSOR_ENABLE.is_set(sc_mode_cntl_0);
    let viewport_rect = if vport_on {
        generic_rect(
            &mut r,
            reg::PA_SC_VPORT_SCISSOR_0_TL,
            reg::PA_SC_VPORT_SCISSOR_0_BR,
        )
    } else {
        Rect::default()
    };
    let wo = r.req(reg::PA_SC_WINDOW_OFFSET);
    let scissors = Scissors {
        screen,
        window,
        generic,
        viewport: viewport_rect,
        window_offset: (
            f::pa_sc_window_offset::WINDOW_X_OFFSET.get(wo) as u16 as i16,
            f::pa_sc_window_offset::WINDOW_Y_OFFSET.get(wo) as u16 as i16,
        ),
        viewport_enable: vport_on,
    };

    let su = r.req(reg::PA_SU_SC_MODE_CNTL);
    let poly_on = f::pa_su_sc_mode_cntl::POLY_OFFSET_FRONT_ENABLE.is_set(su)
        || f::pa_su_sc_mode_cntl::POLY_OFFSET_BACK_ENABLE.is_set(su)
        || f::pa_su_sc_mode_cntl::POLY_OFFSET_PARA_ENABLE.is_set(su);
    let raster = Raster {
        su_sc_mode_cntl: su,
        poly_offset: [
            f32::from_bits(r.when(poly_on, reg::PA_SU_POLY_OFFSET_FRONT_SCALE)),
            f32::from_bits(r.when(poly_on, reg::PA_SU_POLY_OFFSET_FRONT_OFFSET)),
            f32::from_bits(r.when(poly_on, reg::PA_SU_POLY_OFFSET_BACK_SCALE)),
            f32::from_bits(r.when(poly_on, reg::PA_SU_POLY_OFFSET_BACK_OFFSET)),
        ],
        poly_offset_db_fmt_cntl: r.when(poly_on, reg::PA_SU_POLY_OFFSET_DB_FMT_CNTL),
        sc_mode_cntl_0,
        sc_mode_cntl_1: r.req(reg::PA_SC_MODE_CNTL_1),
        aa_config: r.req(reg::PA_SC_AA_CONFIG),
        vs_out_cntl: r.req(reg::PA_CL_VS_OUT_CNTL),
    };

    let depth_control = r.req(reg::DB_DEPTH_CONTROL);
    let stencil_on = f::db_depth_control::STENCIL_ENABLE.is_set(depth_control);
    let bounds_on = f::db_depth_control::DEPTH_BOUNDS_ENABLE.is_set(depth_control);
    let z_info = r.req(reg::DB_Z_INFO);
    let stencil_info = r.req(reg::DB_STENCIL_INFO);
    let has_z = f::db_z_info::FORMAT.get(z_info) != enums::zformat::Z_INVALID;
    let has_s =
        f::db_stencil_info::FORMAT.get(stencil_info) != enums::stencil_format::STENCIL_INVALID;
    let target = (has_z || has_s).then(|| {
        let htile = f::db_z_info::TILE_SURFACE_ENABLE.is_set(z_info);
        DepthTarget {
            z_info,
            stencil_info,
            depth_info: r.req(reg::DB_DEPTH_INFO),
            z_read_base: r.when(has_z, reg::DB_Z_READ_BASE),
            z_write_base: r.when(has_z, reg::DB_Z_WRITE_BASE),
            stencil_read_base: r.when(has_s, reg::DB_STENCIL_READ_BASE),
            stencil_write_base: r.when(has_s, reg::DB_STENCIL_WRITE_BASE),
            size: r.req(reg::DB_DEPTH_SIZE),
            slice: r.req(reg::DB_DEPTH_SLICE),
            view: r.req(reg::DB_DEPTH_VIEW),
            htile_base: r.when(htile, reg::DB_HTILE_DATA_BASE),
        }
    });
    let depth = DepthStencil {
        depth_control,
        stencil_control: r.when(stencil_on, reg::DB_STENCIL_CONTROL),
        stencil_ref_mask: r.when(stencil_on, reg::DB_STENCILREFMASK),
        stencil_ref_mask_bf: r.when(stencil_on, reg::DB_STENCILREFMASK_BF),
        render_control: r.req(reg::DB_RENDER_CONTROL),
        shader_control: r.req(reg::DB_SHADER_CONTROL),
        bounds: (
            f32::from_bits(r.when(bounds_on, reg::DB_DEPTH_BOUNDS_MIN)),
            f32::from_bits(r.when(bounds_on, reg::DB_DEPTH_BOUNDS_MAX)),
        ),
        depth_clear: f32::from_bits(regs.get(reg::DB_DEPTH_CLEAR).unwrap_or(0)),
        stencil_clear: regs.get(reg::DB_STENCIL_CLEAR).unwrap_or(0),
        target,
    };

    let color_control = r.req(reg::CB_COLOR_CONTROL);
    let target_mask = r.req(reg::CB_TARGET_MASK);
    let shader_mask = r.req(reg::CB_SHADER_MASK);
    let normal = f::cb_color_control::MODE.get(color_control) == enums::cbmode::CB_NORMAL;
    let mut targets = Vec::new();
    if normal {
        for t in 0..COLOR_TARGETS {
            let nib = ((target_mask >> (4 * t)) & 0xF) as u8;
            if nib == 0 {
                continue;
            }
            // A slot whose INFO.FORMAT is COLOR_INVALID is unbound even with mask bits set:
            // radeonsi writes exactly that for an empty slot (si_emit_framebuffer_state).
            let info = r.req(cb_color(reg::CB_COLOR0_INFO, t));
            if f::cb_color0_info::FORMAT.get(info) == enums::color_format::COLOR_INVALID {
                continue;
            }
            targets.push(ColorTarget {
                slot: t as u8,
                base: r.req(cb_color(reg::CB_COLOR0_BASE, t)),
                pitch: r.req(cb_color(reg::CB_COLOR0_PITCH, t)),
                slice: r.req(cb_color(reg::CB_COLOR0_SLICE, t)),
                view: r.req(cb_color(reg::CB_COLOR0_VIEW, t)),
                info,
                attrib: r.req(cb_color(reg::CB_COLOR0_ATTRIB, t)),
                blend: r.req(cb_blend_control(t)),
                write_mask: nib,
            });
        }
    }
    let any_constant = targets
        .iter()
        .any(|t| t.blend_enabled() && uses_blend_constant(t.blend));
    let blend = Blend {
        color_control,
        target_mask,
        shader_mask,
        constant: [
            f32::from_bits(r.when(any_constant, reg::CB_BLEND_RED)),
            f32::from_bits(r.when(any_constant, reg::CB_BLEND_GREEN)),
            f32::from_bits(r.when(any_constant, reg::CB_BLEND_BLUE)),
            f32::from_bits(r.when(any_constant, reg::CB_BLEND_ALPHA)),
        ],
    };

    // A PS bound at address 0 is GNM's null pixel shader (depth-only passes; Little
    // Nightmares binds it with the CB disabled). Its input/output registers are then left
    // at whatever CLEAR_STATE set, so they are not required (ASSUMED: the SPI launches no
    // PS waves for it; docs/research/port-drawstate.md).
    let ps = !null_ps;
    let ps_in_control = r.when(ps, reg::SPI_PS_IN_CONTROL);
    let num_interp =
        (f::spi_ps_in_control::NUM_INTERP.get(ps_in_control) as usize).min(PS_INPUT_SLOTS);
    let mut ps_input_cntl = [0u32; PS_INPUT_SLOTS];
    for (s, slot) in ps_input_cntl.iter_mut().enumerate() {
        *slot = r.when(ps && s < num_interp, spi_ps_input_cntl(s));
    }
    let vs_loads_v2 = shaders.iter().any(|s| {
        s.stage == Stage::Vs && f::spi_shader_pgm_rsrc1_vs::VGPR_COMP_CNT.get(s.rsrc1) >= 2
    });
    let io = ShaderIo {
        vs_out_config: r.req(reg::SPI_VS_OUT_CONFIG),
        pos_format: r.req(reg::SPI_SHADER_POS_FORMAT),
        ps_input_ena: r.when(ps, reg::SPI_PS_INPUT_ENA),
        ps_input_addr: r.when(ps, reg::SPI_PS_INPUT_ADDR),
        ps_in_control,
        baryc_cntl: r.when(ps, reg::SPI_BARYC_CNTL),
        z_format: r.when(ps, reg::SPI_SHADER_Z_FORMAT),
        col_format: r.when(ps, reg::SPI_SHADER_COL_FORMAT),
        ps_input_cntl,
        primitive_id_en: r.when(vs_loads_v2, reg::VGT_PRIMITIVEID_EN),
    };

    let mut missing = r.missing;
    missing.sort();
    missing.dedup();
    let mut unknown = r.unknown;
    unknown.dedup();
    DrawState {
        draw: d,
        stages_en,
        shaders,
        primitive_type,
        index_offset,
        restart_index,
        geometry,
        viewport,
        scissors,
        raster,
        depth,
        blend,
        targets,
        io,
        null_ps,
        missing,
        unknown,
    }
}
