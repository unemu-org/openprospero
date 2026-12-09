// SPDX-License-Identifier: BSD-2-Clause
//! S35 multiple render targets: the runtime side of an immediate MRT draw.
//!
//! An MRT draw (see `colour::is_mrt`) never batches and never stays
//! resident. Before it runs, the engine flushes with a non-lazy reason, so
//! every retained attachment is published and guest memory is authoritative.
//! Each attached target is then read from guest memory, drawn by
//! `Vk::draw_mrt` in one render pass, and published with the CPU-wins merge
//! of `publish_target`, exactly like a resident colour target at a flush.
//! Depth/stencil uses the single-target immediate LOAD and store.
//!
//! Rules (re-derived from Mesa radeonsi/radv and the Vulkan spec):
//! - the framebuffer is the smallest target extent; a scissor that reaches
//!   past it into a larger target is refused (`skipped_mrt_target_extent`),
//!   since Vulkan requires every attachment to cover the framebuffer and
//!   GFX7 writes every target at the same pixel positions;
//! - targets sharing physical bytes with each other or with Z, stencil or
//!   HTILE are refused (`skipped_mrt_target_overlap`): their publication
//!   order would be undefined;
//! - a target with CMASK fast clear (`INFO.FAST_CLEAR`) has every cleared
//!   tile expanded before the draw (`colour_block::expand_before_draw`), the
//!   single-target rule applied per attached slot, only once every slot has
//!   passed the rules here and every CMASK has been read and checked; FMASK
//!   is refused (`skipped_target_fmask`);
//! - per-attachment blend states or write masks need `independentBlend`
//!   (`skipped_host_independent_blend`), the highest slot must be below
//!   `maxColorAttachments` (`skipped_host_colour_attachment_count`).
use super::*;
use opgpu_drawstate::state::ColorTarget;
use opgpu_vulkan::{BlendState, ColourFormat};

/// One attached MRT slot with its resolved surface.
pub(super) struct MrtTarget {
    slot: u8,
    comp_swap: u32,
    surface: opgpu_surface::resolve::Resolved,
    format: ColourFormat,
    blend: BlendState,
    write_mask: u32,
}

/// Guest bytes of one target as loaded before the draw.
pub(super) struct MrtLoad {
    /// Tiled guest bytes: the publication baseline.
    tiled: Vec<u8>,
    /// Bytes handed to the backend: `tiled` for GPU tiling, otherwise the
    /// detiled linear texels in image component order.
    pixels: Vec<u8>,
    plan: Option<opgpu_vulkan::TransferPlan>,
}

impl MrtTarget {
    fn new(d: &DrawState, t: &ColorTarget) -> Result<Self, DrawError> {
        let surface = opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), t)
            .map_err(|_| DrawError::Skip("skipped_target_layout"))?;
        // INFO.FAST_CLEAR alone is ordinary here, as for a single target:
        // execute_inner expanded every cleared CMASK tile of every attached
        // target before run() (colour_block::expand_before_draw), so memory
        // holds every pixel.
        if let Some(reason) = colour_target_refusal(&surface) {
            return skip(reason);
        }
        let format = colour::surface_storage(&surface, t.comp_swap()).ok_or(DrawError::Skip(
            colour::storage_refusal(t.format(), t.number_type()),
        ))?;
        Ok(Self {
            slot: t.slot,
            comp_swap: t.comp_swap(),
            format,
            blend: BlendState::decode(t.blend, !t.blend_enabled()).map_err(DrawError::Skip)?,
            write_mask: colour::slot_write_mask(d, t),
            surface,
        })
    }
    pub(super) fn surface(&self) -> &opgpu_surface::resolve::Resolved {
        &self.surface
    }
    fn extent(&self) -> (u32, u32) {
        (self.surface.levels[0].pitch, self.surface.levels[0].height)
    }
    /// Slices of the view (`CB_COLOR*_VIEW`). More than one only on a layered GS
    /// copy draw (`colour::layered_slice_refusal`); they become array layers.
    pub(super) fn layers(&self) -> u32 {
        let (first, last) = self.surface.view_slices;
        last - first + 1
    }
    /// The backend attachment. `DB_RENDER_OVERRIDE.FORCE_COLOR_KILL` masks
    /// every colour write, as for a single target.
    pub(super) fn attachment<'a>(
        &self,
        load: &'a MrtLoad,
        force_colour_kill: bool,
    ) -> Result<opgpu_vulkan::MrtAttachment<'a>, DrawError> {
        let (width, height) = self.extent();
        Ok(opgpu_vulkan::MrtAttachment {
            slot: self.slot,
            format: self.format,
            width,
            height,
            layers: self.layers(),
            pixels: &load.pixels,
            tiling: load.plan.as_ref(),
            blend: self.blend,
            write_mask: if force_colour_kill {
                0
            } else {
                self.write_mask
            },
        })
    }
    /// The publication record of this target after the draw: a dirty,
    /// immediate colour resident whose baseline is the LOAD.
    pub(super) fn resident(self, ctx: u32, load: MrtLoad, revision: Option<u64>) -> Resident {
        let gpu_tiled = load.plan.is_some();
        Resident {
            input_epoch: None,
            imported: None,
            result: None,
            colour: true,
            deferred: false,
            gpu_tiled,
            ctx,
            surface: self.surface,
            comp_swap: self.comp_swap,
            aliases: Vec::new(),
            colour_alias_count: 0,
            baseline_pixels: load.pixels,
            baseline: load.tiled,
            dirty: true,
            versions: Vec::new(),
            revision,
        }
    }
}

/// Framebuffer extent: the smallest attached target.
pub(super) fn mrt_extent(targets: &[MrtTarget]) -> (u32, u32) {
    targets.iter().fold((u32::MAX, u32::MAX), |(w, h), t| {
        let (tw, th) = t.extent();
        (w.min(tw), h.min(th))
    })
}

/// Host capabilities of the attached targets.
pub(super) fn mrt_capabilities(
    gpu: &opgpu_vulkan::Vk,
    targets: &[MrtTarget],
) -> Result<(), DrawError> {
    let last = targets.iter().map(|t| u32::from(t.slot)).max().unwrap_or(0);
    if last >= gpu.max_colour_attachments() {
        return skip("skipped_host_colour_attachment_count");
    }
    for t in targets {
        if !gpu.supports_colour(t.format, t.blend.0.blend_enable == ash::vk::TRUE) {
            return skip("skipped_host_colour_attachment_format");
        }
        if t.layers() > gpu.max_colour_layers() {
            return skip("skipped_host_colour_attachment_layers");
        }
    }
    if !gpu.supports_independent_blend()
        && opgpu_vulkan::mrt_needs_independent_blend(
            targets.iter().map(|t| (t.slot, t.blend, t.write_mask)),
        )
    {
        return skip("skipped_host_independent_blend");
    }
    Ok(())
}

impl DrawEngine {
    /// Attached targets of an MRT draw, with the extent and overlap rules.
    pub(super) fn mrt_targets(
        &self,
        maps: &Mappings,
        ctx: u32,
        d: &DrawState,
        depth: Option<&opgpu_surface::resolve::Resolved>,
        htile: Option<htile::Layout>,
    ) -> Result<Vec<MrtTarget>, DrawError> {
        let targets = colour::mrt_attachments(d)
            .map(|t| MrtTarget::new(d, t))
            .collect::<Result<Vec<_>, _>>()?;
        let (width, height) = mrt_extent(&targets);
        let (max_width, max_height) = targets.iter().fold((0, 0), |(w, h), t| {
            let (tw, th) = t.extent();
            (w.max(tw), h.max(th))
        });
        if scissor_within(d, width, height) != scissor_within(d, max_width, max_height) {
            return skip("skipped_mrt_target_extent");
        }
        let surfaces: Vec<_> = targets.iter().map(|t| &t.surface).collect();
        if residency::attachments_overlap(maps, ctx, &surfaces, depth, d, htile).unwrap_or(true) {
            return skip("skipped_mrt_target_overlap");
        }
        Ok(targets)
    }

    /// LOAD of one target from guest memory (after the MRT flush). GPU
    /// tiling hands the tiled bytes and a transfer plan to the backend; CPU
    /// tiling detiles here, as the single-target immediate path does.
    pub(super) fn mrt_load(
        &mut self,
        maps: &Mappings,
        backing: &mut DrawBacking<'_, impl Backing>,
        ctx: u32,
        target: &MrtTarget,
    ) -> Result<MrtLoad, DrawError> {
        let surface = &target.surface;
        let level = &surface.levels[0];
        let (width, height) = target.extent();
        let size = surface.bytes as usize;
        maps.check_write(backing, ctx, surface.base, size)?;
        let mut tiled = vec![0; size];
        let started = self.phase_clock();
        maps.read(backing, ctx, surface.base, &mut tiled)?;
        let elapsed = started.elapsed().as_micros() as u64;
        self.host.refresh_us += elapsed;
        self.host.target_load_read_us += elapsed;
        self.target_loads += 1;
        if !self.cpu_tiling {
            let mut plan =
                opgpu_vulkan::TransferPlan::new(level.layout, width, height, target.layers())
                    .map_err(gpu_fault)?;
            colour::plan_colour(&mut plan, surface, target.comp_swap).map_err(gpu_fault)?;
            return Ok(MrtLoad {
                pixels: tiled.clone(),
                tiled,
                plan: Some(plan),
            });
        }
        let layers = target.layers();
        let mut pixels =
            vec![0; width as usize * height as usize * layers as usize * target.format.bytes()];
        let started = self.phase_clock();
        level
            .layout
            .detile(&tiled, width, height, layers, &mut pixels)
            .map_err(|_| DrawError::Skip("skipped_target_detile"))?;
        if colour::swaps_components(surface, target.comp_swap) {
            convert_component_order(&mut pixels, target.comp_swap);
        }
        let elapsed = started.elapsed().as_micros() as u64;
        self.host.tiling_us += elapsed;
        self.host.colour_detile_us += elapsed;
        Ok(MrtLoad {
            tiled,
            pixels,
            plan: None,
        })
    }
}
