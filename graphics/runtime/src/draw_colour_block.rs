// SPDX-License-Identifier: BSD-2-Clause
//! Colour-block operations and CMASK fast-clear state of colour targets.
//!
//! Draws whose `CB_COLOR_CONTROL.MODE` is neither CB_DISABLE nor CB_NORMAL
//! rewrite their own bound target from metadata and discard pixel shader
//! results, so the PS program is never read. GNM binds the null pixel shader
//! (VA 0) for them; Mesa binds a no-op fragment shader for the same passes.
//! READ: Mesa radeonsi gfx/si_blit.c si_blit_decompress_color (full-level
//! util_blitter_custom_color per layer), si_state.c si_create_blend_custom
//! (V_028808_CB_ELIMINATE_FAST_CLEAR, colormask 0xf), radv
//! meta/radv_meta_fast_clear.c (custom_blend_mode, radv_meta_nir_build_fs_noop).
//! https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/gfx/si_blit.c
//! https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/vulkan/meta/radv_meta_fast_clear.c
//!
//! Only CB_ELIMINATE_FAST_CLEAR is implemented. Every other mode is a named
//! refusal, never a submit fault.
//!
//! CMASK model (single-sample targets; FMASK and MSAA are refused by name).
//! A tile whose CMASK element is CLEARED reads as CLEAR_WORD0/1; an EXPANDED
//! tile's pixels are in memory. Both the elimination and a CB_NORMAL draw into
//! a FAST_CLEAR target first leave memory as an elimination of the whole
//! target would: the clear colour is written into every cleared tile, which
//! is then marked expanded. The draw then runs on an ordinary surface, the
//! same way `draw_htile.rs` expands a cleared HTILE before depth draws. Every
//! logical pixel value is unchanged by that step.
//! ASSUMED: hardware expands only the tiles a draw touches, so a guest that
//! read a target's raw memory without eliminating it first would see stale
//! bytes in untouched cleared tiles where we hold the clear colour; drivers
//! eliminate before such reads (radeonsi si_blit_decompress_color), and
//! stale bytes are not a value a title can rely on.
//! Texture reads need no CMASK step: a GFX7 T# has no metadata field
//! (gfx7.json SQ_IMG_RSRC_WORD6; COMPRESSION_EN appears only in gfx8.json),
//! so the texture unit reads the target's memory as it is, here as on
//! hardware.
use super::*;
use opgpu_drawstate::{
    catalog::{cb_color, COLOR_TARGETS},
    regs::enums,
    state::ColorTarget,
};
use opgpu_surface::cmask::{self, Cmask};
use opgpu_tiling::ArrayMode;
#[cfg(test)]
#[path = "../tests/support/draw_fixture.rs"]
mod fixture;

/// Flush reason: every earlier draw completes before the CB rewrites its
/// target, as for DMA_DATA. Not a lazy boundary: residents are materialized.
const REASON: &str = "cb_eliminate_fast_clear";
/// Flush reason of a CB_NORMAL draw that expands cleared CMASK tiles first.
const EXPAND_REASON: &str = "cmask_expand";

/// Outcomes of a completed colour-block operation (`draw::completed_action`).
pub(super) const COMPLETED: [&str; 2] = [REASON, "cb_eliminate_fast_clear_expanded"];

const CMASK_EXPANDED_BYTE: u8 = cmask::EXPANDED << 4 | cmask::EXPANDED;

/// `Some(mode)` when the draw is a colour-block operation: MODE is neither
/// CB_DISABLE (depth-only shader path) nor CB_NORMAL. One register field.
pub(super) fn operation(d: &DrawState) -> Option<u32> {
    let mode = d.blend.mode();
    (mode > enums::cbmode::CB_NORMAL).then_some(mode)
}

/// Named refusal of a colour-block mode without an implementation.
fn mode_refusal(mode: u32) -> &'static str {
    // gfx7.json CBMode: 3 CB_RESOLVE, 4 CB_DECOMPRESS, 5 CB_FMASK_DECOMPRESS;
    // 6 and 7 are outside the GFX7 enum (GFX8 uses 6 for DCC_DECOMPRESS).
    match mode {
        3 => "skipped_cb_mode_3",
        4 => "skipped_cb_mode_4",
        5 => "skipped_cb_mode_5",
        6 => "skipped_cb_mode_6",
        _ => "skipped_cb_mode_7",
    }
}

/// A colour target with CMASK fast clear (`INFO.FAST_CLEAR`), validated from
/// registers. No memory access yet.
#[derive(Debug)]
pub(super) struct Plan {
    surface: opgpu_surface::resolve::Resolved,
    cmask_base: u64,
    cmask: Cmask,
    /// The clear colour as the element's memory bytes; the refusal when a
    /// clear word is absent matters only once a cleared tile is found.
    pixel: Result<Vec<u8>, &'static str>,
}

impl Plan {
    pub fn resolve(regs: &opgpu_pm4::ShadowRegs, t: &ColorTarget) -> Result<Self, DrawError> {
        let get = |r: u32| regs.get(cb_color(r, t.slot as usize));
        if fields::cb_color0_info::COMPRESSION.is_set(t.info) {
            return skip("skipped_cmask_fmask");
        }
        if fields::cb_color0_info::ENDIAN.get(t.info) != 0 {
            return skip("skipped_cmask_endian");
        }
        if fields::cb_color0_info::CMASK_IS_LINEAR.is_set(t.info) {
            return skip("skipped_cmask_linear");
        }
        if t.slices() != (0, 1) {
            return skip("skipped_cmask_slices");
        }
        let tables = Tables::liverpool(RowSize::Kib2);
        let surface = opgpu_surface::resolve::color_target(&tables, t).map_err(|e| {
            DrawError::Skip(match e {
                opgpu_surface::Refusal::Multisample(_) => "skipped_cmask_msaa",
                _ => "skipped_cmask_target_layout",
            })
        })?;
        if surface.bytes > DEPTH_PLANE_BUDGET {
            return skip("skipped_cmask_resource_budget");
        }
        let level = &surface.levels[0];
        let mode = tables
            .tile_mode(level.tile_index)
            .ok_or(DrawError::Skip("skipped_cmask_target_layout"))?;
        // ac_compute_cmask: linear surfaces have no CMASK.
        if fields::cb_color0_info::LINEAR_GENERAL.is_set(t.info)
            || matches!(
                mode.array_mode,
                ArrayMode::LinearGeneral | ArrayMode::LinearAligned
            )
        {
            return skip("skipped_cmask_linear_target");
        }
        let element = surface.format.element;
        if element.block_w != 1 || !matches!(element.bytes, 1 | 2 | 4 | 8) {
            // radeonsi si_set_clear_color: 16-byte clear words are DCC-only.
            return skip("skipped_cmask_element_size");
        }
        // READ: radeonsi si_set_clear_color packs the colour with
        // util_pack_color in the surface's own format, so CLEAR_WORD0/1 are
        // the element's memory bits (low bytes first); radv
        // radv_format_pack_clear_color likewise. ENDIAN is refused above.
        let pixel = match (
            get(reg::CB_COLOR0_CLEAR_WORD0),
            get(reg::CB_COLOR0_CLEAR_WORD1),
        ) {
            (Some(lo), Some(hi)) => Ok((u64::from(lo) | u64::from(hi) << 32).to_le_bytes()
                [..element.bytes as usize]
                .to_vec()),
            _ => Err("skipped_cmask_clear_word_missing"),
        };
        let base =
            get(reg::CB_COLOR0_CMASK).ok_or(DrawError::Skip("skipped_cmask_register_missing"))?;
        let slice =
            get(CB_COLOR0_CMASK_SLICE).ok_or(DrawError::Skip("skipped_cmask_register_missing"))?;
        let cmask = Cmask::new(mode.pipe_config, level.pitch, level.height)
            .ok_or(DrawError::Skip("skipped_cmask_pipes"))?;
        // gfx7.json CB_COLOR0_CMASK_SLICE.TILE_MAX[13:0]: the guest's own
        // statement of the slice. Legacy Mesa, corrected Mesa's aligned slice,
        // and AddrLib pad differently; for one slice all describe the same
        // element addresses. Any other value means another layout.
        if !cmask.tile_max().contains(&(slice & 0x3fff)) {
            return skip("skipped_cmask_slice_layout");
        }
        let cmask_base = u64::from(base) << 8;
        if !cmask_base.is_multiple_of(u64::from(cmask.base_align())) {
            return skip("skipped_cmask_base_alignment");
        }
        Ok(Self {
            surface,
            cmask_base,
            cmask,
            pixel,
        })
    }

    /// Tiles of level 0 whose element is CLEARED, as pixel origins. Any
    /// compression code (FMASK states, invalid without MSAA) is refused.
    /// Elements outside the level (cache-line padding) carry no pixels.
    fn cleared_tiles(&self, tags: &[u8]) -> Result<Vec<(u32, u32)>, DrawError> {
        let level = &self.surface.levels[0];
        let mut tiles = Vec::new();
        for y in (0..level.height).step_by(cmask::TILE as usize) {
            for x in (0..level.pitch).step_by(cmask::TILE as usize) {
                match self.cmask.get(tags, x, y) {
                    cmask::CLEARED => tiles.push((x, y)),
                    cmask::EXPANDED => {}
                    _ => return skip("skipped_cmask_compressed"),
                }
            }
        }
        Ok(tiles)
    }

    /// Element byte ranges (from the surface base) of `tiles`, sorted and
    /// coalesced. A thin micro tile is usually one contiguous run.
    fn tile_runs(&self, tiles: &[(u32, u32)]) -> Vec<(u64, u64)> {
        let level = &self.surface.levels[0];
        let e = u64::from(self.surface.format.element.bytes);
        let mut runs = Vec::with_capacity(tiles.len());
        let mut tile = Vec::with_capacity((cmask::TILE * cmask::TILE) as usize);
        for &(x0, y0) in tiles {
            tile.clear();
            for y in y0..y0 + cmask::TILE {
                for x in x0..x0 + cmask::TILE {
                    let at = level.offset + level.layout.offset(x, y, 0);
                    tile.push((at, at + e));
                }
            }
            runs.extend(coalesce(&mut tile));
        }
        coalesce(&mut runs)
    }
}

fn coalesce(runs: &mut [(u64, u64)]) -> Vec<(u64, u64)> {
    runs.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::new();
    for &(lo, hi) in runs.iter() {
        match out.last_mut() {
            Some(last) if last.1 >= lo => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// The single target a CB_ELIMINATE_FAST_CLEAR rewrites. No memory access.
fn eliminate_plan(regs: &opgpu_pm4::ShadowRegs, d: &DrawState) -> Result<Plan, DrawError> {
    let get = |r: u32, reason: &'static str| regs.get(r).ok_or(DrawError::Skip(reason));
    if d.draw.predicate {
        return skip("skipped_cb_eliminate_predicated");
    }
    // Mesa's blitter disables depth/stencil for the pass; a DB side effect
    // in the same draw has no implementation here.
    if db_active(d) {
        return skip("skipped_cb_eliminate_depth");
    }
    // The slots the CB would bind, by the same rule as drawstate's
    // CB_NORMAL targets: a non-zero CB_TARGET_MASK nibble and a valid FORMAT.
    let mask = get(reg::CB_TARGET_MASK, "skipped_cb_eliminate_state_missing")?;
    let mut targets = Vec::new();
    for slot in 0..COLOR_TARGETS {
        let nib = (mask >> (4 * slot)) & 0xf;
        if nib == 0 {
            continue;
        }
        let state = |r| get(cb_color(r, slot), "skipped_cb_eliminate_state_missing");
        let info = state(reg::CB_COLOR0_INFO)?;
        if fields::cb_color0_info::FORMAT.get(info) == enums::color_format::COLOR_INVALID {
            continue;
        }
        targets.push(ColorTarget {
            slot: slot as u8,
            base: state(reg::CB_COLOR0_BASE)?,
            pitch: state(reg::CB_COLOR0_PITCH)?,
            slice: state(reg::CB_COLOR0_SLICE)?,
            view: state(reg::CB_COLOR0_VIEW)?,
            info,
            attrib: state(reg::CB_COLOR0_ATTRIB)?,
            blend: 0,
            write_mask: nib as u8,
        });
    }
    let t = match targets.as_slice() {
        [t] => *t,
        [] => return skip("skipped_cb_eliminate_no_target"),
        _ => return skip("skipped_cb_eliminate_multiple_targets"),
    };
    if t.write_mask != 0xf {
        return skip("skipped_cb_eliminate_target_mask");
    }
    if !fields::cb_color0_info::FAST_CLEAR.is_set(t.info) {
        // Without CMASK the CB has no fast-cleared tile to eliminate; not
        // a measured no-op, so keep it visible.
        return skip("skipped_cb_eliminate_cmask_disabled");
    }
    Plan::resolve(regs, &t)
}

/// gfx7.json `CB_COLOR0_CMASK_SLICE` (0x28C80); the generated `reg` list
/// names only registers the draw state derives.
const CB_COLOR0_CMASK_SLICE: u32 = 0xa320;

impl DrawEngine {
    /// Execute a colour-block draw. It never reads a shader program and is
    /// never queued as a draw: it either completes here, in packet order, or
    /// is a named refusal.
    pub(super) fn colour_block(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        d: &DrawState,
        mode: u32,
    ) -> Result<&'static str, DrawError> {
        if mode != enums::cbmode::CB_ELIMINATE_FAST_CLEAR {
            return skip(mode_refusal(mode));
        }
        if d.draw.count == 0 || d.draw.instances == 0 {
            return skip("skipped_empty_draw");
        }
        let plan = eliminate_plan(regs, d)?;
        // ASSUMED: an elimination covers the whole target (Mesa draws the
        // full level), so every cleared tile of it is expanded.
        Ok(if self.expand_cmask(maps, backing, ctx, &plan, REASON)? {
            "cb_eliminate_fast_clear"
        } else {
            // Every tile already holds its pixels: the CB writes nothing.
            "cb_eliminate_fast_clear_expanded"
        })
    }

    /// Before a CB_NORMAL VS/PS draw: a target with CMASK fast clear gets
    /// every cleared tile expanded, so the draw renders into, blends with and
    /// publishes an ordinary surface. Targets without FAST_CLEAR (Celeste)
    /// cost one flag test. An MRT draw expands every attached slot with
    /// FAST_CLEAR. GS draws call this from `run_staged` with their copy
    /// draw's state, after their own refusals.
    ///
    /// Nothing is written unless every target-side rule passes for every
    /// target first, so a draw refused by one of them leaves memory alone:
    /// run()'s fixed-function gate (`fixed_function_admits`), the attached
    /// targets' layout, extent and overlap rules (`colour_target_refusal`,
    /// `mrt_targets`), every CMASK against every plane, Z/stencil/HTILE and
    /// every other CMASK (`skipped_cmask_plane_alias`), every CMASK's tags
    /// (`skipped_cmask_compressed`) and clear words
    /// (`skipped_cmask_clear_word_missing`), write access to every plane and
    /// CMASK, and the host capabilities of the attachments. A rule that
    /// run() repeats is left to run() to name; the rest are named here.
    /// Refusals that need the shader programs (run() reads them later) come
    /// after the expansion, which keeps every logical pixel value.
    /// Each target is expanded exactly as an elimination expands it.
    pub(super) fn expand_before_draw(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        d: &DrawState,
    ) -> Result<(), DrawError> {
        if !d
            .targets
            .iter()
            .any(|t| fields::cb_color0_info::FAST_CLEAR.is_set(t.info))
        {
            return Ok(());
        }
        // run() refuses these before any target access; leave memory alone.
        if d.draw.count == 0 || d.draw.instances == 0 || d.draw.predicate {
            return Ok(());
        }
        let mrt = colour::is_mrt(d);
        let attached: Vec<&ColorTarget> = if mrt {
            colour::mrt_attachments(d).collect()
        } else {
            d.targets.iter().collect()
        };
        let plans: Result<Vec<_>, _> = attached
            .iter()
            .filter(|t| fields::cb_color0_info::FAST_CLEAR.is_set(t.info))
            .map(|t| Plan::resolve(regs, t))
            .collect();
        // An MRT draw whose every CMASK already reads EXPANDED (most of LN's
        // GBuffer draws) has nothing to write: skip the gates below. This
        // path only reads; anything unusual takes the full path.
        if mrt
            && plans
                .as_ref()
                .is_ok_and(|plans| self.cmask_expanded(maps, backing, ctx, plans))
        {
            return Ok(());
        }
        if !fixed_function_admits(regs, d) {
            return Ok(());
        }
        let plans = plans?;
        // validate_state_route resolved both above.
        let (Ok(depth), Ok(htile)) = (resolve_depth(d), htile::Layout::resolve(regs, d)) else {
            return Ok(());
        };
        // run()'s rule for the first bound slot, attached or not; then, for
        // an MRT draw, the attached slots. run() makes the same calls on the
        // same inputs and refuses by the same names.
        match first_target_surface(d, depth.as_ref()) {
            Ok(_) => {}
            Err(DrawError::Skip(_)) => return Ok(()),
            Err(e) => return Err(e),
        }
        let targets = if mrt {
            match self.mrt_targets(maps, ctx, d, depth.as_ref(), htile) {
                Ok(targets) => targets,
                Err(DrawError::Skip(_)) => return Ok(()),
                Err(e) => return Err(e),
            }
        } else {
            Vec::new()
        };
        let planes: Vec<_> = if mrt {
            targets.iter().map(|t| t.surface()).collect()
        } else {
            plans.iter().map(|p| &p.surface).collect()
        };
        // A CMASK sharing bytes with a plane, Z, stencil, HTILE or another
        // CMASK would change them under the expansion, an order GCN does not
        // define.
        let metadata: Vec<_> = plans
            .iter()
            .map(|p| (p.cmask_base, p.cmask.bytes()))
            .collect();
        if residency::metadata_overlaps(maps, ctx, &planes, depth.as_ref(), d, htile, &metadata)? {
            return skip("skipped_cmask_plane_alias");
        }
        let mut expansions = Vec::with_capacity(plans.len());
        for plan in &plans {
            if let Some(e) = self.read_expansion(maps, backing, ctx, plan, EXPAND_REASON)? {
                expansions.push(e);
            }
        }
        if expansions.is_empty() {
            return Ok(());
        }
        // Host capabilities need the device; run() creates it the same way.
        if self.gpu.is_none() {
            self.gpu = Some(self.create_gpu()?);
        }
        let gpu = self.gpu.as_ref().expect("created above");
        match attachment_capabilities(gpu, d, mrt.then_some(&targets[..]), false) {
            Ok(()) => {}
            // run() repeats the same query and refuses by the same name.
            Err(DrawError::Skip(_)) => return Ok(()),
            Err(e) => return Err(e),
        }
        for e in expansions {
            self.write_expansion(maps, backing, ctx, e, EXPAND_REASON)?;
        }
        Ok(())
    }

    /// Whether every CMASK of `plans` reads fully EXPANDED, without a flush:
    /// false when a queued producer of a CMASK is pending or a read fails.
    fn cmask_expanded(
        &self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        plans: &[Plan],
    ) -> bool {
        plans.iter().all(|plan| {
            let bytes = plan.cmask.bytes();
            if self.needs_memory_read(maps, ctx, plan.cmask_base, bytes as u64) {
                return false;
            }
            let mut tags = vec![0; bytes];
            maps.read(backing, ctx, plan.cmask_base, &mut tags).is_ok()
                && tags.iter().all(|&b| b == CMASK_EXPANDED_BYTE)
        })
    }

    /// Write the clear colour into every CLEARED tile of `plan`'s target and
    /// mark those tiles EXPANDED, as an elimination would. Returns whether
    /// memory changed. Memory faults stay faults (the CB would fault too).
    fn expand_cmask(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        plan: &Plan,
        reason: &'static str,
    ) -> Result<bool, DrawError> {
        // Metadata and pixels sharing physical bytes have no CB interpretation.
        let metadata = maps.read_aliases(ctx, plan.cmask_base, plan.cmask.bytes())?;
        let plane = maps.read_aliases(ctx, plan.surface.base, plan.surface.bytes as usize)?;
        if metadata
            .iter()
            .any(|&(a, b)| plane.iter().any(|&(lo, hi)| a < hi && lo < b))
        {
            return skip("skipped_cmask_plane_alias");
        }
        let Some(e) = self.read_expansion(maps, backing, ctx, plan, reason)? else {
            return Ok(false);
        };
        self.write_expansion(maps, backing, ctx, e, reason)?;
        Ok(true)
    }

    /// Read `plan`'s CMASK and check everything its expansion needs, without
    /// writing: `None` when no tile is cleared. Every refusal of an expansion
    /// is here (`skipped_cmask_compressed`, `skipped_cmask_clear_word_missing`
    /// and write access to the plane and the CMASK).
    fn read_expansion<'p>(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        plan: &'p Plan,
        reason: &'static str,
    ) -> Result<Option<Expansion<'p>>, DrawError> {
        let bytes = plan.cmask.bytes();
        // A queued producer of the metadata reaches RAM before the CB reads it.
        if self.needs_memory_read(maps, ctx, plan.cmask_base, bytes as u64) {
            self.flush_for(reason, maps, backing)?;
        }
        let mut tags = vec![0; bytes];
        maps.read(backing, ctx, plan.cmask_base, &mut tags)?;
        if tags.iter().all(|&b| b == CMASK_EXPANDED_BYTE) {
            return Ok(None);
        }
        // A driver fast clear writes the whole slice (radeonsi si_clear.c
        // clears cmask_size): then the target is uniform and tiling is
        // immaterial for the fill. Anything else goes through the per-tile
        // element addresses.
        let tiles = if tags.iter().all(|&b| b == 0) {
            None
        } else {
            let tiles = plan.cleared_tiles(&tags)?;
            if tiles.is_empty() {
                return Ok(None);
            }
            Some(tiles)
        };
        let pixel = plan
            .pixel
            .as_deref()
            .map_err(|&reason| DrawError::Skip(reason))?;
        maps.check_write(backing, ctx, plan.surface.base, plan.surface.bytes as usize)?;
        maps.check_write(backing, ctx, plan.cmask_base, bytes)?;
        Ok(Some(Expansion {
            plan,
            tags,
            tiles,
            pixel,
        }))
    }

    /// The writes of a checked expansion (`read_expansion`).
    fn write_expansion(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        e: Expansion<'_>,
        reason: &'static str,
    ) -> Result<(), DrawError> {
        let Expansion {
            plan,
            mut tags,
            tiles,
            pixel,
        } = e;
        // Earlier readers see the old pixels and earlier writers precede the
        // fill; the next draw reloads the target from RAM. Writes go through
        // Mappings::write, so host write tracking sees them as it sees DMA.
        self.flush_for(reason, maps, backing)?;
        let runs = match &tiles {
            None => vec![(0, plan.surface.bytes)],
            Some(tiles) => plan.tile_runs(tiles),
        };
        const CHUNK: u64 = 1 << 22;
        let longest = runs.iter().map(|&(lo, hi)| hi - lo).max().unwrap_or(0);
        let chunk = pixel.repeat((CHUNK.min(longest) as usize / pixel.len()).max(1));
        let mut written = 0;
        for (lo, hi) in runs {
            let mut at = lo;
            while at < hi {
                let n = (chunk.len() as u64).min(hi - at);
                maps.write(backing, ctx, plan.surface.base + at, &chunk[..n as usize])?;
                at += n;
            }
            written += hi - lo;
        }
        // Then the tags: the CB marks expanded tiles as no longer cleared.
        match &tiles {
            None => tags.fill(CMASK_EXPANDED_BYTE),
            Some(tiles) => {
                for &(x, y) in tiles {
                    let (at, shift) = plan.cmask.nibble(x, y);
                    tags[at] |= cmask::EXPANDED << shift;
                }
            }
        }
        maps.write(backing, ctx, plan.cmask_base, &tags)?;
        self.host.target_written_bytes += written + tags.len() as u64;
        Ok(())
    }
}

/// A checked expansion of one target, not yet written (`read_expansion`).
struct Expansion<'p> {
    plan: &'p Plan,
    tags: Vec<u8>,
    /// Origins of the cleared tiles; `None` when every tag is CLEARED (the
    /// uniform driver fast clear fills the whole slice).
    tiles: Option<Vec<(u32, u32)>>,
    pixel: &'p [u8],
}

#[cfg(test)]
mod tests {
    use super::fixture;
    use super::*;
    use crate::{Map, PageImages, Runtime, GPU_READ, GPU_WRITE};
    use opgpu_tiling::PipeConfig;

    const CMASK: u64 = 0x1_0003_0000;
    const CMASK_ID: u32 = 200;
    // 64x64 RGBA8, slot 13 (1D thin, P8_32x32_16x16): 16 KiB, the fixture's
    // TARGET mapping. ac_compute_cmask, 8 pipes: 512x256 -> 1024 B of
    // elements, slice aligned to 2048 B.
    const CMASK_BYTES: usize = 2048;
    const CLEAR: [u8; 4] = [0x11, 0x22, 0x33, 0x44];
    /// The fixture's initial target bytes (draw_fixture.rs).
    const OLD: [u8; 4] = [17; 4];
    /// The fixture's pixel shader (draw_fixture.rs: vs_va + 256).
    const FIXTURE_PS: u64 = 0x1_0000_4100;
    // The fixture triangle (0,64)-(64,64)-(0,0) covers pixels with x < y.
    const INSIDE: (u32, u32) = (2, 60);
    const OUTSIDE: (u32, u32) = (60, 2);

    struct Case {
        runtime: Runtime,
        pages: PageImages,
        regs: opgpu_pm4::ShadowRegs,
        packets: PacketState,
        packet: DrawPacket,
    }

    fn put(regs: &mut opgpu_pm4::ShadowRegs, r: u32, v: u32) {
        regs.write(r, [v]).unwrap();
    }

    fn codec() -> Cmask {
        Cmask::new(PipeConfig::P8_32x32_16x16, 64, 64).unwrap()
    }

    /// The fixture draw retargeted to a tiled FAST_CLEAR surface, with a CMASK.
    fn case(cmask_nibble: u8) -> Case {
        let (mut runtime, mut pages, snapshots) =
            crate::capture_states::rectangle_capture_snapshots(&fixture::fixture());
        let (mut regs, packets, packet) = snapshots[0].clone();
        put(&mut regs, reg::CB_COLOR0_ATTRIB, 13);
        put(&mut regs, reg::CB_COLOR0_INFO, 0x8828 | 1 << 13);
        put(&mut regs, reg::CB_COLOR0_CMASK, (CMASK >> 8) as u32);
        put(&mut regs, CB_COLOR0_CMASK_SLICE, 7);
        put(
            &mut regs,
            reg::CB_COLOR0_CLEAR_WORD0,
            u32::from_le_bytes(CLEAR),
        );
        put(&mut regs, reg::CB_COLOR0_CLEAR_WORD1, 0);
        // A complete second slot, bound only when a test widens CB_TARGET_MASK.
        for r in [
            reg::CB_COLOR0_BASE,
            reg::CB_COLOR0_PITCH,
            reg::CB_COLOR0_SLICE,
            reg::CB_COLOR0_VIEW,
            reg::CB_COLOR0_INFO,
            reg::CB_COLOR0_ATTRIB,
        ] {
            let v = regs.get(r).unwrap();
            put(&mut regs, cb_color(r, 1), v);
        }
        runtime
            .device
            .mappings
            .map(
                fixture::CTX,
                Map {
                    va: CMASK,
                    size: 16384,
                    attr: GPU_READ | GPU_WRITE,
                    backing: CMASK_ID,
                    backing_offset: 0,
                },
            )
            .unwrap();
        let mut bytes = vec![0x5a; 16384];
        bytes[..CMASK_BYTES].fill(cmask_nibble | cmask_nibble << 4);
        pages.insert(CMASK_ID, 0, bytes).unwrap();
        Case {
            runtime,
            pages,
            regs,
            packets,
            packet,
        }
    }

    /// An expanded CMASK whose tiles at the given pixel origins are cleared.
    fn mixed(tiles: &[(u32, u32)]) -> Case {
        let mut c = case(0xf);
        for &(x, y) in tiles {
            set_tile(&mut c, x, y, cmask::CLEARED);
        }
        c
    }

    fn set_tile(c: &mut Case, x: u32, y: u32, value: u8) {
        let (at, shift) = codec().nibble(x, y);
        let mut byte = read(c, CMASK + at as u64, 1)[0];
        byte = byte & !(0xf << shift) | value << shift;
        c.runtime
            .device
            .mappings
            .write(&mut c.pages, fixture::CTX, CMASK + at as u64, &[byte])
            .unwrap();
    }

    /// The pass as Little Nightmares encodes it: MODE=2, no pixel shader.
    fn eliminate(c: &mut Case) {
        put(&mut c.regs, reg::CB_COLOR_CONTROL, 0x00cc_0020);
        put(&mut c.regs, reg::SPI_SHADER_PGM_LO_PS, 0);
        put(&mut c.regs, reg::SPI_SHADER_PGM_HI_PS, 0);
    }

    /// Back to the fixture's CB_NORMAL draw.
    fn normal(c: &mut Case) {
        put(&mut c.regs, reg::CB_COLOR_CONTROL, 0x00cc_0010);
        put(
            &mut c.regs,
            reg::SPI_SHADER_PGM_LO_PS,
            (FIXTURE_PS >> 8) as u32,
        );
    }

    fn execute(engine: &mut DrawEngine, c: &mut Case) -> Result<&'static str, Fault> {
        engine.execute(
            &c.runtime.device.mappings,
            &mut c.pages,
            fixture::CTX,
            &c.regs,
            &c.packets,
            c.packet,
        )
    }

    fn publish(engine: &mut DrawEngine, c: &mut Case) {
        engine
            .flush_for("submit_end", &c.runtime.device.mappings, &mut c.pages)
            .unwrap();
    }

    fn read(c: &Case, va: u64, len: usize) -> Vec<u8> {
        let mut out = vec![0; len];
        c.runtime
            .device
            .mappings
            .read(&c.pages, fixture::CTX, va, &mut out)
            .unwrap();
        out
    }

    /// Element `(x, y)` of the 64x64 1D-thin target.
    fn pixel(c: &Case, x: u32, y: u32) -> [u8; 4] {
        let layout = opgpu_tiling::Layout::new(
            &Tables::liverpool(RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 13,
                element_bytes: 4,
                pitch: 64,
                height: 64,
            },
        )
        .unwrap();
        let at = fixture::TARGET + layout.offset(x, y, 0);
        read(c, at, 4).try_into().unwrap()
    }

    fn pixels(c: &Case) -> Vec<[u8; 4]> {
        (0..64)
            .flat_map(|y| (0..64).map(move |x| (x, y)))
            .map(|(x, y)| pixel(c, x, y))
            .collect()
    }

    fn tile_is(c: &Case, (x0, y0): (u32, u32), value: [u8; 4]) -> bool {
        (y0..y0 + 8).all(|y| (x0..x0 + 8).all(|x| pixel(c, x, y) == value))
    }

    #[test]
    fn cmask_slice_register_matches_the_catalogue() {
        assert_eq!(
            opgpu_drawstate::catalog::index("CB_COLOR0_CMASK_SLICE"),
            Some(CB_COLOR0_CMASK_SLICE)
        );
    }

    #[test]
    fn plan_uses_the_addrlib_layout_and_accepts_either_tile_max() {
        for tile_max in [7, 15] {
            let mut c = case(0);
            put(&mut c.regs, CB_COLOR0_CMASK_SLICE, tile_max);
            let d = state::derive(&c.regs, &c.packets, c.packet);
            let plan = Plan::resolve(&c.regs, &d.targets[0]).unwrap_or_else(|_| panic!());
            assert_eq!(plan.cmask, codec());
            assert_eq!(plan.cmask.bytes(), CMASK_BYTES);
            assert_eq!(plan.pixel.as_deref(), Ok(&CLEAR[..]));
        }
    }

    #[test]
    fn plan_accepts_all_720p_tile_max_conventions_and_refuses_other_values() {
        let mut c = case(0);
        put(&mut c.regs, reg::CB_COLOR0_PITCH, 1280 / 8 - 1);
        put(&mut c.regs, reg::CB_COLOR0_SLICE, 1280 * 720 / 64 - 1);
        let d = state::derive(&c.regs, &c.packets, c.packet);
        for tile_max in [71, 79, 95] {
            put(&mut c.regs, CB_COLOR0_CMASK_SLICE, tile_max);
            let plan = Plan::resolve(&c.regs, &d.targets[0]).unwrap_or_else(|_| {
                panic!("valid 720p TILE_MAX {tile_max} refused");
            });
            assert_eq!(plan.cmask.bytes(), 10240);
            assert_eq!(plan.cmask.extent(), (1536, 768));
        }
        for tile_max in [70, 72, 78, 80, 94, 96] {
            put(&mut c.regs, CB_COLOR0_CMASK_SLICE, tile_max);
            assert!(matches!(
                Plan::resolve(&c.regs, &d.targets[0]),
                Err(DrawError::Skip("skipped_cmask_slice_layout"))
            ));
        }
    }

    fn check_aligned_slice_720p_target(elimination: bool) {
        const TARGET: u64 = 0x1_0010_0000;
        const TARGET_BYTES: usize = 1280 * 720 * 4;
        const TAG_BYTES: usize = 10240;
        let layout = opgpu_tiling::Layout::new(
            &Tables::liverpool(RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 13,
                element_bytes: 4,
                pitch: 1280,
                height: 720,
            },
        )
        .unwrap();
        let mut c = case(0);
        put(&mut c.regs, reg::CB_COLOR0_BASE, (TARGET >> 8) as u32);
        put(&mut c.regs, reg::CB_COLOR0_PITCH, 1280 / 8 - 1);
        put(&mut c.regs, reg::CB_COLOR0_SLICE, 1280 * 720 / 64 - 1);
        put(&mut c.regs, CB_COLOR0_CMASK_SLICE, 79);
        c.runtime
            .device
            .mappings
            .map(
                fixture::CTX,
                Map {
                    va: TARGET,
                    size: TARGET_BYTES as u64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 201,
                    backing_offset: 0,
                },
            )
            .unwrap();
        c.pages
            .insert(201, 0, OLD.repeat(TARGET_BYTES / 4))
            .unwrap();
        c.runtime
            .device
            .mappings
            .write(&mut c.pages, fixture::CTX, CMASK, &vec![0; TAG_BYTES])
            .unwrap();
        if elimination {
            eliminate(&mut c);
        }
        let mut engine = DrawEngine::default();
        engine.begin_submit();
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            if elimination {
                "cb_eliminate_fast_clear"
            } else {
                "draw_executed"
            }
        );
        publish(&mut engine, &mut c);
        engine.end_submit();
        assert_eq!(read(&c, CMASK, TAG_BYTES), vec![0xff; TAG_BYTES]);
        assert_eq!(read(&c, CMASK + TAG_BYTES as u64, 16), vec![0x5a; 16]);
        assert_eq!(read(&c, TARGET + layout.offset(1279, 719, 0), 4), CLEAR);
        if elimination {
            assert_eq!(
                read(&c, TARGET, TARGET_BYTES),
                CLEAR.repeat(TARGET_BYTES / 4)
            );
        } else {
            let drawn = read(&c, TARGET + layout.offset(INSIDE.0, INSIDE.1, 0), 4);
            assert_ne!(drawn, CLEAR);
            assert_ne!(drawn, OLD);
            assert_eq!(
                read(&c, TARGET + layout.offset(OUTSIDE.0, OUTSIDE.1, 0), 4),
                CLEAR
            );
            assert_eq!(engine.executed, 1);
        }
        assert!(engine.refusals.is_empty());
    }

    #[test]
    fn aligned_slice_720p_target_preserves_draws() {
        check_aligned_slice_720p_target(false);
    }

    #[test]
    fn aligned_slice_720p_target_preserves_fast_clear_elimination() {
        check_aligned_slice_720p_target(true);
    }

    #[test]
    fn cleared_tiles_follow_the_element_addresses() {
        let c = case(0);
        let d = state::derive(&c.regs, &c.packets, c.packet);
        let plan = Plan::resolve(&c.regs, &d.targets[0]).unwrap_or_else(|_| panic!());
        let mut tags = vec![0xff; CMASK_BYTES];
        assert!(plan
            .cleared_tiles(&tags)
            .unwrap_or_else(|_| panic!())
            .is_empty());
        for (x, y) in [(8, 0), (56, 48)] {
            let (at, shift) = codec().nibble(x, y);
            tags[at] &= !(0xf << shift);
        }
        assert_eq!(
            plan.cleared_tiles(&tags).unwrap_or_else(|_| panic!()),
            vec![(8, 0), (56, 48)]
        );
        // One 8x8 tile of a 1D-thin RGBA8 surface is one 256-byte micro tile.
        let runs = plan.tile_runs(&[(8, 0), (56, 48)]);
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|&(lo, hi)| hi - lo == 256));
        let (at, shift) = codec().nibble(0, 0);
        tags[at] = tags[at] & !(0xf << shift) | 0xc << shift;
        assert!(matches!(
            plan.cleared_tiles(&tags),
            Err(DrawError::Skip("skipped_cmask_compressed"))
        ));
    }

    #[test]
    fn null_ps_elimination_with_cleared_cmask_fills_the_clear_colour() {
        let mut c = case(0);
        eliminate(&mut c);
        let mut engine = DrawEngine::default();
        engine.begin_submit();
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "cb_eliminate_fast_clear"
        );
        assert_eq!(read(&c, fixture::TARGET, 16384), CLEAR.repeat(4096));
        // The tags are expanded; bytes past the CMASK slice are untouched.
        assert_eq!(read(&c, CMASK, CMASK_BYTES), vec![0xff; CMASK_BYTES]);
        assert_eq!(read(&c, CMASK + CMASK_BYTES as u64, 16), vec![0x5a; 16]);
        // A second elimination sees expanded tags and writes nothing.
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "cb_eliminate_fast_clear_expanded"
        );
        assert_eq!(engine.executed, 0);
        assert!(engine.refusals.is_empty());
        engine.end_submit();
        // Both outcomes complete the packet: discovery records no skip.
        for action in COMPLETED {
            assert!(crate::draw::completed_action(action), "{action}");
        }
        assert!(!crate::draw::completed_action("skipped_cmask_compressed"));
    }

    #[test]
    fn expanded_cmask_elimination_leaves_the_target_unchanged() {
        let mut c = case(0xf);
        eliminate(&mut c);
        let before = read(&c, fixture::TARGET, 16384);
        let mut engine = DrawEngine::default();
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "cb_eliminate_fast_clear_expanded"
        );
        assert_eq!(read(&c, fixture::TARGET, 16384), before);
        assert_eq!(read(&c, CMASK, CMASK_BYTES), vec![0xff; CMASK_BYTES]);
    }

    #[test]
    fn mixed_cmask_elimination_fills_only_the_cleared_tiles() {
        let mut c = mixed(&[(0, 0), (56, 56)]);
        eliminate(&mut c);
        let mut engine = DrawEngine::default();
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "cb_eliminate_fast_clear"
        );
        assert!(tile_is(&c, (0, 0), CLEAR));
        assert!(tile_is(&c, (56, 56), CLEAR));
        let all = pixels(&c);
        assert_eq!(all.iter().filter(|&&p| p == CLEAR).count(), 128);
        assert_eq!(all.iter().filter(|&&p| p == OLD).count(), 4096 - 128);
        assert_eq!(read(&c, CMASK, CMASK_BYTES), vec![0xff; CMASK_BYTES]);
        assert!(engine.refusals.is_empty());
    }

    #[test]
    fn compressed_cmask_is_a_named_refusal_that_writes_nothing() {
        let mut c = mixed(&[(0, 0)]);
        set_tile(&mut c, 8, 8, 0xc);
        eliminate(&mut c);
        let before = read(&c, fixture::TARGET, 16384);
        let mut engine = DrawEngine::default();
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "skipped_cmask_compressed"
        );
        assert_eq!(read(&c, fixture::TARGET, 16384), before);
        assert_eq!(engine.refusals["skipped_cmask_compressed"], 1);
        // A draw into it is refused the same way, before any shader read.
        normal(&mut c);
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "skipped_cmask_compressed"
        );
        assert_eq!(read(&c, fixture::TARGET, 16384), before);
        // The submit continues: a draw into a target without CMASK executes.
        put(&mut c.regs, reg::CB_COLOR0_INFO, 0x8828);
        assert_eq!(execute(&mut engine, &mut c).unwrap(), "draw_executed");
    }

    #[test]
    fn other_colour_block_modes_are_named_refusals_without_shader_reads() {
        for (mode, reason) in [
            (3, "skipped_cb_mode_3"),
            (4, "skipped_cb_mode_4"),
            (5, "skipped_cb_mode_5"),
            (6, "skipped_cb_mode_6"),
            (7, "skipped_cb_mode_7"),
        ] {
            let mut c = case(0);
            eliminate(&mut c);
            put(&mut c.regs, reg::CB_COLOR_CONTROL, 0x00cc_0000 | mode << 4);
            let before = read(&c, fixture::TARGET, 16384);
            let mut engine = DrawEngine::default();
            assert_eq!(execute(&mut engine, &mut c).unwrap(), reason);
            assert_eq!(read(&c, fixture::TARGET, 16384), before);
        }
    }

    #[test]
    fn unsupported_elimination_state_is_refused_before_memory_access() {
        // An unmapped CMASK would fault on access; each refusal precedes it.
        for (edit, reason) in [
            (
                (reg::CB_COLOR0_INFO, 0x8828),
                "skipped_cb_eliminate_cmask_disabled",
            ),
            (
                (reg::CB_COLOR0_INFO, 0x8828 | 3 << 13),
                "skipped_cmask_fmask",
            ),
            ((reg::CB_TARGET_MASK, 7), "skipped_cb_eliminate_target_mask"),
            (
                (reg::CB_TARGET_MASK, 0xff),
                "skipped_cb_eliminate_multiple_targets",
            ),
            ((reg::CB_TARGET_MASK, 0), "skipped_cb_eliminate_no_target"),
            ((reg::CB_COLOR0_ATTRIB, 8), "skipped_cmask_linear_target"),
            ((reg::CB_COLOR0_ATTRIB, 13 | 1 << 12), "skipped_cmask_msaa"),
            ((CB_COLOR0_CMASK_SLICE, 6), "skipped_cmask_slice_layout"),
            (
                (reg::CB_COLOR0_CMASK, 0x0100_0301),
                "skipped_cmask_base_alignment",
            ),
        ] {
            let mut c = case(0);
            eliminate(&mut c);
            put(&mut c.regs, edit.0, edit.1);
            if edit.0 != reg::CB_COLOR0_CMASK {
                put(&mut c.regs, reg::CB_COLOR0_CMASK, 0x0dea_d000);
            }
            let mut engine = DrawEngine::default();
            assert_eq!(execute(&mut engine, &mut c).unwrap(), reason, "{edit:x?}");
        }
    }

    #[test]
    fn fmask_and_msaa_draw_targets_are_refused_by_name() {
        for ((info, attrib), reason) in [
            ((0x8828 | 3 << 13, 13), "skipped_cmask_fmask"),
            ((0x8828 | 1 << 14, 13), "skipped_target_fmask"),
            ((0x8828 | 1 << 13, 13 | 1 << 12), "skipped_cmask_msaa"),
        ] {
            let mut c = case(0);
            put(&mut c.regs, reg::CB_COLOR0_INFO, info);
            put(&mut c.regs, reg::CB_COLOR0_ATTRIB, attrib);
            let before = read(&c, fixture::TARGET, 16384);
            let mut engine = DrawEngine::default();
            assert_eq!(execute(&mut engine, &mut c).unwrap(), reason);
            assert_eq!(read(&c, fixture::TARGET, 16384), before);
            assert_eq!(read(&c, CMASK, CMASK_BYTES), vec![0; CMASK_BYTES]);
        }
    }

    #[test]
    fn draw_into_a_cleared_target_keeps_the_clear_colour_outside_the_draw() {
        let mut c = case(0);
        let mut engine = DrawEngine::default();
        engine.begin_submit();
        assert_eq!(execute(&mut engine, &mut c).unwrap(), "draw_executed");
        publish(&mut engine, &mut c);
        engine.end_submit();
        let drawn = pixel(&c, INSIDE.0, INSIDE.1);
        assert_ne!(drawn, CLEAR);
        assert_ne!(drawn, OLD);
        assert_eq!(pixel(&c, OUTSIDE.0, OUTSIDE.1), CLEAR);
        // Every pixel is either the draw's colour or the clear colour.
        let all = pixels(&c);
        assert!(all.iter().all(|&p| p == drawn || p == CLEAR));
        assert!(all.iter().filter(|&&p| p == CLEAR).count() > 1024);
        assert_eq!(read(&c, CMASK, CMASK_BYTES), vec![0xff; CMASK_BYTES]);
        assert!(engine.refusals.is_empty());
    }

    #[test]
    fn draw_into_a_mixed_target_expands_only_cleared_tiles() {
        // (56,0) lies outside the triangle, (0,56) inside; the rest is expanded.
        let mut c = mixed(&[(56, 0), (0, 56)]);
        let mut engine = DrawEngine::default();
        engine.begin_submit();
        assert_eq!(execute(&mut engine, &mut c).unwrap(), "draw_executed");
        publish(&mut engine, &mut c);
        engine.end_submit();
        assert!(tile_is(&c, (56, 0), CLEAR));
        let drawn = pixel(&c, INSIDE.0, INSIDE.1);
        assert!(tile_is(&c, (0, 56), drawn));
        // An expanded tile outside the draw keeps its memory.
        assert!(tile_is(&c, (48, 0), OLD));
        assert_eq!(read(&c, CMASK, CMASK_BYTES), vec![0xff; CMASK_BYTES]);
    }

    #[test]
    fn draw_into_an_expanded_target_leaves_memory_outside_the_draw() {
        let mut c = case(0xf);
        let mut engine = DrawEngine::default();
        engine.begin_submit();
        assert_eq!(execute(&mut engine, &mut c).unwrap(), "draw_executed");
        publish(&mut engine, &mut c);
        engine.end_submit();
        assert_eq!(pixel(&c, OUTSIDE.0, OUTSIDE.1), OLD);
        assert_ne!(pixel(&c, INSIDE.0, INSIDE.1), OLD);
        assert_eq!(read(&c, CMASK, CMASK_BYTES), vec![0xff; CMASK_BYTES]);
    }

    #[test]
    fn targets_without_fast_clear_never_touch_cmask() {
        // The Celeste path: FAST_CLEAR off, an unmapped CMASK register.
        let mut c = case(0);
        put(&mut c.regs, reg::CB_COLOR0_INFO, 0x8828);
        put(&mut c.regs, reg::CB_COLOR0_CMASK, 0x0dea_d000);
        let mut engine = DrawEngine::default();
        engine.begin_submit();
        assert_eq!(execute(&mut engine, &mut c).unwrap(), "draw_executed");
        publish(&mut engine, &mut c);
        engine.end_submit();
        assert_eq!(pixel(&c, OUTSIDE.0, OUTSIDE.1), OLD);
        assert_eq!(read(&c, CMASK, CMASK_BYTES), vec![0; CMASK_BYTES]);
    }

    #[test]
    fn elimination_after_draws_and_a_second_fast_clear() {
        let mut c = case(0);
        let mut engine = DrawEngine::default();
        engine.begin_submit();
        assert_eq!(execute(&mut engine, &mut c).unwrap(), "draw_executed");
        // The draw left every tile expanded: the elimination writes nothing.
        eliminate(&mut c);
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "cb_eliminate_fast_clear_expanded"
        );
        publish(&mut engine, &mut c);
        let drawn = pixel(&c, INSIDE.0, INSIDE.1);
        assert_eq!(pixel(&c, OUTSIDE.0, OUTSIDE.1), CLEAR);
        // A guest fast clear with another colour (CMASK rewritten by the CP).
        const NEXT: [u8; 4] = [0x55, 0x66, 0x77, 0x88];
        c.runtime
            .device
            .mappings
            .write(&mut c.pages, fixture::CTX, CMASK, &[0; CMASK_BYTES])
            .unwrap();
        put(
            &mut c.regs,
            reg::CB_COLOR0_CLEAR_WORD0,
            u32::from_le_bytes(NEXT),
        );
        // The next draw sees it: outside its triangle the new colour.
        normal(&mut c);
        assert_eq!(execute(&mut engine, &mut c).unwrap(), "draw_executed");
        publish(&mut engine, &mut c);
        assert_eq!(pixel(&c, OUTSIDE.0, OUTSIDE.1), NEXT);
        assert_eq!(pixel(&c, INSIDE.0, INSIDE.1), drawn);
        // Fast clear again; this time the elimination materialises it.
        c.runtime
            .device
            .mappings
            .write(&mut c.pages, fixture::CTX, CMASK, &[0; CMASK_BYTES])
            .unwrap();
        put(
            &mut c.regs,
            reg::CB_COLOR0_CLEAR_WORD0,
            u32::from_le_bytes(CLEAR),
        );
        eliminate(&mut c);
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "cb_eliminate_fast_clear"
        );
        publish(&mut engine, &mut c);
        engine.end_submit();
        assert_eq!(read(&c, fixture::TARGET, 16384), CLEAR.repeat(4096));
        assert_eq!(engine.executed, 2);
        assert!(engine.refusals.is_empty());
    }

    #[test]
    fn null_ps_without_any_output_is_a_refusal_not_a_fault() {
        // CB_DISABLE, DB inactive: the shader path never reads VA 0.
        let mut c = case(0);
        eliminate(&mut c);
        put(&mut c.regs, reg::CB_COLOR_CONTROL, 0x00cc_0000);
        let mut engine = DrawEngine::default();
        assert_eq!(
            execute(&mut engine, &mut c).unwrap(),
            "skipped_no_output_contract"
        );
    }
}
