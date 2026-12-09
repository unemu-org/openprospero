// SPDX-License-Identifier: BSD-2-Clause
//! Pure GFX7 fixed-function translation; no Vulkan device is needed.
use ash::vk;

// READ: Mesa src/amd/registers/gfx7.json (BlendOp, CombFunc,
// CB_BLEND0_CONTROL), and radeonsi si_state.c, si_create_blend_state:
// https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/registers/gfx7.json
// https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/si_state.c
#[derive(Clone, Copy, Debug, Default)]
pub struct BlendState(pub vk::PipelineColorBlendAttachmentState);

fn factor(v: u32) -> Result<vk::BlendFactor, &'static str> {
    use vk::BlendFactor as F;
    Ok(match v {
        0 => F::ZERO,
        1 => F::ONE,
        2 => F::SRC_COLOR,
        3 => F::ONE_MINUS_SRC_COLOR,
        4 => F::SRC_ALPHA,
        5 => F::ONE_MINUS_SRC_ALPHA,
        6 => F::DST_ALPHA,
        7 => F::ONE_MINUS_DST_ALPHA,
        8 => F::DST_COLOR,
        9 => F::ONE_MINUS_DST_COLOR,
        10 => F::SRC_ALPHA_SATURATE,
        13 => F::CONSTANT_COLOR,
        14 => F::ONE_MINUS_CONSTANT_COLOR,
        19 => F::CONSTANT_ALPHA,
        20 => F::ONE_MINUS_CONSTANT_ALPHA,
        // These require a second fragment output and dualSrcBlend. The
        // runtime's single-export fragment ABI/device does not provide them.
        15..=18 => return Err("skipped_blend_dual_source"),
        // AMD register references mark legacy BOTH modes deprecated; Mesa
        // never emits them. Their destination override is not specified for
        // GFX7, so a faithful independent Vulkan factor cannot be selected.
        11 | 12 => return Err("skipped_blend_legacy_both_factors"),
        _ => return Err("skipped_blend_reserved_factor"),
    })
}
fn combine(v: u32) -> Result<vk::BlendOp, &'static str> {
    Ok(match v {
        0 => vk::BlendOp::ADD,
        1 => vk::BlendOp::SUBTRACT,
        2 => vk::BlendOp::MIN,
        3 => vk::BlendOp::MAX,
        4 => vk::BlendOp::REVERSE_SUBTRACT,
        _ => return Err("skipped_blend_reserved_combine"),
    })
}
impl BlendState {
    pub fn decode(word: u32, bypass: bool) -> Result<Self, &'static str> {
        let mut state = vk::PipelineColorBlendAttachmentState::default();
        if bypass || word & (1 << 30) == 0 {
            return Ok(Self(state));
        }
        if word & 0x0000_e000 != 0 {
            return Err("skipped_blend_reserved_bits");
        }
        state.blend_enable = vk::TRUE;
        state.color_blend_op = combine((word >> 5) & 7)?;
        state.src_color_blend_factor = factor(word & 31)?;
        state.dst_color_blend_factor = factor((word >> 8) & 31)?;
        let alpha = if word & (1 << 29) != 0 {
            word >> 16
        } else {
            word
        };
        state.alpha_blend_op = combine((alpha >> 5) & 7)?;
        state.src_alpha_blend_factor = factor(alpha & 31)?;
        state.dst_alpha_blend_factor = factor((alpha >> 8) & 31)?;
        // READ: si_state.c si_blend_check_commutativity treats MIN/MAX as
        // operations on weighted operands. Vulkan MIN/MAX ignore factors.
        // The normal Mesa path uses ONE/ONE; weighted forms need shader
        // blending, which this fixed-function backend cannot express.
        for (op, src, dst) in [
            (
                state.color_blend_op,
                state.src_color_blend_factor,
                state.dst_color_blend_factor,
            ),
            (
                state.alpha_blend_op,
                state.src_alpha_blend_factor,
                state.dst_alpha_blend_factor,
            ),
        ] {
            if matches!(op, vk::BlendOp::MIN | vk::BlendOp::MAX)
                && (src != vk::BlendFactor::ONE || dst != vk::BlendFactor::ONE)
            {
                return Err("skipped_blend_weighted_minmax");
            }
        }
        Ok(Self(state))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StencilState {
    pub enabled: bool,
    pub front: vk::StencilOpState,
    pub back: vk::StencilOpState,
}
impl StencilState {
    // READ: gfx7.json DB_DEPTH_CONTROL/DB_STENCIL_CONTROL/DB_STENCILREFMASK;
    // radeonsi si_translate_stencil_op / si_emit_stencil_ref, and RADV
    // radv_emit_depth_stencil_control (radv_cmd_buffer.c). ADD/SUB use OPVAL;
    // Mesa programs OPVAL=1. Vulkan only implements increments of one.
    // READ: AMD CIK 3D Register Reference v1, pp.208-209, 218-222,
    // DB_DEPTH_CONTROL, DB_STENCILREFMASK(_BF), DB_STENCIL_CONTROL:
    // https://docs.amd.com/v/u/en-US/CIK_3D_registers_v2
    // https://www.scribd.com/document/622467575/CIK-3D-registers-v2
    // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/vulkan/radv_cmd_buffer.c
    pub fn decode(depth: u32, control: u32, front: u32, back: u32) -> Result<Self, &'static str> {
        if depth & 1 == 0 {
            return Ok(Self::default());
        }
        if control & 0xff00_0000 != 0 {
            return Err("skipped_stencil_reserved_bits");
        }
        fn face(func: u32, ops: u32, mask: u32) -> Result<vk::StencilOpState, &'static str> {
            use vk::StencilOp as O;
            let test = mask & 255;
            let operand = mask >> 24;
            let read = (mask >> 8) & 255;
            let write = (mask >> 16) & 255;
            let mut replacement = None;
            let mut op = |v| {
                if write == 0 {
                    return Ok(O::KEEP);
                }
                let ones = operand & write == write;
                let zero = operand & write == 0;
                let v = match v {
                    11 if ones => 2,
                    13 if zero => 2,
                    _ => v,
                };
                let value = match v {
                    0 => O::KEEP,
                    1 => O::ZERO,
                    2 | 3 | 4 => {
                        let value = match v {
                            2 => 255,
                            3 => test,
                            _ => operand,
                        };
                        if replacement.is_some_and(|r| (r ^ value) & write != 0) {
                            return Err("skipped_stencil_distinct_replace_values");
                        }
                        replacement = Some(value);
                        O::REPLACE
                    }
                    5 if operand == 1 => O::INCREMENT_AND_CLAMP,
                    6 if operand == 1 => O::DECREMENT_AND_CLAMP,
                    7 => O::INVERT,
                    8 if operand == 1 => O::INCREMENT_AND_WRAP,
                    9 if operand == 1 => O::DECREMENT_AND_WRAP,
                    5 | 6 | 8 | 9 if operand == 0 => O::KEEP,
                    10 if ones => O::KEEP,
                    10 if zero => O::ZERO,
                    11 if zero => O::KEEP,
                    12 if zero => O::KEEP,
                    12 if ones => O::INVERT,
                    13 if ones => O::INVERT,
                    14 if ones => O::ZERO,
                    14 if zero => O::INVERT,
                    15 if ones => O::KEEP,
                    15 if zero => O::INVERT,
                    _ => return Err("skipped_stencil_operation_or_operand"),
                };
                Ok(value)
            };
            let fail = op(ops & 15)?;
            let pass = op((ops >> 4) & 15)?;
            let zfail = op((ops >> 8) & 15)?;
            let reference = if let Some(value) = replacement {
                // Vulkan shares its test and replacement reference. Bits outside
                // WRITEMASK are free; only test-visible overlapping bits matter.
                if !matches!(func, 0 | 7) && (value ^ test) & read & write != 0 {
                    return Err("skipped_stencil_separate_test_and_replace_reference");
                }
                (test & !write) | (value & write)
            } else {
                test
            };
            Ok(vk::StencilOpState::default()
                .compare_op(vk::CompareOp::from_raw(func as i32))
                .fail_op(fail)
                .pass_op(pass)
                .depth_fail_op(zfail)
                .reference(reference)
                .compare_mask(read)
                .write_mask(write))
        }
        let front = face((depth >> 8) & 7, control, front)?;
        let back = if depth & 128 != 0 {
            face((depth >> 20) & 7, control >> 12, back)?
        } else {
            front
        };
        Ok(Self {
            enabled: true,
            front,
            back,
        })
    }
}

/// Host storage of an admitted colour attachment (S35 batches 3a and 3b).
///
/// Every variant except `Bgra8` stores the guest's raw texel bits: the GFX7
/// CB format with `COMP_SWAP` = `SWAP_STD` has component 0 in the lowest bits
/// (Mesa `ac_translate_colorswap`), which is exactly the Vulkan component
/// order of the matching format. Upload, readback, tiling and native copies
/// are therefore raw byte moves. `Bgra8` keeps the historical BGRA image and
/// its `TransferPlan::swap_rb` permutation for `SWAP_STD` RGBA8.
///
/// The packed 3b formats follow the same rule: Mesa `ac_get_cb_format` maps
/// `PIPE_FORMAT_R11G11B10_FLOAT` (R in bits 0..10) to `COLOR_10_11_11` and
/// `PIPE_FORMAT_R10G10B10A2_UNORM` (R in bits 0..9, A in 30..31) to
/// `COLOR_2_10_10_10`, both with `SWAP_STD`; these are the bit layouts of
/// Vulkan `B10G11R11_UFLOAT_PACK32` and `A2B10G10R10_UNORM_PACK32`.
///
/// sRGB `COLOR_8_8_8_8` (accepted gap, ADR-019 amendment 2026-12-09): both
/// admitted swaps store raw bytes too. `SWAP_STD` puts R, G, B, A in memory
/// (`R8G8B8A8_SRGB`), `SWAP_ALT` B, G, R, A (`B8G8R8A8_SRGB`, the byte order of
/// the historical `Bgra8` image). Uploads, readbacks and tiling are buffer/image
/// copies, which never convert, so the guest's encoded bytes move unchanged;
/// only the attachment write encodes a linear shader output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColourFormat {
    /// `COLOR_8_8_8_8` UNORM, `SWAP_STD` or `SWAP_ALT`.
    #[default]
    Bgra8,
    /// `COLOR_8` UNORM, `SWAP_STD`.
    R8Unorm,
    /// `COLOR_16` FLOAT, `SWAP_STD`.
    R16Float,
    /// `COLOR_16_16` UNORM, `SWAP_STD`.
    Rg16Unorm,
    /// `COLOR_32` FLOAT, `SWAP_STD`.
    R32Float,
    /// `COLOR_16_16_16_16` FLOAT, `SWAP_STD`.
    Rgba16Float,
    /// `COLOR_16_16` FLOAT, `SWAP_STD`.
    Rg16Float,
    /// `COLOR_10_11_11` FLOAT, `SWAP_STD` (unsigned 11/11/10-bit floats).
    B10G11R11Float,
    /// `COLOR_2_10_10_10` UNORM, `SWAP_STD`.
    A2B10G10R10Unorm,
    /// `COLOR_32_32` FLOAT, `SWAP_STD`.
    Rg32Float,
    /// `COLOR_32_32_32_32` FLOAT, `SWAP_STD`.
    Rgba32Float,
    /// `COLOR_8_8_8_8` SRGB, `SWAP_STD` (R, G, B, A in memory).
    Rgba8Srgb,
    /// `COLOR_8_8_8_8` SRGB, `SWAP_ALT` (B, G, R, A in memory).
    Bgra8Srgb,
}
impl ColourFormat {
    pub const ALL: [Self; 13] = [
        Self::Bgra8,
        Self::R8Unorm,
        Self::R16Float,
        Self::Rg16Unorm,
        Self::R32Float,
        Self::Rgba16Float,
        Self::Rg16Float,
        Self::B10G11R11Float,
        Self::A2B10G10R10Unorm,
        Self::Rg32Float,
        Self::Rgba32Float,
        Self::Rgba8Srgb,
        Self::Bgra8Srgb,
    ];
    /// Bytes per texel; equal to the GFX7 CB element size of the source format.
    pub fn bytes(self) -> usize {
        match self {
            Self::R8Unorm => 1,
            Self::R16Float => 2,
            Self::Bgra8
            | Self::Rg16Unorm
            | Self::R32Float
            | Self::Rg16Float
            | Self::B10G11R11Float
            | Self::A2B10G10R10Unorm
            | Self::Rgba8Srgb
            | Self::Bgra8Srgb => 4,
            Self::Rgba16Float | Self::Rg32Float => 8,
            Self::Rgba32Float => 16,
        }
    }
    pub fn vk(self) -> vk::Format {
        match self {
            Self::Bgra8 => vk::Format::B8G8R8A8_UNORM,
            Self::R8Unorm => vk::Format::R8_UNORM,
            Self::R16Float => vk::Format::R16_SFLOAT,
            Self::Rg16Unorm => vk::Format::R16G16_UNORM,
            Self::R32Float => vk::Format::R32_SFLOAT,
            Self::Rgba16Float => vk::Format::R16G16B16A16_SFLOAT,
            Self::Rg16Float => vk::Format::R16G16_SFLOAT,
            Self::B10G11R11Float => vk::Format::B10G11R11_UFLOAT_PACK32,
            Self::A2B10G10R10Unorm => vk::Format::A2B10G10R10_UNORM_PACK32,
            Self::Rg32Float => vk::Format::R32G32_SFLOAT,
            Self::Rgba32Float => vk::Format::R32G32B32A32_SFLOAT,
            Self::Rgba8Srgb => vk::Format::R8G8B8A8_SRGB,
            Self::Bgra8Srgb => vk::Format::B8G8R8A8_SRGB,
        }
    }
    /// Whether the attachment stores an alpha component.
    pub fn has_alpha(self) -> bool {
        matches!(
            self,
            Self::Bgra8
                | Self::Rgba16Float
                | Self::A2B10G10R10Unorm
                | Self::Rgba32Float
                | Self::Rgba8Srgb
                | Self::Bgra8Srgb
        )
    }
    /// sRGB-encoded storage: the attachment write encodes R, G and B.
    pub fn is_srgb(self) -> bool {
        matches!(self, Self::Rgba8Srgb | Self::Bgra8Srgb)
    }
    /// Floating-point (no clamping when blending) rather than fixed-point.
    pub fn is_float(self) -> bool {
        matches!(
            self,
            Self::R16Float
                | Self::R32Float
                | Self::Rgba16Float
                | Self::Rg16Float
                | Self::B10G11R11Float
                | Self::Rg32Float
                | Self::Rgba32Float
        )
    }
    pub(crate) fn index(self) -> usize {
        Self::ALL.iter().position(|f| *f == self).unwrap()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthFormat {
    D16,
    D32,
    D32S8,
}
impl DepthFormat {
    pub fn bytes(self) -> usize {
        match self {
            Self::D16 => 2,
            Self::D32 => 4,
            Self::D32S8 => 5,
        }
    }
    pub(crate) fn vk(self) -> vk::Format {
        match self {
            Self::D16 => vk::Format::D16_UNORM,
            Self::D32 => vk::Format::D32_SFLOAT,
            Self::D32S8 => vk::Format::D32_SFLOAT_S8_UINT,
        }
    }
    pub(crate) fn aspect(self) -> vk::ImageAspectFlags {
        if self == Self::D32S8 {
            vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL
        } else {
            vk::ImageAspectFlags::DEPTH
        }
    }
    // Private transfer buffer: contiguous depth plane followed by stencil,
    // never an assumed interleaved host representation of D32_SFLOAT_S8_UINT.
    pub(crate) fn regions(self, w: u32, h: u32, offset: u64) -> Vec<vk::BufferImageCopy> {
        let mut r = super::copy_region_aspect(w, h, vk::ImageAspectFlags::DEPTH).to_vec();
        r[0].buffer_offset = offset;
        if self == Self::D32S8 {
            let mut s = super::copy_region_aspect(w, h, vk::ImageAspectFlags::STENCIL)[0];
            s.buffer_offset = offset + u64::from(w) * u64::from(h) * 4;
            r.push(s);
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colour_formats_map_to_distinct_vulkan_storage_of_the_cb_element_size() {
        use ColourFormat as F;
        assert_eq!(F::default(), F::Bgra8);
        let expected = [
            (F::Bgra8, vk::Format::B8G8R8A8_UNORM, 4, true, false),
            (F::R8Unorm, vk::Format::R8_UNORM, 1, false, false),
            (F::R16Float, vk::Format::R16_SFLOAT, 2, false, true),
            (F::Rg16Unorm, vk::Format::R16G16_UNORM, 4, false, false),
            (F::R32Float, vk::Format::R32_SFLOAT, 4, false, true),
            (F::Rgba16Float, vk::Format::R16G16B16A16_SFLOAT, 8, true, true),
            (F::Rg16Float, vk::Format::R16G16_SFLOAT, 4, false, true),
            (F::B10G11R11Float, vk::Format::B10G11R11_UFLOAT_PACK32, 4, false, true),
            (F::A2B10G10R10Unorm, vk::Format::A2B10G10R10_UNORM_PACK32, 4, true, false),
            (F::Rg32Float, vk::Format::R32G32_SFLOAT, 8, false, true),
            (F::Rgba32Float, vk::Format::R32G32B32A32_SFLOAT, 16, true, true),
            (F::Rgba8Srgb, vk::Format::R8G8B8A8_SRGB, 4, true, false),
            (F::Bgra8Srgb, vk::Format::B8G8R8A8_SRGB, 4, true, false),
        ];
        assert_eq!(F::ALL.len(), expected.len());
        for (i, (f, vk, bytes, alpha, float)) in expected.into_iter().enumerate() {
            assert_eq!(F::ALL[i], f);
            assert_eq!(f.index(), i);
            assert_eq!((f.vk(), f.bytes(), f.has_alpha(), f.is_float()), (vk, bytes, alpha, float));
        }
        let distinct: std::collections::BTreeSet<_> = F::ALL.iter().map(|f| f.vk()).collect();
        assert_eq!(distinct.len(), F::ALL.len());
        let srgb: Vec<_> = F::ALL.into_iter().filter(|f| f.is_srgb()).collect();
        assert_eq!(srgb, [F::Rgba8Srgb, F::Bgra8Srgb]);
    }
    #[test]
    fn combined_depth_stencil_copies_use_distinct_aspects_and_planar_offsets() {
        let regions = DepthFormat::D32S8.regions(64, 32, 128);
        assert_eq!(regions.len(), 2);
        assert_eq!(
            regions[0].image_subresource.aspect_mask,
            vk::ImageAspectFlags::DEPTH
        );
        assert_eq!(
            regions[1].image_subresource.aspect_mask,
            vk::ImageAspectFlags::STENCIL
        );
        assert_eq!(regions[0].buffer_offset, 128);
        assert_eq!(regions[1].buffer_offset, 128 + 64 * 32 * 4);
        assert_eq!(DepthFormat::D32S8.bytes() * 64 * 32, 10240);
        for format in [DepthFormat::D16, DepthFormat::D32] {
            assert_eq!(format.regions(64, 32, 128).len(), 1);
            assert_eq!(format.aspect(), vk::ImageAspectFlags::DEPTH);
        }
    }
}
