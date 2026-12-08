// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Resource descriptors: V# (buffer), T# (image) and S# (sampler).
//!
//! Pure bit decoding of the `SQ_BUF_RSRC_WORD*`, `SQ_IMG_RSRC_WORD*` and
//! `SQ_IMG_SAMP_WORD*` layouts in Mesa gfx7.json. Descriptors live in guest memory;
//! [`fetch`] reads one through the caller's [`Memory`], which owns address translation.
//! Buffer bases use Liverpool's 40-bit byte address. Image bases use the
//! Liverpool T# layout: a 38-bit base in 256-byte units, then a two-bit L2
//! memory type (docs/research/s35-tsharp-address.md).

use opgpu_pm4::{Memory, MemoryError};

use crate::regs::fields as f;

/// Read `N` dwords at GPU VA `va` through `mem`.
pub fn fetch<M: Memory, const N: usize>(mem: &M, va: u64) -> Result<[u32; N], MemoryError> {
    let mut bytes = vec![0u8; N * 4];
    mem.read(va, &mut bytes)?;
    let mut out = [0u32; N];
    for (w, b) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *w = u32::from_le_bytes(*b);
    }
    Ok(out)
}

/// A buffer resource (V#), four dwords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferRsrc(pub [u32; 4]);

impl BufferRsrc {
    /// Liverpool byte base: word0 | word1[7:0] << 32. The generic Mesa
    /// `BASE_ADDRESS_HI` field includes eight bits outside Liverpool's VA.
    pub fn base(&self) -> u64 {
        u64::from(self.0[0]) | u64::from(self.0[1] & 0xff) << 32
    }
    /// `STRIDE` in bytes.
    pub fn stride(&self) -> u32 {
        f::sq_buf_rsrc_word1::STRIDE.get(self.0[1])
    }
    /// `SWIZZLE_ENABLE`.
    pub fn swizzle_enable(&self) -> bool {
        f::sq_buf_rsrc_word1::SWIZZLE_ENABLE.is_set(self.0[1])
    }
    /// `NUM_RECORDS` (word2).
    pub fn num_records(&self) -> u32 {
        self.0[2]
    }
    /// `DST_SEL_X..W` (`SQ_SEL_XYZW01`).
    pub fn dst_sel(&self) -> [u32; 4] {
        let w = self.0[3];
        use f::sq_buf_rsrc_word3 as g;
        [
            g::DST_SEL_X.get(w),
            g::DST_SEL_Y.get(w),
            g::DST_SEL_Z.get(w),
            g::DST_SEL_W.get(w),
        ]
    }
    /// `NUM_FORMAT` (`BUF_NUM_FORMAT`).
    pub fn num_format(&self) -> u32 {
        f::sq_buf_rsrc_word3::NUM_FORMAT.get(self.0[3])
    }
    /// `DATA_FORMAT` (`BUF_DATA_FORMAT`).
    pub fn data_format(&self) -> u32 {
        f::sq_buf_rsrc_word3::DATA_FORMAT.get(self.0[3])
    }
    /// `ELEMENT_SIZE` in bytes for swizzled buffers: 2, 4, 8, 16.
    pub fn element_size(&self) -> u32 {
        2 << f::sq_buf_rsrc_word3::ELEMENT_SIZE.get(self.0[3])
    }
    /// `INDEX_STRIDE` for swizzled buffers: 8, 16, 32, 64.
    pub fn index_stride(&self) -> u32 {
        8 << f::sq_buf_rsrc_word3::INDEX_STRIDE.get(self.0[3])
    }
    /// `ADD_TID_ENABLE`.
    pub fn add_tid(&self) -> bool {
        f::sq_buf_rsrc_word3::ADD_TID_ENABLE.is_set(self.0[3])
    }
    /// `TYPE` (`SQ_RSRC_BUF_TYPE`; 0 for a buffer).
    pub fn rsrc_type(&self) -> u32 {
        f::sq_buf_rsrc_word3::TYPE.get(self.0[3])
    }
}

/// An image resource (T#), eight dwords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageRsrc(pub [u32; 8]);

impl ImageRsrc {
    /// Byte base: (word0 | word1[5:0] << 32) << 8. The Liverpool T# base is 38
    /// bits in 256-byte units (address bits 45:8); word1[7:6] is the L2 memory
    /// type, a cache policy, not address. The generic Mesa `BASE_ADDRESS_HI`
    /// field spans word1[7:0]. Bits 45:40 stay in the result, so a base outside
    /// the 40-bit VA still reaches the callers' range refusals. Sources and
    /// measurements: docs/research/s35-tsharp-address.md.
    pub fn base(&self) -> u64 {
        (u64::from(self.0[0]) | u64::from(self.0[1] & 0x3f) << 32) << 8
    }
    /// `MIN_LOD` (4.8 fixed point).
    pub fn min_lod(&self) -> u32 {
        f::sq_img_rsrc_word1::MIN_LOD.get(self.0[1])
    }
    /// `DATA_FORMAT` (`IMG_DATA_FORMAT`).
    pub fn data_format(&self) -> u32 {
        f::sq_img_rsrc_word1::DATA_FORMAT.get(self.0[1])
    }
    /// `NUM_FORMAT` (`IMG_NUM_FORMAT`).
    pub fn num_format(&self) -> u32 {
        f::sq_img_rsrc_word1::NUM_FORMAT.get(self.0[1])
    }
    /// Width: `WIDTH + 1`.
    pub fn width(&self) -> u32 {
        f::sq_img_rsrc_word2::WIDTH.get(self.0[2]) + 1
    }
    /// Height: `HEIGHT + 1`.
    pub fn height(&self) -> u32 {
        f::sq_img_rsrc_word2::HEIGHT.get(self.0[2]) + 1
    }
    /// `DST_SEL_X..W` (`SQ_SEL_XYZW01`).
    pub fn dst_sel(&self) -> [u32; 4] {
        let w = self.0[3];
        use f::sq_img_rsrc_word3 as g;
        [
            g::DST_SEL_X.get(w),
            g::DST_SEL_Y.get(w),
            g::DST_SEL_Z.get(w),
            g::DST_SEL_W.get(w),
        ]
    }
    /// `BASE_LEVEL`.
    pub fn base_level(&self) -> u32 {
        f::sq_img_rsrc_word3::BASE_LEVEL.get(self.0[3])
    }
    /// `LAST_LEVEL`.
    pub fn last_level(&self) -> u32 {
        f::sq_img_rsrc_word3::LAST_LEVEL.get(self.0[3])
    }
    /// `TILING_INDEX`: slot in the GB_TILE_MODE table.
    pub fn tiling_index(&self) -> u32 {
        f::sq_img_rsrc_word3::TILING_INDEX.get(self.0[3])
    }
    /// `POW2_PAD`.
    pub fn pow2_pad(&self) -> bool {
        f::sq_img_rsrc_word3::POW2_PAD.is_set(self.0[3])
    }
    /// `TYPE` (`SQ_RSRC_IMG_TYPE`).
    pub fn rsrc_type(&self) -> u32 {
        f::sq_img_rsrc_word3::TYPE.get(self.0[3])
    }
    /// Depth (3D) or array size - 1 field + 1: `DEPTH + 1`.
    pub fn depth(&self) -> u32 {
        f::sq_img_rsrc_word4::DEPTH.get(self.0[4]) + 1
    }
    /// Pitch in elements: `PITCH + 1`.
    pub fn pitch(&self) -> u32 {
        f::sq_img_rsrc_word4::PITCH.get(self.0[4]) + 1
    }
    /// `BASE_ARRAY`.
    pub fn base_array(&self) -> u32 {
        f::sq_img_rsrc_word5::BASE_ARRAY.get(self.0[5])
    }
    /// `LAST_ARRAY`.
    pub fn last_array(&self) -> u32 {
        f::sq_img_rsrc_word5::LAST_ARRAY.get(self.0[5])
    }
}

/// A sampler (S#), four dwords. Fields are returned as their gfx7.json enum values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sampler(pub [u32; 4]);

impl Sampler {
    /// `CLAMP_X/Y/Z` (`SQ_TEX_CLAMP`).
    pub fn clamp(&self) -> [u32; 3] {
        use f::sq_img_samp_word0 as g;
        [
            g::CLAMP_X.get(self.0[0]),
            g::CLAMP_Y.get(self.0[0]),
            g::CLAMP_Z.get(self.0[0]),
        ]
    }
    /// `MAX_ANISO_RATIO`.
    pub fn max_aniso_ratio(&self) -> u32 {
        f::sq_img_samp_word0::MAX_ANISO_RATIO.get(self.0[0])
    }
    /// `DEPTH_COMPARE_FUNC` (`SQ_TEX_DEPTH_COMPARE`).
    pub fn depth_compare(&self) -> u32 {
        f::sq_img_samp_word0::DEPTH_COMPARE_FUNC.get(self.0[0])
    }
    /// `FORCE_UNNORMALIZED`.
    pub fn unnormalized(&self) -> bool {
        f::sq_img_samp_word0::FORCE_UNNORMALIZED.is_set(self.0[0])
    }
    /// `DISABLE_CUBE_WRAP`.
    pub fn disable_cube_wrap(&self) -> bool {
        f::sq_img_samp_word0::DISABLE_CUBE_WRAP.is_set(self.0[0])
    }
    /// `MIN_LOD`, `MAX_LOD` (4.8 fixed point).
    pub fn lod_range(&self) -> (u32, u32) {
        (
            f::sq_img_samp_word1::MIN_LOD.get(self.0[1]),
            f::sq_img_samp_word1::MAX_LOD.get(self.0[1]),
        )
    }
    /// `LOD_BIAS` (signed 6.8 fixed point, raw).
    pub fn lod_bias(&self) -> u32 {
        f::sq_img_samp_word2::LOD_BIAS.get(self.0[2])
    }
    /// `XY_MAG_FILTER`, `XY_MIN_FILTER` (`SQ_TEX_XY_FILTER`), `Z_FILTER`, `MIP_FILTER`.
    pub fn filters(&self) -> [u32; 4] {
        use f::sq_img_samp_word2 as g;
        let w = self.0[2];
        [
            g::XY_MAG_FILTER.get(w),
            g::XY_MIN_FILTER.get(w),
            g::Z_FILTER.get(w),
            g::MIP_FILTER.get(w),
        ]
    }
    /// `BORDER_COLOR_TYPE` (`SQ_TEX_BORDER_COLOR`) and `BORDER_COLOR_PTR`.
    pub fn border(&self) -> (u32, u32) {
        (
            f::sq_img_samp_word3::BORDER_COLOR_TYPE.get(self.0[3]),
            f::sq_img_samp_word3::BORDER_COLOR_PTR.get(self.0[3]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One(Vec<u8>, u64);

    impl Memory for One {
        fn read(&self, va: u64, out: &mut [u8]) -> Result<(), MemoryError> {
            let off = va
                .checked_sub(self.1)
                .ok_or(MemoryError { va, len: out.len() })? as usize;
            let src = self
                .0
                .get(off..off + out.len())
                .ok_or(MemoryError { va, len: out.len() })?;
            out.copy_from_slice(src);
            Ok(())
        }
    }

    #[test]
    fn vsharp_fields() {
        // Liverpool byte base, stride, swizzled element size and index stride.
        let v = BufferRsrc([
            0x1234_5678,
            0x8000_0000 | 12 << 16 | 0xAB,
            100,
            3 << 19 | 1 << 21 | 1 << 23,
        ]);
        assert_eq!(v.base(), 0xAB_1234_5678);
        assert_eq!(v.stride(), 12);
        assert!(v.swizzle_enable() && v.add_tid());
        assert_eq!((v.element_size(), v.index_stride()), (16, 16));
        assert_eq!(v.num_records(), 100);
    }

    #[test]
    fn liverpool_buffer_base_excludes_padding_and_preserves_stride() {
        for padding in 0..=255 {
            let v = BufferRsrc([0x1234_5678, 0x2a | padding << 8 | 12 << 16, 100, 0]);
            assert_eq!(v.base(), 0x2a_1234_5678);
            assert_eq!(v.stride(), 12);
        }
    }

    #[test]
    fn liverpool_image_base_excludes_the_l2_memory_type() {
        // Little Nightmares compute T# (ln17): word1 0xc0a00040 names the colour
        // target the same title programs as CB_COLOR0_BASE 0x88bd480.
        let ln = ImageRsrc([0x088b_d480, 0xc0a0_0040, 0, 0, 0, 0, 0, 0]);
        assert_eq!(ln.base(), 0x8_8bd4_8000);
        assert_eq!((ln.data_format(), ln.num_format()), (10, 0));
        for hi in 0..=255u32 {
            let t = ImageRsrc([0xffff_ffff, hi | 0xfff << 8, 0, 0, 0, 0, 0, 0]);
            let expected = (0xffff_ffffu64 | u64::from(hi & 0x3f) << 32) << 8;
            assert_eq!(t.base(), expected, "word1[7:0] = {hi:#x}");
            assert_eq!(t.min_lod(), 0xfff);
            // Only word1[5:0] can move the base past the 40-bit VA.
            assert_eq!(t.base() < 1 << 40, hi & 0x3f == 0, "word1[7:0] = {hi:#x}");
        }
    }

    #[test]
    fn tsharp_fields() {
        // Celeste splash atlas (unemups4 task-155): word4 0xf3e000 is PITCH 1951 -> 1952.
        let t = ImageRsrc([
            0x0012_3400,
            0x40 | 10 << 20,
            1921 | 1079 << 14,
            14 << 20 | 9 << 28,
            0x00f3_e000,
            0,
            0,
            0,
        ]);
        assert_eq!(
            t.base(),
            0x1234_0000,
            "word1[7:6] is the L2 memory type, not address"
        );
        assert_eq!((t.width(), t.height()), (1922, 1080));
        assert_eq!(t.pitch(), 1952);
        assert_eq!(t.tiling_index(), 14);
        assert_eq!(t.rsrc_type(), 9);
        assert_eq!(t.data_format(), 10);
        // An all-zero word4 is pitch 1, not a "pitch unknown" sentinel.
        let z = ImageRsrc([0; 8]);
        assert_eq!((z.pitch(), z.depth()), (1, 1));
    }

    #[test]
    fn ssharp_fields() {
        let s = Sampler([
            2 | 1 << 3 | 1 << 28,
            0xFFF << 12,
            1 << 20 | 1 << 22 | 2 << 26,
            3 << 30,
        ]);
        assert_eq!(s.clamp(), [2, 1, 0]);
        assert!(s.disable_cube_wrap());
        assert_eq!(s.lod_range(), (0, 0xFFF));
        assert_eq!(s.filters(), [1, 1, 0, 2]);
        assert_eq!(s.border().0, 3);
    }

    #[test]
    fn fetch_through_memory() {
        let words = [1u32, 2, 3, 4];
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let m = One(bytes, 0x7000_0000);
        assert_eq!(fetch::<_, 4>(&m, 0x7000_0000), Ok(words));
        assert!(fetch::<_, 8>(&m, 0x7000_0000).is_err());
    }
}
