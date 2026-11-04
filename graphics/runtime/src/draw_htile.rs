// SPDX-License-Identifier: BSD-2-Clause
//! Conservative GFX7 Z-only HTILE expansion. Guest planes remain authoritative
//! after publication; metadata is never treated as an invisible host cache.
use super::*;
#[cfg(test)]
#[path = "../tests/support/draw_fixture.rs"]
mod fixture;

// READ: Mesa ac_descriptors.h HTILE_Z_UNCOMPRESSED: ZMASK[3:0]=15,
// MINZ[17:4]=0, MAXZ[31:18]=0x3fff. ZMASK=0 sources DB_DEPTH_CLEAR (CIK).
// https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/common/ac_descriptors.h
// https://docs.amd.com/v/u/en-US/CIK_3D_registers_v2
pub(super) const EXPANDED: u32 = 0xfffc_000f;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    pub base: u64,
    pub bytes: usize,
    clear_value: Option<u32>,
}

impl Layout {
    pub fn resolve(regs: &opgpu_pm4::ShadowRegs, d: &DrawState) -> Result<Option<Self>, DrawError> {
        let Some(t) = d.depth.target.filter(|t| db_active(d) && t.htile()) else {
            return Ok(None);
        };
        // READ: gfx7.json DB_STENCIL_INFO.TILE_STENCIL_DISABLE selects Z-only
        // metadata even with a valid S8 plane. Combined Z/S words need a separate
        // SMEM codec; never interpret their shared bits as MINZ/MAXZ.
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/registers/gfx7.json
        if !fields::db_stencil_info::TILE_STENCIL_DISABLE.is_set(t.stencil_info) {
            return skip("skipped_htile_combined_z_stencil");
        }
        if t.z_format() != 3 || t.tile_mode_index() > 4 || t.slices() != (0, 1) {
            return skip("skipped_htile_layout");
        }
        let control = regs
            .get(reg::DB_HTILE_SURFACE)
            .ok_or(DrawError::Skip("skipped_htile_surface_missing"))?;
        // PRELOAD/FULL_CACHE/prefetch size affect caching only. LINEAR,
        // HTILE_USES_PRELOAD_WIN and DST_OUTSIDE_ZERO_TO_ONE need other layouts
        // or hierarchical bounds and are deliberately outside this profile.
        if control & !0xfffa != 0 {
            return skip("skipped_htile_surface_mode");
        }
        // READ: AddrLib1 ComputeHtileInfo/ComputeTileDataWidthAndHeight,
        // addrcommon.h HtileCacheBits=16384, EgBasedLib::ComputeHtileBytes.
        // Eight Liverpool pipes yield 512x512-pixel cache macro tiles;
        // one 32-bit word per 8x8 pixels, single-slice size aligned to 16 KiB.
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/addrlib/src/core/addrlib1.cpp
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/addrlib/src/core/addrcommon.h
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/addrlib/src/r800/egbaddrlib.cpp
        let pitch = u64::from(t.pitch_px()).div_ceil(512) * 512;
        let height = u64::from(t.height_px()).div_ceil(512) * 512;
        let bytes = pitch * height / 16;
        if bytes > DEPTH_PLANE_BUDGET {
            return skip("skipped_htile_resource_budget");
        }
        let base = u64::from(t.htile_base) << 8;
        if !base.is_multiple_of(2048) {
            return skip("skipped_htile_base_swizzle");
        }
        Ok(Some(Self {
            base,
            bytes: bytes as usize,
            clear_value: regs.get(reg::DB_DEPTH_CLEAR),
        }))
    }
}

pub(super) struct Frame {
    pub layout: Layout,
    pub clear: Option<u32>,
}

// Uniform semantic states do not require a coordinate-to-HTILE address codec:
// pipe interleave is a permutation over the entire padded allocation. Padding
// with a different state is conservatively refused too, never guessed at.
pub(super) fn uniform_clear(bytes: &[u8]) -> Result<bool, DrawError> {
    let mut state = None;
    for word in bytes.chunks_exact(4) {
        let mask = u32::from_le_bytes(word.try_into().unwrap()) & 15;
        let clear = match mask {
            0 => true,
            15 => false,
            _ => return skip("skipped_htile_compressed_zmask"),
        };
        if state.is_some_and(|old| old != clear) {
            return skip("skipped_htile_mixed_clear_expanded");
        }
        state = Some(clear);
    }
    state.ok_or(DrawError::Skip("skipped_htile_empty"))
}

impl Frame {
    pub fn load(
        layout: Layout,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
        depth: &opgpu_surface::resolve::Resolved,
    ) -> Result<Self, DrawError> {
        // Validate all metadata permissions and physical aliases before any
        // publication. A metadata/data alias has no supported DB interpretation.
        let aliases = maps.read_aliases(ctx, layout.base, layout.bytes)?;
        let mut planes = maps.read_aliases(
            ctx,
            u64::from(d.depth.target.unwrap().z_read_base) << 8,
            depth.bytes as usize,
        )?;
        if z_test(d) && z_write(d) {
            planes.extend(maps.read_aliases(ctx, depth.base, depth.bytes as usize)?);
        }
        if stencil_used(d) {
            let s = resolve_stencil(d)?;
            planes.extend(maps.read_aliases(
                ctx,
                u64::from(d.depth.target.unwrap().stencil_read_base) << 8,
                s.bytes as usize,
            )?);
            if stencil_writes(d) {
                planes.extend(maps.read_aliases(ctx, s.base, s.bytes as usize)?);
            }
        }
        for target in &d.targets {
            let color =
                opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), target)
                    .map_err(|_| DrawError::Skip("skipped_target_layout"))?;
            planes.extend(maps.read_aliases(ctx, color.base, color.bytes as usize)?);
        }
        if aliases
            .iter()
            .any(|&(a, b)| planes.iter().any(|&(lo, hi)| a < hi && lo < b))
        {
            return skip("skipped_htile_plane_alias");
        }
        let mut bytes = vec![0; layout.bytes];
        maps.read(backing, ctx, layout.base, &mut bytes)?;
        let clear = if uniform_clear(&bytes)? {
            let bits = layout
                .clear_value
                .ok_or(DrawError::Skip("skipped_htile_clear_register_missing"))?;
            let value = f32::from_bits(bits);
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return skip("skipped_htile_clear_value_range");
            }
            Some(bits)
        } else {
            None
        };
        if z_test(d) && z_write(d) {
            maps.check_write(backing, ctx, layout.base, layout.bytes)?;
        }
        Ok(Self { layout, clear })
    }

    pub fn store(
        &self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        host: &mut HostStats,
    ) -> Result<(), DrawError> {
        // ASSUMED: publishing another legal GFX7 representation is allowed;
        // bit-for-bit DB compression decisions/timing are not emulated. All
        // logical Z values (including uncovered pixels) were materialized first.
        // CPU/DMA/shader readers see raw planes paired with expanded metadata;
        // a later DB clear-register change cannot reinterpret our completed draw.
        // Coverage clears use this same expanded representation, not an incorrect
        // whole-surface fast-clear tag. No Sony binaries supply these encodings.
        // ASSUMED: incoming HiZ bounds conservatively describe their logical Z
        // values, as required of a valid driver-produced metadata/data pair.
        // We use the logical contents and discard the hierarchical optimization.
        let bytes = EXPANDED.to_le_bytes().repeat(self.layout.bytes / 4);
        maps.write(backing, ctx, self.layout.base, &bytes)?;
        host.target_written_bytes += bytes.len() as u64;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ, GPU_WRITE};

    fn setup(
        write_metadata: bool,
    ) -> (
        Mappings,
        PageImages,
        DrawState,
        opgpu_surface::resolve::Resolved,
        Layout,
    ) {
        let (runtime, mut pages, states) =
            crate::capture_states::rectangle_capture_states(&fixture::fixture());
        let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
        let mut maps = runtime.mappings;
        let mut d = states[0].clone();
        d.depth.depth_control = 0x76;
        d.depth.depth_clear = 0.75;
        let tables = Tables::liverpool(RowSize::Kib2);
        let layout = opgpu_tiling::Layout::new(
            &tables,
            opgpu_tiling::Surface {
                tile_index: 0,
                element_bytes: 4,
                pitch: 2048,
                height: 1152,
            },
        )
        .unwrap();
        let b = layout.macro_geometry().unwrap().banks;
        d.depth.target = Some(state::DepthTarget {
            z_info: 0xa0000003,
            stencil_info: 0x20000001,
            depth_info: 0xc40
                | b.bank_width.trailing_zeros() << 13
                | b.bank_height.trailing_zeros() << 15
                | b.macro_aspect.trailing_zeros() << 17
                | (b.banks.trailing_zeros() - 1) << 19,
            z_read_base: 0x4000,
            z_write_base: 0x4000,
            // A declared but disabled stencil buffer must never be accessed.
            stencil_read_base: 0xdead0001,
            stencil_write_base: 0xbeef0001,
            size: 0x478ff,
            slice: 0x8fff,
            view: 0,
            htile_base: 0x20000,
        });
        regs.write(reg::DB_HTILE_SURFACE, [8]).unwrap();
        regs.write(reg::DB_DEPTH_CLEAR, [0.75f32.to_bits()])
            .unwrap();
        let metadata = Layout::resolve(&regs, &d)
            .unwrap_or_else(|_| panic!("layout"))
            .unwrap();
        assert_eq!(metadata.bytes, 196608);
        let surface = resolve_depth(&d)
            .unwrap_or_else(|_| panic!("plane"))
            .unwrap();
        assert_eq!(surface.bytes, 9437184);
        for (id, va, bytes, attr) in [
            (
                100,
                surface.base,
                vec![0xa5; surface.bytes as usize],
                GPU_READ | GPU_WRITE,
            ),
            (
                101,
                metadata.base,
                // Mesa HTILE_Z_CLEAR_REG(.75): round(.75 * 0x3fff)=0x2fff.
                ((0x2fffu32 << 4) | (0x2fff << 18))
                    .to_le_bytes()
                    .repeat(metadata.bytes / 4),
                GPU_READ | if write_metadata { GPU_WRITE } else { 0 },
            ),
        ] {
            maps.map(
                fixture::CTX,
                Map {
                    va,
                    size: bytes.len() as u64,
                    attr,
                    backing: id,
                    backing_offset: 0,
                },
            )
            .unwrap();
            pages.insert(id, 0, bytes).unwrap();
        }
        (maps, pages, d, surface, metadata)
    }

    #[test]
    fn cropped_clear_expansion_materializes_uncovered_extent_and_publishes_metadata() {
        let (maps, mut pages, d, surface, metadata) = setup(true);
        let mut host = HostStats::default();
        let mut frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface.clone(),
            Some(metadata),
            32,
            16,
            &mut host,
            false,
            None,
        )
        .unwrap_or_else(|_| panic!("load"));
        assert!(frame.stencil.is_none());
        assert_eq!(frame.pixels, 0.75f32.to_le_bytes().repeat(32 * 16));
        let mut pixels = frame.pixels.clone();
        pixels[..4].copy_from_slice(&0.5f32.to_le_bytes());
        frame
            .store(&maps, &mut pages, fixture::CTX, &pixels, &mut host, None)
            .unwrap_or_else(|_| panic!("store"));
        let mut tiled = vec![0; surface.bytes as usize];
        maps.read(&pages, fixture::CTX, surface.base, &mut tiled)
            .unwrap();
        for (x, y, z) in [
            (0, 0, 0.5f32),
            (31, 15, 0.75),
            (1024, 1000, 0.75),
            (2047, 1151, 0.75),
        ] {
            let at = surface.levels[0].layout.offset(x, y, 0) as usize;
            assert_eq!(&tiled[at..at + 4], &z.to_le_bytes());
        }
        let mut words = vec![0; metadata.bytes];
        maps.read(&pages, fixture::CTX, metadata.base, &mut words)
            .unwrap();
        assert_eq!(words, EXPANDED.to_le_bytes().repeat(metadata.bytes / 4));
        // Once expanded, a different clear register must not reinterpret data.
        let mut next = d.clone();
        next.depth.depth_clear = 0.125;
        let frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &next,
            surface,
            Some(metadata),
            32,
            16,
            &mut host,
            false,
            None,
        )
        .unwrap_or_else(|_| panic!("reload"));
        assert_eq!(frame.pixels, pixels);
    }

    #[test]
    fn metadata_permission_failure_precedes_any_plane_write() {
        let (maps, pages, d, surface, metadata) = setup(false);
        let mut host = HostStats::default();
        assert!(matches!(
            DepthFrame::load(
                &maps,
                &pages,
                fixture::CTX,
                &d,
                surface.clone(),
                Some(metadata),
                32,
                16,
                &mut host,
                false,
                None
            ),
            Err(DrawError::Fault(_))
        ));
        let mut pixel = [0; 4];
        maps.read(&pages, fixture::CTX, surface.base, &mut pixel)
            .unwrap();
        assert_eq!(pixel, [0xa5; 4]);
        // Read-only DB use needs only readable metadata, and leaves fast-clear
        // tags and stale physical bytes untouched for later guest expansion.
        let mut d = d;
        d.depth.depth_control &= !4;
        d.depth.target.as_mut().unwrap().z_write_base = 0xdead0000;
        let surface = resolve_depth(&d)
            .unwrap_or_else(|_| panic!("read-only layout"))
            .unwrap();
        let frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface,
            Some(metadata),
            32,
            16,
            &mut host,
            false,
            None,
        )
        .unwrap_or_else(|_| panic!("read only"));
        assert_eq!(frame.pixels, 0.75f32.to_le_bytes().repeat(32 * 16));
    }

    #[test]
    fn fast_clear_requires_a_known_clear_register_but_expanded_depth_does_not() {
        let (maps, mut pages, d, surface, mut metadata) = setup(true);
        metadata.clear_value = None;
        let mut host = HostStats::default();
        assert!(matches!(
            DepthFrame::load(
                &maps,
                &pages,
                fixture::CTX,
                &d,
                surface.clone(),
                Some(metadata),
                32,
                16,
                &mut host,
                false,
                None
            ),
            Err(DrawError::Skip("skipped_htile_clear_register_missing"))
        ));
        maps.write(
            &mut pages,
            fixture::CTX,
            metadata.base,
            &EXPANDED.to_le_bytes().repeat(metadata.bytes / 4),
        )
        .unwrap();
        assert!(DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface,
            Some(metadata),
            32,
            16,
            &mut host,
            false,
            None
        )
        .is_ok());
    }
    #[test]
    fn zmask_clear_expanded_compressed_and_mixed_are_distinct() {
        assert!(matches!(uniform_clear(&[0; 16]), Ok(true)));
        assert!(matches!(
            uniform_clear(&EXPANDED.to_le_bytes().repeat(4)),
            Ok(false)
        ));
        for mask in 1u32..15 {
            assert!(matches!(
                uniform_clear(&mask.to_le_bytes()),
                Err(DrawError::Skip("skipped_htile_compressed_zmask"))
            ));
        }
        assert!(matches!(
            uniform_clear(
                &[0u32, EXPANDED]
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>()
            ),
            Err(DrawError::Skip("skipped_htile_mixed_clear_expanded"))
        ));
    }
}
