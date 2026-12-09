// SPDX-License-Identifier: BSD-2-Clause
//! Colour target formats beyond RGBA8 (S35 batches 3a and 3b) and multiple
//! render targets (S35 MRT): CB format/number/swap
//! decoding, the pixel-shader export formats each target admits, and the CB
//! blend controls Vulkan can reproduce. Everything outside is an explicit
//! refusal. RGBA8 keeps its historical admission in `validate_state` and does
//! no work here.
//!
//! Sources (re-derived, not copied from unemups4):
//! - CB `FORMAT`/`NUMBER_TYPE`/`COMP_SWAP` values: drawstate's gfx7 register
//!   catalogue (Mesa `src/amd/registers/gfx7.json`).
//! - Component order: Mesa `ac_formats.c` `ac_translate_colorswap`, where
//!   `SWAP_STD` places component 0 lowest (X, XY, XYZW), i.e. the Vulkan order
//!   of R8, R16, R16G16, R32 and R16G16B16A16.
//! - Export formats: Mesa `ac_shader_util.c` `ac_choose_spi_color_formats`
//!   (GFX7 has no RB+, so `COLOR_8` may use 32_R) plus 32_ABGR, which carries
//!   every component and is already admitted for RGBA8.
//! - `BLEND_CLAMP`, `ROUND_MODE`: Mesa `ac_descriptors.c`
//!   `ac_init_cb_surface` sets BLEND_CLAMP for normalized types only and
//!   ROUND_MODE for every non-normalized type. Vulkan clamps blend inputs of
//!   fixed-point attachments only (spec "Blending").
//! - Missing destination alpha: Vulkan substitutes (0,0,0,1) ("Component
//!   Substitution"); Mesa sets `CB_COLOR_ATTRIB.FORCE_DST_ALPHA_1` for formats
//!   without alpha, so a guest without it has no defined destination alpha.
//! - AMD SI 3D Register Reference, DB_ALPHA_TO_MASK: coverage is ANDed with
//!   an alpha-derived mask unless DB_SHADER_CONTROL.ALPHA_TO_MASK_DISABLE.
//!   Vulkan's alpha-to-coverage algorithm does not specify the GCN dither.
use super::{skip, DrawError};
use opgpu_drawstate::{
    regs::{enums, fields},
    state::{ColorTarget, DrawState},
};
use opgpu_vulkan::ColourFormat;

/// Host storage of a CB target, or None for an unadmitted combination.
pub(crate) fn storage(format: u32, number: u32, swap: u32) -> Option<ColourFormat> {
    use enums::{color_format as c, surface_number as n, surface_swap as s};
    Some(match (format, number, swap) {
        (c::COLOR_8_8_8_8, n::NUMBER_UNORM, s::SWAP_STD | s::SWAP_ALT) => ColourFormat::Bgra8,
        (c::COLOR_8, n::NUMBER_UNORM, s::SWAP_STD) => ColourFormat::R8Unorm,
        (c::COLOR_16, n::NUMBER_FLOAT, s::SWAP_STD) => ColourFormat::R16Float,
        (c::COLOR_16_16, n::NUMBER_UNORM, s::SWAP_STD) => ColourFormat::Rg16Unorm,
        (c::COLOR_32, n::NUMBER_FLOAT, s::SWAP_STD) => ColourFormat::R32Float,
        (c::COLOR_16_16_16_16, n::NUMBER_FLOAT, s::SWAP_STD) => ColourFormat::Rgba16Float,
        // Little Nightmares: Mesa ac_get_cb_format maps R16G16_FLOAT to
        // COLOR_16_16 FLOAT with SWAP_STD (XY).
        (c::COLOR_16_16, n::NUMBER_FLOAT, s::SWAP_STD) => ColourFormat::Rg16Float,
        // S35 batch 3b: Mesa ac_get_cb_format / ac_translate_colorswap map
        // R11G11B10_FLOAT, R10G10B10A2_UNORM, R32G32_FLOAT and
        // R32G32B32A32_FLOAT to these formats with SWAP_STD.
        (c::COLOR_10_11_11, n::NUMBER_FLOAT, s::SWAP_STD) => ColourFormat::B10G11R11Float,
        (c::COLOR_2_10_10_10, n::NUMBER_UNORM, s::SWAP_STD) => ColourFormat::A2B10G10R10Unorm,
        (c::COLOR_32_32, n::NUMBER_FLOAT, s::SWAP_STD) => ColourFormat::Rg32Float,
        (c::COLOR_32_32_32_32, n::NUMBER_FLOAT, s::SWAP_STD) => ColourFormat::Rgba32Float,
        // Accepted gap (ADR-019 amendment 2026-12-09, chapter 09 "sRGB render
        // targets"): the host encodes linear exports; R, G, B within one code
        // of GCN, alpha exact. Both swaps store raw bytes (Little Nightmares'
        // GBuffer slot 3 is SWAP_ALT). Blending stays refused in `validate`.
        (c::COLOR_8_8_8_8, n::NUMBER_SRGB, s::SWAP_STD) => ColourFormat::Rgba8Srgb,
        (c::COLOR_8_8_8_8, n::NUMBER_SRGB, s::SWAP_ALT) => ColourFormat::Bgra8Srgb,
        _ => return None,
    })
}

/// The coarse refusal `skipped_target_format_or_blend` is split into the
/// sub-reasons of `storage_refusal`, `color_control_refusal` and
/// `draw::target_format_refusal`. Each keeps that key as a prefix, so
/// consumers that match the prefix still see them (S35 MRT targets,
/// `docs/research/s35-mrt-targets.md`).
///
/// Named sub-reason of a CB `FORMAT`/`NUMBER_TYPE`/`COMP_SWAP` that
/// `storage` refuses. Only refused draws pay for it.
/// - `_comp_swap`: a format/number pair that is admitted with another swap
///   (also `COLOR_8_8_8_8` SRGB with a reversed swap).
/// - `_srgb`: `NUMBER_SRGB` on a format other than `COLOR_8_8_8_8`; the
///   accepted sRGB gap covers only that format.
/// - `_number_type`: a format that is admitted with another number type.
/// - `_format`: a format without any admitted host storage.
pub(crate) fn storage_refusal(format: u32, number: u32) -> &'static str {
    if (0..4).any(|s| storage(format, number, s).is_some()) {
        "skipped_target_format_or_blend_comp_swap"
    } else if number == enums::surface_number::NUMBER_SRGB {
        "skipped_target_format_or_blend_srgb"
    } else if (0..8).any(|n| (0..4).any(|s| storage(format, n, s).is_some())) {
        "skipped_target_format_or_blend_number_type"
    } else {
        "skipped_target_format_or_blend_format"
    }
}

/// `CB_COLOR_CONTROL` that ordinary colour draws admit: no degamma,
/// `MODE=CB_NORMAL`, `ROP3=COPY` (0xcc). Colour-block modes are dispatched
/// before this gate (`colour_block::operation`).
pub(crate) const COLOR_CONTROL_NORMAL_COPY: u32 = 0x00cc_0010;

/// Named sub-reason of any other `CB_COLOR_CONTROL`: `_degamma`
/// (DEGAMMA_ENABLE), `_rop3` (a ROP other than COPY: Vulkan logic ops are not
/// part of the host contract), `_cb_mode` (MODE other than CB_NORMAL, e.g.
/// CB_DISABLE with a bound target) and `_color_control` (reserved bits).
pub(crate) fn color_control_refusal(color_control: u32) -> Option<&'static str> {
    use fields::cb_color_control as f;
    if color_control == COLOR_CONTROL_NORMAL_COPY {
        None
    } else if f::DEGAMMA_ENABLE.is_set(color_control) {
        Some("skipped_target_format_or_blend_degamma")
    } else if f::ROP3.get(color_control) != enums::rop3::ROP3_COPY {
        Some("skipped_target_format_or_blend_rop3")
    } else if f::MODE.get(color_control) != enums::cbmode::CB_NORMAL {
        Some("skipped_target_format_or_blend_cb_mode")
    } else {
        Some("skipped_target_format_or_blend_color_control")
    }
}

/// Slice view of a colour target (`CB_COLOR*_VIEW`). One slice is admitted: the target
/// resolves from its first slice (`opgpu_surface::resolve::color_target`, exact for every
/// layout `opgpu_tiling::Layout::slice_view` admits), so a cube face or array layer renders
/// like slice 0 of its own surface. Several slices require layered rendering and are a
/// named refusal. Slice 0 alone (Celeste) costs one comparison.
pub(crate) fn slice_refusal(t: &ColorTarget) -> Option<&'static str> {
    match t.slices() {
        (0, 1) => None,
        (_, 1) => match opgpu_surface::resolve::color_target(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            t,
        ) {
            Err(opgpu_surface::resolve::Refusal::SliceView(_)) => {
                Some("skipped_target_slice_layout")
            }
            // Other layout refusals keep their draw-time name (skipped_target_layout).
            _ => None,
        },
        _ => Some("skipped_target_slice_view"),
    }
}

/// Slice view of a colour target of a layered GS copy draw (`draw_gs.rs`): any number
/// of slices. The target resolves every slice of its view from the first
/// (`opgpu_surface::resolve::color_target`); the host attaches them as array layers and
/// the copy shader's layer selects one per primitive.
pub(crate) fn layered_slice_refusal(t: &ColorTarget) -> Option<&'static str> {
    match opgpu_surface::resolve::color_target(
        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
        t,
    ) {
        Err(opgpu_surface::resolve::Refusal::SliceView(_)) => Some("skipped_target_slice_layout"),
        // Other layout refusals keep their draw-time name (skipped_target_layout).
        _ => None,
    }
}

pub(crate) fn target_storage(t: &ColorTarget) -> Option<ColourFormat> {
    storage(t.format(), t.number_type(), t.comp_swap())
}

/// Host storage of a resolved colour surface with its CB swap.
pub(crate) fn surface_storage(
    surface: &opgpu_surface::resolve::Resolved,
    swap: u32,
) -> Option<ColourFormat> {
    storage(surface.format.data_format, surface.format.num_format, swap)
}

/// Mark a colour transfer plan with its host storage. Only RGBA8 `SWAP_STD`
/// permutes components (into the BGRA image); every other format is raw.
pub(crate) fn plan_colour(
    plan: &mut opgpu_vulkan::TransferPlan,
    surface: &opgpu_surface::resolve::Resolved,
    swap: u32,
) -> Result<(), String> {
    let format = surface_storage(surface, swap).ok_or("colour target storage format")?;
    plan.colour = format;
    plan.swap_rb = format == ColourFormat::Bgra8 && swap == enums::surface_swap::SWAP_STD;
    Ok(())
}

/// Whether the CPU path must permute RGBA8 bytes for this resident.
pub(crate) fn swaps_components(surface: &opgpu_surface::resolve::Resolved, swap: u32) -> bool {
    surface_storage(surface, swap) == Some(ColourFormat::Bgra8)
        && swap == enums::surface_swap::SWAP_STD
}

/// Candidate `SPI_SHADER_COL_FORMAT` values (MRT0 nibble, others ZERO) for
/// each target. Every listed format has an export lowering in shader.rs;
/// `validate` also checks effective CB state, including half-target rounding.
pub(crate) fn export_formats(format: ColourFormat) -> &'static [u32] {
    use enums::spi_shader_ex_format as e;
    match format {
        // RGBA8 is admitted by the historical rule in validate_state.
        ColourFormat::Bgra8 => &[e::SPI_SHADER_FP16_ABGR, e::SPI_SHADER_32_ABGR],
        ColourFormat::R8Unorm => &[
            e::SPI_SHADER_32_R,
            e::SPI_SHADER_FP16_ABGR,
            e::SPI_SHADER_32_ABGR,
        ],
        // Mesa chooses FP16_ABGR for a float COLOR_16 and 32_R / 32_AR for the
        // blendable exports of COLOR_16 with SWAP_STD (its UNORM/SNORM rows): the
        // CB converts 32-bit components into a 16-bit target. Little Nightmares
        // exports 32_R to R16F (S35 ln10). Conversion rounding: `validate`.
        ColourFormat::R16Float => &[
            e::SPI_SHADER_32_R,
            e::SPI_SHADER_32_AR,
            e::SPI_SHADER_FP16_ABGR,
            e::SPI_SHADER_32_ABGR,
        ],
        // Mesa: FLOAT 16-bit formats export FP16_ABGR for every use.
        ColourFormat::Rg16Float | ColourFormat::Rgba16Float => {
            &[e::SPI_SHADER_FP16_ABGR, e::SPI_SHADER_32_ABGR]
        }
        ColourFormat::Rg16Unorm => &[
            e::SPI_SHADER_32_GR,
            e::SPI_SHADER_UNORM16_ABGR,
            e::SPI_SHADER_32_ABGR,
        ],
        ColourFormat::R32Float => &[
            e::SPI_SHADER_32_R,
            e::SPI_SHADER_32_AR,
            e::SPI_SHADER_32_ABGR,
        ],
        // Mesa: the packed 10/11-bit formats export FP16_ABGR for every
        // use (normal, alpha, blend); 32_ABGR carries every component too.
        ColourFormat::B10G11R11Float | ColourFormat::A2B10G10R10Unorm => {
            &[e::SPI_SHADER_FP16_ABGR, e::SPI_SHADER_32_ABGR]
        }
        // COLOR_32_32 SWAP_STD: 32_GR normal/blend, 32_ABGR with alpha.
        ColourFormat::Rg32Float => &[e::SPI_SHADER_32_GR, e::SPI_SHADER_32_ABGR],
        ColourFormat::Rgba32Float => &[e::SPI_SHADER_32_ABGR],
        // As RGBA8: the export carries every component as a linear value
        // (FP16 or 32-bit); the host attachment encodes R, G and B.
        ColourFormat::Rgba8Srgb | ColourFormat::Bgra8Srgb => {
            &[e::SPI_SHADER_FP16_ABGR, e::SPI_SHADER_32_ABGR]
        }
    }
}

/// Float storage narrower than an f32 export: converting an export or a
/// blend result to it can round (Vulkan "Floating-Point Format Conversions").
fn narrow_float(format: ColourFormat) -> bool {
    matches!(
        format,
        ColourFormat::R16Float
            | ColourFormat::Rg16Float
            | ColourFormat::Rgba16Float
            | ColourFormat::B10G11R11Float
    )
}

/// The GCN ROUND_TRUNCATE conversion the shader performs for a slot with
/// this storage and export nibble (`shader::EXPORT_ROUND_*`), or NONE when
/// the host attachment stores the exported value unchanged.
fn rounding(format: ColourFormat, col_format: u32) -> u32 {
    use crate::shader as s;
    match format {
        ColourFormat::R16Float | ColourFormat::Rg16Float | ColourFormat::Rgba16Float
            if col_format != enums::spi_shader_ex_format::SPI_SHADER_FP16_ABGR =>
        {
            s::EXPORT_ROUND_HALF_TRUNCATE
        }
        ColourFormat::B10G11R11Float => s::EXPORT_ROUND_UFLOAT_11_11_10_TRUNCATE,
        _ => s::EXPORT_ROUND_NONE,
    }
}

/// Per-slot export rounding nibbles of a draw for `GraphicsAbi`, after
/// admission (which refuses every slot that would need another mode).
/// Zero for RGBA8 and for every other target that stores exports as is.
/// Zero for a blending slot too: GCN blends the unrounded 32-bit source and
/// converts the blend result, so the shader exports full precision and the
/// host blend converts (accepted gap of at most one ulp, ADR-019 amendment
/// 2026-12-08).
pub(crate) fn export_rounding(d: &DrawState) -> u32 {
    let mrt = is_mrt(d);
    d.targets.iter().fold(0, |acc, t| {
        let nibble = if mrt {
            slot_export(d.io.col_format, t.slot)
        } else {
            d.io.col_format
        };
        match target_storage(t) {
            Some(ColourFormat::Bgra8) | None => acc,
            Some(_) if t.blend_enabled() => acc,
            Some(format) => acc | rounding(format, nibble) << (4 * u32::from(t.slot)),
        }
    })
}

fn exports_alpha(col_format: u32) -> bool {
    use enums::spi_shader_ex_format as e;
    !matches!(col_format, e::SPI_SHADER_32_R | e::SPI_SHADER_32_GR)
}

fn reads(blend: u32, factors: &[u32]) -> bool {
    use fields::cb_blend0_control as c;
    [c::COLOR_SRCBLEND, c::COLOR_DESTBLEND]
        .iter()
        .any(|f| factors.contains(&f.get(blend)))
}

/// Admission of one target beyond its storage format: a single non-RGBA8
/// target, or any slot of an MRT draw. `col_format` is the target's
/// SPI_SHADER_COL_FORMAT nibble; `alpha_to_mask` is the draw's effective
/// alpha-to-mask state (`alpha_to_mask`).
pub(crate) fn validate(
    t: &ColorTarget,
    format: ColourFormat,
    col_format: u32,
    alpha_to_mask: bool,
) -> Result<(), DrawError> {
    use enums::blend_op as b;
    if !export_formats(format).contains(&col_format) {
        return skip("skipped_target_export_format");
    }
    // The accepted sRGB gap covers unblended draws only: a blend reads the
    // destination through the host's sRGB decode and re-encodes the result,
    // which the gap does not bound (ADR-019 amendment 2026-12-09).
    if format.is_srgb() && t.blend_enabled() {
        return skip("skipped_target_format_or_blend_srgb_blend");
    }
    // GraphicsRecipe disables alpha-to-coverage, so effective alpha-to-mask
    // (also with an alpha-bearing export) is refused; see `alpha_to_mask`.
    if alpha_to_mask {
        return skip("skipped_target_alpha_to_mask");
    }
    // Vulkan blends against the attachment's stored alpha. Overriding it
    // on an alpha-bearing target needs blend translation, including the
    // separate alpha equation and SRC_ALPHA_SATURATE. Refuse until supported.
    if format.has_alpha()
        && t.blend_enabled()
        && fields::cb_color0_attrib::FORCE_DST_ALPHA_1.is_set(t.attrib)
    {
        return skip("skipped_CB_COLOR0_ATTRIB_FORCE_DST_ALPHA_1");
    }
    // GCN ROUND_MODE selects round-by-half (0) or truncate (1) when the CB
    // converts to the target format. Vulkan leaves float attachment
    // conversion rounding undefined ("Floating-Point Format Conversions")
    // but keeps exactly representable values. Only ROUND_TRUNCATE is
    // admitted: Mesa programs 1 for every float format, and the tie rule of
    // ROUND_BY_HALF is not established. Unblended, packed FP16 into a 16F
    // target needs no conversion; any other unblended narrow conversion is
    // done exactly by the shader (`export_rounding`). A blend result is
    // converted after blending, out of the shader's reach: the host blend
    // converts it, within one ulp of GCN (accepted gap, ADR-019 amendment
    // 2026-12-08), so every blended narrow-float slot needs ROUND_TRUNCATE.
    if narrow_float(format)
        && (t.blend_enabled() || rounding(format, col_format) != crate::shader::EXPORT_ROUND_NONE)
        && !fields::cb_color0_info::ROUND_MODE.is_set(t.info)
    {
        return skip("skipped_CB_COLOR0_INFO_ROUND_MODE");
    }
    if !t.blend_enabled() {
        return Ok(());
    }
    // Mesa: "UNORM16 and SNORM16 don't support blending"; it switches to
    // 32-bit exports whenever blending is on. Hardware result unknown.
    if col_format == enums::spi_shader_ex_format::SPI_SHADER_UNORM16_ABGR {
        return skip("skipped_target_export_blend");
    }
    // Vulkan clamps fixed-point blend inputs and never clamps float ones.
    if fields::cb_color0_info::BLEND_CLAMP.is_set(t.info) != !format.is_float() {
        return skip("skipped_CB_COLOR0_INFO_BLEND_CLAMP");
    }
    // Only colour factors reach a target without alpha. Partial 32-bit
    // exports deliver no source alpha to those factors.
    if !exports_alpha(col_format)
        && reads(
            t.blend,
            &[
                b::BLEND_SRC_ALPHA,
                b::BLEND_ONE_MINUS_SRC_ALPHA,
                b::BLEND_SRC_ALPHA_SATURATE,
                b::BLEND_BOTH_SRC_ALPHA,
                b::BLEND_BOTH_INV_SRC_ALPHA,
            ],
        )
    {
        return skip("skipped_target_export_source_alpha");
    }
    if !format.has_alpha()
        && !fields::cb_color0_attrib::FORCE_DST_ALPHA_1.is_set(t.attrib)
        && reads(
            t.blend,
            &[
                b::BLEND_DST_ALPHA,
                b::BLEND_ONE_MINUS_DST_ALPHA,
                b::BLEND_SRC_ALPHA_SATURATE,
            ],
        )
    {
        return skip("skipped_target_destination_alpha");
    }
    Ok(())
}

/// Effective GCN alpha-to-mask: `DB_ALPHA_TO_MASK.ALPHA_TO_MASK_ENABLE`
/// (unknown, so assumed on, when the register is unwritten) unless
/// `DB_SHADER_CONTROL.ALPHA_TO_MASK_DISABLE` overrides it. GraphicsRecipe
/// disables alpha-to-coverage, and Vulkan's algorithm does not specify the
/// GCN dither, so new colour paths refuse it. RGBA8 single targets keep their
/// historical admission and never call this.
pub(crate) fn effective_alpha_to_mask(d: &DrawState, db_alpha_to_mask: Option<u32>) -> bool {
    !fields::db_shader_control::ALPHA_TO_MASK_DISABLE.is_set(d.depth.shader_control)
        && db_alpha_to_mask.is_none_or(|v| v & 1 != 0)
}

/// A draw that needs the multiple-render-target path: a bound slot other
/// than 0, more than one bound slot, or pixel exports to slots above 0.
/// Everything else (Celeste's single slot-0 target) keeps the single-target
/// path; this is its only extra per-draw work.
pub(crate) fn is_mrt(d: &DrawState) -> bool {
    match d.targets.as_slice() {
        [] => false,
        [t] => t.slot != 0 || d.io.col_format >> 4 != 0,
        _ => true,
    }
}

/// `SPI_SHADER_COL_FORMAT` nibble of a CB slot.
pub(crate) fn slot_export(col_format: u32, slot: u8) -> u32 {
    (col_format >> (4 * u32::from(slot))) & 0xf
}

/// Components the CB writes for a bound slot: its `CB_TARGET_MASK` nibble
/// and its `CB_SHADER_MASK` nibble (radeonsi derives the latter from the
/// export formats; a component the shader does not export is not written).
pub(crate) fn slot_write_mask(d: &DrawState, t: &ColorTarget) -> u32 {
    u32::from(t.write_mask) & (d.blend.shader_mask >> (4 * u32::from(t.slot))) & 0xf
}

/// MRT targets that receive writes, in slot order. Bound slots whose
/// effective write mask is empty get no attachment (nothing is loaded,
/// written or published).
pub(crate) fn mrt_attachments(d: &DrawState) -> impl Iterator<Item = &ColorTarget> {
    d.targets.iter().filter(|t| slot_write_mask(d, t) != 0)
}

/// Admission of a multiple-render-target draw: every attached slot
/// separately under the single-target rules, with its own export format
/// nibble, blend control and write mask. Host and memory rules (formats,
/// independent blend, overlap, extents) are checked when the draw runs. A layered
/// GS copy draw (`layered`) admits multi-slice views (`layered_slice_refusal`).
pub(crate) fn validate_mrt(
    d: &DrawState,
    alpha_to_mask: Option<u32>,
    layered: bool,
) -> Result<(), DrawError> {
    let alpha_to_mask = effective_alpha_to_mask(d, alpha_to_mask);
    use enums::spi_shader_ex_format as e;
    if let Some(reason) = color_control_refusal(d.blend.color_control) {
        return skip(reason);
    }
    let mut attached = 0;
    for t in mrt_attachments(d) {
        attached += 1;
        let nibble = slot_export(d.io.col_format, t.slot);
        if nibble == e::SPI_SHADER_ZERO {
            return skip("skipped_mrt_target_without_export");
        }
        if t.info & 3 != 0 {
            return skip("skipped_CB_COLOR0_INFO_ENDIAN");
        }
        let Some(format) = target_storage(t) else {
            return skip(storage_refusal(t.format(), t.number_type()));
        };
        if t.info & (1 << 18) != 0 && !format.is_float() {
            return skip("skipped_CB_COLOR0_INFO_ROUND_MODE");
        }
        let slices = if layered {
            layered_slice_refusal(t)
        } else {
            slice_refusal(t)
        };
        if let Some(reason) = slices {
            return skip(reason);
        }
        if t.blend_enabled()
            && (fields::cb_color0_info::BLEND_OPT_DONT_RD_DST.get(t.info) >= 2
                || fields::cb_color0_info::BLEND_OPT_DISCARD_PIXEL.get(t.info) >= 2)
        {
            return skip("skipped_CB_COLOR0_INFO_BLEND_OPT");
        }
        opgpu_vulkan::BlendState::decode(t.blend, !t.blend_enabled()).map_err(DrawError::Skip)?;
        // Every slot, RGBA8 included (export_formats keeps the historical
        // FP16_ABGR / 32_ABGR rule), takes the full per-target CB rules:
        // export format, FORCE_DST_ALPHA_1, narrow-float ROUND_MODE,
        // BLEND_CLAMP and the alpha sources of its blend factors. A single
        // RGBA8 target keeps its historical admission (Celeste's cost).
        validate(t, format, nibble, false)?;
    }
    if attached == 0 {
        return skip("skipped_mrt_no_written_target");
    }
    // DB_ALPHA_TO_MASK takes MRT0's alpha and masks every target; the
    // backend has no alpha-to-coverage path. Same effective rule as a single
    // non-RGBA8 target (an unwritten enable is unknown), checked once after
    // the per-slot rules, so every slot (also RGBA8) is covered.
    if alpha_to_mask {
        return skip("skipped_mrt_alpha_to_mask");
    }
    Ok(())
}

/// Static export requirements of an MRT draw, as output masks (bit `1 + K` =
/// `mrtK`; exports are compacted, so `mrtK` is the K-th slot with an export
/// format): `required` holds each attached slot's export, `beyond` every
/// export index past the last formatted slot. Multiplicity across basic blocks
/// is checked per invocation by the compiled shader (shader_exports.rs).
pub(crate) fn mrt_export_requirement(d: &DrawState) -> (u16, u16) {
    let mut required = 0u16;
    let mut k = 0;
    for slot in 0..8u8 {
        if slot_export(d.io.col_format, slot) == 0 {
            continue;
        }
        if mrt_attachments(d).any(|t| t.slot == slot) {
            required |= 1 << (1 + k);
        }
        k += 1;
    }
    let beyond = (0x1feu16 >> (1 + k)) << (1 + k);
    (required, beyond)
}

#[cfg(test)]
mod tests {
    use super::*;
    use enums::{color_format as c, spi_shader_ex_format as e, surface_number as n};

    #[test]
    fn storage_admits_exactly_the_batch_formats_with_std_swap() {
        let admitted = [
            (c::COLOR_8, n::NUMBER_UNORM, ColourFormat::R8Unorm, 1),
            (c::COLOR_16, n::NUMBER_FLOAT, ColourFormat::R16Float, 2),
            (c::COLOR_16_16, n::NUMBER_UNORM, ColourFormat::Rg16Unorm, 4),
            (c::COLOR_32, n::NUMBER_FLOAT, ColourFormat::R32Float, 4),
            (
                c::COLOR_16_16_16_16,
                n::NUMBER_FLOAT,
                ColourFormat::Rgba16Float,
                8,
            ),
            (c::COLOR_16_16, n::NUMBER_FLOAT, ColourFormat::Rg16Float, 4),
            (
                c::COLOR_10_11_11,
                n::NUMBER_FLOAT,
                ColourFormat::B10G11R11Float,
                4,
            ),
            (
                c::COLOR_2_10_10_10,
                n::NUMBER_UNORM,
                ColourFormat::A2B10G10R10Unorm,
                4,
            ),
            (c::COLOR_32_32, n::NUMBER_FLOAT, ColourFormat::Rg32Float, 8),
            (
                c::COLOR_32_32_32_32,
                n::NUMBER_FLOAT,
                ColourFormat::Rgba32Float,
                16,
            ),
        ];
        for format in 0..32 {
            for number in 0..8 {
                for swap in 0..4 {
                    let got = storage(format, number, swap);
                    let want = if format == c::COLOR_8_8_8_8 && number == 0 && swap < 2 {
                        Some(ColourFormat::Bgra8)
                    } else if format == c::COLOR_8_8_8_8 && number == n::NUMBER_SRGB && swap < 2 {
                        Some([ColourFormat::Rgba8Srgb, ColourFormat::Bgra8Srgb][swap as usize])
                    } else {
                        admitted
                            .iter()
                            .find(|a| (a.0, a.1, 0) == (format, number, swap))
                            .map(|a| a.2)
                    };
                    assert_eq!(got, want, "format={format} number={number} swap={swap}");
                }
            }
        }
        // The texel size equals the CB element the surface layer addresses.
        for (format, _, storage, bytes) in admitted {
            assert_eq!(storage.bytes(), bytes);
            assert_eq!(
                opgpu_surface::format::color_element(format).unwrap().bytes as usize,
                bytes
            );
        }
        // The reversed packed layouts have no Vulkan storage format.
        for format in [c::COLOR_11_11_10, c::COLOR_10_10_10_2] {
            for number in 0..8 {
                assert_eq!(storage(format, number, 0), None);
            }
        }
        for (format, number) in [
            (c::COLOR_16, n::NUMBER_UNORM),
            (c::COLOR_16_16, n::NUMBER_SNORM),
            (c::COLOR_8, n::NUMBER_SRGB),
            (c::COLOR_32, n::NUMBER_UINT),
            (c::COLOR_16_16_16_16, n::NUMBER_UNORM),
            (c::COLOR_10_11_11, n::NUMBER_UNORM),
            (c::COLOR_2_10_10_10, n::NUMBER_FLOAT),
            (c::COLOR_2_10_10_10, n::NUMBER_SNORM),
            (c::COLOR_32_32, n::NUMBER_UINT),
            (c::COLOR_32_32_32_32, n::NUMBER_SINT),
        ] {
            assert_eq!(storage(format, number, 0), None);
        }
    }

    #[test]
    fn storage_refusals_name_their_cause_under_the_coarse_prefix() {
        use enums::surface_swap as s;
        for format in 0..32 {
            for number in 0..8 {
                for swap in 0..4 {
                    if storage(format, number, swap).is_some() {
                        continue;
                    }
                    let reason = storage_refusal(format, number);
                    assert!(reason.starts_with("skipped_target_format_or_blend_"));
                    let want = if (0..4).any(|w| storage(format, number, w).is_some()) {
                        "skipped_target_format_or_blend_comp_swap"
                    } else if number == n::NUMBER_SRGB {
                        "skipped_target_format_or_blend_srgb"
                    } else if (0..8).any(|m| (0..4).any(|w| storage(format, m, w).is_some())) {
                        "skipped_target_format_or_blend_number_type"
                    } else {
                        "skipped_target_format_or_blend_format"
                    };
                    assert_eq!(reason, want, "{format} {number} {swap}");
                }
            }
        }
        // Little Nightmares' GBuffer slot 3: COLOR_8_8_8_8 SRGB SWAP_ALT is
        // admitted (accepted gap); reversed swaps and other formats are not.
        assert_eq!(
            storage(c::COLOR_8_8_8_8, n::NUMBER_SRGB, s::SWAP_ALT),
            Some(ColourFormat::Bgra8Srgb)
        );
        assert_eq!(
            storage(c::COLOR_8_8_8_8, n::NUMBER_SRGB, s::SWAP_STD),
            Some(ColourFormat::Rgba8Srgb)
        );
        assert_eq!(
            storage(c::COLOR_8_8_8_8, n::NUMBER_SRGB, s::SWAP_STD_REV),
            None
        );
        assert_eq!(
            storage_refusal(c::COLOR_8_8_8_8, n::NUMBER_SRGB),
            "skipped_target_format_or_blend_comp_swap"
        );
        assert_eq!(
            storage_refusal(c::COLOR_8, n::NUMBER_SRGB),
            "skipped_target_format_or_blend_srgb"
        );
        assert_eq!(
            storage_refusal(c::COLOR_2_10_10_10, n::NUMBER_UNORM),
            "skipped_target_format_or_blend_comp_swap"
        );
        assert_eq!(
            storage_refusal(c::COLOR_16_16_16_16, n::NUMBER_UNORM),
            "skipped_target_format_or_blend_number_type"
        );
        assert_eq!(
            storage_refusal(c::COLOR_10_10_10_2, n::NUMBER_UNORM),
            "skipped_target_format_or_blend_format"
        );
    }

    #[test]
    fn color_control_refusals_are_named() {
        assert_eq!(color_control_refusal(COLOR_CONTROL_NORMAL_COPY), None);
        for (control, reason) in [
            (0x00cc_0018, "skipped_target_format_or_blend_degamma"),
            (0x0088_0010, "skipped_target_format_or_blend_rop3"),
            (0x00cc_0000, "skipped_target_format_or_blend_cb_mode"),
            (0x00cc_0020, "skipped_target_format_or_blend_cb_mode"),
            (0x01cc_0010, "skipped_target_format_or_blend_color_control"),
            (0x00cc_0011, "skipped_target_format_or_blend_color_control"),
        ] {
            assert_eq!(color_control_refusal(control), Some(reason), "{control:#x}");
        }
    }

    #[test]
    fn export_formats_follow_mesa_choices_plus_full_32_abgr() {
        assert_eq!(
            export_formats(ColourFormat::R8Unorm),
            [
                e::SPI_SHADER_32_R,
                e::SPI_SHADER_FP16_ABGR,
                e::SPI_SHADER_32_ABGR
            ]
        );
        assert_eq!(
            export_formats(ColourFormat::Rg16Unorm),
            [
                e::SPI_SHADER_32_GR,
                e::SPI_SHADER_UNORM16_ABGR,
                e::SPI_SHADER_32_ABGR
            ]
        );
        assert_eq!(
            export_formats(ColourFormat::R32Float),
            [
                e::SPI_SHADER_32_R,
                e::SPI_SHADER_32_AR,
                e::SPI_SHADER_32_ABGR
            ]
        );
        assert_eq!(
            export_formats(ColourFormat::R16Float),
            [
                e::SPI_SHADER_32_R,
                e::SPI_SHADER_32_AR,
                e::SPI_SHADER_FP16_ABGR,
                e::SPI_SHADER_32_ABGR
            ]
        );
        for f in [
            ColourFormat::Rg16Float,
            ColourFormat::Rgba16Float,
            ColourFormat::B10G11R11Float,
            ColourFormat::A2B10G10R10Unorm,
        ] {
            assert_eq!(
                export_formats(f),
                [e::SPI_SHADER_FP16_ABGR, e::SPI_SHADER_32_ABGR]
            );
        }
        assert_eq!(
            export_formats(ColourFormat::Rg32Float),
            [e::SPI_SHADER_32_GR, e::SPI_SHADER_32_ABGR]
        );
        assert_eq!(
            export_formats(ColourFormat::Rgba32Float),
            [e::SPI_SHADER_32_ABGR]
        );
        // SNORM16/UINT16/SINT16 have no lowering and no admitted target.
        for f in ColourFormat::ALL {
            for x in [
                e::SPI_SHADER_ZERO,
                e::SPI_SHADER_SNORM16_ABGR,
                e::SPI_SHADER_UINT16_ABGR,
                e::SPI_SHADER_SINT16_ABGR,
            ] {
                assert!(!export_formats(f).contains(&x));
            }
        }
    }
}
