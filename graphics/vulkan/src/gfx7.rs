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
