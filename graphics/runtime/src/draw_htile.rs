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
    /// Z_16 plane: a ZMASK=0 tile reads as DB_DEPTH_CLEAR in UNORM16.
    z16: bool,
}

impl Layout {
    pub fn resolve(regs: &opgpu_pm4::ShadowRegs, d: &DrawState) -> Result<Option<Self>, DrawError> {
        let Some(t) = d.depth.target.filter(|t| db_active(d) && t.htile()) else {
            return Ok(None);
        };
        Self::resolve_target(regs, &t).map(Some)
    }

    /// The metadata layout of an HTILE-enabled target, whatever the DB tests
    /// (the in-place decompress runs with every test off).
    pub fn resolve_target(
        regs: &opgpu_pm4::ShadowRegs,
        t: &state::DepthTarget,
    ) -> Result<Self, DrawError> {
        // READ: gfx7.json DB_STENCIL_INFO.TILE_STENCIL_DISABLE selects Z-only
        // metadata even with a valid S8 plane. Combined Z/S words need a separate
        // SMEM codec; never interpret their shared bits as MINZ/MAXZ.
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/registers/gfx7.json
        if !fields::db_stencil_info::TILE_STENCIL_DISABLE.is_set(t.stencil_info) {
            return skip("skipped_htile_combined_z_stencil");
        }
        // READ: the Z-only HTILE word (ZMASK[3:0], MINZ[17:4], MAXZ[31:18]) and
        // its 8x8-pixel granularity do not depend on the Z format: Mesa
        // initializes Z_16 and Z_32_FLOAT surfaces alike (radv_image.h
        // radv_get_htile_initial_value returns ac_descriptors.h
        // HTILE_Z_UNCOMPRESSED whenever TILE_STENCIL_DISABLE), AddrLib1
        // ComputeHtileInfo sizes HTILE from pitch/height/pipes only, and
        // radeonsi si_fast_clear/si_can_fast_clear_depth fast-clears any Z
        // format through HTILE ZMASK=0 plus DB_DEPTH_CLEAR (si_clear.c).
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/vulkan/radv_image.h
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/si_clear.c
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/addrlib/src/core/addrlib1.cpp
        // READ: AddrLib1 ADDR_COMPUTE_HTILE_INFO_INPUT (addrinterface.h) has no
        // depth element size either. Z_24 stays outside this profile.
        if !matches!(t.z_format(), Z_16 | Z_32_FLOAT)
            || t.tile_mode_index() > 4
            || t.slices() != (0, 1)
        {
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
        Ok(Self {
            base,
            bytes: bytes as usize,
            clear_value: regs.get(reg::DB_DEPTH_CLEAR),
            z16: t.z_format() == Z_16,
        })
    }

    /// The 32-bit plane fill word a ZMASK=0 tile reads as, when admitted:
    /// the DB_DEPTH_CLEAR bits for Z_32_FLOAT, and its UNORM16 value in both
    /// halves for Z_16 (two pixels per word; every plane is a whole number of
    /// 128-byte micro tiles, so word fills cover it exactly).
    pub fn clear_bits(&self) -> Result<u32, DrawError> {
        let bits = self
            .clear_value
            .ok_or(DrawError::Skip("skipped_htile_clear_register_missing"))?;
        let value = f32::from_bits(bits);
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return skip("skipped_htile_clear_value_range");
        }
        if !self.z16 {
            return Ok(bits);
        }
        // READ: Mesa ac_descriptors.h (a cleared Z-only word holds only HiZ;
        // "the DB register contain[s] the full clear values"); radeonsi
        // programs DB_DEPTH_CLEAR as a float for every Z format, Z_16
        // included (si_state.c), so the DB converts it to the plane format.
        let code =
            z16_code(value).ok_or(DrawError::Skip("skipped_htile_clear_value_z16_rounding"))?;
        Ok(u32::from(code) * 0x0001_0001)
    }
}

/// `DB_Z_INFO.FORMAT` values (gfx7.json ZFormat) with HTILE support here.
const Z_16: u32 = opgpu_drawstate::regs::enums::zformat::Z_16;
const Z_32_FLOAT: u32 = opgpu_drawstate::regs::enums::zformat::Z_32_FLOAT;

/// The Z_16 UNORM code of a clear depth in [0, 1], only where every conforming
/// float-to-UNORM conversion agrees: `depth * 65535` is an integer (exact in
/// f64: a 24-bit mantissa times a 16-bit integer). Otherwise the code would
/// depend on the DB's rounding, which no public source states. Only 0.0 and
/// 1.0 qualify: an f32 in (0, 1) is a dyadic fraction and 65535 is odd.
/// READ: Vulkan spec, "Conversion From Floating-Point to Normalized
/// Fixed-Point": c = convertFloatToUint(f * (2^b - 1), b), which returns one
/// of the two integers closest to its argument (round to nearest is only
/// recommended); an integral argument has a single answer.
/// https://registry.khronos.org/vulkan/specs/latest/html/vkspec.html#fundamentals-fpfixedconv
fn z16_code(depth: f32) -> Option<u16> {
    let scaled = f64::from(depth) * 65535.0;
    ((0.0..=65535.0).contains(&scaled) && scaled.fract() == 0.0).then_some(scaled as u16)
}

/// Planned semantic interpretation, carried with each immutable depth version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Unknown,
    UniformClear(u32),
    Expanded,
}

#[derive(Clone)]
pub(super) struct Frame {
    pub layout: Layout,
    pub clear: Option<u32>,
    /// Guest snapshot remains unchanged until publication; planned state advances
    /// in draw order even though queued GPU stores have not executed yet.
    pub baseline: Vec<u8>,
    pub state: State,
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
            Some(layout.clear_bits()?)
        } else {
            None
        };
        if z_test(d) && z_write(d) {
            maps.check_write(backing, ctx, layout.base, layout.bytes)?;
        }
        Ok(Self {
            layout,
            clear,
            baseline: bytes,
            state: clear.map_or(State::Expanded, State::UniformClear),
        })
    }

    pub fn reusable(&self, next: Option<Layout>) -> bool {
        next.is_some_and(|next| self.layout.base == next.base && self.planned_reusable(Some(next)))
    }

    pub fn planned_reusable(&self, next: Option<Layout>) -> bool {
        next.is_some_and(|next| {
            self.layout.bytes == next.bytes
                && match self.state {
                    State::Unknown => false,
                    State::UniformClear(bits) => next.clear_bits().ok() == Some(bits),
                    State::Expanded => true,
                }
        })
    }

    pub fn unchanged(
        &self,
        maps: &Mappings,
        backing: &DrawBacking<'_, impl Backing>,
        ctx: u32,
    ) -> Result<bool, DrawError> {
        Ok(backing.baseline_unchanged(maps, ctx, self.layout.base, &self.baseline)?)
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

    #[test]
    fn z16_clear_codes_are_exact_only() {
        for (depth, code) in [(0.0f32, Some(0u16)), (-0.0, Some(0)), (1.0, Some(0xffff))] {
            assert_eq!(z16_code(depth), code, "{depth}");
        }
        // Every f32 in (0, 1) is a dyadic fraction; 65535 is odd, so none is
        // an exact UNORM16 code. Sample the nearest and the halfway values.
        for depth in [
            0.5f32,
            0.25,
            0.75,
            1.0 / 65535.0,
            32768.0 / 65535.0,
            f32::MIN_POSITIVE,
            1.0 - f32::EPSILON,
        ] {
            assert_eq!(z16_code(depth), None, "{depth}");
        }
        for depth in [1.5f32, -0.5, f32::NAN, f32::INFINITY] {
            assert_eq!(z16_code(depth), None, "{depth}");
        }
    }

    pub(super) fn setup(
        write_metadata: bool,
    ) -> (
        Mappings,
        PageImages,
        DrawState,
        opgpu_surface::resolve::Resolved,
        Layout,
    ) {
        setup_format(write_metadata, false)
    }

    /// `z16`: the S35 ln19 Z_16 shadow-map form (clear 1.0, no stencil).
    pub(super) fn setup_format(
        write_metadata: bool,
        z16: bool,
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
        let mut maps = runtime.device.mappings;
        let mut d = states[0].clone();
        d.depth.depth_control = 0x76;
        let clear = if z16 { 1.0f32 } else { 0.75 };
        d.depth.depth_clear = clear;
        let tables = Tables::liverpool(RowSize::Kib2);
        let layout = opgpu_tiling::Layout::new(
            &tables,
            opgpu_tiling::Surface {
                tile_index: 0,
                element_bytes: if z16 { 2 } else { 4 },
                pitch: 2048,
                height: 1152,
            },
        )
        .unwrap();
        let b = layout.macro_geometry().unwrap().banks;
        d.depth.target = Some(state::DepthTarget {
            z_info: if z16 { 0xa0000001 } else { 0xa0000003 },
            stencil_info: if z16 { 0x20000000 } else { 0x20000001 },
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
        regs.write(reg::DB_DEPTH_CLEAR, [clear.to_bits()]).unwrap();
        let metadata = Layout::resolve(&regs, &d)
            .unwrap_or_else(|_| panic!("layout"))
            .unwrap();
        assert_eq!(metadata.bytes, 196608);
        let surface = resolve_depth(&d)
            .unwrap_or_else(|_| panic!("plane"))
            .unwrap();
        assert_eq!(surface.bytes, if z16 { 4718592 } else { 9437184 });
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

#[cfg(test)]
mod gpu_plan_host_tests {
    use super::*;

    #[test]
    fn cleared_htile_gpu_plan_stages_full_baseline_and_keeps_metadata_boundary() {
        // Reuse the public-source HTILE fixture; no Vulkan device is constructed.
        let (maps, mut pages, d, surface, metadata) = super::tests::setup(true);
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
            true,
            None,
        )
        .unwrap_or_else(|_| panic!("GPU transfer planning"));
        assert!(frame.gpu_tiled);
        assert!(frame.source.is_none());
        assert_eq!(frame.pixels.len(), surface.bytes as usize);
        // GPU LOAD performs the fill; retain physical RAM for CPU-change checks.
        assert!(frame.pixels.iter().all(|&b| b == 0xa5));
        assert_eq!(frame.htile.as_ref().unwrap().clear, Some(0.75f32.to_bits()));
        assert_eq!(host.cpu_depth_tiling_control, 0);
        assert_eq!(host.cpu_depth_tiling_plan, 0);
        // Planning must not publish metadata or physical depth before the draw.
        let mut before = vec![0; metadata.bytes];
        maps.read(&pages, fixture::CTX, metadata.base, &mut before)
            .unwrap();
        assert_eq!(uniform_clear(&before).ok(), Some(true));
        let mut output = 0.75f32.to_le_bytes().repeat(surface.bytes as usize / 4);
        let at = surface.levels[0].layout.offset(1, 1, 0) as usize;
        output[at..at + 4].copy_from_slice(&0.5f32.to_le_bytes());
        frame
            .store(&maps, &mut pages, fixture::CTX, &output, &mut host, None)
            .unwrap_or_else(|_| panic!("tiled GPU result publication"));
        let mut actual = vec![0; output.len()];
        maps.read(&pages, fixture::CTX, surface.base, &mut actual)
            .unwrap();
        assert_eq!(actual, output);
        maps.read(&pages, fixture::CTX, metadata.base, &mut before)
            .unwrap();
        assert_eq!(before, EXPANDED.to_le_bytes().repeat(metadata.bytes / 4));
        let mut cpu_host = HostStats::default();
        let cpu = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface,
            Some(metadata),
            32,
            16,
            &mut cpu_host,
            false,
            None,
        )
        .unwrap_or_else(|_| panic!("CPU control"));
        assert!(!cpu.gpu_tiled);
        assert_eq!(cpu_host.cpu_depth_tiling_control, 1);
        assert_eq!(cpu_host.cpu_depth_tiling_plan, 0);
    }

    /// S35 ln19: a cleared Z_16 HTILE target plans the same GPU LOAD with the
    /// UNORM16 fill word; the CPU control materializes identical pixels.
    #[test]
    fn cleared_z16_htile_plans_gpu_load_and_cpu_control_with_unorm16_word() {
        let (maps, pages, d, surface, metadata) = super::tests::setup_format(true, true);
        assert_eq!(surface.levels[0].layout.surface().element_bytes, 2);
        let mut host = HostStats::default();
        let frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface.clone(),
            Some(metadata),
            32,
            16,
            &mut host,
            true,
            None,
        )
        .unwrap_or_else(|_| panic!("GPU transfer planning"));
        assert!(frame.gpu_tiled);
        assert_eq!(frame.htile.as_ref().unwrap().clear, Some(0xffff_ffff));
        for defer in [false, true] {
            let plan = frame
                .transfer_plan(32, 16, defer)
                .unwrap_or_else(|e| panic!("Z_16 HTILE plan: {e}"));
            assert_eq!(plan.depth_clear, Some(0xffff_ffff));
            assert!(plan
                .validate_depth(opgpu_vulkan::DepthFormat::D16, 32, 16)
                .is_ok());
        }
        let cpu = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface,
            Some(metadata),
            32,
            16,
            &mut HostStats::default(),
            false,
            None,
        )
        .unwrap_or_else(|_| panic!("CPU control"));
        assert!(!cpu.gpu_tiled);
        assert_eq!(cpu.pixels, 0xffffu16.to_le_bytes().repeat(32 * 16));
    }

    #[test]
    fn gpu_plan_checks_htile_write_permission_before_staging_or_publication() {
        let (maps, pages, d, surface, metadata) = super::tests::setup(false);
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
                true,
                None,
            ),
            Err(DrawError::Fault(_))
        ));
        let mut bytes = vec![0; surface.bytes as usize];
        maps.read(&pages, fixture::CTX, surface.base, &mut bytes)
            .unwrap();
        assert!(bytes.iter().all(|&b| b == 0xa5));
    }
}

/// Keep the original immediate path whenever deferred attachment identity or
/// independent-plane ordering cannot be proved. This never changes admission.
pub(super) fn defer_fallback(
    immediate_control: bool,
    cpu_control: bool,
    maps: &Mappings,
    ctx: u32,
    d: &DrawState,
    depth: &opgpu_surface::resolve::Resolved,
    target: &opgpu_surface::resolve::Resolved,
) -> Result<Option<&'static str>, DrawError> {
    if immediate_control {
        return Ok(Some("htile_immediate_control"));
    }
    if cpu_control {
        return Ok(Some("htile_cpu_tiling_control"));
    }
    let t = d.depth.target.unwrap();
    if (z_write(d) && t.z_read_base != t.z_write_base)
        || (stencil_writes(d) && t.stencil_read_base != t.stencil_write_base)
    {
        return Ok(Some("htile_separate_read_write_bases"));
    }
    let stencil = if stencil_used(d) {
        Some(resolve_stencil(d)?)
    } else {
        None
    };
    if opgpu_vulkan::TransferPlan::depth_planes(
        depth.levels[0].layout,
        stencil.as_ref().map(|s| s.levels[0].layout),
        target.levels[0].pitch,
        target.levels[0].height,
    )
    .is_err()
    {
        return Ok(Some("htile_gpu_transfer_plan"));
    }
    // A failed alias proof is a scheduling fallback, not a new MAP check.
    // Let the original immediate LOAD retain its metadata-first fault order.
    let Ok(planes) = (|| -> Result<_, Fault> {
        let mut planes =
            vec![maps.read_aliases(ctx, u64::from(t.z_read_base) << 8, depth.bytes as usize)?];
        if let Some(s) = stencil {
            planes.push(maps.read_aliases(
                ctx,
                u64::from(t.stencil_read_base) << 8,
                s.bytes as usize,
            )?);
        }
        if !d.targets.is_empty() {
            planes.push(maps.read_aliases(ctx, target.base, target.bytes as usize)?);
        }
        Ok(planes)
    })() else {
        return Ok(Some("htile_alias_unproven"));
    };
    for (i, a) in planes.iter().enumerate() {
        if planes[i + 1..].iter().any(|b| {
            a.iter()
                .any(|&(lo, hi)| b.iter().any(|&(x, y)| lo < y && x < hi))
        }) {
            return Ok(Some("htile_attachment_alias"));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod deferred_host_tests {
    use super::*;

    #[test]
    fn ordered_metadata_identity_tracks_clear_register_until_planned_expansion() {
        let (maps, pages, d, surface, layout) = super::tests::setup(true);
        let mut h = Frame::load(layout, &maps, &pages, fixture::CTX, &d, &surface)
            .unwrap_or_else(|_| panic!("metadata LOAD"));
        let mut next = layout;
        next.clear_value = Some(0.125f32.to_bits());
        assert_eq!(h.state, State::UniformClear(0.75f32.to_bits()));
        assert!(h.planned_reusable(Some(layout)));
        assert!(!h.planned_reusable(Some(next)));
        assert!(h.reusable(Some(layout)));
        assert!(!h.reusable(Some(next)));
        h.state = State::Unknown;
        assert!(!h.planned_reusable(Some(layout)));
        h.state = State::Expanded; // A queued, writing draw plans expansion in order.
        assert!(h.planned_reusable(Some(next)));
        assert!(h.reusable(Some(next)));
        assert!(!h.reusable(None));
        next.base += 0x800;
        assert!(!h.reusable(Some(next)));
        next = layout;
        next.bytes += 4;
        assert!(!h.reusable(Some(next)));
    }

    #[test]
    fn metadata_cpu_changes_are_detected_and_survive_pending_expansion() {
        let (maps, mut pages, d, surface, layout) = super::tests::setup(true);
        let mut host = HostStats::default();
        let mut frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface.clone(),
            Some(layout),
            32,
            16,
            &mut host,
            true,
            None,
        )
        .unwrap_or_else(|_| panic!("LOAD"));
        let h = frame.htile.as_ref().unwrap();
        let pending = vec![(101, 0, layout.bytes as u64), (100, 0, surface.bytes)];
        let mut guarded = DrawBacking::new(&mut pages, pending.clone(), vec![]);
        assert!(h.unchanged(&maps, &guarded, fixture::CTX).unwrap_or(false));
        guarded.reset(pending.clone(), vec![(101, 0, layout.bytes as u64)]);
        assert!(h.unchanged(&maps, &guarded, fixture::CTX).is_err());
        assert!(guarded.blocked());
        assert_eq!(guarded.blocked_consumer(), "baseline_in_flight");
        guarded.reset(pending, vec![]);
        assert!(h.unchanged(&maps, &guarded, fixture::CTX).unwrap_or(false));
        assert!(!guarded.blocked());
        // An unsynchronized CPU re-clear has no visibility-time contract, but
        // the observed change must invalidate planning and survive that drain.
        let clear = 0x1111_1110u32.to_le_bytes().repeat(layout.bytes / 4);
        maps.write(&mut guarded, fixture::CTX, layout.base, &clear)
            .unwrap();
        assert!(!frame
            .htile
            .as_ref()
            .unwrap()
            .unchanged(&maps, &guarded, fixture::CTX)
            .unwrap_or(true));
        assert!(!guarded.blocked());
        // The same bytes cannot supply a new metadata LOAD while pending.
        assert!(Frame::load(layout, &maps, &guarded, fixture::CTX, &d, &surface).is_err());
        assert!(guarded.blocked());
        let mut output = 0.75f32.to_le_bytes().repeat(surface.bytes as usize / 4);
        output.extend_from_slice(&EXPANDED.to_le_bytes().repeat(layout.bytes / 4));
        frame
            .store(&maps, guarded.inner, fixture::CTX, &output, &mut host, None)
            .unwrap_or_else(|_| panic!("deferred publication"));
        let mut actual = vec![0; layout.bytes];
        maps.read(guarded.inner, fixture::CTX, layout.base, &mut actual)
            .unwrap();
        assert!(actual == clear);
    }

    #[test]
    fn retained_depth_and_htile_baselines_keep_preparation_batched_after_planned_expansion() {
        retained_plane_baselines(false);
    }

    #[test]
    fn in_flight_stencil_baseline_unwinds_and_retries_preparation() {
        retained_plane_baselines(true);
    }

    fn retained_plane_baselines(stencil: bool) {
        let (mut maps, mut pages, mut d, surface, layout) = super::tests::setup(true);
        let mut flights = vec![
            vec![(100, 0, surface.bytes)],
            vec![(101, 0, layout.bytes as u64)],
        ];
        if stencil {
            d.depth.depth_control |= 1;
            let target = d.depth.target.as_mut().unwrap();
            target.stencil_read_base = 0x40000;
            target.stencil_write_base = 0x40000;
            let s = resolve_stencil(&d).unwrap_or_else(|_| panic!("stencil plane"));
            maps.map(
                fixture::CTX,
                crate::Map {
                    va: s.base,
                    size: s.bytes,
                    attr: crate::GPU_READ | crate::GPU_WRITE,
                    backing: 102,
                    backing_offset: 0,
                },
            )
            .unwrap();
            pages.insert(102, 0, vec![17; s.bytes as usize]).unwrap();
            flights.push(vec![(102, 0, s.bytes)]);
        }
        let (runtime, _, _) = crate::capture_states::rectangle_capture_states(&fixture::fixture());
        let mut regs = runtime.state(fixture::CTX).unwrap().regs.clone();
        regs.write(reg::DB_HTILE_SURFACE, [8]).unwrap();
        regs.write(reg::DB_DEPTH_CLEAR, [0.125f32.to_bits()])
            .unwrap();
        let colour =
            opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), &d.targets[0])
                .unwrap();
        let mut baseline = vec![0; colour.bytes as usize];
        maps.read(&pages, fixture::CTX, colour.base, &mut baseline)
            .unwrap();
        let mut frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface.clone(),
            Some(layout),
            colour.levels[0].pitch,
            colour.levels[0].height,
            &mut HostStats::default(),
            true,
            None,
        )
        .unwrap_or_else(|_| panic!("LOAD"));
        frame.htile.as_mut().unwrap().state = State::Expanded;
        let mut aliases = maps
            .read_aliases(fixture::CTX, colour.base, baseline.len())
            .unwrap();
        let colour_alias_count = aliases.len();
        let depth_aliases = frame.publication_aliases(&maps, fixture::CTX).unwrap();
        aliases.extend_from_slice(&depth_aliases);
        let mut engine = DrawEngine::default();
        engine.batching = true;
        engine.resident = Some(Resident {
            input_epoch: None,
            imported: None,
            result: None,
            colour: true,
            deferred: true,
            gpu_tiled: true,
            ctx: fixture::CTX,
            surface: colour,
            comp_swap: d.targets[0].comp_swap(),
            baseline_pixels: baseline.clone(),
            baseline,
            aliases,
            colour_alias_count,
            dirty: true,
            versions: vec![],
            revision: None,
        });
        engine.depth_resident = Some(ResidentDepth {
            input_epoch: None,
            htile_provenance: None,
            frame,
            ctx: fixture::CTX,
            read_base: surface.base,
            versions: vec![],
            revision: None,
            aliases: depth_aliases,
            dirty: true,
        });
        engine.pending.push(Pending {
            serial: 1,
            ctx: fixture::CTX,
            regs: regs.clone(),
            packets: PacketState::default(),
            packet: DrawPacket {
                kind: d.draw.kind,
                count: d.draw.count,
                initiator: d.draw.initiator,
                predicate: d.draw.predicate,
            },
            key: (fixture::CTX, "auto", 4, 3, 1),
            textured: false,
            refusals: Default::default(),
            depth_write: true,
            z_write: true,
            stencil_write: false,
        });
        d.draw.initiator = 0;
        d.draw.kind = DrawKind::Index2 {
            index_addr: 0xdead0000,
            max_size: 2,
        };
        let mut guarded = DrawBacking::new(
            &mut pages,
            engine.pending_physical(&maps).unwrap(),
            engine.in_flight_physical(),
        );
        assert!(matches!(
            engine.run_inner(
                &maps,
                &mut guarded,
                fixture::CTX,
                &regs,
                &d,
                engine.preparation_epoch.begin()
            ),
            Err(DrawError::Skip("skipped_index_extent"))
        ));
        assert!(!guarded.blocked());
        assert_eq!(engine.sync_points, 0);
        assert_eq!(engine.pending.len(), 1);
        // Each comparison bypass must unwind when the corresponding physical
        // plane belongs to an eagerly submitted publication. Exercise the real
        // preparation path, then retry with the post-join range lists.
        for flight in flights {
            guarded.reset(engine.pending_physical(&maps).unwrap(), flight);
            assert!(matches!(
                engine.run_inner(
                    &maps,
                    &mut guarded,
                    fixture::CTX,
                    &regs,
                    &d,
                    engine.preparation_epoch.begin(),
                ),
                Err(DrawError::Fault(_))
            ));
            assert!(guarded.blocked());
            assert_eq!(guarded.blocked_consumer(), "baseline_in_flight");
            assert!(engine.gpu.is_none());
            guarded.reset(engine.pending_physical(&maps).unwrap(), vec![]);
            assert!(matches!(
                engine.run_inner(
                    &maps,
                    &mut guarded,
                    fixture::CTX,
                    &regs,
                    &d,
                    engine.preparation_epoch.begin(),
                ),
                Err(DrawError::Skip("skipped_index_extent"))
            ));
        }
        assert!(
            engine
                .depth_resident
                .as_ref()
                .unwrap()
                .frame
                .htile
                .as_ref()
                .unwrap()
                .state
                == State::Expanded
        );
        assert!(engine.gpu.is_none());
        assert!(maps
            .read(&guarded, fixture::CTX, surface.base, &mut [0; 4])
            .is_err());
    }

    #[test]
    fn immediate_publication_keeps_htile_alias_as_retained_colour_dependency() {
        let (mut maps, pages, d, surface, layout) = super::tests::setup(true);
        let alias = 0x1_0041_0000;
        maps.map(
            fixture::CTX,
            crate::Map {
                va: alias,
                size: layout.bytes as u64,
                attr: crate::GPU_READ,
                backing: 101,
                backing_offset: 0,
            },
        )
        .unwrap();
        let mut frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface.clone(),
            Some(layout),
            32,
            16,
            &mut HostStats::default(),
            false,
            None,
        )
        .unwrap_or_else(|_| panic!("immediate LOAD"));
        let colour = fixture::TARGET;
        let mut aliases = vec![(colour, colour + 16384)];
        aliases.extend(frame.publication_aliases(&maps, fixture::CTX).unwrap());
        let mut engine = DrawEngine::default();
        engine.resident = Some(Resident {
            input_epoch: None,
            imported: None,
            result: None,
            colour: true,
            deferred: false,
            gpu_tiled: false,
            ctx: fixture::CTX,
            surface,
            comp_swap: 1,
            baseline: Vec::new(),
            baseline_pixels: Vec::new(),
            aliases,
            colour_alias_count: 1,
            dirty: true,
            versions: Vec::new(),
            revision: None,
        });
        // The real READ_TAGS decision must drain colour for both VAs even
        // though the immediate DB store has already completed. Unrelated
        // prefetches must keep their existing non-draining behavior.
        assert!(engine.needs_host_read(layout.base, 92));
        assert!(engine.needs_host_read(alias, 92));
        assert!(!engine.needs_host_read(alias + layout.bytes as u64, 92));
        engine.resident.as_mut().unwrap().dirty = false;
        assert!(!engine.needs_host_read(alias, 92));
        frame.write_depth = false;
        assert!(frame
            .publication_aliases(&maps, fixture::CTX)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn recovered_nonwriting_prefix_does_not_publish_speculative_depth_or_metadata() {
        let (maps, mut pages, d, surface, layout) = super::tests::setup(true);
        let mut host = HostStats::default();
        let mut frame = DepthFrame::load(
            &maps,
            &pages,
            fixture::CTX,
            &d,
            surface.clone(),
            Some(layout),
            32,
            16,
            &mut host,
            true,
            None,
        )
        .unwrap_or_else(|_| panic!("LOAD"));
        let mut output = 0.5f32.to_le_bytes().repeat(surface.bytes as usize / 4);
        output.extend_from_slice(&EXPANDED.to_le_bytes().repeat(layout.bytes / 4));
        frame.write_depth = false; // restored from valid-prefix write enables
        frame
            .store(&maps, &mut pages, fixture::CTX, &output, &mut host, None)
            .unwrap_or_else(|_| panic!("nonwriting prefix"));
        let mut actual = vec![0; layout.bytes];
        maps.read(&pages, fixture::CTX, layout.base, &mut actual)
            .unwrap();
        assert!(uniform_clear(&actual).unwrap_or(false));
        let mut depth = [0; 4];
        maps.read(&pages, fixture::CTX, surface.base, &mut depth)
            .unwrap();
        assert_eq!(depth, [0xa5; 4]);
        assert_eq!(host.target_written_bytes, 0);
    }

    #[test]
    fn deferred_fallbacks_preserve_controls_and_uncertain_attachment_identity() {
        let (mut maps, _, mut d, surface, _) = super::tests::setup(true);
        // This setup has a large colour surface not mapped in this test; a
        // depth-only pass isolates each named fallback without creating Vulkan.
        d.targets.clear();
        let reason = |control, cpu, maps: &Mappings, d: &DrawState| {
            defer_fallback(control, cpu, maps, fixture::CTX, d, &surface, &surface)
                .unwrap_or_else(|_| panic!("fallback planning"))
        };
        assert_eq!(
            reason(true, false, &maps, &d),
            Some("htile_immediate_control")
        );
        assert_eq!(
            reason(false, true, &maps, &d),
            Some("htile_cpu_tiling_control")
        );
        assert_eq!(reason(false, false, &maps, &d), None);
        d.depth.target.as_mut().unwrap().z_write_base += 8;
        assert_eq!(
            reason(false, false, &maps, &d),
            Some("htile_separate_read_write_bases")
        );
        d.depth.target.as_mut().unwrap().z_write_base -= 8;
        let mut unmapped = d.clone();
        unmapped.depth.target.as_mut().unwrap().z_read_base = 0xdead0000;
        unmapped.depth.target.as_mut().unwrap().z_write_base = 0xdead0000;
        assert_eq!(
            reason(false, false, &maps, &unmapped),
            Some("htile_alias_unproven")
        );
        // An independent VA for S8 can alias the D32 backing. Do not batch it.
        let t = d.depth.target.as_mut().unwrap();
        t.stencil_read_base = 0x90000;
        t.stencil_write_base = t.stencil_read_base;
        d.depth.depth_control |= 1;
        let stencil = resolve_stencil(&d).unwrap_or_else(|_| panic!("S8"));
        maps.map(
            fixture::CTX,
            crate::Map {
                va: u64::from(d.depth.target.unwrap().stencil_read_base) << 8,
                size: stencil.bytes,
                attr: crate::GPU_READ | crate::GPU_WRITE,
                backing: 100,
                backing_offset: 0,
            },
        )
        .unwrap();
        assert_eq!(
            reason(false, false, &maps, &d),
            Some("htile_attachment_alias")
        );
    }
}
