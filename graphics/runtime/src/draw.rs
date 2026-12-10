// SPDX-License-Identifier: BSD-2-Clause
//! Triangle lists/strips, MAP-backed fetch calls, VINTRP and guest-VA textures,
//! with one BGRA8 target. Unsupported state is refused before GPU work.
#[cfg(test)]
use crate::mirror::Mirror;
use crate::{Backing, Fault, Mappings};
use opgpu_drawstate::{
    regs::{fields, reg},
    state::{self, DrawKind, DrawPacket, DrawState, Missing, PacketState, Stage},
};
use opgpu_gcn::{
    cfg::{Kind, Program, Terminator},
    decode::{Body, Format},
    operand::Operand,
};
use opgpu_vulkan::profile_eprintln;
#[path = "draw_cache.rs"]
mod cache;
#[path = "draw_backing.rs"]
mod draw_backing;
#[path = "draw_clock.rs"]
mod draw_clock;
#[path = "draw_colour.rs"]
pub(crate) mod colour;
#[path = "draw_loops.rs"]
pub(crate) mod loops;
#[path = "draw_depth_block.rs"]
mod depth_block;
#[path = "draw_geometry.rs"]
mod geometry;
#[path = "draw_gs.rs"]
mod gs_draw;
#[path = "draw_programs.rs"]
mod program_cache;
use draw_backing::DrawBacking;
#[path = "draw_colour_block.rs"]
mod colour_block;
#[cfg(test)]
#[path = "draw_host_tests.rs"]
mod host_tests;
#[path = "draw_htile.rs"]
mod htile;
#[path = "draw_mrt.rs"]
mod mrt;
use mrt::{mrt_capabilities, mrt_extent, MrtTarget};
#[cfg(test)]
#[path = "draw_preparation_tests.rs"]
mod preparation_tests;
#[path = "draw_refusals.rs"]
mod refusal_summary;
#[cfg(test)]
#[path = "draw_write_tracking_tests.rs"]
mod write_tracking_tests;
// Deferred launches need a 16-byte fault record and two 16-SGPR banks.
// The immediate heap keeps the mirror's page-sized private tail for compatibility.
fn launch_prefix_bytes(deferred: bool) -> usize {
    if deferred {
        16 + 2 * 64
    } else {
        16384
    }
}

pub use cache::{KeyHistogramStats, TranslationStats};
use opgpu_tiling::{RowSize, Tables};
use opgpu_vulkan::{PrepMark, PrepPhase, PrepStats};
use std::collections::{BTreeMap, BTreeSet};

/// Host-only phases, separate from the Vulkan staging/record/wait/readback clocks.
#[derive(Clone, Copy, Debug, Default)]
pub struct HostStats {
    pub tiling_us: u64,
    pub colour_detile_us: u64,
    pub depth_detile_us: u64,
    pub colour_tile_us: u64,
    pub depth_tile_us: u64,
    /// Named CPU fallback reasons, counted once per attachment LOAD.
    pub cpu_depth_tiling_control: u64,
    pub cpu_depth_tiling_plan: u64,
    pub native_tiling_us: u64,
    pub refresh_us: u64,
    pub mirror_refresh_us: u64,
    pub target_check_us: u64,
    pub target_load_read_us: u64,
    pub publication_read_us: u64,
    pub texture_refresh_us: u64,
    /// Previously untimed stencil reads; excluded from refresh/accounted_us.
    pub stencil_read_us: u64,
    pub log_us: u64,
    pub writeback_us: u64,
    pub target_written_bytes: u64,
    pub unchanged_publications: u64,
}
/// Explicit benchmark-only substitutions. They change rendered output and must
/// never be selected by the live runtime or a correctness test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawDiagnostic {
    #[default]
    Normal,
    TrivialFragment,
    RasterDiscard,
}
/// Cumulative device-heap counters; draw_batch reports exact submit deltas.
#[derive(Clone, Copy, Debug, Default)]
pub struct HeapStats {
    pub forced_switch_full_uploads: u64,
    /// Staged bytes and zero-filled bytes are separate, as in mirror counters.
    pub switch_upload_bytes: u64,
    pub switch_clear_bytes: u64,
    /// CPU time selecting upload ranges and recording/staging copies and fills.
    /// Deferred GPU transfer service is included in the existing batch clocks.
    pub switch_upload_us: u64,
    pub context_hits: u64,
    /// Capacity evictions, excluding explicit destruction/authority revocation.
    pub evictions: u64,
}
impl HeapStats {
    pub fn fields_since(self, before: Self) -> String {
        format!(
            "forced_switch_full_uploads={} switch_upload_bytes={} switch_clear_bytes={} switch_upload_us={} heap_context_hits={} heap_context_evictions={}",
            self.forced_switch_full_uploads - before.forced_switch_full_uploads,
            self.switch_upload_bytes - before.switch_upload_bytes,
            self.switch_clear_bytes - before.switch_clear_bytes,
            self.switch_upload_us - before.switch_upload_us,
            self.context_hits - before.context_hits,
            self.evictions - before.evictions
        )
    }
}
#[path = "draw_resident.rs"]
mod residency;
pub use residency::{GpuMode, ResidentStats};

/// Library clients and reference tests default to exact arithmetic. The runtime
/// frontend selects its validated process policy with [`Self::with_float_mode`].
#[derive(Default)]
pub struct DrawEngine {
    /// Expensive draw/MAP inventories and detail logs. Counters stay enabled.
    pub verbose: bool,
    pub mode: GpuMode,
    pub resident_stats: ResidentStats,
    /// Optional lower residency limit for constrained hosts and differential tests.
    /// The process-wide 256 MiB maximum still applies.
    pub resident_budget_bytes: Option<u64>,
    residency: residency::Store,
    planning_sources: Vec<opgpu_vulkan::SurfaceResult>,
    pub diagnostic: DrawDiagnostic,
    pub profile_draws: bool,
    pub profile_sync: bool,
    /// Named CPU accounting, enabled for live submit phase reports.
    pub profile_other: bool,
    /// Differential control; normal batched submits use GPU surface transforms.
    pub cpu_tiling: bool,
    /// Differential control for b1: retain GPU colour and D16 transfers.
    pub cpu_depth_stencil_tiling: bool,
    /// Generic A/B control: retain the per-draw HTILE path.
    pub immediate_htile: bool,
    pub deferred_htile_draws: u64,
    pub htile_fallbacks: BTreeMap<&'static str, u64>,
    pub disable_host_import: bool,
    /// Differential control: exercise the vertex pre-pass on small public draws.
    pub force_vertex_prepass: bool,
    /// Differential control: take the stored-corner route
    /// (`GraphicsAbi::with_stored_corners`) for every draw with parameters.
    pub force_stored_corners: bool,
    /// Draws prepared with the stored-corner route.
    pub stored_corner_draws: u64,
    /// Differential benchmark control: use one pre-C1 heap within this lane.
    pub single_device_heap: bool,
    pub heap_stats: HeapStats,
    other_us: std::cell::Cell<[u64; 8]>,
    preparation_profile: std::sync::Arc<opgpu_vulkan::PreparationProfile>,
    preparation_before: [opgpu_vulkan::PreparationCacheStats; 3],
    textures_before: opgpu_vulkan::TextureStats,
    imported_textures_before: [u64; 3],
    /// Differential control for the depth-only to read-only depth handoff.
    pub eager_depth_publication: bool,
    held_depth: Option<(ResidentDepth, Vec<u8>)>,
    pub depth_handoffs: u64,
    diagnostic_fragments: BTreeMap<std::sync::Arc<[u32]>, std::sync::Arc<[u32]>>,
    /// Host fragment modules of null-PS draws, by DB_DEPTH_CLEAR bits when a
    /// depth clear is enabled ([`crate::shader::null_fragment`]).
    null_fragments: BTreeMap<Option<u32>, std::sync::Arc<[u32]>>,
    pub host: HostStats,
    gpu: Option<opgpu_vulkan::Vk>,
    /// Where graphics-queue compute dispatches run. The library default keeps the
    /// interpreter and needs no Vulkan device; the frontend selects the GPU route.
    pub compute_route: crate::compute_gpu::ComputeRoute,
    compute_gpu: crate::compute_gpu::State,
    translations: cache::Translations,
    programs: program_cache::Programs,
    geometry: geometry::Cache,
    /// The current GS copy draw's vertex list (`draw_gs.rs`), in place of the cache.
    gs_geometry: Option<std::sync::Arc<geometry::Geometry>>,
    /// The current GS copy draw selects its render-target slice per primitive
    /// (`PA_CL_VS_OUT_CNTL.USE_VTX_RENDER_TARGET_INDX`, `draw_gs.rs`): the draw is
    /// admitted by `validate_state_route(.., true)`, runs the immediate MRT route
    /// into layered attachments and its VS writes `Layer`.
    gs_layered: bool,
    feedback_cache: crate::feedback::Cache,
    // CPU scratch only. Queued launches receive independent owned snapshots.
    runtime_parameters: Vec<Vec<u32>>,
    parameter_tables: Vec<std::sync::Arc<[u8]>>,
    parameter_bytes: Vec<u8>,
    native_textures: crate::native_textures::Cache,
    pub texture_mode: crate::native_textures::TextureMode,
    #[cfg(test)]
    force_native_texture_fallback: bool,
    /// Set only inside execute_discovery: a run-time shader fault that is not
    /// a memory-safety fault becomes the skip below, with its message here.
    discovery_shader_faults: bool,
    pub(crate) discovery_shader_fault: Option<String>,
    /// Test-only: report this fault mask/detail as the next draw's GPU result.
    #[cfg(test)]
    pub(crate) test_shader_fault: Option<(u32, [u8; 12])>,
    /// Differential diagnostic: zero the resolved table and use exact VA walks.
    pub page_walk_buffers: bool,
    pub buffer_stats: crate::buffer_ranges::BufferStats,
    batching: bool,
    serial: u64,
    last_textured: bool,
    pub(crate) fault_serial: Option<u64>,
    pending: Vec<Pending>,
    /// Differential control: complete each interval as the pre-(d) path did.
    pub separate_dependency_intervals: bool,
    intervals: Vec<DrawInterval>,
    pub eager_submit: opgpu_vulkan::EagerSubmit,
    /// Differential oracle: retain deferred colour ping-pong and full copies.
    pub attachment_copy_reference: bool,
    eager_pins: Vec<opgpu_vulkan::SurfaceResult>,
    preparation_epoch: draw_backing::PreparationEpoch,
    resolved_interval: Option<opgpu_vulkan::CompletedInterval>,
    resolving_intervals: bool,
    depth_resident: Option<ResidentDepth>,
    pub sync_points: u64,
    pub sync_reasons: BTreeMap<&'static str, u64>,
    pub clean_drops: u64,
    pub immediate_draws: u64,
    // Launch/fault-read and plane-store timers overlap the corresponding host phases.
    pub immediate_us: u64,
    /// Conservative overlap: preparation attempts wholly covered by one outstanding fence.
    pub overlap_us: u64,
    pub immediate_store_us: u64,
    pub reloads_same_surface: u64,
    last_dropped_surface: Option<(u32, opgpu_surface::resolve::Resolved, u32)>,
    pub read_set_bytes: u64,
    /// Union of colour/depth attachment ranges, including overlap with shader reads.
    pub read_set_attachment_bytes: u64,
    pub resource_drains: u64,
    pub executed: u64,
    pub textured_executed: u64,
    pub native_attempts: u64,
    pub refusals: BTreeMap<&'static str, u64>,
    refusal_summary: refusal_summary::Summaries,
    pub shader_refusals: BTreeMap<&'static str, u64>,
    resident: Option<Resident>,
    uploaded: BTreeMap<u32, u64>,
    // Host changes or staged heap writes that an abandoned attempt must revoke.
    mirror_upload_pending: Option<u32>,
    last_heap_context: Option<u32>,
    mirrors: crate::mirror::Cache,
    pub mirror_stats: crate::mirror::MirrorStats,
    /// Per-batch bounded certification attempts, in draw order.
    pub mirror_normalized_ranges_per_draw: Vec<usize>,
    pub mirror_wide_reasons: BTreeMap<&'static str, u64>,
    mirror_budget_refusals: u64,
    pub target_loads: u64,
    pub target_readbacks: u64,
    pub mirror_uploaded_bytes: u64,
    pub mirror_cleared_bytes: u64,
    pub feedback_retries: u64,
    /// Draws whose shader converted an image coordinate by the float-to-fixed rule
    /// (`shader::COORDINATE_CONVERTED`), by pixel shader address. Logged once per shader.
    pub coordinate_conversions: BTreeMap<u64, u64>,
    inventory: BTreeMap<String, (bool, bool, u64)>,
    pub uncatalogued: u64,
    pub packets: BTreeMap<(u32, u8), u64>,
    pub executed_by_packet: BTreeMap<(u32, &'static str, u32, u32, u32), u64>,
    pub draws_by_packet: BTreeMap<(u32, &'static str, u32, u32, u32), u64>,
    reported: BTreeSet<String>,
    reported_maps: BTreeSet<String>,
}
// Canonical neighbouring bytes make rounded transfers safe for partial MAPs.
// Merge overlaps so a full upload plus table fixups is counted/copied only once.
fn upload_ranges(ranges: Vec<(usize, usize)>, size: usize) -> Vec<(usize, usize)> {
    let mut ranges: Vec<_> = ranges
        .into_iter()
        .filter(|&(_, len)| len != 0)
        .map(|(at, len)| (at / 4 * 4, (at + len).next_multiple_of(4).min(size)))
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (lo, hi) in ranges {
        if let Some(last) = merged.last_mut().filter(|(at, len)| lo <= *at + *len) {
            last.1 = hi.max(last.0 + last.1) - last.0;
        } else {
            merged.push((lo, hi - lo));
        }
    }
    merged
}

// Dirty spans are already rounded to words and merged. Keep nonzero 4 KiB
// chunks intact; clearing long zero runs avoids staging sparse page tables and
// imported-page placeholders while still overwriting unknown/stale GPU bytes.
fn sparse_mirror_ranges(
    bytes: &[u8],
    dirty: &[(usize, usize)],
) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let (mut uploads, mut clears) = (Vec::new(), Vec::new());
    for &(offset, len) in dirty {
        for (i, chunk) in bytes[offset..offset + len].chunks(4096).enumerate() {
            let at = offset + i * 4096;
            let target: &mut Vec<(usize, usize)> = if chunk.iter().all(|b| *b == 0) {
                &mut clears
            } else {
                &mut uploads
            };
            if let Some(last) = target.last_mut().filter(|p| p.0 + p.1 == at) {
                last.1 += chunk.len();
            } else {
                target.push((at, chunk.len()));
            }
        }
    }
    (uploads, clears)
}

/// The pixel shader address of a pending draw's registers (0 if unset).
fn pending_ps(regs: &opgpu_pm4::ShadowRegs) -> u64 {
    let lo = regs.get(reg::SPI_SHADER_PGM_LO_PS).unwrap_or(0);
    let hi = regs.get(reg::SPI_SHADER_PGM_HI_PS).unwrap_or(0);
    opgpu_drawstate::state::program_addr(lo, hi)
}

/// Non-fatal draw status: count it in `conversions` ([`DrawEngine::coordinate_conversions`])
/// and log the first occurrence per shader.
fn note_status(conversions: &mut BTreeMap<u64, u64>, flags: u32, ps: u64) {
    if flags & crate::shader::COORDINATE_CONVERTED == 0 {
        return;
    }
    let count = conversions.entry(ps).or_default();
    *count += 1;
    if *count == 1 {
        eprintln!(
            "opgpu: shader_diagnostic class=ImageCoordinateConverted ps={ps:#x} \
             (a NaN, infinite, denormal or |v|>=2^20 image coordinate/LOD was converted by \
             the float-to-fixed rule; draw executed; logged once per shader)"
        );
    }
}

struct Pending {
    serial: u64,
    ctx: u32,
    regs: opgpu_pm4::ShadowRegs,
    packets: PacketState,
    packet: DrawPacket,
    key: (u32, &'static str, u32, u32, u32),
    textured: bool,
    refusals: BTreeMap<&'static str, u64>,
    /// Any effective DB write (Z or stencil), for publication ordering.
    depth_write: bool,
    z_write: bool,
    stencil_write: bool,
}
// The interpreter remains synchronously borrowed through final completion.
// These owners and packet checkpoints outlive every speculative interval.
struct DrawInterval {
    target: Resident,
    depth: Option<ResidentDepth>,
    pending: Vec<Pending>,
    reason: &'static str,
    keep_native: bool,
    outputs: [Option<opgpu_vulkan::SurfaceResult>; 2],
    spans: Vec<(u32, u64, usize)>,
    submitted: bool,
    gpu_writes: Option<opgpu_vhost::write_tracking::GpuWriteGuard>,
}
impl DrawInterval {
    fn tokens(&self) -> impl Iterator<Item = opgpu_vulkan::SurfaceResult> + '_ {
        self.outputs
            .into_iter()
            .flatten()
            .chain(self.target.result)
            .chain(self.depth.as_ref().and_then(|d| d.frame.result))
            .chain(self.depth.as_ref().and_then(|d| d.frame.attachment))
    }
}
// Pins are counted. Roll back only this attempt's new pins on failure; the
// earlier submitted prefix keeps its ownership until the join.
fn with_submission_pins<T: Copy + Eq>(
    existing: &[T],
    tokens: impl Iterator<Item = T>,
    mut pin: impl FnMut(T) -> Result<(), String>,
    mut unpin: impl FnMut(T),
    submit: impl FnOnce() -> usize,
) -> Option<(usize, Vec<T>)> {
    let mut pins = Vec::new();
    for token in tokens {
        if existing.contains(&token) || pins.contains(&token) {
            continue;
        }
        if pin(token).is_err() {
            for token in pins {
                unpin(token);
            }
            return None;
        }
        pins.push(token);
    }
    Some((submit(), pins))
}
fn depth_publication_writes(prior: (bool, bool), pending: &[Pending]) -> (bool, bool) {
    (
        prior.0 || pending.iter().any(|p| p.z_write),
        prior.1 || pending.iter().any(|p| p.stencil_write),
    )
}
fn depth_write_spans(
    maps: &Mappings,
    depth: &ResidentDepth,
    z: bool,
    stencil: bool,
) -> Result<Vec<(u32, u64, usize)>, Fault> {
    let mut spans = Vec::new();
    let f = &depth.frame;
    if z {
        spans.extend(maps.write_segments(depth.ctx, f.surface.base, f.surface.bytes as usize)?);
    }
    if let Some(s) = f.stencil.as_ref().filter(|_| stencil) {
        spans.extend(maps.write_segments(depth.ctx, s.surface.base, s.surface.bytes as usize)?);
    }
    if let Some(h) = f.htile.as_ref().filter(|_| z) {
        spans.extend(maps.write_segments(depth.ctx, h.layout.base, h.layout.bytes)?);
    }
    Ok(spans)
}
#[derive(Clone)]
struct ResidentDepth {
    input_epoch: Option<(u64, u64)>,
    htile_provenance: Option<residency::DepthProvenance>,
    frame: DepthFrame,
    ctx: u32,
    read_base: u64,
    versions: Vec<Option<u64>>,
    revision: Option<u64>,
    aliases: Vec<(u64, u64)>,
    dirty: bool,
}
#[derive(Clone)]
struct Resident {
    // External-writer proof anchored at LOAD; own eager GPU leases do not revoke it.
    input_epoch: Option<(u64, u64)>,
    imported: Option<opgpu_vulkan::ImportedRange>,
    result: Option<opgpu_vulkan::SurfaceResult>,
    colour: bool,
    deferred: bool,
    gpu_tiled: bool,
    ctx: u32,
    surface: opgpu_surface::resolve::Resolved,
    comp_swap: u32,
    baseline: Vec<u8>,
    baseline_pixels: Vec<u8>,
    aliases: Vec<(u64, u64)>,
    colour_alias_count: usize,
    dirty: bool,
    versions: Vec<Option<u64>>,
    revision: Option<u64>,
}
impl Resident {
    fn reusable(
        &self,
        ctx: u32,
        surface: &opgpu_surface::resolve::Resolved,
        comp_swap: u32,
        colour: bool,
        deferred: bool,
    ) -> bool {
        self.ctx == ctx
            && self.surface == *surface
            && self.comp_swap == comp_swap
            && self.colour == colour
            && self.deferred == deferred
    }
}
impl DrawEngine {
    fn phase_clock(&self) -> draw_clock::PhaseClock {
        draw_clock::PhaseClock::new(
            self.profile_sync || self.profile_other || self.profile_draws || self.verbose,
        )
    }

    /// Select arithmetic explicitly; the library default uses exact reference lowering.
    pub fn with_float_mode(float_mode: opgpu_gcn_spirv::FloatMode) -> Self {
        let mut engine = Self::default();
        engine.translations.float_mode = float_mode;
        engine
    }

    pub fn float_mode(&self) -> opgpu_gcn_spirv::FloatMode {
        self.translations.float_mode
    }

    /// A NOP packet body of context `ctx`: pass markers for refusal diagnostics.
    pub fn note_nop(&mut self, ctx: u32, body: opgpu_pm4::Words<'_>) {
        self.refusal_summary.note_nop(ctx, body);
    }

    /// Select where compute dispatches run (docs/research/s35-gpu-compute.md).
    pub fn with_compute_route(mut self, route: crate::compute_gpu::ComputeRoute) -> Self {
        self.compute_route = route;
        self
    }

    pub fn compute_stats(&self) -> &crate::compute_gpu::ComputeStats {
        &self.compute_gpu.stats
    }

    /// Whether mirrors may import guest pages instead of copying them (as for draws).
    pub(crate) fn host_import(&self) -> bool {
        !self.cpu_tiling && !self.disable_host_import
    }

    pub(crate) fn compute_state(&mut self) -> &mut crate::compute_gpu::State {
        &mut self.compute_gpu
    }

    /// The shared device for the GPU compute route, created on first use. A failed
    /// creation is remembered: the interpreter keeps every later dispatch.
    pub(crate) fn compute_device(
        &mut self,
    ) -> Result<(&opgpu_vulkan::Vk, &mut crate::compute_gpu::State), String> {
        if let Some(e) = &self.compute_gpu.unavailable {
            return Err(e.clone());
        }
        if self.gpu.is_none() {
            match self.create_gpu() {
                Ok(gpu) => self.gpu = Some(gpu),
                Err(e) => {
                    let e = format!("{e:?}");
                    self.compute_gpu.unavailable = Some(e.clone());
                    return Err(e);
                }
            }
        }
        Ok((self.gpu.as_ref().unwrap(), &mut self.compute_gpu))
    }

    pub(crate) fn fault_dump_snapshot(&self) -> (u64, usize, usize) {
        (self.serial, self.pending.len(), self.intervals.len())
    }
    pub(crate) fn fault_dump_state(&self) -> String {
        // Used only by opt-in diagnostics. Bound formatting independently of
        // the number of sealed intervals; never complete or mutate GPU work.
        format!("mode={:?} serial={} fault_serial={:?} pending={} intervals={} resident={:?} depth={:?} residency={:?} interval_prefix={:?}",
            self.mode, self.serial, self.fault_serial, self.pending.len(), self.intervals.len(),
            self.resident.as_ref().map(|r| (r.ctx, r.surface.base, r.result)),
            self.depth_resident.as_ref().map(|r| (r.ctx, r.frame.result)),
            self.resident_stats,
            self.intervals.iter().take(64).map(|i| (i.reason, i.keep_native, i.outputs,
                i.pending.first().map(|p| p.serial), i.pending.last().map(|p| p.serial),
                i.spans.len(), i.spans.iter().take(16).collect::<Vec<_>>()))
                .collect::<Vec<_>>())
    }
    pub(crate) fn forget_context(&mut self, ctx: u32) {
        self.forget_resident_context(ctx);
        self.mirrors.remove(ctx);
        self.compute_gpu.forget_context(ctx);
        self.uploaded.remove(&ctx);
        if let Some(gpu) = &self.gpu {
            gpu.retain_context_heaps(&self.mirrors.contexts());
        }
    }

    fn report_mirror_budget(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        reads: &crate::buffer_ranges::ReadSet,
        launch_bytes: usize,
    ) {
        self.mirror_budget_refusals += 1;
        if !crate::mirror_budget::should_report(self.mirror_budget_refusals) {
            return;
        }
        // A diagnostic must never replace the original draw refusal.
        let Ok(maps) = maps.entries(ctx) else {
            return;
        };
        let gpu = self
            .gpu
            .as_ref()
            .filter(|_| !self.cpu_tiling && !self.disable_host_import);
        let summary = crate::mirror_budget::inspect(&maps, reads, backing, gpu);
        let (copy_min, copy_max) = summary.copy_bytes();
        let (read_set, copy_basis) = if reads.bounded().is_some() {
            ("bounded", "bounded_read_set")
        } else {
            ("wide/None", "full_map_fallback")
        };
        let number = |value: Option<u64>| value.map_or_else(|| "unknown".into(), |v| v.to_string());
        profile_eprintln!(
            "opgpu: phase=mirror_budget_refusal reason=skipped_shader_mirror_budget refusal={} ctx={ctx} page_bytes=4096 readable_map_bytes={} readable_pages={} read_set={read_set} read_bytes={} read_pages={} wide_reasons={:?} unprobed=eligible/unknown readable_imported_pages={} readable_eligible_unknown_pages={} readable_copy_pages={} selected_imported_pages={} selected_eligible_unknown_pages={} selected_copy_pages={} root_tables=1 l2_tables={} selected_l2_tables={} copy_basis={copy_basis} copy_bytes_min={copy_min} copy_bytes_max={copy_max} metadata_bytes={} launch_bytes={launch_bytes} copy_budget_bytes={}",
            self.mirror_budget_refusals,
            summary.readable_bytes,
            summary.readable_pages,
            number(summary.read_bytes),
            number(summary.read_pages),
            reads.wide_reasons,
            summary.readable.imported,
            summary.readable.eligible_unknown,
            summary.readable.copy,
            summary.selected.imported,
            summary.selected.eligible_unknown,
            summary.selected.copy,
            summary.l2_tables,
            summary.selected_l2_tables,
            summary.metadata_bytes,
            crate::mirror::MIRROR_BUDGET,
        );
    }

    pub fn host_import_fallbacks(
        &self,
    ) -> BTreeMap<&'static str, opgpu_vulkan::HostImportFallbackStats> {
        self.gpu
            .as_ref()
            .map_or_else(BTreeMap::new, |g| g.host_import_fallbacks())
    }
    /// Import windows, live heap budget and idle pool current/cap bytes.
    pub fn memory_report(&self) -> Option<opgpu_vulkan::MemoryReport> {
        self.gpu.as_ref().map(|g| g.memory_report())
    }
    pub fn host_import_stats(&self) -> opgpu_vulkan::HostImportStats {
        self.gpu
            .as_ref()
            .map_or_else(Default::default, |g| g.host_import_stats())
    }
    pub fn prep_stats(&self) -> PrepStats {
        self.preparation_profile.stats()
    }
    // Exclude exactly the clocks used by draw_batch's old other_us. Do not use
    // accounted_us(): its legacy CPU buckets are independent diagnostics.
    fn prep_accounted_us(&self) -> u64 {
        let h = self.host_stats();
        let p = self.phase_stats();
        h.tiling_us
            + h.refresh_us
            + h.writeback_us
            + h.log_us
            + p.staging_us
            + p.record_us
            + p.wait_us
            + p.queue_submit_us
            + p.readback_us
            + self.pipeline_stats().compile_us
    }
    fn prep_mark(&self) -> Option<(PrepMark, u64)> {
        self.preparation_profile
            .mark()
            .map(|mark| (mark, self.prep_accounted_us()))
    }
    fn prep_finish(&self, mark: Option<(PrepMark, u64)>, phase: PrepPhase) {
        if let Some((mark, before)) = mark {
            self.preparation_profile.finish(
                Some(mark),
                phase,
                self.prep_accounted_us().saturating_sub(before),
            );
        }
    }
    fn create_gpu(&self) -> Result<opgpu_vulkan::Vk, DrawError> {
        let mark = self.preparation_profile.mark();
        let mut gpu = opgpu_vulkan::Vk::new().map_err(gpu_fault)?;
        gpu.set_preparation_profile(self.preparation_profile.clone());
        gpu.set_attachment_copy_reference(
            self.attachment_copy_reference || opgpu_vulkan::attachment_copy_reference_from_env(),
        );
        gpu.prepare_wait_draw(self.serial);
        self.preparation_profile.finish(mark, PrepPhase::Device, 0);
        Ok(gpu)
    }
    pub fn other_stats(&self) -> [u64; 8] {
        self.other_us.get()
    }
    fn accounted_us(&self) -> u64 {
        let h = self.host_stats();
        let p = self.phase_stats();
        h.tiling_us
            + h.refresh_us
            + h.writeback_us
            + h.log_us
            + p.staging_us
            + p.record_us
            + p.wait_us
            + p.queue_submit_us
            + p.readback_us
            + self.other_us.get().iter().sum::<u64>()
    }
    fn other_mark(&self) -> Option<(std::time::Instant, u64)> {
        self.profile_other
            .then(|| (std::time::Instant::now(), self.accounted_us()))
    }
    fn finish_other(&self, mark: Option<(std::time::Instant, u64)>, phase: usize) {
        if let Some((start, before)) = mark {
            let elapsed = start.elapsed().as_micros() as u64;
            let nested = self.accounted_us().saturating_sub(before);
            let mut times = self.other_us.get();
            times[phase] += elapsed.saturating_sub(nested);
            self.other_us.set(times);
        }
    }
    /// Shader identity, depth render pass, depth framebuffer.
    pub fn preparation_stats(&self) -> [opgpu_vulkan::PreparationCacheStats; 3] {
        self.gpu
            .as_ref()
            .map(|g| g.preparation_stats())
            .unwrap_or_default()
    }
    pub fn begin_submit(&mut self) {
        debug_assert!(
            self.intervals.is_empty(),
            "interval crossed submit boundary"
        );
        self.preparation_epoch.clear();
        self.mirror_normalized_ranges_per_draw.clear();
        self.preparation_profile.set_enabled(self.profile_sync);
        self.mirror_stats.profile_comparisons = self.profile_sync;
        self.native_textures.preparation_profile =
            self.profile_sync.then(|| self.preparation_profile.clone());
        self.batching = true;
        self.fault_serial = None;
        self.last_dropped_surface = None;
        if let Some(gpu) = &self.gpu {
            gpu.begin_submit();
        }
        if self.profile_sync {
            // Diagnostics only (OPGPU_PROFILE_SYNC): snapshot counters only when reported.
            self.preparation_before = self.preparation_stats();
            self.textures_before = self.texture_stats();
            let native = &self.native_textures.stats;
            self.imported_textures_before = [
                native.imported_generation_hits,
                native.imported_tracked_versions,
                native.imported_untracked_versions,
            ];
        }
    }
    pub fn end_submit(&mut self) {
        debug_assert!(
            self.intervals.is_empty(),
            "submit ended before interval join"
        );
        self.preparation_epoch.clear();
        let prep = self.prep_mark();
        let trim_started = self.profile_sync.then(std::time::Instant::now);
        if let Some(gpu) = &self.gpu {
            gpu.end_submit();
        }
        // After the Vulkan trim: demoted snapshot entries whose versions it
        // dropped are bounded again (no-op unless an entry was demoted).
        self.native_textures.end_submit();
        let trim_us = trim_started.map_or(0, |start| start.elapsed().as_micros());
        if self.profile_sync {
            for ((name, now), before) in
                ["shader_identity", "depth_renderpass", "depth_framebuffer"]
                    .into_iter()
                    .zip(self.preparation_stats())
                    .zip(self.preparation_before)
            {
                let delta = now.delta(before);
                profile_eprintln!(
                    "opgpu: phase=prep_cache cache={name} hits={} misses={} evictions={}",
                    delta.hits,
                    delta.misses,
                    delta.evictions
                );
            }
        }
        if self.profile_sync {
            let now = self.texture_stats();
            let old = self.textures_before;
            profile_eprintln!(
                "opgpu: phase=texture_cache_storage image_retained_bytes={} image_idle_retained_bytes={} image_evicted_retained_bytes={} image_released_conversion_bytes={} image_full_overwrites={} image_trims={} trim_us={}",
                now.image_retained_bytes,
                now.image_idle_retained_bytes,
                now.image_evicted_retained_bytes - old.image_evicted_retained_bytes,
                now.image_released_conversion_bytes - old.image_released_conversion_bytes,
                now.image_full_overwrites - old.image_full_overwrites,
                now.image_trims - old.image_trims,
                trim_us
            );
            profile_eprintln!(
                "opgpu: phase=texture_cache images_created={} images_updated={} images_reused_unchanged={} image_evictions={} uploaded_bytes={} descriptor_sets={} descriptor_updates={} image_misses={} image_version_misses={} image_reuse_blocked_referenced={} image_reuse_blocked_unready={} image_evicted_bytes={} image_cached_bytes={} image_referenced_bytes={} image_idle_budget_bytes={} image_working_set_bytes={} native_samples={}",
                now.images_created - old.images_created,
                now.images_updated - old.images_updated,
                now.image_hits - old.image_hits,
                now.image_evictions - old.image_evictions,
                now.uploaded_bytes - old.uploaded_bytes,
                now.descriptor_sets - old.descriptor_sets,
                now.descriptor_updates - old.descriptor_updates,
                now.image_misses - old.image_misses,
                now.image_version_misses - old.image_version_misses,
                now.image_reuse_blocked_referenced - old.image_reuse_blocked_referenced,
                now.image_reuse_blocked_unready - old.image_reuse_blocked_unready,
                now.image_evicted_bytes - old.image_evicted_bytes,
                now.image_cached_bytes,
                now.image_referenced_bytes,
                now.image_idle_budget_bytes,
                now.image_working_set_bytes,
                now.native_samples - old.native_samples
            );
            let native = &self.native_textures.stats;
            let [hits, tracked, untracked] = self.imported_textures_before;
            profile_eprintln!(
                "opgpu: phase=texture_identity imported_generation_hits={} imported_tracked_versions={} imported_untracked_versions={}",
                native.imported_generation_hits - hits,
                native.imported_tracked_versions - tracked,
                native.imported_untracked_versions - untracked
            );
        }
        self.refusal_summary.end_batch();
        self.batching = false;
        if let Some(gpu) = &self.gpu {
            gpu.set_deferred(false);
            let quiescent = self.resident.is_none()
                && self.held_depth.is_none()
                && self.depth_resident.is_none()
                && self.pending.is_empty();
            // Same point and conditions as view retirement below: every
            // interval was observed in end_submit and no retained attachment
            // holds an imported range. Shader mirrors pin their windows. Only
            // under a constrained memory plan with an aged unpinned window.
            if quiescent && gpu.import_release_pending() {
                self.native_textures.discard_imported();
                gpu.release_idle_import_windows();
            }
            if gpu.host_import_stats().active_views >= 128 && quiescent {
                self.native_textures.discard_import_views();
                // No retained attachment or CPU texture descriptor can refer to
                // a view. Shader mirrors contain direct physical frame BDAs,
                // never fragmented view addresses. The GPU checks queued owners.
                gpu.retire_import_views();
            }
        }
        self.prep_finish(prep, PrepPhase::Retire);
    }
    pub(crate) fn needs_host_read(&self, va: u64, len: u64) -> bool {
        let overlaps = |aliases: &[(u64, u64)]| {
            aliases
                .iter()
                .any(|&(lo, hi)| va < hi && va.saturating_add(len) > lo)
        };
        self.resident
            .as_ref()
            .is_some_and(|r| r.dirty && overlaps(&r.aliases))
            || self
                .held_depth
                .as_ref()
                .is_some_and(|(r, _)| overlaps(&r.aliases))
            || self.mode == GpuMode::Resident
                && self
                    .depth_resident
                    .as_ref()
                    .is_some_and(|r| r.dirty && overlaps(&r.aliases))
    }
    #[cfg(test)]
    fn active_pending_aliases(&self) -> Vec<(u64, u64)> {
        self.resident
            .iter()
            .filter(|r| r.dirty)
            .flat_map(|r| &r.aliases)
            .chain(self.held_depth.iter().flat_map(|(r, _)| &r.aliases))
            .copied()
            .collect()
    }
    fn pending_physical(&self, maps: &Mappings) -> Result<Vec<(u32, u64, u64)>, Fault> {
        let mut physical = Vec::new();
        let mut add = |ctx, base, len| -> Result<(), Fault> {
            physical.extend(
                maps.write_segments(ctx, base, len)?
                    .into_iter()
                    .map(|(id, off, n)| (id, off, off + n as u64)),
            );
            Ok(())
        };
        if let Some(r) = self.resident.as_ref().filter(|r| {
            r.colour && (r.dirty || self.mode == GpuMode::Resident && r.result.is_some())
        }) {
            add(r.ctx, r.surface.base, r.surface.bytes as usize)?;
        }
        for (r, write_depth, write_stencil) in self
            .depth_resident
            .iter()
            .filter(|r| r.dirty || self.mode == GpuMode::Resident && r.frame.result.is_some())
            // A resident frame may have been LOADed by a read-only draw.
            // Effective writes belong to queued draws until prefix recovery
            // finalizes the frame's publication flags in flush_inner.
            .map(|r| {
                (
                    r,
                    self.pending.iter().any(|p| p.ctx == r.ctx && p.z_write)
                        || self.mode == GpuMode::Resident && r.frame.write_depth,
                    self.pending
                        .iter()
                        .any(|p| p.ctx == r.ctx && p.stencil_write)
                        || self.mode == GpuMode::Resident && r.frame.write_stencil,
                )
            })
            .chain(
                self.held_depth
                    .iter()
                    .map(|(r, _)| (r, r.frame.write_depth, r.frame.write_stencil)),
            )
        {
            if write_depth {
                add(r.ctx, r.frame.surface.base, r.frame.surface.bytes as usize)?;
                if let Some(h) = &r.frame.htile {
                    add(r.ctx, h.layout.base, h.layout.bytes)?;
                }
            }
            if let Some(s) = r.frame.stencil.as_ref().filter(|_| write_stencil) {
                add(r.ctx, s.surface.base, s.surface.bytes as usize)?;
            }
        }
        if self.mode == GpuMode::Resident {
            self.residency.add_pending(maps, &mut physical)?;
        }
        physical.extend(self.intervals.iter().flat_map(|i| {
            i.spans
                .iter()
                .map(|&(id, off, n)| (id, off, off + n as u64))
        }));
        physical.sort_unstable();
        physical.dedup();
        Ok(physical)
    }
    fn flush_draw(
        &mut self,
        reason: &'static str,
        maps: &Mappings,
        backing: &mut DrawBacking<'_, impl Backing>,
        hold_depth: bool,
    ) -> Result<(), Fault> {
        let before = self.phase_stats();
        // Publication reads compare CPU baselines and merge the authoritative
        // GPU result. They are the barrier itself, never draw-input reads.
        if self.mode == GpuMode::Faithful || hold_depth {
            self.flush_mode(
                reason,
                "status_and_publication",
                maps,
                backing.inner,
                hold_depth,
            )?;
        } else {
            self.flush_for(reason, maps, backing.inner)?;
        }
        self.preparation_epoch.joined(before, self.phase_stats());
        backing.reset(self.pending_physical(maps)?, self.in_flight_physical());
        Ok(())
    }
    fn in_flight_physical(&self) -> Vec<(u32, u64, u64)> {
        self.intervals
            .iter()
            .filter(|i| i.submitted && !i.keep_native)
            .flat_map(|i| {
                i.spans
                    .iter()
                    .map(|&(id, off, n)| (id, off, off + n as u64))
            })
            .collect()
    }
    fn eager_submission_allowed(&self) -> bool {
        self.mode == GpuMode::Faithful
            && self.batching
            && !self.resolving_intervals
            && self.eager_submit != opgpu_vulkan::EagerSubmit::Off
    }
    fn try_submit_sealed(&mut self) {
        if !self.eager_submission_allowed() || self.intervals.last().is_none_or(|i| i.submitted) {
            return;
        }
        let Some(gpu) = &self.gpu else { return };
        if !gpu.eager_submission_ready(self.eager_submit) {
            return;
        }
        let Some((prefix, pins)) = with_submission_pins(
            &self.eager_pins,
            self.intervals
                .iter()
                .filter(|i| !i.submitted)
                .flat_map(DrawInterval::tokens),
            |token| gpu.pin_surface(token),
            |token| gpu.unpin_surface(token),
            || gpu.submit_sealed(self.eager_submit),
        ) else {
            return;
        };
        for interval in self.intervals.iter_mut().take(prefix) {
            interval.submitted = true;
        }
        // A failed recording may leave only the old submitted prefix. Retain
        // exactly its tokens; no unsubmitted work needs an eager pin.
        for token in pins {
            if self
                .intervals
                .iter()
                .filter(|i| i.submitted)
                .any(|i| i.tokens().any(|t| t == token))
            {
                self.eager_pins.push(token);
            } else {
                gpu.unpin_surface(token);
            }
        }
    }
    fn release_eager_pins(&mut self) {
        if let Some(gpu) = &self.gpu {
            for token in self.eager_pins.drain(..) {
                gpu.unpin_surface(token);
            }
        }
    }
    /// Whole current dwords before the first pending physical/VA alias.
    /// Never inspect pending bytes to decide where the program ends.
    fn shader_read_words(&self, maps: &Mappings, ctx: u32, va: u64) -> usize {
        {
            let Ok(pending) = self.pending_physical(maps) else {
                return 0;
            };
            let Ok(entries) = maps.entries(ctx) else {
                return 0;
            };
            return entries
                .iter()
                .filter(|m| m.attr & crate::GPU_READ != 0)
                .flat_map(|m| {
                    pending.iter().filter_map(move |&(id, lo, hi)| {
                        let lo = lo.max(m.backing_offset);
                        let hi = hi.min(m.backing_offset + m.size);
                        (id == m.backing && lo < hi)
                            .then_some((m.va + lo - m.backing_offset, m.va + hi - m.backing_offset))
                    })
                })
                .filter(|&(_, hi)| va < hi)
                .map(|(lo, _)| (lo.saturating_sub(va) / 4).min(MAX_PROGRAM_WORDS as u64) as usize)
                .min()
                .unwrap_or(MAX_PROGRAM_WORDS);
        }
    }
    fn read_current_program(
        &self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        kind: Kind,
    ) -> Result<std::sync::Arc<program_cache::Analyzed>, Fault> {
        self.programs
            .read(
                maps,
                backing,
                ctx,
                va,
                kind,
                self.shader_read_words(maps, ctx, va),
            )?
            .ok_or_else(|| Fault::packet(va, "shader read requires pending GPU publication"))
    }
    /// A failed program read: in discovery an unreadable address skips this
    /// draw by name (nothing is committed before program reads); otherwise the
    /// fault fails the submit.
    fn program_read_fault(&mut self, what: &str, va: u64, e: Fault) -> DrawError {
        match discovery_program_unreadable(self.discovery_shader_faults, what, va, &e) {
            Some(message) => {
                self.discovery_shader_fault = Some(message);
                DrawError::Skip(DISCOVERY_PROGRAM_UNREADABLE)
            }
            None => DrawError::Fault(e),
        }
    }
    fn needs_shader_host_read(
        &self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        shader: &state::Shader,
    ) -> bool {
        let p = match self.programs.read(
            maps,
            backing,
            ctx,
            shader.addr,
            Kind::Shader,
            self.shader_read_words(maps, ctx, shader.addr),
        ) {
            Ok(None) => return true,
            Ok(Some(p)) => p,
            // A failed current-byte read/CFG cannot cause translation to read
            // further. Preserve the normal fault/refusal path without a cut.
            Err(_) => return false,
        };
        let mut calls = Some(0);
        for &target in &p.calls {
            if let Some(va) = shader.user_pointer(target as usize) {
                match self.programs.read(
                    maps,
                    backing,
                    ctx,
                    va,
                    Kind::Subroutine,
                    self.shader_read_words(maps, ctx, va),
                ) {
                    Ok(None) => return true,
                    Ok(Some(sub)) if p.images => {
                        calls = calls.and_then(|mask| Some(mask | sub.call_clobbers()?));
                    }
                    Ok(Some(_)) => {}
                    Err(_) => calls = None,
                }
            } else {
                calls = None;
            }
        }
        // Callee code still needs current bytes even without images. Only image
        // discovery needs its cached scalar writes; no subroutine vector or
        // instruction scan is needed here, including on the image-free VS path.
        // Buffer-range hints skip pending scalar words and leave unknown facts
        // for the GPU feedback guard. Descriptor discovery needs current scalar
        // data for CPU admission, so guard its exact loads. Image sampling ranges
        // are checked separately before native texture preparation.
        p.images
            && crate::textures::needs_host_read_plan(
                maps,
                backing,
                ctx,
                shader,
                &p.analysis,
                calls,
                &mut |va, len| {
                    if self.mode == GpuMode::Resident {
                        self.needs_memory_read(maps, ctx, va, len)
                    } else {
                        self.needs_host_read(va, len)
                    }
                },
            )
    }
    fn needs_draw_host_read(
        &self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
    ) -> bool {
        d.shaders.iter().any(|s| {
            // No pending attachment means no discovery work is needed here.
            (self
                .resident
                .as_ref()
                .is_some_and(|r| r.dirty || self.mode == GpuMode::Resident && r.result.is_some())
                || self.held_depth.is_some()
                || !self.intervals.is_empty()
                || self.mode == GpuMode::Resident
                    && (!self.residency.is_empty() || self.depth_resident.is_some()))
                && self.needs_shader_host_read(maps, backing, ctx, s)
                || self.mode == GpuMode::Faithful
                    && s.user_data.windows(2).any(|pair| {
                        pair[1] < 256
                            && self.needs_host_read(
                                u64::from(pair[0]) | (u64::from(pair[1]) << 32),
                                16384,
                            )
                    })
        }) || d.draw.first_index_addr().is_some_and(|va| {
            let len = u64::from(draw_input_count(d)) * u64::from(d.draw.index_bytes());
            self.needs_memory_read(maps, ctx, va, len)
        })
    }
    pub(crate) fn pending_serial_bounds(&self) -> Option<(u64, u64)> {
        // Sealing moves a nonempty pending prefix into an immutable interval.
        // Resolution drains all intervals before recording resumes. Skipped
        // serials are pruned at the executor's tail on the draw that skips them.
        // Bounds therefore suffice without a scan of the retained draw lists.
        let first = self
            .intervals
            .first()
            .and_then(|i| i.pending.first())
            .or_else(|| self.pending.first())?;
        let last = self
            .pending
            .last()
            .or_else(|| self.intervals.last().and_then(|i| i.pending.last()))?;
        Some((first.serial, last.serial))
    }
    pub(crate) fn next_serial(&self) -> u64 {
        self.serial + 1
    }
    pub fn host_stats(&self) -> HostStats {
        let mut stats = self.host;
        stats.native_tiling_us = self.native_textures.stats.tiling_us;
        stats.tiling_us += stats.native_tiling_us;
        stats.texture_refresh_us += self.native_textures.stats.refresh_us;
        stats.refresh_us += self.native_textures.stats.refresh_us;
        stats
    }
    pub fn phase_stats(&self) -> opgpu_vulkan::PhaseStats {
        self.gpu
            .as_ref()
            .map(|g| g.phase_stats())
            .unwrap_or_default()
    }
    pub fn wait_origin_us_summary(&self) -> String {
        self.gpu
            .as_ref()
            .map_or_else(|| "{}".into(), |g| g.wait_origin_us_summary())
    }
    pub fn wait_origin_summary(&self) -> String {
        self.gpu
            .as_ref()
            .map_or_else(|| "{}".into(), |g| g.wait_origin_summary())
    }
    pub fn join_origin_summary(&self) -> String {
        self.gpu
            .as_ref()
            .map_or_else(|| "[]".into(), |g| g.join_origin_summary())
    }
    pub fn attributed_waits(&self) -> u64 {
        self.gpu.as_ref().map_or(0, |g| g.attributed_waits())
    }

    pub fn surface_stats(&self) -> opgpu_vulkan::SurfaceStats {
        self.gpu
            .as_ref()
            .map_or(Default::default(), |g| g.surface_stats())
    }
    pub fn pipeline_key_histogram(&self) -> opgpu_vulkan::PipelineKeyStats {
        self.gpu
            .as_ref()
            .map(|g| g.pipeline_key_histogram())
            .unwrap_or_default()
    }
    pub fn pipeline_stats(&self) -> opgpu_vulkan::PipelineStats {
        self.gpu
            .as_ref()
            .map(|gpu| gpu.pipeline_stats())
            .unwrap_or_default()
    }
    pub fn translation_key_histogram(&self) -> KeyHistogramStats {
        self.translations.histogram.stats()
    }
    pub fn pipeline_compilations(&self) -> Vec<opgpu_vulkan::PipelineCompilation> {
        self.gpu
            .as_ref()
            .map(|g| g.pipeline_compilations())
            .unwrap_or_default()
    }
    pub fn native_texture_stats(&self) -> &crate::native_textures::NativeTextureStats {
        &self.native_textures.stats
    }
    pub fn texture_stats(&self) -> opgpu_vulkan::TextureStats {
        self.gpu
            .as_ref()
            .map(|g| g.texture_stats())
            .unwrap_or_default()
    }
    pub fn translation_stats(&self) -> TranslationStats {
        self.translations.stats
    }
    pub fn save_pipeline_cache(&self) -> Result<(), String> {
        self.gpu
            .as_ref()
            .map_or(Ok(()), |gpu| gpu.save_pipeline_cache())
    }

    /// Publish all completed colour writes before a guest-visible dependency.
    /// Guest CPU writes synchronized through EOP see this publication. For
    /// unsynchronized writes, preserve changed bytes observed since target LOAD;
    /// equal-value racing writes cannot be detected without guest DIRTY events.
    pub fn flush(&mut self, maps: &Mappings, backing: &mut impl Backing) -> Result<(), Fault> {
        self.flush_for("renderer_dependency", maps, backing)
    }
    pub fn flush_for(
        &mut self,
        reason: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        self.flush_for_consumer(reason, "status_and_publication", maps, backing)
    }
    fn flush_for_consumer(
        &mut self,
        reason: &'static str,
        host_read: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        // Materialization after flush_mode may itself submit transfers. Keep
        // their original consumer reason rather than attributing them to the
        // surrounding draw's preparation scope.
        let _wait_scope = self
            .gpu
            .as_ref()
            .map(|gpu| gpu.wait_scope(reason, host_read, "none", self.serial));
        let result = self.flush_mode(reason, host_read, maps, backing, false);
        result?;
        if self.mode == GpuMode::Resident && !residency::lazy_boundary(reason) {
            self.materialize_residents(reason, maps, backing)?;
        }
        self.enforce_resident_budget(maps, backing)
    }
    fn flush_mode(
        &mut self,
        reason: &'static str,
        host_read: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
        hold_depth: bool,
    ) -> Result<(), Fault> {
        let hold_depth = hold_depth
            && (self.separate_dependency_intervals
                || !backing.gpu_publication()
                || self.disable_host_import
                || self.cpu_tiling
                || self.cpu_depth_stencil_tiling);
        let _wait_scope = self.gpu.as_ref().map(|gpu| {
            gpu.wait_scope(
                reason,
                host_read,
                if matches!(
                    reason,
                    "host_read_alias" | "fetch_program_alias" | "command_dependency"
                ) {
                    "candidate_alias"
                } else {
                    "none"
                },
                self.serial,
            )
        });
        let prep = self.prep_mark();
        let mark = self.other_mark();
        let before = self.host;
        let sync = self.sync_points;
        let colour = self.resident.as_ref().map(|r| {
            (
                r.ctx,
                r.surface.base,
                r.surface.levels[0].pitch,
                r.surface.levels[0].height,
                r.colour,
            )
        });
        let depth = self
            .depth_resident
            .as_ref()
            .map(|r| (r.read_base, r.frame.width, r.frame.height, r.dirty));
        let depth_writes = self.profile_sync.then(|| {
            let prior = self.depth_resident.as_ref().map_or((false, false), |r| {
                (
                    r.frame.result.is_some() && r.frame.write_depth,
                    r.frame.result.is_some() && r.frame.write_stencil,
                )
            });
            (
                prior.0 || self.pending.iter().any(|p| p.z_write),
                prior.1 || self.pending.iter().any(|p| p.stencil_write),
            )
        });
        let mut keep_native = self.mode == GpuMode::Resident
            && residency::lazy_boundary(reason)
            && !self.pending.is_empty()
            && self
                .resident
                .as_ref()
                .is_some_and(|r| r.deferred && (!r.colour || r.gpu_tiled))
            && self
                .depth_resident
                .as_ref()
                .is_none_or(|r| r.frame.gpu_tiled);
        if keep_native && self.attachment_versions_overlap(maps)? {
            // Independent native snapshots cannot both describe overlapping
            // physical bytes. Complete this boundary using faithful depth-then-
            // colour publication, and reload RAM on the next draw. Drain older
            // completed versions first to preserve boundary order.
            self.materialize_residents("attachment_overlap", maps, backing)?;
            *self
                .resident_stats
                .materializations
                .entry("attachment_overlap")
                .or_default() += 1;
            keep_native = false;
        }
        let result = self
            .flush_inner(
                reason,
                maps,
                backing,
                hold_depth && self.mode == GpuMode::Faithful,
                keep_native,
            )
            .and_then(|()| self.enforce_resident_budget(maps, backing));
        if self.mode == GpuMode::Resident
            && !keep_native
            && self.sync_points != sync
            && result.is_ok()
        {
            *self
                .resident_stats
                .materializations
                .entry(reason)
                .or_default() += 1;
        }
        if self.sync_points != sync {
            *self.sync_reasons.entry(reason).or_default() += 1;
            if let Some(gpu) = &self.gpu {
                gpu.advance_wait_interval();
            }
        }
        if self.profile_sync && self.sync_points != sync {
            profile_eprintln!(
                "opgpu: phase=attachment_publication reason={reason} colour={colour:?} depth={depth:?} depth_writes={depth_writes:?} tiling_us={} writeback_us={} written_bytes={} unchanged={}",
                self.host.tiling_us - before.tiling_us,
                self.host.writeback_us - before.writeback_us,
                self.host.target_written_bytes - before.target_written_bytes,
                self.host.unchanged_publications - before.unchanged_publications
            );
        }
        self.finish_other(mark, 6);
        self.prep_finish(prep, PrepPhase::Publication);
        if let Err(fault) = &result {
            self.preparation_epoch.failed(fault);
        }
        result
    }
    fn publish_held_depth(
        &mut self,
        reason: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        if let Some((mut depth, pixels)) = self.held_depth.take() {
            let before = self.host;
            depth
                .frame
                .store(
                    maps,
                    backing,
                    depth.ctx,
                    &pixels,
                    &mut self.host,
                    self.gpu.as_ref(),
                )
                .map_err(|e| match e {
                    DrawError::Fault(e) => e,
                    DrawError::Skip(e) => Fault::packet(0, e),
                })?;
            if self.profile_sync {
                profile_eprintln!(
                    "opgpu: phase=depth_handoff_publication reason={reason} base={} width={} height={} tiling_us={} writeback_us={} written_bytes={}",
                    depth.read_base,
                    depth.frame.width,
                    depth.frame.height,
                    self.host.tiling_us - before.tiling_us,
                    self.host.writeback_us - before.writeback_us,
                    self.host.target_written_bytes - before.target_written_bytes
                );
            }
        }
        Ok(())
    }
    fn flush_inner(
        &mut self,
        reason: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
        hold_depth: bool,
        keep_native: bool,
    ) -> Result<(), Fault> {
        if self.pending.is_empty() && !self.intervals.is_empty() {
            if self.resident.is_none()
                && self.depth_resident.is_none()
                && self.held_depth.is_none()
                && matches!(
                    reason,
                    "acquire_mem" | "surface_sync" | "pfp_sync_me" | "eop_without_label"
                )
                && (self.mode == GpuMode::Resident || backing.gpu_publication())
            {
                return Ok(());
            }
            if let Some(gpu) = &self.gpu {
                gpu.discard_unfinished_draw();
            }
            if self.mode == GpuMode::Resident {
                if let Some(depth) = self.depth_resident.take() {
                    if depth.frame.result.is_some() {
                        self.park_depth(depth, maps, backing)?;
                    }
                }
                if let Some(target) = self.resident.take() {
                    if target.result.is_some() {
                        self.park_colour(target, maps, backing)?;
                    }
                }
            }
            self.resident = None;
            self.depth_resident = None;
            return self.complete_intervals(reason, maps, backing);
        }
        // Faithful mode publishes at every boundary. Resident mode completes
        // and validates the same prefix, then retains immutable native versions
        // at the boundaries admitted by lazy_boundary().
        // A retained depth handoff is already validated. Publish it at the
        // start of the next draw CB instead of submitting a separate transfer.
        // Failed admission keeps the original publication/fault ordering.
        let held_publication =
            if !self.pending.is_empty() && self.resident.as_ref().is_some_and(|t| t.dirty) {
                self.held_depth.as_ref().and_then(|(depth, _)| {
                    let result = depth.frame.result?;
                    import_range(
                        maps,
                        backing,
                        self.gpu.as_ref().unwrap(),
                        depth.ctx,
                        depth.frame.surface.base,
                        depth.frame.surface.bytes as usize,
                        true,
                    )
                    .ok()
                    .flatten()
                    .map(|destination| (result, destination))
                })
            } else {
                None
            };
        if held_publication.is_none() {
            self.publish_held_depth(reason, maps, backing)?;
        }
        let Some(mut target) = self.resident.take() else {
            self.depth_resident = None;
            return Ok(());
        };
        self.last_dropped_surface = Some((target.ctx, target.surface.clone(), target.comp_swap));
        if !target.dirty {
            self.clean_drops += 1;
            self.depth_resident = None;
            return Ok(());
        }
        self.sync_points += 1;
        let level = &target.surface.levels[0];
        let mut pixels = vec![
            0;
            if keep_native || !target.colour || target.imported.is_some() {
                0
            } else if target.gpu_tiled {
                target.baseline.len()
            } else {
                level.pitch as usize
                    * level.height as usize
                    * target.surface.format.element.bytes as usize
            }
        ];
        let pending = std::mem::take(&mut self.pending);
        let previous_native = if self.mode == GpuMode::Resident {
            target.result.take()
        } else {
            None
        };
        let previous_depth = self
            .depth_resident
            .as_mut()
            .and_then(|r| r.frame.result.take());
        let prior_depth_writes = self
            .depth_resident
            .as_ref()
            .map(|r| {
                (
                    previous_depth.is_some() && r.frame.write_depth,
                    previous_depth.is_some() && r.frame.write_stencil,
                )
            })
            .unwrap_or_default();
        let mut depth_pixels = None;
        let mut depth_gpu = None;
        let mut depth_published = false;
        let mut pipeline_error = None;
        let bad = if pending.is_empty() {
            // Immediate draws have already completed and stored their DB/HTILE
            // results. Private colour scratch has no guest destination or
            // readback allocation; read_target requires a full BGRA image.
            // Deferred depth-only draws must still finish their batch below.
            if previous_native.is_some() {
                target.result = previous_native;
            } else if target.colour {
                self.gpu
                    .as_ref()
                    .unwrap()
                    .read_target(&mut pixels)
                    .map_err(|e| Fault::packet(0, e))?;
            }
            None
        } else {
            // MAP/backing state cannot change through this executor while the
            // interval runs. Probe the ordinary publication checks now, so the
            // GPU can publish after checking all draw statuses in the same CB.
            // A failed probe defers to the original post-recovery checks, keeping
            // fault and valid-prefix publication ordering unchanged.
            // A raw LOAD (or an eagerly published planned predecessor) already
            // has current guest bytes. A native resident's unpublished writes
            // are included in prior_depth_writes; never suppress their STORE.
            // These plane obligations are also needed for imports, retention
            // and write tracking. Omission adds no extra pending-draw scan.
            let depth_writes = depth_publication_writes(prior_depth_writes, &pending);
            if depth_writes == (false, false) {
                self.gpu
                    .as_ref()
                    .unwrap()
                    .omit_unchanged_depth_publication();
            }
            let publication_check = self.prep_mark();
            let (destinations, depth_planes) = if keep_native {
                ([None, None], Vec::new())
            } else {
                (|| -> Result<_, Fault> {
                    let gpu = self.gpu.as_ref().unwrap();
                    let colour = if target.colour && target.imported.is_some() {
                        let size = target.surface.bytes as usize;
                        import_range(
                            maps,
                            backing,
                            gpu,
                            target.ctx,
                            target.surface.base,
                            size,
                            false,
                        )?;
                        Some(
                            import_range(
                                maps,
                                backing,
                                gpu,
                                target.ctx,
                                target.surface.base,
                                size,
                                true,
                            )?
                            .ok_or_else(|| {
                                Fault::packet(0, "target publication import unavailable")
                            })?,
                        )
                    } else {
                        None
                    };
                    let mut planes = Vec::new();
                    if !hold_depth && (depth_writes.0 || depth_writes.1) {
                        let depth = self
                            .depth_resident
                            .as_ref()
                            .ok_or_else(|| Fault::packet(0, "missing depth publication owner"))?;
                        let f = &depth.frame;
                        if !f.gpu_tiled || (f.source.is_none() && f.plane_sources.is_empty()) {
                            return Err(Fault::packet(0, "depth publication needs CPU fallback"));
                        }
                        let (z, stencil) = depth_writes;
                        let mut admit = |offset, base, size, word_merge| -> Result<(), Fault> {
                            // The word merge reads the current metadata; retain
                            // both MAP permissions and backing bookkeeping.
                            if word_merge {
                                for (id, off, len) in maps.read_segments(depth.ctx, base, size)? {
                                    backing
                                        .check(id, off, len, false)
                                        .map_err(|e| Fault::address(base, size as u64, e))?;
                                }
                            }
                            let r = import_range(maps, backing, gpu, depth.ctx, base, size, true)?
                                .ok_or_else(|| {
                                    Fault::packet(0, "depth plane publication import unavailable")
                                })?;
                            planes.push((offset, r, word_merge));
                            Ok(())
                        };
                        let size = f.surface.bytes as usize;
                        if z {
                            admit(0, f.surface.base, size, false)?;
                        }
                        let mut offset = size;
                        if let Some(s) = &f.stencil {
                            if stencil {
                                admit(offset, s.surface.base, s.surface.bytes as usize, false)?;
                            }
                            offset += s.surface.bytes as usize;
                        }
                        if let Some(h) = f.htile.as_ref().filter(|_| z) {
                            admit(offset, h.layout.base, h.layout.bytes, true)?;
                        }
                    }
                    Ok(([colour, None], planes))
                })()
                .unwrap_or(([None, None], Vec::new()))
            };
            self.prep_finish(publication_check, PrepPhase::PublicationCheck);
            let publication_execute = self.prep_mark();
            let completion_retention = self.mode == GpuMode::Faithful
                && matches!(reason, "eop_label" | "guest_label" | "submit_completion")
                && (target.input_epoch.is_some()
                    || self
                        .depth_resident
                        .as_ref()
                        .is_some_and(|d| d.input_epoch.is_some()));
            // Reclaim dead completed owners before reserving native outputs.
            self.prune_cross_submit();
            let gpu = self.gpu.as_ref().unwrap();
            let can_seal = !self.separate_dependency_intervals
                && !self.resolving_intervals
                && backing.gpu_publication()
                && (keep_native || self.mode == GpuMode::Faithful)
                && !hold_depth
                && held_publication.is_none()
                && (keep_native || (previous_native.is_none() && previous_depth.is_none()))
                && (completion_retention
                    || matches!(
                        reason,
                        "acquire_mem"
                            | "surface_sync"
                            | "pfp_sync_me"
                            | "eop_without_label"
                            | "attachment_switch"
                            | "depth_switch_or_cpu_change"
                    ))
                && (keep_native || !target.colour || destinations[0].is_some())
                && (keep_native || depth_writes == (false, false) || !depth_planes.is_empty())
                && self.intervals.len() < 63;
            let seal = !self.resolving_intervals && (can_seal || !self.intervals.is_empty());
            let track_writes = opgpu_vhost::write_tracking::enabled()
                && self.resolved_interval.is_none()
                && ((!keep_native
                    && (destinations.iter().any(Option::is_some) || !depth_planes.is_empty()))
                    || held_publication.is_some());
            let mut spans = Vec::new();
            let mut depth_spans = Vec::new();
            if seal || track_writes {
                if target.colour {
                    spans.extend(maps.write_segments(
                        target.ctx,
                        target.surface.base,
                        target.surface.bytes as usize,
                    )?);
                }
                if let Some(depth) = &self.depth_resident {
                    depth_spans = depth_write_spans(maps, depth, depth_writes.0, depth_writes.1)?;
                    spans.extend_from_slice(&depth_spans);
                }
            }
            if track_writes && held_publication.is_some() {
                if let Some((depth, _)) = &self.held_depth {
                    spans.extend(maps.write_segments(
                        depth.ctx,
                        depth.frame.surface.base,
                        depth.frame.surface.bytes as usize,
                    )?);
                }
            }
            // All possible guest destinations, including independent Z/S/HTILE
            // planes, stay unknown until this publication's ordered completion.
            let gpu_writes = if track_writes {
                backing.begin_gpu_write(&spans)
            } else {
                None
            };
            if seal {
                let retain_depth = can_seal
                    && !keep_native
                    && self.mode == GpuMode::Faithful
                    && self.depth_resident.as_ref().is_some_and(|d| {
                        d.frame.gpu_tiled
                            && (d.frame.source.is_some() || !d.frame.plane_sources.is_empty())
                            && (residency::retainable_depth(d) || depth_writes.0)
                    });
                let retain_colour = can_seal
                    && !keep_native
                    && target.colour
                    && target.gpu_tiled
                    && target.imported.is_some()
                    && residency::colour_retention_boundary(
                        reason,
                        &target,
                        &depth_spans,
                        maps,
                        backing,
                    )?;
                let mut sealed = gpu.seal_interval_with_attachments(
                    pixels.len(),
                    destinations,
                    depth_planes.clone(),
                    held_publication,
                    keep_native,
                    retain_colour,
                    retain_depth,
                );
                while sealed
                    .as_ref()
                    .err()
                    .is_some_and(|e| e == opgpu_vulkan::NATIVE_RESIDENCY_PRESSURE)
                    && self.evict_cross_submit()
                {
                    sealed = self.gpu.as_ref().unwrap().seal_interval_with_attachments(
                        pixels.len(),
                        destinations,
                        depth_planes.clone(),
                        held_publication,
                        keep_native,
                        retain_colour,
                        retain_depth,
                    );
                }
                let gpu = self.gpu.as_ref().unwrap();
                let retention_refusal = if !retain_depth {
                    Some(if !can_seal {
                        "completion_boundary"
                    } else {
                        "depth_input_ineligible"
                    })
                } else {
                    sealed.as_ref().err().map(|error| {
                        if error == opgpu_vulkan::NATIVE_RESIDENCY_PRESSURE {
                            "native_residency_pressure"
                        } else {
                            "native_allocation_failed"
                        }
                    })
                };
                let sealed = if sealed.is_err() && (retain_depth || retain_colour) {
                    gpu.seal_interval_with_depth(
                        pixels.len(),
                        destinations,
                        depth_planes.clone(),
                        held_publication,
                        keep_native,
                        false,
                    )
                } else {
                    sealed
                };
                let ordinal = match sealed {
                    Ok(ordinal) => ordinal,
                    Err(error) => {
                        target.result = previous_native;
                        if let Some(depth) = self.depth_resident.as_mut() {
                            depth.frame.result = previous_depth;
                        }
                        self.resident = Some(target);
                        self.pending = pending;
                        if keep_native {
                            return self.retry_native_admission(reason, maps, backing);
                        }
                        return Err(Fault::packet(0, error));
                    }
                };
                target.result = previous_native;
                if let Some(depth) = self.depth_resident.as_mut() {
                    depth.frame.result = previous_depth;
                }
                let outputs = gpu.sealed_native_surfaces(ordinal);
                let depth = self.depth_resident.take();
                let native_colour = keep_native.then(|| target.clone());
                let native_depth = if keep_native { depth.clone() } else { None };
                self.intervals.push(DrawInterval {
                    target,
                    depth,
                    pending,
                    reason,
                    keep_native,
                    outputs,
                    spans,
                    submitted: false,
                    gpu_writes,
                });
                if !keep_native {
                    let interval = self.intervals.last().unwrap();
                    let mut depth = interval.depth.clone();
                    if let Some(depth) = &mut depth {
                        depth.frame.write_depth = depth_writes.0;
                        depth.frame.write_stencil = depth_writes.1;
                    }
                    let writes = interval.spans.clone();
                    let colour = if interval.target.colour {
                        maps.write_segments(
                            interval.target.ctx,
                            interval.target.surface.base,
                            interval.target.surface.bytes as usize,
                        )?
                    } else {
                        Vec::new()
                    };
                    self.index_depth_output(
                        depth,
                        outputs[1],
                        retention_refusal,
                        &writes,
                        &colour,
                        maps,
                        backing,
                    )?;
                }
                if !keep_native {
                    let interval = self.intervals.last().unwrap();
                    self.residency.index_published_colour(
                        &interval.target,
                        outputs[0],
                        &interval.spans,
                        &depth_spans,
                        maps,
                        backing,
                    )?;
                }
                self.prune_cross_submit();
                self.try_submit_sealed();
                if let Some(mut depth) = native_depth {
                    depth.frame.result = outputs[1];
                    if depth.frame.result.is_some() {
                        self.park_depth(depth, maps, backing)?;
                    }
                }
                if let Some(mut colour) = native_colour {
                    colour.result = outputs[0];
                    if colour.colour && colour.result.is_some() {
                        self.park_colour(colour, maps, backing)?;
                    }
                }
                return if can_seal && !completion_retention {
                    Ok(())
                } else {
                    self.complete_intervals(reason, maps, backing)
                };
            }
            if !keep_native && self.resolved_interval.is_none() {
                self.depth_retention_refused(maps, reason);
            }
            let gpu = self.gpu.as_ref().unwrap();
            let result = if let Some(completed) = self.resolved_interval.take() {
                pixels = completed.pixels;
                completed.result
            } else if keep_native {
                match gpu
                    .finish_batch_retaining()
                    .map_err(|e| Fault::packet(0, e))?
                {
                    Some(result) => result,
                    None => {
                        target.result = previous_native;
                        if let Some(depth) = self.depth_resident.as_mut() {
                            depth.frame.result = previous_depth;
                        }
                        self.resident = Some(target);
                        self.pending = pending;
                        return self.retry_native_admission(reason, maps, backing);
                    }
                }
            } else if !depth_planes.is_empty() && held_publication.is_none() {
                gpu.finish_batch_planes(&mut pixels, destinations[0], depth_planes)
                    .map_err(|e| Fault::packet(0, e))?
            } else {
                gpu.finish_batch_publishing(&mut pixels, destinations, held_publication)
                    .map_err(|e| Fault::packet(0, e))?
            };
            if let Some(writes) = gpu_writes {
                writes.complete();
            }
            if let Some(old) = previous_native {
                gpu.discard_surface(old);
            }
            if let Some(old) = previous_depth {
                gpu.discard_surface(old);
            }
            self.prep_finish(publication_execute, PrepPhase::PublicationExecute);
            assert_eq!(result.flags.len(), pending.len());
            for (&flags, p) in result.flags.iter().zip(&pending) {
                note_status(&mut self.coordinate_conversions, flags, pending_ps(&p.regs));
            }
            if held_publication.is_some() {
                self.held_depth = None;
                backing.publish().map_err(|e| Fault::packet(0, e))?;
            }
            depth_pixels = result.depth;
            target.result = result.colour_gpu;
            depth_gpu = result.depth_gpu;
            depth_published = result.depth_published;
            if depth_published {
                backing.publish().map_err(|e| Fault::packet(0, e))?;
            }
            if result.colour_published {
                backing.publish().map_err(|e| Fault::packet(0, e))?;
                target.dirty = false;
                self.target_readbacks += 1;
            }
            if result
                .first_bad
                .is_some_and(|bad| result.flags[bad] & crate::shader::RESIDENT_FEEDBACK != 0)
            {
                // The rejected draw is retried below, after publishing its
                // completed predecessors. Count the actual GPU dependency even
                // though the synchronous retry now reads freshly published RAM.
                self.feedback_retries += 1;
            }
            pipeline_error = result.pipeline_error;
            result.first_bad
        };
        // Prefix publication and synchronous suffix retries can submit their
        // own transfers after the backend replay's scope has ended.
        let _recovery_scope = bad.map(|_| self.gpu.as_ref().unwrap().recovery_wait_scope());
        let mut depth = self.depth_resident.take();
        if let Some(r) = depth.as_mut() {
            r.frame.result = depth_gpu.take().or(if pending.is_empty() {
                previous_depth
            } else {
                None
            });
            // Speculative suffix draws can add write enables before failing.
            // Publish only the planes written by the recovered valid prefix.
            let valid = &pending[..bad.unwrap_or(pending.len())];
            r.frame.write_depth = prior_depth_writes.0 || valid.iter().any(|p| p.z_write);
            r.frame.write_stencil = prior_depth_writes.1 || valid.iter().any(|p| p.stencil_write);
        }
        if let Some(unused) = depth_gpu {
            self.gpu.as_ref().unwrap().discard_surface(unused);
        }
        if depth.as_ref().is_some_and(|r| r.frame.result.is_some()) {
            depth_pixels = Some(Vec::new());
        }
        if keep_native && bad.is_none() {
            if let Some(depth) = depth.take() {
                if depth.frame.result.is_some() {
                    self.park_depth(depth, maps, backing)?;
                }
            }
            if target.colour && target.result.is_some() {
                self.park_colour(target, maps, backing)?;
            }
            self.resident_stats.publications_avoided += 1;
            return Ok(());
        }
        if keep_native && bad.is_some() {
            *self
                .resident_stats
                .materializations
                .entry("fault_prefix")
                .or_default() += 1;
        }
        if !depth_published
            && (prior_depth_writes.0
                || prior_depth_writes.1
                || pending[..bad.unwrap_or(pending.len())]
                    .iter()
                    .any(|p| p.depth_write))
        {
            if let (Some(mut depth), Some(pixels)) = (depth.take(), depth_pixels.take()) {
                if hold_depth && bad.is_none() {
                    self.depth_handoffs += 1;
                    if self.profile_sync {
                        profile_eprintln!(
                            "opgpu: phase=depth_handoff_deferred base={} width={} height={} bytes={}",
                            depth.read_base,
                            depth.frame.width,
                            depth.frame.height,
                            pixels.len()
                        );
                    }
                    self.held_depth = Some((depth, pixels));
                } else {
                    depth
                        .frame
                        .store(
                            maps,
                            backing,
                            depth.ctx,
                            &pixels,
                            &mut self.host,
                            self.gpu.as_ref(),
                        )
                        .map_err(|e| match e {
                            DrawError::Fault(e) => e,
                            DrawError::Skip(e) => Fault::packet(0, e),
                        })?;
                }
            }
        }
        if let Some(unused) = depth.and_then(|d| d.frame.result) {
            self.gpu.as_ref().unwrap().discard_surface(unused);
        }
        if bad == Some(0) && previous_native.is_none() {
            target.dirty = false;
            if let Some(unused) = target.result.take() {
                self.gpu.as_ref().unwrap().discard_surface(unused);
            }
        }
        if target.dirty {
            self.publish_target(maps, backing, target, pixels)?;
        }
        if let Some(bad) = bad {
            // Discard every speculative counter after the last good draw. The
            // Vulkan recovery already restored that exact prefix, including its
            // original LOAD, shader inputs and upload bytes. Replay only the
            // exceptional suffix synchronously, using the existing refusal,
            // fault and resident-feedback retry paths.
            let original_refusals = self.refusals.clone();
            self.refusals = pending[bad].refusals.clone();
            for p in &pending[bad..] {
                self.executed -= 1;
                self.textured_executed -= u64::from(p.textured);
                if let Some(n) = self.executed_by_packet.get_mut(&p.key) {
                    *n -= 1;
                }
                if let Some(n) = self.draws_by_packet.get_mut(&p.key) {
                    *n -= 1;
                }
            }
            let batching = self.batching;
            self.batching = false;
            self.gpu.as_ref().unwrap().set_deferred(false);
            let result = (|| {
                let mut previous = &pending[bad].refusals;
                for (index, p) in pending.iter().enumerate().skip(bad) {
                    // Preserve earlier shader faults/refusals before reporting
                    // the original compiler failure at its packet checkpoint.
                    if let Some((failed, error)) = &pipeline_error {
                        if index == *failed {
                            self.fault_serial = Some(p.serial);
                            return Err(Fault::packet(0, error.clone()));
                        }
                    }
                    for (&reason, &count) in &p.refusals {
                        *self.refusals.entry(reason).or_default() +=
                            count - previous.get(reason).copied().unwrap_or(0);
                    }
                    previous = &p.refusals;
                    if let Err(e) =
                        self.execute(maps, backing, p.ctx, &p.regs, &p.packets, p.packet)
                    {
                        self.fault_serial = Some(p.serial);
                        return Err(e);
                    }
                }
                for (&reason, &count) in &original_refusals {
                    *self.refusals.entry(reason).or_default() +=
                        count - previous.get(reason).copied().unwrap_or(0);
                }
                self.flush_for("recovery_suffix", maps, backing)
            })();
            self.batching = batching;
            return result;
        }
        Ok(())
    }
    fn complete_intervals(
        &mut self,
        reason: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        // Status/publication failures are real prefix faults, not preparation
        // dependencies that a retry may discard.
        if !self.intervals.is_empty() {
            self.preparation_epoch.completed();
        }
        let result = self.complete_intervals_inner(maps, backing);
        if result.is_err() {
            self.residency.clear_published_colour();
            self.clear_planned_depths(reason);
            self.prune_cross_submit();
        }
        if self
            .gpu
            .as_ref()
            .is_some_and(|g| g.submitted_interval_count() == 0)
        {
            self.release_eager_pins();
        }
        if let Err(fault) = &result {
            self.preparation_epoch.failed(fault);
        }
        result
    }
    fn complete_intervals_inner(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        let eager_outputs: Vec<_> = self
            .intervals
            .iter()
            .filter(|i| !i.keep_native)
            .flat_map(|i| i.outputs.into_iter().flatten())
            .collect();
        let mut retained = Vec::new();
        for interval in &self.intervals {
            for token in interval.tokens() {
                if !retained.contains(&token) {
                    retained.push(token);
                }
            }
        }
        let gpu = self.gpu.as_ref().unwrap();
        for (index, &token) in retained.iter().enumerate() {
            if let Err(error) = gpu.pin_surface(token) {
                for &old in &retained[..index] {
                    gpu.unpin_surface(old);
                }
                return Err(Fault::packet(0, error));
            }
        }
        // All tokens are pinned above, including resident intervals that never
        // use the eager offer. Carry the policy into their recording loop too.
        let completed = match gpu.complete_for_host_consumer_with_policy(self.eager_submit) {
            Ok(completed) => completed,
            Err(error) => {
                let cancelled: Vec<_> = self
                    .intervals
                    .iter()
                    .flat_map(|i| i.outputs.into_iter().flatten())
                    .collect();
                self.forget_speculative_versions(&cancelled);
                let intervals = std::mem::take(&mut self.intervals);
                // Preserve the original completion error, and release every
                // pin even if restoring an input reports a secondary error.
                for interval in &intervals {
                    let _ = self.restore_cancelled_inputs(interval, &cancelled, maps, backing);
                }
                for token in retained {
                    let gpu = self.gpu.as_ref().unwrap();
                    if cancelled.contains(&token) {
                        gpu.discard_surface(token);
                    }
                    gpu.unpin_surface(token);
                }
                return Err(Fault::packet(0, error));
            }
        };
        let mut intervals = std::mem::take(&mut self.intervals);
        for interval in &mut intervals {
            if let Some(writes) = interval.gpu_writes.take() {
                writes.complete();
            }
        }
        // No CPU publication/recovery reads are allowed before this wait.
        // Later native freshness reads can now inspect the completed backing.
        assert_eq!(completed.len(), intervals.len());
        for (interval, result) in intervals.iter().zip(&completed) {
            if result.cancelled {
                self.rollback_draw_counts(&interval.pending);
            }
        }
        let speculative: Vec<_> = intervals
            .iter()
            .flat_map(|i| i.outputs.into_iter().flatten())
            .collect();
        let native_fault = completed.iter().any(|r| r.result.first_bad.is_some());
        if native_fault {
            let tokens: Vec<_> = intervals
                .iter()
                .flat_map(|i| i.outputs.into_iter().flatten())
                .collect();
            self.forget_speculative_versions(&tokens);
        }
        // Recovery may execute authored packets again. Speculative lookup
        // entries must not supply a failed or cancelled image to those draws.
        if native_fault
            || completed
                .iter()
                .any(|r| r.cancelled || r.result.pipeline_error.is_some())
        {
            self.residency.clear_published_colour();
            self.clear_planned_depths("completion_fault");
            self.prune_cross_submit();
        }
        // Native successors inherit the original RAM baseline and the complete
        // preceding image. Publishing an intermediate version would make its
        // GPU bytes look like CPU edits to the successor's CPU-wins merge.
        // A non-cancelled successor (including a recovered fault prefix) owns
        // that publication obligation. Cancelled suffixes own no valid output.
        let mut superseded: Vec<_> = if native_fault {
            intervals
                .iter()
                .zip(&completed)
                .filter(|(_, c)| !c.cancelled)
                .flat_map(|(i, _)| {
                    [
                        i.target.result,
                        i.depth.as_ref().and_then(|d| d.frame.result),
                    ]
                })
                .flatten()
                .collect()
        } else {
            Vec::new()
        };
        // Token membership is indexed once at this completion boundary, rather
        // than scanning the entire interval list for each valid predecessor.
        superseded.sort_unstable();
        superseded.dedup();
        self.resolving_intervals = true;
        let mut remaining = intervals.into_iter().zip(completed);
        let mut validated_native = Vec::new();
        let result = (|| {
            for (mut interval, mut completed) in remaining.by_ref() {
                if completed.cancelled {
                    self.restore_cancelled_inputs(&interval, &speculative, maps, backing)?;
                    // An earlier GPU refusal/fault suppressed this boundary.
                    // Replay its packets only after resolving that earlier
                    // interval; no cancelled publication is ever repeated.
                    let batching = self.batching;
                    self.batching = false;
                    self.gpu.as_ref().unwrap().set_deferred(false);
                    let replay = (|| {
                        for (index, p) in interval.pending.iter().enumerate() {
                            if let Some((failed, error)) = &completed.result.pipeline_error {
                                if index == *failed {
                                    self.fault_serial = Some(p.serial);
                                    return Err(Fault::packet(0, error.clone()));
                                }
                            }
                            self.execute(maps, backing, p.ctx, &p.regs, &p.packets, p.packet)
                                .map_err(|e| {
                                    self.fault_serial = Some(p.serial);
                                    e
                                })?;
                        }
                        self.flush_for(interval.reason, maps, backing)
                    })();
                    self.batching = batching;
                    replay?;
                } else if interval.keep_native && !native_fault {
                    validated_native.extend(interval.outputs.into_iter().flatten());
                    // Planning already parked these immutable versions for
                    // ordered GPU consumers. Their statuses now validate them.
                    if let Some(old) = interval.target.result {
                        if Some(old) != interval.outputs[0] {
                            self.gpu.as_ref().unwrap().discard_surface(old);
                        }
                    }
                    if let Some(old) = interval.depth.and_then(|d| d.frame.result) {
                        if Some(old) != interval.outputs[1] {
                            self.gpu.as_ref().unwrap().discard_surface(old);
                        }
                    }
                    self.resident_stats.publications_avoided += 1;
                } else {
                    if interval.keep_native && completed.result.first_bad.is_none() {
                        if interval.outputs[0].is_some_and(|t| superseded.binary_search(&t).is_ok())
                        {
                            interval.target.colour = false;
                            completed.result.colour_gpu = None;
                        }
                        if interval.outputs[1].is_some_and(|t| superseded.binary_search(&t).is_ok())
                        {
                            // Suppressing the output also removes flush_inner's
                            // owner of the input. Retire it here, including a
                            // committed LOAD retained by an earlier submit.
                            // Completion pins keep it alive until final cleanup.
                            if let Some(old) = interval.depth.take().and_then(|d| d.frame.result) {
                                self.gpu.as_ref().unwrap().discard_surface(old);
                            }
                            completed.result.depth_gpu = None;
                            completed.result.depth = None;
                            for p in &mut interval.pending {
                                p.depth_write = false;
                                p.z_write = false;
                                p.stencil_write = false;
                            }
                        }
                    }
                    self.resident = Some(interval.target);
                    self.depth_resident = interval.depth;
                    self.pending = interval.pending;
                    self.resolved_interval = Some(completed);
                    // The boundary was counted when it was sealed.
                    self.sync_points -= 1;
                    self.flush_inner(interval.reason, maps, backing, false, false)?;
                }
            }
            Ok(())
        })();
        // Resolution can stop at the first real shader fault. Unvisited LOAD
        // owners still contain committed versions removed from the store during
        // planning. Return them before dropping the cancelled suffix or unpinning.
        let cancelled_outputs: Vec<_> = speculative
            .iter()
            .copied()
            .filter(|token| !validated_native.contains(token))
            .collect();
        if result.is_err() {
            self.forget_speculative_versions(&cancelled_outputs);
        }
        let mut restore_error = None;
        for (interval, _) in remaining {
            if let Err(error) =
                self.restore_cancelled_inputs(&interval, &cancelled_outputs, maps, backing)
            {
                restore_error.get_or_insert(error);
            }
        }
        self.resolving_intervals = false;
        if !native_fault && result.is_ok() && restore_error.is_none() {
            self.retain_completed_attachments(maps, backing);
        } else {
            self.residency.clear_published_colour();
            self.clear_planned_depths("completion_fault");
            self.prune_cross_submit();
        }
        if native_fault || result.is_err() {
            for token in cancelled_outputs {
                self.gpu.as_ref().unwrap().discard_surface(token);
            }
        }
        for token in eager_outputs {
            self.gpu.as_ref().unwrap().discard_surface(token);
        }
        for token in retained {
            self.gpu.as_ref().unwrap().unpin_surface(token);
        }
        result.and(restore_error.map_or(Ok(()), Err))
    }
    fn rollback_draw_counts(&mut self, pending: &[Pending]) {
        for p in pending {
            self.executed -= 1;
            self.textured_executed -= u64::from(p.textured);
            if let Some(n) = self.executed_by_packet.get_mut(&p.key) {
                *n -= 1;
            }
            if let Some(n) = self.draws_by_packet.get_mut(&p.key) {
                *n -= 1;
            }
        }
    }
    pub(crate) fn visibility_is_recorded(&self) -> bool {
        !self.intervals.is_empty()
    }
    fn publication_overlap(&self, maps: &Mappings, ctx: u32, va: u64, len: u64) -> bool {
        if self.intervals.is_empty() {
            return false;
        }
        let Ok(n) = usize::try_from(len) else {
            return true;
        };
        let Ok(spans) = maps.read_segments(ctx, va, n) else {
            return true;
        };
        self.intervals.iter().filter(|i| !i.keep_native).any(|i| {
            spans.iter().any(|&(id, lo, n)| {
                i.spans.iter().any(|&(other, off, count)| {
                    id == other
                        && lo < off.saturating_add(count as u64)
                        && off < lo.saturating_add(n as u64)
                })
            })
        })
    }
    fn sealed_overlap(&self, maps: &Mappings, ctx: u32, va: u64, len: u64) -> bool {
        if self.intervals.is_empty() {
            return false;
        }
        let Ok(n) = usize::try_from(len) else {
            return true;
        };
        let Ok(spans) = maps.read_segments(ctx, va, n) else {
            return true;
        };
        self.intervals.iter().any(|i| {
            spans.iter().any(|&(id, lo, n)| {
                i.spans.iter().any(|&(other, off, count)| {
                    id == other
                        && lo < off.saturating_add(count as u64)
                        && off < lo.saturating_add(n as u64)
                })
            })
        })
    }
    fn pending_aliases(&self, maps: &Mappings, ctx: u32) -> Vec<(u64, u64)> {
        self.pending_physical(maps)
            .and_then(|pending| maps.physical_aliases(ctx, &pending))
            .unwrap_or_default()
    }

    fn htile_metadata_requires_completion(
        &self,
        maps: &Mappings,
        ctx: u32,
        base: u64,
        bytes: u64,
    ) -> bool {
        // The held-depth path below reuses already expanded pixels and never
        // decodes guest metadata. It has no CPU metadata consumer to join for.
        self.held_depth.is_none() && self.sealed_overlap(maps, ctx, base, bytes)
    }

    fn sealed_read_dependencies(
        &self,
        maps: &Mappings,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
    ) -> Vec<(u64, u64)> {
        // Select sealed physical bytes before coalescing their readable aliases.
        // Including active outputs first can join an imported sealed output to
        // an adjacent copied target and spuriously require host completion.
        let sealed: Vec<_> = self
            .intervals
            .iter()
            .flat_map(|i| {
                i.spans
                    .iter()
                    .map(|&(id, off, n)| (id, off, off + n as u64))
            })
            .collect();
        maps.physical_aliases(ctx, &sealed)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|(lo, hi)| {
                if let Some(ranges) = ranges {
                    ranges
                        .iter()
                        .filter_map(move |&(a, z)| {
                            let start = lo.max(a);
                            let end = hi.min(z);
                            (start < end).then_some((start, end))
                        })
                        .collect::<Vec<_>>()
                } else {
                    vec![(lo, hi)]
                }
            })
            .collect()
    }

    fn flush_draw_for_consumer(
        &mut self,
        reason: &'static str,
        consumer: &'static str,
        maps: &Mappings,
        backing: &mut DrawBacking<'_, impl Backing>,
    ) -> Result<(), Fault> {
        let before = self.phase_stats();
        let result = self.flush_for_consumer(reason, consumer, maps, backing.inner);
        self.preparation_epoch.joined(before, self.phase_stats());
        backing.reset(self.pending_physical(maps)?, self.in_flight_physical());
        result
    }
    fn publish_target(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        mut target: Resident,
        mut pixels: Vec<u8>,
    ) -> Result<(), Fault> {
        let _scope = self
            .gpu
            .as_ref()
            .map(|g| g.host_read_scope("colour_publication_fallback"));
        if !target.colour {
            return Ok(());
        }
        self.target_readbacks += 1;
        if let Some(result) = target.result.take() {
            let mut imported_publication = false;
            let published = (|| -> Result<(), Fault> {
                let size = target.surface.bytes as usize;
                let gpu = self.gpu.as_ref().unwrap();
                import_range(
                    maps,
                    backing,
                    gpu,
                    target.ctx,
                    target.surface.base,
                    size,
                    false,
                )?;
                if let Some(destination) = import_range(
                    maps,
                    backing,
                    gpu,
                    target.ctx,
                    target.surface.base,
                    size,
                    true,
                )? {
                    let writes = if opgpu_vhost::write_tracking::enabled() {
                        let spans = maps.write_segments(target.ctx, target.surface.base, size)?;
                        backing.begin_gpu_write(&spans)
                    } else {
                        None
                    };
                    gpu.publish_surface(result, destination, true)
                        .map_err(|e| Fault::packet(0, e))?;
                    if let Some(writes) = writes {
                        writes.complete();
                    }
                    backing.publish().map_err(|e| Fault::packet(0, e))?;
                    imported_publication = true;
                    Ok(())
                } else {
                    // Allocation pressure can remove import admission after a
                    // LOAD. Retain the exact GPU LOAD baseline for CPU-wins merge.
                    target.baseline = gpu
                        .read_surface_baseline(result)
                        .map_err(|e| Fault::packet(0, e))?;
                    target.baseline_pixels = target.baseline.clone();
                    pixels = gpu.read_surface(result).map_err(|e| Fault::packet(0, e))?;
                    target.gpu_tiled = true;
                    target.imported = None;
                    Ok(())
                }
            })();
            self.gpu.as_ref().unwrap().discard_surface(result);
            published?;
            if imported_publication {
                return Ok(());
            }
        }

        // Do not defer publication past a label/interrupt. Prove the GPU made
        // no change instead: guest CPU changes are then already authoritative
        // and must not be overwritten, even if they equal a previous baseline.
        let started = self.phase_clock();
        let unchanged = pixels == target.baseline_pixels;
        self.host.writeback_us += started.elapsed().as_micros() as u64;
        // Preserve the old read-before-write validation even when no data copy
        // is necessary. Skipping bytes must not skip MAP/backing permissions.
        for (id, off, len) in
            maps.read_segments(target.ctx, target.surface.base, target.baseline.len())?
        {
            backing.check(id, off, len, false).map_err(|e| {
                Fault::address(target.surface.base, target.baseline.len() as u64, e)
            })?;
        }
        maps.check_write(
            backing,
            target.ctx,
            target.surface.base,
            target.baseline.len(),
        )?;
        if unchanged {
            self.host.unchanged_publications += 1;
            backing.publish().map_err(|e| Fault::packet(0, e))?;
            return Ok(());
        }
        let level = &target.surface.levels[0];
        let mut current = vec![0; target.baseline.len()];
        let started = self.phase_clock();
        maps.read(backing, target.ctx, target.surface.base, &mut current)?;
        let elapsed = started.elapsed().as_micros() as u64;
        self.host.refresh_us += elapsed;
        self.host.publication_read_us += elapsed;
        let mut tiled = if target.gpu_tiled {
            pixels
        } else {
            let started = self.phase_clock();
            if colour::swaps_components(&target.surface, target.comp_swap) {
                convert_component_order(&mut pixels, target.comp_swap);
            }
            let mut tiled = target.baseline.clone();
            // Every slice of the view: one, or the array layers of a layered
            // GS copy draw (draw_mrt.rs).
            let (first, last) = target.surface.view_slices;
            level
                .layout
                .tile(
                    &pixels,
                    level.pitch,
                    level.height,
                    last - first + 1,
                    &mut tiled,
                )
                .map_err(|e| Fault::packet(0, format!("resident target tile: {e:?}")))?;
            let elapsed = started.elapsed().as_micros() as u64;
            self.host.tiling_us += elapsed;
            self.host.colour_tile_us += elapsed;
            tiled
        };
        let started = self.phase_clock();
        for ((byte, &now), old) in tiled.iter_mut().zip(&current).zip(&target.baseline) {
            if now != *old {
                *byte = now;
            }
        }
        // Full destination permissions were checked above. Coalesce changed
        // cache lines; unchanged target bytes need no guest store/invalidation.
        let mut start = None;
        for at in (0..tiled.len()).step_by(256) {
            let end = (at + 256).min(tiled.len());
            if tiled[at..end] != current[at..end] {
                start.get_or_insert(at);
            } else if let Some(lo) = start.take() {
                maps.write(
                    backing,
                    target.ctx,
                    target.surface.base + lo as u64,
                    &tiled[lo..at],
                )?;
                self.host.target_written_bytes += (at - lo) as u64;
            }
        }
        if let Some(lo) = start {
            maps.write(
                backing,
                target.ctx,
                target.surface.base + lo as u64,
                &tiled[lo..],
            )?;
            self.host.target_written_bytes += (tiled.len() - lo) as u64;
        }
        backing.publish().map_err(|e| Fault::packet(0, e))?;
        self.host.writeback_us += started.elapsed().as_micros() as u64;
        Ok(())
    }
    pub fn discard_pending(&mut self) {
        self.preparation_epoch.clear();
        let colour = self.resident.take().and_then(|r| r.result);
        let depth = self.depth_resident.take().and_then(|r| r.frame.result);
        self.pending.clear();
        let tokens: Vec<_> = self
            .intervals
            .iter()
            .flat_map(|i| i.outputs.into_iter().flatten())
            .collect();
        self.residency.clear_published_colour();
        self.clear_planned_depths("cancelled");
        self.prune_cross_submit();
        self.forget_speculative_versions(&tokens);
        self.intervals.clear();
        self.resolved_interval = None;
        if let Some(gpu) = &self.gpu {
            gpu.discard_batch();
            for token in tokens {
                gpu.discard_surface(token);
            }
            if let Some(result) = colour {
                gpu.discard_surface(result);
            }
            if let Some(result) = depth {
                gpu.discard_surface(result);
            }
        }
        self.release_eager_pins();
        self.update_resident_bytes();
    }
    /// Check effective fixed-function state without creating a Vulkan device.
    /// This does not compile shaders or admit unsupported draw packet classes.
    pub fn state_refusal(
        regs: &opgpu_pm4::ShadowRegs,
        packets: &PacketState,
        packet: DrawPacket,
    ) -> Option<&'static str> {
        let d = state::derive(regs, packets, packet);
        let d = if d.null_ps { vertex_only(&d) } else { d };
        match validate_state(regs, &d) {
            Ok(()) => None,
            Err(DrawError::Skip(reason)) => Some(reason),
            Err(DrawError::Fault(_)) => {
                unreachable!("fixed-function gate performs no memory or GPU operations")
            }
        }
    }
    /// Instruction/EXEC gate shared by private CPU audits and device execution.
    pub fn program_refusal(program: &Program) -> Option<&'static str> {
        match validate_program(program) {
            Ok(()) => None,
            Err(DrawError::Skip(why)) => Some(why),
            Err(DrawError::Fault(_)) => unreachable!("program gate performs no memory operations"),
        }
    }

    /// Discovery resolves this draw before continuing CP state, so refusals are
    /// attributed to the actual packet rather than a later label/flush.
    #[cold]
    pub(crate) fn execute_discovery(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        packets: &PacketState,
        packet: DrawPacket,
    ) -> Result<&'static str, Fault> {
        let batching = self.batching;
        self.batching = false;
        self.discovery_shader_faults = true;
        self.discovery_shader_fault = None;
        let outcome = self.execute(maps, backing, ctx, regs, packets, packet);
        self.discovery_shader_faults = false;
        self.batching = batching;
        outcome
    }

    pub fn execute(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        packets: &PacketState,
        packet: DrawPacket,
    ) -> Result<&'static str, Fault> {
        self.preparation_profile.set_enabled(self.profile_sync);
        self.mirror_stats.profile_comparisons = self.profile_sync;
        let prep = self.prep_mark();
        let result = self.execute_inner(maps, backing, ctx, regs, packets, packet);
        self.update_resident_bytes();
        self.prep_finish(prep, PrepPhase::Packet);
        result
    }
    fn execute_inner(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        packets: &PacketState,
        packet: DrawPacket,
    ) -> Result<&'static str, Fault> {
        let prep = self.prep_mark();
        self.serial += 1;
        let serial = self.serial;
        let _wait_scope = self
            .gpu
            .as_ref()
            .map(|gpu| gpu.wait_scope("draw_preparation", "none", "none", serial));
        let d = state::derive(regs, packets, packet);
        self.prep_finish(prep, PrepPhase::State);
        let kind = match d.draw.kind {
            DrawKind::Auto => "auto",
            DrawKind::Index2 { .. } => "index2",
            DrawKind::IndexOffset2 { .. } => "offset2",
            DrawKind::Indirect { .. } => "indirect",
        };
        let key = (ctx, kind, d.primitive_type, d.draw.count, d.draw.instances);
        if self.draws_by_packet.len() < 256 || self.draws_by_packet.contains_key(&key) {
            *self.draws_by_packet.entry(key).or_default() += 1;
        }
        // DB_RENDER_CONTROL's compress-disable bits make the draw an in-place
        // DB decompress of the bound depth/stencil surface; CB_COLOR_CONTROL.MODE
        // decides a colour-block operation. Neither reads the pixel shader.
        // The only cost to draws without extra stages: GS draws drain and draw
        // their waves unbatched inside run_staged and leave nothing pending.
        let staged = d.stages_en.0 != 0;
        let mut outcome = if depth_block::operation(&d) {
            match self.depth_block(maps, backing, ctx, regs, &d) {
                Ok(action) => return Ok(action),
                Err(error) => Err(error),
            }
        } else {
            match colour_block::operation(&d) {
                Some(mode) => match self.colour_block(maps, backing, ctx, regs, &d, mode) {
                    Ok(action) => return Ok(action),
                    Err(error) => Err(error),
                },
                // A GS draw expands its fast-cleared targets in run_staged,
                // after its static and CPU-side refusals.
                None if staged => self.run_staged(maps, backing, ctx, regs, &d),
                None => self
                    .expand_before_draw(maps, backing, ctx, regs, &d)
                    .and_then(|()| self.run(maps, backing, ctx, regs, &d)),
            }
        };
        if !staged && matches!(outcome, Err(DrawError::Skip("retry_resident_feedback"))) {
            self.feedback_retries += 1;
            self.flush_for("shader_feedback", maps, backing)?;
            outcome = self.run(maps, backing, ctx, regs, &d);
        }
        match outcome {
            Ok(()) => {
                if !staged && self.gpu.as_ref().is_some_and(|gpu| gpu.deferred()) {
                    self.pending.push(Pending {
                        serial,
                        ctx,
                        regs: regs.clone(),
                        packets: *packets,
                        packet,
                        key,
                        textured: self.last_textured,
                        refusals: self.refusals.clone(),
                        depth_write: db_writes(&d),
                        z_write: z_test(&d) && z_write(&d),
                        stencil_write: stencil_writes(&d),
                    });
                }
                self.executed += 1;
                if self.executed_by_packet.len() < 256 || self.executed_by_packet.contains_key(&key)
                {
                    *self.executed_by_packet.entry(key).or_default() += 1;
                }
                Ok("draw_executed")
            }
            Err(DrawError::Skip(reason)) => {
                if reason.starts_with("skipped_htile_") {
                    *self.htile_fallbacks.entry(reason).or_default() += 1;
                }
                let count = self.refusals.entry(reason).or_default();
                *count += 1;
                self.refusal_summary.record_refusal(ctx, reason);
                if let Some(signature) = refusal_summary::draw_signature(ctx, reason, regs, &d) {
                    self.refusal_summary.report(signature);
                }
                if let Some(signature) =
                    refusal_summary::draw_state_signature(ctx, reason, regs, &d)
                {
                    self.refusal_summary.report_draw_state(ctx, signature);
                }
                if self.verbose && self.reported.len() < 256 {
                    let log_started = self.phase_clock();
                    let class = refusal_class(ctx, reason, regs, &d, maps);
                    if !self.reported.contains(&class) {
                        self.report_class(class, refusal_detail(ctx, reason, regs, &d, maps));
                    }
                    self.host.log_us += log_started.elapsed().as_micros() as u64;
                }
                Ok(reason)
            }
            Err(DrawError::Fault(e)) => Err(e),
        }
    }
    fn report_map(&mut self, detail: String) {
        if self.reported_maps.len() < 128 && self.reported_maps.insert(detail.clone()) {
            profile_eprintln!("opgpu: {detail}");
            if self.reported_maps.len() == 128 {
                profile_eprintln!("opgpu: subpage MAP detail catalogue full (128)");
            }
        }
    }
    fn report_class(&mut self, class: String, detail: String) {
        // Separate from counts: changed offending values form a new diagnostic
        // class, even when earlier draws exhausted a reason's old eight-log limit.
        if self.reported.len() < 256 && self.reported.insert(class) {
            profile_eprintln!("opgpu: {detail}");
            if self.reported.len() == 256 {
                profile_eprintln!(
                    "opgpu: refusal/MAP detail catalogue full (256); counters continue"
                );
            }
        }
    }
    fn report_exec_mask(
        &mut self,
        ctx: u32,
        stage: Stage,
        code_va: u64,
        program: &program_cache::Analyzed,
    ) {
        if let Some(refusal) = &program.exec_mask_refusal {
            self.report_mask_refusal(ctx, stage, code_va, program, refusal);
        }
    }
    /// First occurrence per code VA (a callee's own VA for a callee refusal).
    fn report_mask_refusal(
        &mut self,
        ctx: u32,
        stage: Stage,
        code_va: u64,
        program: &program_cache::Analyzed,
        (why, words): &(crate::textures::MaskRefusal, Vec<u32>),
    ) {
        let class = format!("exec mask {code_va:#x}");
        if self.reported.len() >= 256 || self.reported.contains(&class) {
            return;
        }
        let instruction = &program
            .insts
            .iter()
            .find(|(offset, _)| *offset == why.instruction)
            .unwrap()
            .1;
        self.report_class(class, format!(
            "shader EXEC mask refusal ctx={ctx} stage={stage:?} code_va={code_va:#x} reason={} offending_dw={} offending_opcode={} rule={:?}{}",
            why.reason, why.instruction, instruction.name(), why.rule,
            refusal_summary::instruction_detail(words, instruction),
        ));
    }
    fn inventory(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
    ) -> (bool, bool) {
        let kind = match d.draw.kind {
            DrawKind::Auto => "auto",
            DrawKind::Index2 { .. } => "index2",
            DrawKind::IndexOffset2 { .. } => "offset2",
            DrawKind::Indirect { .. } => "indirect",
        };
        let key = format!(
            "ctx={ctx} kind={kind} prim={} shaders={:?} targets={:?} depth={} io={}/{}/{}",
            d.primitive_type,
            d.shaders
                .iter()
                .map(|s| (s.stage, s.addr, s.rsrc1, s.rsrc2))
                .collect::<Vec<_>>(),
            d.targets
                .iter()
                .map(|t| (t.info, t.attrib, t.blend, t.write_mask))
                .collect::<Vec<_>>(),
            d.depth.depth_control,
            d.io.col_format,
            d.io.z_format,
            d.io.ps_in_control
        );
        if let Some((images, lds, count)) = self.inventory.get_mut(&key) {
            *count += 1;
            return (*images, *lds);
        }
        if self.inventory.len() >= 64 {
            self.uncatalogued += 1;
            return (false, false);
        }
        profile_eprintln!(
            "opgpu draw inventory {key} count={} instances={} viewport={:?} targets={:?} missing={:?}",
            d.draw.count,
            d.draw.instances,
            d.viewport,
            d.targets,
            d.missing.iter().map(|m| m.name()).collect::<Vec<_>>()
        );
        profile_eprintln!(
            "opgpu draw inventory state depth={:?} blend={:?} io={:?}",
            d.depth,
            d.blend,
            d.io
        );
        let mut images = false;
        let mut lds = false;
        for shader in &d.shaders {
            match self.read_current_program(maps, backing, ctx, shader.addr, Kind::Shader) {
                Ok(p) => {
                    let mut programs = vec![("main", p)];
                    let calls: Vec<_> = programs[0]
                        .1
                        .blocks
                        .iter()
                        .filter_map(|b| match b.term {
                            Terminator::Call { target, .. } => shader.user_pointer(target as usize),
                            _ => None,
                        })
                        .collect();
                    for va in calls {
                        match self.read_current_program(maps, backing, ctx, va, Kind::Subroutine) {
                            Ok(p) => programs.push(("fetch", p)),
                            Err(e) => {
                                profile_eprintln!("opgpu draw inventory fetch unavailable {e}")
                            }
                        }
                    }
                    for (kind, p) in programs {
                        let mut names = BTreeMap::new();
                        for (_, i) in &p.insts {
                            *names.entry(i.name()).or_insert(0u32) += 1;
                            images |= i.format == Format::Mimg;
                            lds |= i.format == Format::Ds
                                || matches!(i.body, Body::Buffer { lds: true, .. });
                        }
                        let images_slots: BTreeSet<_> = p
                            .insts
                            .iter()
                            .filter_map(|(_, i)| match i.body {
                                Body::Mimg { srsrc, ssamp, .. } => Some((srsrc, ssamp)),
                                _ => None,
                            })
                            .collect();
                        if !images_slots.is_empty() {
                            profile_eprintln!(
                                "opgpu draw inventory T#/S# SGPR starts={images_slots:?}"
                            );
                        }
                        let exports: Vec<_> = p
                            .insts
                            .iter()
                            .filter_map(|(_, i)| {
                                if let Body::Exp {
                                    target, en, compr, ..
                                } = i.body
                                {
                                    Some((target, en, compr))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        profile_eprintln!(
                            "opgpu draw inventory stage={:?} kind={kind} code_va={:#x} dwords={} ops={names:?} exports={exports:?} launch={:?}",
                            shader.stage,
                            shader.addr,
                            p.extent(),
                            d.launch(shader.stage)
                        );
                    }
                }
                Err(e) => profile_eprintln!(
                    "opgpu draw inventory stage={:?} unavailable {e}",
                    shader.stage
                ),
            }
        }
        self.inventory.insert(key, (images, lds, 1));
        (images, lds)
    }
    pub fn inventory_counts(&self) -> impl Iterator<Item = (&str, u64)> {
        self.inventory.iter().map(|(s, (_, _, n))| (s.as_str(), *n))
    }
    /// Advance the coherent host mirror without discarding a valid device
    /// upload certificate. The successful caller consumes the precise ranges;
    /// abandoned preparation is invalidated by run() before another attempt.
    fn refresh_mirror(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        ranges: Option<&[(u64, u64)]>,
    ) -> Result<Vec<(usize, usize)>, DrawError> {
        let import_gpu = self
            .gpu
            .as_ref()
            .filter(|_| !self.cpu_tiling && !self.disable_host_import);
        let result = self.mirrors.refresh_cached(
            maps,
            backing,
            ctx,
            ranges,
            &mut self.mirror_stats,
            import_gpu,
        );
        if result.as_ref().map_or(true, |changed| !changed.is_empty()) {
            self.mirror_upload_pending = Some(ctx);
        }
        if result.is_err() {
            self.abandon_mirror_upload(ctx);
        }
        result
    }

    fn abandon_mirror_upload(&mut self, ctx: u32) {
        if self.mirror_upload_pending == Some(ctx) {
            self.uploaded.remove(&ctx);
            self.mirror_upload_pending = None;
        }
    }

    fn run(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        d: &DrawState,
    ) -> Result<(), DrawError> {
        #[cfg(test)]
        if let Some((flags, detail)) = self.test_shader_fault.take() {
            return Err(shader_fault(
                self.discovery_shader_faults,
                &mut self.discovery_shader_fault,
                flags,
                &detail,
            ));
        }
        loop {
            let prep = self.prep_mark();
            let mark = self.other_mark();
            // A seal refused by the in-flight cap stays pending. Retry before
            // preparing each draw so a signalled slot feeds the sealed prefix
            // without waiting for another seal or the final consumer join.
            // Build the read guard afterwards: submission protects baselines.
            self.try_submit_sealed();
            let pending = self.pending_physical(maps)?;
            let epoch = self.preparation_epoch.begin();
            let pin_base = self.planning_sources.len();
            let mut guarded = DrawBacking::new(backing, pending, self.in_flight_physical());
            let overlap = self
                .profile_sync
                .then(|| {
                    self.gpu.as_ref().and_then(|g| {
                        (g.outstanding_intervals() != 0)
                            .then(|| (std::time::Instant::now(), g.phase_stats()))
                    })
                })
                .flatten();
            let result = self.run_inner(maps, &mut guarded, ctx, regs, d, epoch);
            if let Some((start, before)) = overlap {
                let gpu = self.gpu.as_ref().unwrap();
                let after = gpu.phase_stats();
                // With the same newest fence still outstanding, this entire
                // attempt ran concurrently. Partial attempts are omitted.
                if before.queue_submissions == after.queue_submissions
                    && before.resolved_intervals == after.resolved_intervals
                    && gpu.outstanding_intervals() != 0
                {
                    self.overlap_us += start.elapsed().as_micros() as u64;
                }
            }
            let blocked = guarded.blocked();
            let consumer = guarded.blocked_consumer();
            let retry = blocked
                || self.preparation_epoch.invalidated(epoch)
                || matches!(result, Err(DrawError::Skip("retry_preparation")));
            let cleanup = if result.is_err() || retry {
                // Preparation may have advanced the host mirror, then lost its
                // local changed ranges. Only abandoned attempts revoke the
                // device certificate; successful draws retain precise uploads.
                self.abandon_mirror_upload(ctx);
                self.cancel_failed_draw(maps, guarded.inner)
            } else {
                self.mirror_upload_pending = None;
                Ok(())
            };
            if let Some(gpu) = &self.gpu {
                for source in self.planning_sources.drain(pin_base..) {
                    gpu.unpin_surface(source);
                }
            }
            self.finish_other(mark, 7);
            self.prep_finish(prep, PrepPhase::RunRest);
            if let Some(fault) = self.preparation_epoch.take_fault() {
                return Err(fault.into());
            }
            cleanup?;
            if !retry {
                return result;
            }
            if blocked {
                self.flush_for_consumer("host_read_alias", consumer, maps, guarded.inner)?;
            }
        }
    }
    fn cancel_failed_draw(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        let discarded = self
            .gpu
            .as_ref()
            .is_some_and(|gpu| gpu.discard_unfinished_draw());
        if !self.pending.is_empty() {
            return Ok(());
        }
        if self.mode == GpuMode::Resident {
            // A native depth restore records no command. Its completed version
            // still needs an owner when admission refuses before the first LOAD.
            // Preserve faithful depth-before-colour order if parking publishes.
            if self
                .depth_resident
                .as_ref()
                .is_some_and(|r| r.frame.result.is_some())
            {
                let depth = self.depth_resident.take().unwrap();
                self.park_depth(depth, maps, backing)?;
            }
            if self.resident.as_ref().is_some_and(|r| r.result.is_some()) {
                let colour = self.resident.take().unwrap();
                self.park_colour(colour, maps, backing)?;
            }
        }
        if discarded {
            self.resident = None;
            self.depth_resident = None;
        }
        Ok(())
    }
    fn note_resource_drain(&mut self, reason: &'static str, additional: usize) {
        self.resource_drains += 1;
        if self.profile_sync {
            let (bytes, limit, resident, reserved) = self.gpu.as_ref().map_or((0, 0, 0, 0), |g| {
                (
                    g.recorded_bytes(),
                    g.recording_budget_bytes(),
                    g.native_surface_bytes(),
                    g.residency_reserved_bytes(),
                )
            });
            let [textures, images, transient] = self
                .gpu
                .as_ref()
                .map_or([0; 3], |g| g.recording_credit_bytes());
            profile_eprintln!(
                "opgpu: phase=resource_drain recording_texture_bytes={textures} recording_attachment_image_bytes={images} recording_transient_bytes={transient} reason={reason} recording_bytes={bytes} additional_bytes={additional} budget_bytes={limit} resident_bytes={resident} residency_reserved_bytes={reserved} pending={} resource_drains={}",
                self.pending.len(), self.resource_drains
            );
        }
    }
    fn run_inner(
        &mut self,
        maps: &Mappings,
        backing: &mut DrawBacking<'_, impl Backing>,
        ctx: u32,
        regs: &opgpu_pm4::ShadowRegs,
        d: &DrawState,
        preparation_epoch: u64,
    ) -> Result<(), DrawError> {
        // GNM's null pixel shader (VA 0) is a binding, not a program: never
        // read it. The draw runs with its VS alone (see `vertex_only`).
        let vertex_only_state;
        let d = if d.null_ps {
            vertex_only_state = vertex_only(d);
            &vertex_only_state
        } else {
            d
        };
        let detail_before =
            (self.profile_sync && self.verbose).then(|| self.preparation_profile.stats());
        let mut prep = self.prep_mark();
        let mut mark = self.other_mark();
        self.native_textures.gpu_tiling = !self.cpu_tiling && self.batching;
        let started = self.phase_clock();
        let pending_limit = self.pending.len() >= 1024;
        if pending_limit
            || self
                .gpu
                .as_ref()
                .is_some_and(|g| !g.recording_budget_accepts(0))
        {
            self.note_resource_drain(
                if pending_limit {
                    "pending_limit"
                } else {
                    "recording_bytes"
                },
                0,
            );
            self.flush_draw("resource_budget", maps, backing, false)?;
        }
        if d.draw.count == 0 {
            return skip("skipped_empty_draw");
        }
        // Draws with extra stages take run_staged (execute_inner); its copy draws
        // have VS/PS only.
        debug_assert_eq!(d.stages_en.0, 0);
        if !draw_class(d) {
            return skip("skipped_draw_class");
        }
        // NUM_INSTANCES > 1 (S35 ln21): the host draws the same instance count
        // and the VS reads its instance VGPRs from the host instance index.
        let instance_step_rates = instance_step_rates(regs, d)?;
        if draw_vertex_count(d)? == 0 {
            // Incomplete primitive groups emit no raster work. In particular,
            // RECTLIST count=1/2 must never dispatch a zero-size export prepass.
            return skip("skipped_empty_draw");
        }
        validate_state_route(regs, d, self.gs_layered)?;
        if d.null_ps && d.targets.is_empty() && !db_output(d) {
            // Without any colour or DB output this is the same refusal as
            // below, reached without reading the VS either.
            return skip("skipped_no_output_contract");
        }
        if self.mode == GpuMode::Resident {
            // Boolean baseline checks and publication/CPU-byte merges are the
            // barrier's resolution path. They never supply prepared draw input.
            self.invalidate_cpu_residents(maps, backing.inner)?;
            backing.reset(self.pending_physical(maps)?, self.in_flight_physical());
        }
        // Host-side shader/IB/index fetches must also observe resident writes.
        // Discover code only from current bytes; faithful retains user-pointer windows;
        // dynamically addressed buffer feedback is handled by the shader hook.
        if self.needs_draw_host_read(maps, backing, ctx, d) {
            self.flush_draw("host_read_alias", maps, backing, false)?;
        }
        if self.verbose {
            let log_started = self.phase_clock();
            self.inventory(maps, backing, ctx, d);
            self.host.log_us += log_started.elapsed().as_micros() as u64;
        }
        self.prep_finish(prep, PrepPhase::State);
        prep = self.prep_mark();
        let mut programs = Vec::new();
        for shader in &d.shaders {
            let p = self
                .read_current_program(maps, backing, ctx, shader.addr, Kind::Shader)
                .map_err(|e| match e {
                    Fault::BadPacket { .. } => {
                        self.report_class(
                            format!(
                                "cfg ctx={ctx} stage={:?} va={:#x} {e}",
                                shader.stage, shader.addr
                            ),
                            format!(
                                "shader CFG refusal ctx={ctx} stage={:?} va={:#x} error={e}",
                                shader.stage, shader.addr
                            ),
                        );
                        DrawError::Skip("skipped_shader_cfg")
                    }
                    e => self.program_read_fault(&format!("{:?}", shader.stage), shader.addr, e),
                })?;
            if p.lds {
                return skip("skipped_lds_8f");
            }
            programs.push(p);
        }
        let mut prepared = Vec::new();
        for (shader, p) in d.shaders.iter().zip(&programs) {
            let mut subs = BTreeMap::new();
            for &target in &p.calls {
                let va = shader
                    .user_pointer(target as usize)
                    .ok_or(DrawError::Skip("skipped_fetch_target_not_user_pointer"))?;
                let sub = self
                    .read_current_program(maps, backing, ctx, va, Kind::Subroutine)
                    .map_err(|e| match e {
                        Fault::BadPacket { .. } => DrawError::Skip("skipped_fetch_shader_cfg"),
                        e => self.program_read_fault(
                            &format!("{:?} fetch subroutine", shader.stage),
                            va,
                            e,
                        ),
                    })?;
                subs.insert(va, sub);
            }
            for (code_va, q) in
                std::iter::once((shader.addr, p)).chain(subs.iter().map(|(&va, p)| (va, p)))
            {
                if shader.stage == Stage::Ps {
                    validate_rectangle_interp(d, q)?;
                }
                if let Err(reason) = q.validation {
                    self.report_exec_mask(ctx, shader.stage, code_va, q);
                    let error = DrawError::Skip(reason);
                    if let DrawError::Skip(reason) = &error {
                        if let Some((offset, instruction)) = q
                            .insts
                            .iter()
                            .find(|(_, i)| buffer_exec_refusal(i) == Some(*reason))
                        {
                            self.report_class(
                                format!("exec ctx={ctx} {:?} {code_va:#x} {offset} {reason}", shader.stage),
                                format!("shader EXEC refusal ctx={ctx} stage={:?} code_va={code_va:#x} offset_dw={offset} opcode={} reason={reason}; first EXEC site; the EXEC mask refusal line names the unproved instruction",shader.stage,instruction.name()),
                            );
                        }
                    }
                    return Err(error);
                }
            }
            // An image program's call contract has a callee side
            // (`textures::coverage_callee_refusal`); image-free callers keep
            // the buffer-only gate alone.
            // A buffer-only program admitted by the EXEC proof has the same
            // caller side, so its callees take the same callee side; a
            // violation keeps the program's buffer-only reason.
            if p.images || p.buffer_exec_proved.is_some() {
                for (&code_va, sub) in &subs {
                    if let Some(refusal) = &sub.callee_coverage_refusal {
                        let reason = p.buffer_exec_proved.unwrap_or(refusal.0.reason);
                        let refusal = &(
                            crate::textures::MaskRefusal {
                                reason,
                                ..refusal.0.clone()
                            },
                            refusal.1.clone(),
                        );
                        self.report_mask_refusal(ctx, shader.stage, code_va, sub, refusal);
                        return skip(reason);
                    }
                }
            }
            prepared.push(self.programs.prepare(p.clone(), subs));
        }
        let subroutines: Vec<_> = prepared.iter().map(|p| &p.subroutines).collect();
        // Multiple render targets run as one immediate, self-contained draw
        // (S35 MRT), and so do layered GS copy draws (S35, draw_gs.rs), which
        // need array attachments. Single-target draws pay only this check.
        let mrt = colour::is_mrt(d) || self.gs_layered;
        // The CMASK expansion before a draw (draw_colour_block.rs) resolves
        // targets with single-slice rules; a layered copy draw's multi-slice
        // views are never expanded there, so a fast-cleared layered target
        // would be read unexpanded. draw_gs::layer_limit refuses it by name
        // before any memory access; this repeats that refusal.
        if self.gs_layered
            && d
                .targets
                .iter()
                .any(|t| fields::cb_color0_info::FAST_CLEAR.is_set(t.info))
        {
            return skip("skipped_gs_layer_fast_clear");
        }
        for (shader, p) in d.shaders.iter().zip(&programs) {
            if shader.stage == Stage::Vs && d.io.ps_inputs() != 0 {
                // Branches are admitted when each parameter export runs
                // once on every path; the compiled VS checks per lane that
                // the lane is in EXEC there whenever the program writes EXEC
                // (S35 exports). Exports inside a selection still refuse.
                if p.conditional && !p.parameters_once {
                    return skip("skipped_conditional_parameter_exports");
                }
                for param in 0..d.io.vs_exports() {
                    if p.parameter_exports.get(&param).copied().unwrap_or(0) != 1 {
                        return skip("skipped_parameter_export_sequence");
                    }
                }
            }
            // Static admission requires only a reachable data export per
            // required target. Multiplicity, including EXEC-masked exports, is
            // checked per lane by the compiled shader where it can vary.
            // PS exports are compacted (mrtK is the K-th slot with an export
            // format): an attached slot needs its export, and no export may
            // address a slot past the formatted ones.
            let (required, beyond) = if shader.stage == Stage::Vs {
                (1u16, 0u16)
            } else if mrt {
                colour::mrt_export_requirement(d)
            } else {
                (1 << 1, 0)
            };
            for output in 0..9 {
                let missing = required & (1 << output) != 0 && p.output_exports[output] == 0;
                let stray = beyond & (1 << output) != 0 && p.output_exports[output] != 0;
                if !missing && !stray {
                    continue;
                }
                let target = if output == 0 {
                    "pos0".into()
                } else {
                    format!("mrt{}", output - 1)
                };
                let reason = if missing {
                    "no reachable static data export"
                } else {
                    "export past the formatted MRT slots"
                };
                self.report_class(
                    format!("exports ctx={ctx} {:?} {:#x} {:?} {output} {reason}", shader.stage, shader.addr, p.output_exports),
                    format!("graphics export sequence refusal ctx={ctx} stage={:?} va={:#x} target={target} static_exports(pos0,mrt0..7)={:?} reason={reason}", shader.stage, shader.addr, p.output_exports),
                );
                return skip("skipped_graphics_export_sequence");
            }
            if shader.stage == Stage::Ps && depth_export(d) {
                p.depth_export.map_err(DrawError::Skip)?;
            }
        }
        if d.targets.is_empty() && !db_output(d) {
            // Absence of attachments does not prove supported shaders or valid
            // memory accesses. Until full no-effect execution is implemented,
            // keep this an explicit refusal, including for otherwise valid code.
            return skip("skipped_no_output_contract");
        }
        self.finish_other(mark, 0);
        self.prep_finish(prep, PrepPhase::Program);
        prep = self.prep_mark();
        mark = self.other_mark();
        let t = d.targets.first();
        let depth_surface = resolve_depth(d)?;
        let htile_layout = htile::Layout::resolve(regs, d)?;
        let surface = first_target_surface(d, depth_surface.as_ref())?;
        // Array depth attachments are not modelled (draw_gs.rs refuses first).
        if self.gs_layered && depth_surface.is_some() {
            return skip("skipped_gs_layer_depth");
        }
        let mrt_targets = if mrt {
            self.mrt_targets(maps, ctx, d, depth_surface.as_ref(), htile_layout)?
        } else {
            Vec::new()
        };
        // A depth-only pass uses a private BGRA scratch image; it is not a
        // guest colour target and must not inherit CB's 128 MiB plane cap.
        if t.is_none()
            && u64::from(surface.levels[0].pitch) * u64::from(surface.levels[0].height) * 4
                > DEPTH_PLANE_BUDGET
        {
            return skip("skipped_depth_scratch_resource_budget");
        }
        let alias_prep = self.prep_mark();
        if self.mode == GpuMode::Resident
            && (self.resident.is_some()
                || self.depth_resident.is_some()
                || !self.residency.is_empty())
            && residency::attachment_loads_overlap(
                maps,
                ctx,
                t.map(|_| &surface),
                depth_surface.as_ref(),
                d,
                htile_layout,
            )
            .unwrap_or(true)
        {
            // A compatible colour restore must not hide its unpublished bytes
            // from a newly enabled aliased depth/stencil LOAD (or vice versa).
            // Publish before selecting either native version or texture source.
            // An unprovable alias also drains; ordinary admission/LOAD below
            // still decides whether this draw faults or is unsupported.
            self.flush_draw("attachment_overlap", maps, backing, false)?;
        }
        if let (Some(depth), Some(resident)) = (&depth_surface, &self.resident) {
            let read_base = u64::from(d.depth.target.unwrap().z_read_base) << 8;
            let mut aliases = maps.read_aliases(ctx, read_base, depth.bytes as usize)?;
            if stencil_used(d) {
                let stencil = resolve_stencil(d)?;
                aliases.extend(maps.read_aliases(
                    ctx,
                    u64::from(d.depth.target.unwrap().stencil_read_base) << 8,
                    stencil.bytes as usize,
                )?);
            }
            if let Some(h) = htile_layout {
                aliases.extend(maps.read_aliases(ctx, h.base, h.bytes)?);
            }
            if resident.dirty
                && aliases.iter().any(|&(a, b)| {
                    resident.aliases[..resident.colour_alias_count]
                        .iter()
                        .any(|&(lo, hi)| a < hi && lo < b)
                })
            {
                self.flush_draw("depth_colour_alias", maps, backing, false)?;
            }
        }
        self.prep_finish(alias_prep, PrepPhase::AttachmentAlias);
        // Compile first; unsupported instructions never allocate a device or change pixels.
        let mut shaders = Vec::new();
        let mut shader_shapes = Vec::new();
        let mut has_images = false;
        if self.gpu.is_none() && backing.shared_regions().is_some() {
            self.gpu = Some(self.create_gpu()?);
        }
        // Up to four parameters fit Vulkan's guaranteed minimum interface.
        // Keep small triangle draws on their existing preparation path.
        let mut stored_corners = false;
        if d.io.ps_inputs() > 4 || d.primitive_type == 17 || self.force_stored_corners {
            if self.gpu.is_none() {
                self.gpu = Some(self.create_gpu()?);
            }
            let (vs, ps) = self.gpu.as_ref().unwrap().graphics_interface_limits();
            stored_corners = match varying_route(d, vs, ps, self.force_stored_corners) {
                Ok(stored) => stored,
                Err(e) => {
                    if validate_varying_limits(&d.io, d.primitive_type == 17, vs, ps).is_err() {
                        let shader = d
                            .shaders
                            .iter()
                            .zip(&programs)
                            .find(|(s, _)| s.stage == Stage::Ps)
                            .map(|(s, p)| (s, &p.program));
                        let (detail, class) = varying_refusal_detail(ctx, d, shader, vs, ps);
                        self.report_class(class, detail);
                    }
                    return Err(e);
                }
            };
        }
        // Stored corners live in the prepass records, and the prepass has one
        // dispatch row per instance (Vulkan's guaranteed
        // maxComputeWorkGroupCount[1] is 65535). Beyond it there is no record
        // source for the PS.
        if stored_corners && d.draw.instances > 65535 {
            return skip("skipped_stored_corner_instances");
        }
        let mut native_bindings = [Vec::new(), Vec::new()];
        let mut vertex_prepass = None;
        let mut vertex_prepass_shape = None;
        for (shader, p) in d.shaders.iter().zip(&programs) {
            let launch = d.launch(shader.stage).map_err(|e| {
                self.report_class(
                    format!(
                        "launch ctx={ctx} stage={:?} va={:#x} {e:?}",
                        shader.stage, shader.addr
                    ),
                    format!(
                        "shader launch refusal ctx={ctx} stage={:?} va={:#x} error={e:?}",
                        shader.stage, shader.addr
                    ),
                );
                DrawError::Skip("skipped_shader_launch")
            })?;
            let texture_prep = self.prep_mark();
            let mut scalar_loads = p.scalar_load_proofs();
            let image_bindings = if p.images {
                has_images = true;
                // VS images (S35 ln21) take the PS route: the VS has its own
                // descriptor set (set 0, also visible to the export prepass).
                // Forms whose result depends on implicit derivatives need a
                // fragment quad and stay refused by the translator ("graphics
                // quads require fragment stage"). Discovery runs across the
                // fetch-shader call with the callee's scalar writes unknown.
                let calls = prepared[shaders.len()].image_call_clobbers;
                let aliases = backing.aliases(maps, ctx)?;
                let mut descriptor = None;
                crate::textures::discover_resident_plan_loads(
                    maps,
                    backing,
                    ctx,
                    shader,
                    &p.analysis,
                    calls,
                    &aliases,
                    self.mode == GpuMode::Resident
                        || (!self.separate_dependency_intervals && backing.gpu_publication()),
                    &mut |site, raw, sampler| {
                        let mut words = [0; 8];
                        words[..raw.len()].copy_from_slice(raw);
                        descriptor = Some((
                            site,
                            opgpu_drawstate::descriptor::ImageRsrc(words),
                            raw.len(),
                            sampler,
                        ));
                    },
                    scalar_loads.as_mut(),
                )
                .map_err(|e| {
                    match e {
                        crate::textures::Error::Memory(e) => DrawError::Fault(e),
                        crate::textures::Error::Resident => {
                            DrawError::Skip("retry_resident_feedback")
                        }
                        crate::textures::Error::Unresolved(why) => DrawError::Skip(why),
                        crate::textures::Error::Admission(e) => {
                            // The observer runs before resource/sampler admission,
                            // so even an invalid format retains its actual T#/S#.
                            if let Some((site, descriptor, words, sampler)) = descriptor {
                                self.refusal_summary
                                    .report(refusal_summary::image_signature(
                                        ctx,
                                        shader.stage,
                                        shader.addr,
                                        &e.to_string(),
                                        descriptor,
                                        words,
                                        site,
                                        sampler,
                                    ));
                            }
                            DrawError::Skip(e.reason())
                        }
                    }
                })?
            } else {
                Default::default()
            };
            self.prep_finish(texture_prep, PrepPhase::TextureDiscovery);
            if self.mode == GpuMode::Faithful
                && image_bindings.values().any(|b| {
                    b.resources.iter().any(|r| {
                        let range = r.surface().range();
                        self.needs_host_read(range.start, range.end - range.start)
                            || (r.descriptor().num_format() == 7
                                && self.sealed_overlap(
                                    maps,
                                    ctx,
                                    range.start,
                                    range.end - range.start,
                                ))
                    })
                })
            {
                return skip("retry_resident_feedback");
            }
            if image_bindings.values().any(|b| {
                b.resources.iter().any(|r| {
                    let range = r.surface().range();
                    r.descriptor().num_format() == 7
                        && self.sealed_overlap(maps, ctx, range.start, range.end - range.start)
                })
            }) {
                self.flush_draw_for_consumer(
                    "texture_float_admission",
                    "host_texture_validation",
                    maps,
                    backing,
                )?;
            }
            let active_sources = if self.mode == GpuMode::Resident && !image_bindings.is_empty() {
                match self.snapshot_texture_sources(maps, backing, ctx, &image_bindings)? {
                    Some(sources) => sources,
                    None => {
                        self.flush_draw_for_consumer(
                            "resident_texture_cpu_fallback",
                            "texture_admission_or_cpu_change",
                            maps,
                            backing,
                        )?;
                        self.invalidate_cpu_residents(maps, backing.inner)?;
                        backing.reset(self.pending_physical(maps)?, self.in_flight_physical());
                        Vec::new()
                    }
                }
            } else {
                Vec::new()
            };
            let texture_prep = self.prep_mark();
            // New native image operations need actual format/MinLod capabilities
            // before route planning, including on the device's first draw.
            if self.gpu.is_none() && p.insts.iter().any(|(_, i)| {
                i.name().starts_with("image_gather4") || (i.name().starts_with("image_sample")
                    && i.name().split('_').any(|p| matches!(p, "d" | "cd" | "cl")))
            }) {
                self.gpu = Some(self.create_gpu()?);
            }
            // Demoted snapshot entries share their pixels with Vulkan images.
            // An image the Vulkan cache evicted since the last check (also by
            // a within-submit trim) leaves its pixels with the entry alone:
            // bound them again before this draw adds more. Only while some
            // entry is demoted; one counter compare otherwise.
            if self.native_textures.has_demoted() {
                if let Some(gpu) = &self.gpu {
                    self.native_textures
                        .rebound(gpu.texture_stats().image_evictions);
                }
            }
            let float_validation = image_bindings
                .values()
                .any(|b| b.resources.iter().any(|r| r.descriptor().num_format() == 7));
            let _texture_host_scope = self
                .gpu
                .as_ref()
                .filter(|_| float_validation)
                .map(|g| g.host_read_scope("host_texture_validation"));
            let (native_routes, textures, native_reasons) = if self.texture_mode
                == crate::native_textures::TextureMode::Hybrid
                && !image_bindings.is_empty()
            {
                let gpu = self.gpu.as_ref();
                let mut sources = self.resident_texture_sources();
                sources.extend(active_sources);
                let residency = &self.residency;
                self.native_textures.plan_resident_with_reasons(
                    &image_bindings,
                    p,
                    maps,
                    backing,
                    ctx,
                    |f, l, w, h| gpu.is_none_or(|g| g.supports_texture(f, l, w, h)),
                    self.gpu
                        .as_ref()
                        .filter(|_| !self.disable_host_import && !self.cpu_tiling),
                    |r, format| {
                        gpu.and_then(|gpu| {
                            residency
                                .published_texture_data(maps, backing, ctx, r, format, gpu)
                                .or_else(|| {
                                    residency::texture_data(&sources, maps, ctx, r, format, gpu)
                                })
                        })
                    },
                )
            } else {
                let mut reasons = crate::shader::NativeReasons::new();
                for (&site, b) in &image_bindings {
                    for ri in 0..b.resources.len() {
                        for si in 0..b.samplers.len().max(1) {
                            reasons.insert(
                                (site, ri, si),
                                opgpu_gcn_spirv::image::NativeReason::TextureMode,
                            );
                        }
                    }
                }
                (Default::default(), Vec::new(), reasons)
            };
            // Native planning may turn a failed freshness read into a software
            // fallback. A publication request must still unwind preparation.
            backing.ensure_current()?;
            if self.mode == GpuMode::Faithful {
                for (&site, bindings) in &image_bindings {
                    for (ri, resource) in bindings.resources.iter().enumerate() {
                        let range = resource.surface().range();
                        if self.sealed_overlap(maps, ctx, range.start, range.end - range.start) {
                            for si in 0..bindings.samplers.len().max(1) {
                                if native_routes
                                    .get(&(site, ri, si))
                                    .and_then(|(slot, _)| textures.get(*slot as usize))
                                    .is_some_and(|b| {
                                        b.data.tiled.as_ref().is_none_or(|t| {
                                            t.imported.is_none() && t.retained.is_none()
                                        })
                                    })
                                {
                                    return skip("retry_resident_feedback");
                                }
                            }
                        }
                    }
                }
            }
            if self.mode == GpuMode::Resident {
                for (&site, bindings) in &image_bindings {
                    for (ri, resource) in bindings.resources.iter().enumerate() {
                        let range = resource.surface().range();
                        if self.needs_memory_read(maps, ctx, range.start, range.end - range.start) {
                            for si in 0..bindings.samplers.len().max(1) {
                                let retained = native_routes
                                    .get(&(site, ri, si))
                                    .and_then(|(slot, _)| textures.get(*slot as usize))
                                    .and_then(|b| b.data.tiled.as_ref())
                                    .is_some_and(|t| t.retained.is_some());
                                if !retained {
                                    return skip("retry_resident_feedback");
                                }
                            }
                        }
                    }
                }
            }
            {
                for source in textures.iter().filter_map(|b| {
                    b.data
                        .tiled
                        .as_ref()
                        .and_then(|t| t.retained)
                        .map(|(s, _)| s)
                }) {
                    self.gpu
                        .as_ref()
                        .unwrap()
                        .pin_surface(source)
                        .map_err(gpu_fault)?;
                    self.planning_sources.push(source);
                }
                self.resident_stats.hits += textures
                    .iter()
                    .filter(|b| b.data.tiled.as_ref().is_some_and(|t| t.retained.is_some()))
                    .count() as u64;
            }
            self.prep_finish(texture_prep, PrepPhase::TextureLookup);
            let translation_prep = self.prep_mark();
            native_bindings[shaders.len()] = textures;
            let mut abi = shader_abi(shader.clone(), launch, d);
            if let (Stage::Vs, Some(rates)) = (shader.stage, instance_step_rates) {
                abi = abi.with_instancing(rates);
            }
            let mut abi = abi
                .with_stored_corners(stored_corners)
                .with_layer(self.gs_layered)
                .with_images(image_bindings)
                .with_native_images(native_routes)
                .with_native_reasons(native_reasons)
                .with_shader_resource_min_lod(
                    self.gpu
                        .as_ref()
                        .is_some_and(|gpu| gpu.supports_shader_resource_min_lod()),
                );
            if let Some(mut loads) = scalar_loads {
                // Key only the proofs a per-lane SCC branch may consult.
                loads.retain(|o| p.scc_loads.contains(o));
                abi = abi.with_scalar_loads(loads);
            }
            // Small draws retain the direct wrapper: its extra guest executions
            // cost less than allocating and dispatching an export buffer. Bound
            // exports and indices to the per-draw geometry budget. Its maximum
            // count also fits Vulkan's minimum compute dispatch limits.
            // The prepass dispatches one row per instance: stay within Vulkan's
            // guaranteed maxComputeWorkGroupCount[1] (65535); beyond it the
            // direct wrapper runs the same instances.
            let cache_vertex = shader.stage == Stage::Vs
                && (d.io.ps_inputs() != 0 || d.primitive_type == 17)
                && (u64::from(d.draw.count) * u64::from(d.draw.instances) >= 4096
                    || self.force_vertex_prepass
                    || d.primitive_type == 17
                    || stored_corners)
                && d.draw.instances <= 65535;
            // A layered copy draw writes Layer from the direct VS only.
            if self.gs_layered && shader.stage == Stage::Vs && (cache_vertex || stored_corners) {
                return skip("skipped_gs_layer_vertex_route");
            }
            if cache_vertex {
                abi = abi.with_vertex_mode(crate::shader::VertexMode::Cached);
            }
            let words = self
                .translations
                .compile_profiled(
                    &prepared[shaders.len()],
                    &mut abi,
                    &self.preparation_profile,
                )
                .map_err(|e| {
                    let n = self.shader_refusals.entry(e.reason()).or_default();
                    *n += 1;
                    let class = format!(
                        "compiler ctx={ctx} stage={:?} va={:#x} {e}",
                        shader.stage, shader.addr
                    );
                    // Only the first report of a class reads the instruction bytes.
                    let insn = if self.reported.contains(&class) {
                        String::new()
                    } else {
                        refused_instruction(
                            maps,
                            backing,
                            ctx,
                            shader.addr,
                            &prepared[shaders.len()].main,
                            &e,
                            &|o| opgpu_gcn_spirv::HostAbi::scalar_load_mapped(&abi, o),
                        )
                    };
                    self.report_class(
                        class,
                        format!(
                            "shader compile refusal ctx={ctx} stage={:?} va={:#x} error={e}{insn}",
                            shader.stage, shader.addr
                        ),
                    );
                    DrawError::Skip("skipped_shader_compile")
                })?;
            if cache_vertex {
                let stride = abi.vertex_record_bytes();
                prepass_budget(d, stride, stored_corners)?;
                shader_shapes.push(abi.shape);
                abi = abi.with_vertex_mode(crate::shader::VertexMode::Precompute);
                let compute = self
                    .translations
                    .compile_profiled(
                        &prepared[shaders.len()],
                        &mut abi,
                        &self.preparation_profile,
                    )
                    .map_err(|e| {
                        *self.shader_refusals.entry(e.reason()).or_default() += 1;
                        self.report_class(
                            format!("vertex prepass {e}"),
                            format!("vertex prepass compile refusal: {e}"),
                        );
                        DrawError::Skip("skipped_shader_compile")
                    })?;
                vertex_prepass_shape = Some(abi.shape);
                vertex_prepass = Some((compute, stride));
                self.stored_corner_draws += u64::from(stored_corners);
            } else {
                shader_shapes.push(abi.shape);
            }
            if self.runtime_parameters.len() == shaders.len() {
                self.runtime_parameters.push(Vec::new());
                self.parameter_tables.push(std::sync::Arc::from([]));
            }
            abi.runtime_words_into(&mut self.runtime_parameters[shaders.len()]);
            shaders.push(words);
            self.prep_finish(translation_prep, PrepPhase::Translation);
        }
        self.runtime_parameters.truncate(shaders.len());
        self.parameter_tables.truncate(shaders.len());
        if d.null_ps {
            // The fragment stage of a null PS: no guest program, so no
            // runtime parameters, user data or textures (index 1 stays empty).
            let clear = z_clear(d).then_some(d.depth.depth_clear.to_bits());
            let words = self
                .null_fragments
                .entry(clear)
                .or_insert_with(|| crate::shader::null_fragment(clear).into())
                .clone();
            shader_shapes.push(opgpu_gcn_spirv::shape::ShaderShape {
                spirv: opgpu_gcn_spirv::shape::SpirvShape::from_words(&words)
                    .expect("the null fragment builder produces a valid module"),
                ..Default::default()
            });
            shaders.push(words);
        }
        let htile_fallback = if htile_layout.is_some() && self.batching {
            htile::defer_fallback(
                self.immediate_htile,
                self.cpu_tiling || self.cpu_depth_stencil_tiling,
                maps,
                ctx,
                d,
                depth_surface.as_ref().unwrap(),
                &surface,
            )?
        } else {
            None
        };
        if let Some(reason) = htile_fallback {
            *self.htile_fallbacks.entry(reason).or_default() += 1;
            self.flush_draw("htile_immediate_fallback", maps, backing, false)?;
        }
        let defer = self.batching && htile_fallback.is_none() && !mrt;
        // Admit the next interval before creating its LOAD snapshots or native
        // versions. An individually oversized target may run alone, but cannot
        // accumulate with earlier intervals below a pixels-only budget.
        let new_colour = self.resident.as_ref().is_none_or(|r| {
            !r.reusable(
                ctx,
                &surface,
                t.map_or(1, |t| t.comp_swap()),
                t.is_some(),
                defer,
            )
        });
        // Colour targets hold their CB element per texel; depth-only scratch is BGRA8.
        let texel = if t.is_some() {
            surface.format.element.bytes as usize
        } else {
            4
        };
        let mut allocation = if new_colour {
            opgpu_vulkan::Vk::attachment_recording_bytes(
                surface.bytes as usize,
                surface.levels[0].pitch as usize * surface.levels[0].height as usize * texel,
            )
        } else {
            0
        };
        if let Some(depth) = depth_surface.as_ref().filter(|depth| {
            self.depth_resident.as_ref().is_none_or(|old| {
                old.ctx != ctx
                    || old.frame.surface != **depth
                    || old.frame.width != surface.levels[0].pitch
                    || old.frame.height != surface.levels[0].height
            })
        }) {
            let stencil = if stencil_used(d) {
                resolve_stencil(d)?.bytes as usize
            } else {
                0
            };
            allocation = allocation.saturating_add(opgpu_vulkan::Vk::attachment_recording_bytes(
                depth.bytes as usize + stencil + htile_layout.map_or(0, |h| h.bytes),
                surface.levels[0].pitch as usize
                    * surface.levels[0].height as usize
                    * depth_format(d).bytes(),
            ));
        }
        if (!self.intervals.is_empty() || !self.pending.is_empty())
            && self
                .gpu
                .as_ref()
                .is_some_and(|g| !g.recording_budget_accepts(allocation))
        {
            self.note_resource_drain("attachment_admission", allocation);
            self.flush_draw("resource_budget", maps, backing, false)?;
            return skip("retry_preparation");
        }
        if !defer
            || self.mode == GpuMode::Resident && (self.cpu_tiling || self.cpu_depth_stencil_tiling)
        {
            // An MRT draw reads every target from guest memory: publish and
            // materialise all retained attachments first (not a lazy boundary).
            let reason = if mrt {
                "multiple_colour_targets"
            } else {
                "immediate_or_cpu_tiling"
            };
            self.flush_draw(reason, maps, backing, false)?;
        }
        if self.verbose && self.reported_maps.len() < 128 {
            let log_started = self.phase_clock();
            for m in maps.entries(ctx)?.iter() {
                if m.va % 16384 != 0 || m.size % 16384 != 0 {
                    self.report_map(format!("shader mirror subpage ctx={ctx}{}", map_detail(m)));
                }
            }
            self.host.log_us += log_started.elapsed().as_micros() as u64;
        }
        // Immediate HTILE draws leave a committed image resident, but their
        // LOAD has already executed outside the command batch. A following
        // deferred draw must publish/reload it even if CB is unchanged: batch
        // execution and valid-prefix recovery both require their own LOAD.
        // Scratch and guest colour also have different publication contracts.
        if self.resident.as_ref().is_some_and(|old| {
            !old.reusable(
                ctx,
                &surface,
                t.map_or(1, |t| t.comp_swap()),
                t.is_some(),
                defer,
            )
        }) {
            // A depth-only pass followed by the same read-only depth plane
            // has no guest completion between the draws. Retain its validated
            // linear result until the next actual publication/alias boundary.
            // Never carry it through another depth write, layout, or context.
            let colour_aliases = maps.read_aliases(ctx, surface.base, surface.bytes as usize)?;
            let hold_depth = t.is_some()
                && !self.eager_depth_publication
                && defer
                && !z_write(d)
                && self
                    .resident
                    .as_ref()
                    .is_some_and(|r| !r.colour && r.ctx == ctx)
                && self.depth_resident.as_ref().is_some_and(|old| {
                    old.dirty
                        && old.frame.stencil.is_none()
                        && old.frame.surface.format.data_format == 1
                        && !colour_aliases
                            .iter()
                            .any(|&(a, b)| old.aliases.iter().any(|&(lo, hi)| a < hi && lo < b))
                        && old.ctx == ctx
                        && depth_surface.as_ref() == Some(&old.frame.surface)
                        && d.depth
                            .target
                            .is_some_and(|t| u64::from(t.z_read_base) << 8 == old.read_base)
                        && old.read_base == old.frame.surface.base
                        && surface.levels[0].pitch <= old.frame.width
                        && surface.levels[0].height <= old.frame.height
                });
            self.flush_draw("attachment_switch", maps, backing, hold_depth)?;
        }
        if self.preparation_epoch.invalidated(preparation_epoch) {
            return skip("retry_preparation");
        }
        if self.mode == GpuMode::Resident && defer {
            self.restore_colour(
                maps,
                backing.inner,
                ctx,
                &surface,
                t.map_or(1, |t| t.comp_swap()),
                t.is_some(),
            )?;
            backing.reset(self.pending_physical(maps)?, self.in_flight_physical());
        }
        let colour_check = self.prep_mark();
        if let Some(old) = &self.resident {
            if old.colour
                && (old.imported.is_none() || self.mode == GpuMode::Resident)
                && (backing.revision().is_none() || backing.revision() != old.revision)
            {
                let versions =
                    target_versions(maps, backing, ctx, surface.base, old.baseline.len())?;
                if versions.iter().any(Option::is_none) || versions != old.versions {
                    let refresh_started = self.phase_clock();
                    let changed =
                        !backing.baseline_unchanged(maps, ctx, surface.base, &old.baseline)?;
                    let elapsed = refresh_started.elapsed().as_micros() as u64;
                    self.host.refresh_us += elapsed;
                    self.host.target_check_us += elapsed;
                    if changed {
                        self.flush_draw("cpu_colour_change", maps, backing, false)?;
                    }
                }
            }
        }
        self.prep_finish(colour_check, PrepPhase::AttachmentColourCheck);
        let depth_check = self.prep_mark();
        if defer {
            if let Some(depth) = &depth_surface {
                let read_base = u64::from(d.depth.target.unwrap().z_read_base) << 8;
                let level = &surface.levels[0];
                if self.mode == GpuMode::Resident {
                    self.restore_depth(
                        maps,
                        backing.inner,
                        ctx,
                        d,
                        depth,
                        htile_layout,
                        level.pitch,
                        level.height,
                    )?;
                    backing.reset(self.pending_physical(maps)?, self.in_flight_physical());
                }
                if let Some(old) = &self.depth_resident {
                    let changed_layout = old.ctx != ctx
                        || old.read_base != read_base
                        || old.frame.surface != *depth
                        || old.frame.width != level.pitch
                        || old.frame.height != level.height
                        || match &old.frame.htile {
                            Some(h) => !h.reusable(htile_layout),
                            None => htile_layout.is_some(),
                        }
                        || old
                            .frame
                            .stencil
                            .as_ref()
                            .map(|s| (s.surface.clone(), s.read_base))
                            != if stencil_used(d) {
                                Some((
                                    resolve_stencil(d)?,
                                    u64::from(d.depth.target.unwrap().stencil_read_base) << 8,
                                ))
                            } else {
                                None
                            };
                    let versions_mark = self.prep_mark();
                    let versions = if changed_layout {
                        Vec::new()
                    } else {
                        target_versions(maps, backing, ctx, read_base, depth.bytes as usize)?
                    };
                    self.prep_finish(versions_mark, PrepPhase::AttachmentDepthVersions);
                    let mut changed = changed_layout;
                    // Imported LOADs own their ordered GPU baseline, including
                    // independent Z/S planes. Faithful mode reuses that owner;
                    // it has no CPU snapshot to compare. Native retention keeps
                    // comparison-only snapshots to detect external CPU writes.
                    let compare_cpu_planes = old.frame.attachment.is_none()
                        && (self.mode == GpuMode::Resident
                            || (old.frame.source.is_none() && old.frame.plane_sources.is_empty()));
                    if !changed_layout
                        && compare_cpu_planes
                        && (backing.revision().is_none() || backing.revision() != old.revision)
                        && (versions.iter().any(Option::is_none) || versions != old.versions)
                    {
                        let refresh_started = self.phase_clock();
                        changed =
                            !backing.baseline_unchanged(maps, ctx, read_base, &old.frame.tiled)?;
                        let elapsed = refresh_started.elapsed().as_micros() as u64;
                        self.host.refresh_us += elapsed;
                        self.host.target_check_us += elapsed;
                    }
                    if !changed && compare_cpu_planes {
                        if let Some(stencil) = &old.frame.stencil {
                            let stencil_check = self.prep_mark();
                            let started = self.phase_clock();
                            changed = !backing.baseline_unchanged(
                                maps,
                                ctx,
                                stencil.read_base,
                                &stencil.tiled,
                            )?;
                            self.host.stencil_read_us += started.elapsed().as_micros() as u64;
                            self.prep_finish(stencil_check, PrepPhase::AttachmentStencilCheck);
                        }
                    }
                    if !changed && old.frame.attachment.is_none() {
                        if old.frame.htile.is_some() {
                            let started = self.phase_clock();
                            changed =
                                !residency::active_depth_metadata_unchanged(maps, backing, old)?;
                            let elapsed = started.elapsed().as_micros() as u64;
                            self.host.refresh_us += elapsed;
                            self.host.target_check_us += elapsed;
                        }
                    }
                    if changed {
                        self.flush_draw("depth_switch_or_cpu_change", maps, backing, false)?;
                        if self.mode == GpuMode::Resident {
                            self.restore_depth(
                                maps,
                                backing.inner,
                                ctx,
                                d,
                                depth,
                                htile_layout,
                                level.pitch,
                                level.height,
                            )?;
                            backing.reset(self.pending_physical(maps)?, self.in_flight_physical());
                        }
                    }
                }
                if self.preparation_epoch.invalidated(preparation_epoch) {
                    return skip("retry_preparation");
                }
                let htile_restore_miss = self.restore_planned_depth(
                    maps,
                    backing,
                    ctx,
                    d,
                    depth,
                    htile_layout,
                    level.pitch,
                    level.height,
                )?;
                let depth_permission = self.prep_mark();
                if z_write(d) {
                    maps.check_write(backing, ctx, depth.base, depth.bytes as usize)?;
                }
                if stencil_writes(d) {
                    let stencil = resolve_stencil(d)?;
                    maps.check_write(backing, ctx, stencil.base, stencil.bytes as usize)?;
                }
                self.prep_finish(depth_permission, PrepPhase::AttachmentDepthPermission);
                if let Some(h) = htile_layout.filter(|_| z_test(d) && z_write(d)) {
                    maps.check_write(backing, ctx, h.base, h.bytes)?;
                }
                if self.depth_resident.is_none() {
                    // Only a new host metadata interpretation needs completion.
                    // A compatible native restore already owns its expanded state.
                    if htile_layout.is_some_and(|h| {
                        self.htile_metadata_requires_completion(maps, ctx, h.base, h.bytes as u64)
                    }) {
                        let reason = htile_restore_miss.unwrap_or("no_native_attachment");
                        *self
                            .resident_stats
                            .htile_join_fallbacks
                            .entry(reason)
                            .or_default() += 1;
                        if self.profile_sync {
                            let h = htile_layout.unwrap();
                            let z_spans = maps
                                .read_segments(ctx, read_base, depth.bytes as usize)
                                .ok();
                            let htile_spans = maps.read_segments(ctx, h.base, h.bytes).ok();
                            let keys = self.depth_key_diagnostic(
                                maps,
                                ctx,
                                d,
                                depth,
                                htile_layout,
                                level.pitch,
                                level.height,
                            );
                            eprintln!("opgpu: phase=htile_join_fallback reason={reason} ctx={ctx} z_read_base={read_base:#x} z_write_base={:#x} stencil_read_base={:#x} htile_base={:#x} htile_bytes={} width={} height={} z_bytes={} format={:?} z_spans={z_spans:?} htile_spans={htile_spans:?} {keys}", depth.base, u64::from(d.depth.target.unwrap().stencil_read_base) << 8, h.base, h.bytes, level.pitch, level.height, depth.bytes, depth_format(d));
                        }
                        self.flush_draw_for_consumer(
                            "htile_metadata_read",
                            "host_decoded_metadata",
                            maps,
                            backing,
                        )?;
                    }
                    let depth_load = self.prep_mark();
                    // Anchor before metadata interpretation; seal/restore revalidate
                    // this epoch without claiming pending RAM is already current.
                    let input_epoch = Self::depth_input_epoch(
                        maps,
                        backing,
                        ctx,
                        d,
                        depth,
                        htile_layout,
                        level.pitch,
                        level.height,
                    );
                    let mut frame = if let Some((old, pixels)) = &self.held_depth {
                        // The previous GPU result is authoritative for this
                        // read-only depth attachment. Keep the tiled baseline
                        // for CPU-change detection; preserve the full original
                        // extent for eventual guest publication, including its
                        // rows/columns outside this draw's cropped viewport.
                        maps.read_segments(ctx, read_base, old.frame.surface.bytes as usize)?
                            .into_iter()
                            .try_for_each(|(id, off, len)| {
                                backing
                                    .check(id, off, len, false)
                                    .map_err(|e| Fault::address(read_base, len as u64, e))
                            })?;
                        let width = level.pitch;
                        let height = level.height;
                        let cropped = if old.frame.gpu_tiled {
                            pixels.clone()
                        } else {
                            let mut cropped = vec![0; width as usize * height as usize * 2];
                            for y in 0..height as usize {
                                let src = y * old.frame.width as usize * 2;
                                let dst = y * width as usize * 2;
                                cropped[dst..dst + width as usize * 2]
                                    .copy_from_slice(&pixels[src..src + width as usize * 2]);
                            }
                            cropped
                        };
                        DepthFrame {
                            attachment: None,
                            htile: None,
                            stencil: None,
                            write_depth: false,
                            write_stencil: false,
                            source: old.frame.result.map(opgpu_vulkan::SurfaceSource::Retained),
                            plane_sources: Vec::new(),
                            result: None,
                            gpu_tiled: old.frame.gpu_tiled,
                            surface: depth.clone(),
                            tiled: old.frame.tiled.clone(),
                            pixels: cropped,
                            width,
                            height,
                        }
                    } else {
                        DepthFrame::load(
                            maps,
                            backing,
                            ctx,
                            d,
                            depth.clone(),
                            htile_layout,
                            level.pitch,
                            level.height,
                            &mut self.host,
                            !self.cpu_tiling
                                && defer
                                && (!self.cpu_depth_stencil_tiling
                                    || depth_format(d) == opgpu_vulkan::DepthFormat::D16),
                            self.gpu
                                .as_ref()
                                .filter(|_| !self.disable_host_import && !self.cpu_tiling),
                        )?
                    };
                    // Native retention compares external CPU writes against
                    // RAM at admission. These snapshots are comparison-only;
                    // imported pixel input and recovery baselines are captured
                    // by the ordered GPU LOAD. A restored version keeps its
                    // original comparison baseline instead of reading pending Z/S.
                    if self.mode == GpuMode::Resident && frame.tiled.is_empty() {
                        frame.tiled.resize(depth.bytes as usize, 0);
                        maps.read(backing, ctx, read_base, &mut frame.tiled)?;
                        if let Some(s) = &mut frame.stencil {
                            s.tiled.resize(s.surface.bytes as usize, 0);
                            let started = self.phase_clock();
                            maps.read(backing, ctx, s.read_base, &mut s.tiled)?;
                            self.host.stencil_read_us += started.elapsed().as_micros() as u64;
                        }
                    }
                    if let Some(h) = &frame.htile {
                        frame.pixels.extend_from_slice(&h.baseline);
                    }
                    let versions =
                        target_versions(maps, backing, ctx, read_base, depth.bytes as usize)?;
                    let mut aliases = maps.read_aliases(ctx, read_base, depth.bytes as usize)?;
                    if let Some(stencil) = &frame.stencil {
                        aliases.extend(maps.read_aliases(
                            ctx,
                            stencil.read_base,
                            stencil.surface.bytes as usize,
                        )?);
                    }
                    if let Some(h) = &frame.htile {
                        aliases.extend(maps.read_aliases(ctx, h.layout.base, h.layout.bytes)?);
                    }
                    self.depth_resident = Some(ResidentDepth {
                        input_epoch,
                        htile_provenance: None,
                        frame,
                        ctx,
                        read_base,
                        versions,
                        revision: backing.revision(),
                        aliases,
                        dirty: false,
                    });
                    self.prep_finish(depth_load, PrepPhase::AttachmentDepthLoad);
                }
            }
        }
        self.prep_finish(depth_check, PrepPhase::AttachmentDepthCheck);
        if self.preparation_epoch.invalidated(preparation_epoch) {
            return skip("retry_preparation");
        }
        if self.mode == GpuMode::Resident && defer {
            self.restore_colour(
                maps,
                backing.inner,
                ctx,
                &surface,
                t.map_or(1, |t| t.comp_swap()),
                t.is_some(),
            )?;
            backing.reset(self.pending_physical(maps)?, self.in_flight_physical());
        }
        self.finish_other(mark, 1);
        self.prep_finish(prep, PrepPhase::Attachment);
        prep = self.prep_mark();
        mark = self.other_mark();
        let translated = self.phase_clock();
        let geometry_prep = self.prep_mark();
        let geometry = match &self.gs_geometry {
            Some(copy) => copy.clone(),
            None => self
                .geometry
                .prepare(maps, backing, ctx, d, &self.preparation_profile)?,
        };
        let vertices = &geometry.vertices;
        self.prep_finish(geometry_prep, PrepPhase::VertexGeometry);
        let alias_prep = self.prep_mark();
        let aliases = backing.aliases(maps, ctx)?;
        self.prep_finish(alias_prep, PrepPhase::VertexAliases);
        let read_prep = self.prep_mark();
        let buffer_started = self.phase_clock();
        let host_aliases = self.pending_aliases(maps, ctx);
        let (reads, discoveries, attachment_bytes) = read_set_impl(
            maps,
            backing,
            ctx,
            d,
            &programs.iter().map(|p| &p.program).collect::<Vec<_>>(),
            &subroutines,
            &host_aliases,
            Some(&prepared),
        )?;
        self.read_set_bytes += reads.ranges.iter().map(|(lo, hi)| hi - lo).sum::<u64>();
        self.read_set_attachment_bytes += attachment_bytes;
        self.buffer_stats.host_us += buffer_started.elapsed().as_micros() as u64;
        if reads.wide_reasons.is_empty() {
            self.mirror_stats.bounded_draws += 1;
        } else {
            self.mirror_stats.wide_draws += 1;
            for &why in &reads.wide_reasons {
                *self.mirror_wide_reasons.entry(why).or_default() += 1;
            }
        }
        self.prep_finish(read_prep, PrepPhase::ReadSet);
        if self.gpu.is_none() {
            self.gpu = Some(self.create_gpu()?);
        }
        let import_gpu = self
            .gpu
            .as_ref()
            .filter(|_| !self.cpu_tiling && !self.disable_host_import);
        let parameters_bytes: usize = self.runtime_parameters.iter().map(|v| v.len() * 4).sum();
        let feedback_prep = self.prep_mark();
        let feedback = self.feedback_cache.get(&aliases, &self.preparation_profile);
        self.prep_finish(feedback_prep, PrepPhase::VertexFeedback);
        let launch_bytes = launch_prefix_bytes(defer)
            + ((vertices.len() * 4).next_multiple_of(8) + parameters_bytes).next_multiple_of(8)
            + feedback.bytes.len();
        let refresh_started = self.phase_clock();
        // Check launch capacity before touching the coherent mirror cache.
        crate::mirror::heap_size(0, launch_bytes, defer)?;
        let certifications_before =
            self.mirror_stats.certification_hits + self.mirror_stats.certification_misses;
        // Import certification covers layout/residency only. CPU snapshots
        // still go through DrawBacking; copied sealed dependencies below still
        // complete and retry preparation before recording this draw.
        let mirror_prep = self.prep_mark();
        let construction = self.refresh_mirror(maps, &backing.mirror(), ctx, reads.bounded());
        self.prep_finish(mirror_prep, PrepPhase::VertexMirror);
        if self.mirror_stats.certification_hits + self.mirror_stats.certification_misses
            != certifications_before
        {
            self.mirror_normalized_ranges_per_draw
                .push(self.mirror_stats.last_normalized_ranges);
        }
        let mut changed = match construction {
            Ok(changed) => changed,
            Err(error) => {
                if matches!(error, DrawError::Skip("skipped_shader_mirror_budget")) {
                    self.report_mirror_budget(maps, backing, ctx, &reads, launch_bytes);
                }
                return Err(error);
            }
        };
        let dependency_prep = self.prep_mark();
        let pending_reads = self.sealed_read_dependencies(maps, ctx, reads.bounded());
        self.prep_finish(dependency_prep, PrepPhase::VertexDependencies);
        let coverage_prep = self.prep_mark();
        let copied_dependency = !pending_reads.is_empty()
            && self
                .mirrors
                .entry(ctx)
                .as_ref()
                .is_some_and(|m| !m.imports_cover(&pending_reads));
        self.prep_finish(coverage_prep, PrepPhase::VertexCoverage);
        if copied_dependency {
            self.flush_draw_for_consumer(
                "copied_mirror_payload",
                "host_copied_shader_payload",
                maps,
                backing,
            )?;
            return skip("retry_preparation");
        }
        // Admission has succeeded. Use the host cache's exact LRU decision;
        // failed admission never evicts another context's device owner.
        let retained = self.mirrors.contexts();
        self.uploaded.retain(|id, _| retained.contains(id));
        self.heap_stats.evictions += self.gpu.as_ref().unwrap().retain_context_heaps(&retained);
        let mut mirror = self.mirrors.entry(ctx).take().unwrap();
        let elapsed = refresh_started.elapsed().as_micros() as u64;
        self.host.refresh_us += elapsed;
        self.host.mirror_refresh_us += elapsed;
        let fault_offset = mirror.bytes.len() - 16384;
        let indices_offset = fault_offset + launch_prefix_bytes(defer);
        let parameters_offset = (indices_offset + vertices.len() * 4).next_multiple_of(8);
        let feedback_offset = (parameters_offset + parameters_bytes).next_multiple_of(8);

        let heap_extent = feedback_offset + feedback.bytes.len();
        self.mirror_stats.metadata_bytes = mirror.metadata_bytes as u64;
        self.mirror_stats.copied_payload_bytes = mirror.copied_bytes as u64;
        self.mirror_stats.launch_bytes = (heap_extent - fault_offset) as u64;
        self.finish_other(mark, 2);
        self.prep_finish(prep, PrepPhase::Vertex);
        prep = self.prep_mark();
        mark = self.other_mark();
        let capabilities = self.prep_mark();
        let mirrored = self.phase_clock();
        // A target change has already drained and published the old resident.
        // Allocate/LOAD its replacement before staging this draw's heap writes;
        // those writes must never be mistaken for users of the retired image.
        let cold_device = self.gpu.is_none();
        if self.gpu.is_none() {
            self.gpu = Some(self.create_gpu()?);
        }
        let gpu = self.gpu.as_ref().unwrap();
        if native_bindings
            .iter()
            .flatten()
            .any(|b| !gpu.supports_anisotropy(b.sampler.max_anisotropy))
        {
            return skip("skipped_sampler_anisotropy_device");
        }
        attachment_capabilities(gpu, d, mrt.then_some(&mrt_targets[..]), self.gs_layered)?;
        if self.disable_host_import {
            gpu.record_host_import_fallback("disabled", 0);
        } else if self.cpu_tiling {
            gpu.record_host_import_fallback("cpu_tiling_control", 0);
        }
        if native_bindings.iter().flatten().any(|b| {
            // Exercise the cold-device recursive fallback independently of the
            // test host's optional sampled-image format capabilities.
            #[cfg(test)]
            if self.force_native_texture_fallback {
                return true;
            }
            !gpu.supports_texture(
                b.data.format,
                b.sampler.linear || b.sampler.mag_linear,
                b.data.width,
                b.data.height,
            )
        }) {
            *self
                .native_textures
                .stats
                .fallbacks
                .entry("native_device_format")
                .or_default() += 1;
            let mode = std::mem::replace(
                &mut self.texture_mode,
                crate::native_textures::TextureMode::Software,
            );
            // The recursive fallback refreshes the same host mirror and cannot
            // inherit this attempt's local upload ranges.
            self.abandon_mirror_upload(ctx);
            let result = self.run_inner(maps, backing, ctx, regs, d, preparation_epoch);
            self.texture_mode = mode;
            return result;
        }
        gpu.set_deferred(defer);
        if has_images && !gpu.fragment_quads {
            return skip("skipped_images_fragment_quads_unavailable");
        }
        self.prep_finish(capabilities, PrepPhase::DeviceCapabilities);
        if self.preparation_epoch.invalidated(preparation_epoch) {
            return skip("retry_preparation");
        }
        if defer && self.mode == GpuMode::Faithful {
            self.restore_published_colour(maps, backing, ctx, &surface, t.map(|t| t.comp_swap()))?;
        }
        let device_load = self.prep_mark();
        let mut mrt_loads = Vec::with_capacity(mrt_targets.len());
        if mrt {
            debug_assert!(self.resident.is_none(), "MRT flush keeps no resident");
            for target in &mrt_targets {
                mrt_loads.push(self.mrt_load(maps, backing, ctx, target)?);
            }
        }
        let gpu = self.gpu.as_ref().unwrap();
        let level = &surface.levels[0];
        let (width, height) = if mrt {
            mrt_extent(&mrt_targets)
        } else {
            (level.pitch, level.height)
        };
        // MRT targets are loaded above, outside the device borrow.
        if let Some(t) = t.filter(|_| !mrt) {
            if self.resident.is_none() {
                let size = surface.bytes as usize;
                maps.check_write(backing, ctx, surface.base, size)?;
                // Imported LOADs execute after sealed publications on the GPU
                // queue. Only the CPU fallback below needs the read barrier.
                let gpu_tiled = !self.cpu_tiling && defer;
                let imported = if gpu_tiled && !self.disable_host_import && size.is_multiple_of(4) {
                    let read = import_range(maps, backing, gpu, ctx, surface.base, size, false)?;
                    let write = import_range(maps, backing, gpu, ctx, surface.base, size, true)?;
                    if read.is_some() && write.is_some() && read != write {
                        gpu.record_host_import_fallback("read_write_import_mismatch", size);
                    }
                    read.filter(|r| Some(*r) == write)
                } else {
                    None
                };
                if gpu_tiled && !self.disable_host_import && !size.is_multiple_of(4) {
                    gpu.record_host_import_fallback("attachment_extent_alignment", size);
                }
                let mut tiled = vec![
                    0;
                    if imported.is_some() && self.mode == GpuMode::Faithful {
                        0
                    } else {
                        size
                    }
                ];
                if !tiled.is_empty() {
                    let refresh_started = self.phase_clock();
                    maps.read(backing, ctx, surface.base, &mut tiled)?;
                    let elapsed = refresh_started.elapsed().as_micros() as u64;
                    self.host.refresh_us += elapsed;
                    self.host.target_load_read_us += elapsed;
                }
                let storage = colour::target_storage(t).ok_or(DrawError::Skip(
                    colour::storage_refusal(t.format(), t.number_type()),
                ))?;
                let pixels = if gpu_tiled {
                    let mut plan = opgpu_vulkan::TransferPlan::new(level.layout, width, height, 1)
                        .map_err(gpu_fault)?;
                    colour::plan_colour(&mut plan, &surface, t.comp_swap()).map_err(gpu_fault)?;
                    plan.source = imported.map(opgpu_vulkan::SurfaceSource::Imported);
                    gpu.load_target_tiled(&plan, &tiled).map_err(gpu_fault)?;
                    tiled.clone()
                } else {
                    let mut pixels =
                        vec![0; width as usize * height as usize * storage.bytes()];
                    let tiling_started = self.phase_clock();
                    level
                        .layout
                        .detile(&tiled, width, height, 1, &mut pixels)
                        .map_err(|_| DrawError::Skip("skipped_target_detile"))?;
                    if colour::swaps_components(&surface, t.comp_swap()) {
                        convert_component_order(&mut pixels, t.comp_swap());
                    }
                    let elapsed = tiling_started.elapsed().as_micros() as u64;
                    self.host.tiling_us += elapsed;
                    self.host.colour_detile_us += elapsed;
                    gpu.load_target_format(storage, width, height, &pixels)
                        .map_err(gpu_fault)?;
                    pixels
                };
                let (versions, revision) = target_freshness(
                    maps,
                    backing,
                    ctx,
                    surface.base,
                    size,
                    imported.is_none() || self.mode != GpuMode::Faithful,
                )?;
                let mut aliases = maps.read_aliases(ctx, surface.base, size)?;
                let colour_alias_count = aliases.len();
                if let Some((depth, _)) = &self.held_depth {
                    aliases.extend_from_slice(&depth.aliases);
                }
                let spans = maps.read_segments(ctx, surface.base, size)?;
                self.resident = Some(Resident {
                    input_epoch: backing.gpu_input_epoch(&spans),
                    imported,
                    result: None,
                    colour: true,
                    deferred: defer,
                    gpu_tiled,
                    ctx,
                    surface: surface.clone(),
                    comp_swap: t.comp_swap(),
                    aliases,
                    colour_alias_count,
                    baseline: tiled,
                    baseline_pixels: pixels,
                    dirty: false,
                    versions,
                    revision,
                });
                if self.last_dropped_surface.as_ref().is_some_and(
                    |(old_ctx, old_surface, old_swap)| {
                        *old_ctx == ctx && *old_surface == surface && *old_swap == t.comp_swap()
                    },
                ) {
                    self.reloads_same_surface += 1;
                }
                self.target_loads += 1;
            }
        } else if !mrt && self.resident.is_none() {
            if defer {
                gpu.clear_private_target(width, height).map_err(gpu_fault)?;
            } else {
                gpu.load_target(
                    width,
                    height,
                    &vec![0; width as usize * height as usize * 4],
                )
                .map_err(gpu_fault)?;
            }
            self.resident = Some(Resident {
                input_epoch: None,
                imported: None,
                result: None,
                colour: false,
                deferred: defer,
                gpu_tiled: false,
                ctx,
                surface: surface.clone(),
                comp_swap: 1,
                baseline: Vec::new(),
                baseline_pixels: Vec::new(),
                aliases: Vec::new(),
                colour_alias_count: 0,
                dirty: false,
                versions: Vec::new(),
                revision: backing.revision(),
            });
        }
        self.prep_finish(device_load, PrepPhase::DeviceLoad);
        self.finish_other(mark, 3);
        self.prep_finish(prep, PrepPhase::Device);
        prep = self.prep_mark();
        mark = self.other_mark();
        let device_ready = self.phase_clock();
        // Fixed capacity covers bounded metadata, all admitted copy slots and
        // launch storage, so new residency high-water marks never move BDAs.
        let heap_bytes = crate::mirror::heap_size(heap_extent, launch_bytes, defer)?;
        let mut heap = if self.single_device_heap {
            gpu.heap(heap_bytes)
        } else {
            gpu.context_heap(ctx, heap_bytes)
        }
        .map_err(gpu_fault)?;
        let aligned = heap.aligned_offset();
        let base = heap.address() + aligned as u64;
        let switch = self.last_heap_context.is_some_and(|old| old != ctx);
        let hit = self.uploaded.get(&ctx) == Some(&heap.generation())
            && !(self.single_device_heap && switch);
        if !hit {
            changed = vec![(0, mirror.bytes.len())];
        }
        changed.extend(mirror.relocate(base));
        let buffer_started = self.phase_clock();
        for (index, bases) in discoveries.iter().enumerate() {
            let (table, cached) = mirror.cached_buffer_table(bases, &aliases);
            self.preparation_profile.count(
                if cached {
                    opgpu_vulkan::PrepCounter::BufferTableHits
                } else {
                    opgpu_vulkan::PrepCounter::BufferTableMisses
                },
                1,
            );
            let known = bases.iter().filter(|b| b.is_some()).count() as u64;
            let resolved = if self.page_walk_buffers {
                0
            } else {
                table
                    .words
                    .chunks_exact(6)
                    .filter(|w| w[2] != 0 || w[3] != 0)
                    .count() as u64
            };
            self.buffer_stats.catalogued += known;
            self.buffer_stats.resolved += resolved;
            self.buffer_stats.unresolved += known - resolved;
            // The immutable encoded table is reused verbatim in each owned
            // launch. Only the small subroutine/image prefix is encoded anew.
            self.parameter_tables[index] = table.bytes.clone();
        }
        self.buffer_stats.host_us += buffer_started.elapsed().as_micros() as u64;

        let switch_upload_started = switch.then(|| self.phase_clock());
        for (off, len) in gpu.take_invalidated_uploads(&heap) {
            // Indices and SGPR/status uploads are regenerated separately. Only
            // invalidate the portion covered by the current mirror.
            let lo = off.max(aligned);
            let hi = (off + len).min(aligned + mirror.bytes.len());
            if lo < hi {
                changed.push((lo - aligned, hi - lo));
            }
        }
        // Immediate status/SGPR writes mutate the heap tail. Deferred launches
        // live entirely in batch staging and leave the canonical mirror intact.
        if !defer {
            changed.push((fault_offset, 16384));
        }
        let changed = upload_ranges(changed, mirror.bytes.len());
        let (uploads, clears) = if defer {
            sparse_mirror_ranges(&mirror.bytes, &changed)
        } else {
            (changed, Vec::new())
        };
        self.mirror_upload_pending = Some(ctx);
        if !clears.is_empty() {
            heap.clear_ranges(
                &clears
                    .iter()
                    .map(|&(off, len)| (aligned + off, len))
                    .collect::<Vec<_>>(),
            )
            .map_err(gpu_fault)?;
        }
        let ranges: Vec<_> = uploads
            .iter()
            .map(|&(off, len)| (aligned + off, &mirror.bytes[off..off + len]))
            .collect();
        heap.write_ranges(&ranges).map_err(gpu_fault)?;
        let uploaded_bytes = uploads.iter().map(|(_, n)| *n as u64).sum::<u64>();
        let cleared_bytes = clears.iter().map(|(_, n)| *n as u64).sum::<u64>();
        self.mirror_uploaded_bytes += uploaded_bytes;
        self.mirror_cleared_bytes += cleared_bytes;
        self.heap_stats.context_hits += u64::from(hit);
        self.heap_stats.forced_switch_full_uploads += u64::from(switch && !hit);
        if let Some(started) = switch_upload_started {
            self.heap_stats.switch_upload_bytes += uploaded_bytes;
            self.heap_stats.switch_clear_bytes += cleared_bytes;
            self.heap_stats.switch_upload_us += started.elapsed().as_micros() as u64;
        }
        self.uploaded.insert(ctx, heap.generation());
        self.last_heap_context = Some(ctx);
        *self.mirrors.entry(ctx) = Some(mirror);
        let mut launch = defer.then(|| {
            opgpu_vulkan::LaunchSnapshot::new(
                heap_extent - fault_offset,
                base + fault_offset as u64,
                feedback
                    .fixups()
                    .iter()
                    .map(|&(at, target)| {
                        (
                            feedback_offset - fault_offset + at,
                            feedback_offset - fault_offset + target,
                        )
                    })
                    .collect(),
                &self.preparation_profile,
            )
        });
        let mut write_launch = |off: usize, bytes: std::sync::Arc<[u8]>| -> Result<(), DrawError> {
            if let Some(launch) = &mut launch {
                let at = off - fault_offset;
                launch.write(at, bytes);
                Ok(())
            } else {
                heap.write(aligned + off, &bytes).map_err(gpu_fault)
            }
        };
        write_launch(indices_offset, geometry.bytes.clone())?;
        // Reset status for this draw, independently of the cached mirror prefix.
        if !defer {
            write_launch(fault_offset, std::sync::Arc::from([0; 16]))?;
        }

        let mut push = [0; 96];
        // A null PS keeps its guest address, 0 (the host fragment stage has no
        // guest code, so nothing reads it).
        for (i, stage) in [Stage::Vs, Stage::Ps].into_iter().enumerate() {
            push[64 + i * 8..72 + i * 8]
                .copy_from_slice(&d.shader(stage).map_or(0, |s| s.addr).to_le_bytes());
        }
        if !feedback.bytes.is_empty() {
            let root = base + feedback_offset as u64;
            if defer {
                write_launch(feedback_offset, feedback.bytes.clone())?;
            } else {
                let mut relocated = (*feedback).clone();
                relocated.relocate(root);
                write_launch(feedback_offset, relocated.bytes)?;
            }
            push[48..56].copy_from_slice(&root.to_le_bytes());
        }
        // Push bytes 56..60 are reserved; feedback uses the sparse root at 48.
        push[40..48].copy_from_slice(&(base + indices_offset as u64).to_le_bytes());
        push[0..8].copy_from_slice(&base.to_le_bytes());
        push[8..16].copy_from_slice(&(base + fault_offset as u64).to_le_bytes());
        for (i, stage) in [Stage::Vs, Stage::Ps].into_iter().enumerate() {
            // A null PS has no user data (vertex_only removed its shader).
            let user_data = d.shader(stage).map_or(&[][..], |s| &s.user_data[..]);
            let off = fault_offset + 16 + i * 64;
            let mut values = [0; 64];
            for (dst, word) in values.chunks_exact_mut(4).zip(user_data.iter()) {
                dst.copy_from_slice(&word.to_le_bytes());
            }
            let values = &values[..user_data.len() * 4];
            if let Some(launch) = &mut launch {
                launch.write_bytes(off - fault_offset, values);
            } else {
                heap.write(aligned + off, values).map_err(gpu_fault)?;
            }
            push[16 + i * 8..24 + i * 8].copy_from_slice(&(base + off as u64).to_le_bytes());
        }
        let mut at = parameters_offset;
        for (i, values) in self.runtime_parameters.iter().enumerate() {
            let len = values.len() * 4;
            let prefix = &values[..values.len() - crate::buffer_ranges::TABLE_WORDS];
            let prefix_bytes = prefix.len() * 4;
            let table = self.parameter_tables[i].as_ref();
            if let Some(launch) = &mut launch {
                let offset = at - fault_offset;
                launch.write_words(offset, prefix);
                if !self.page_walk_buffers {
                    launch.write(offset + prefix_bytes, self.parameter_tables[i].clone());
                }
            } else {
                self.parameter_bytes.clear();
                self.parameter_bytes
                    .extend(prefix.iter().flat_map(|v| v.to_le_bytes()));
                if self.page_walk_buffers {
                    self.parameter_bytes.resize(len, 0);
                } else {
                    self.parameter_bytes.extend_from_slice(table);
                }
                heap.write(aligned + at, &self.parameter_bytes)
                    .map_err(gpu_fault)?;
            }
            push[80 + i * 8..88 + i * 8].copy_from_slice(&(base + at as u64).to_le_bytes());
            at += len;
        }
        if d.null_ps {
            // The host fragment stage of a null PS has no runtime parameters
            // and reads none. Its slot must still lie inside the launch
            // snapshot (relocated per launch): alias the VS block.
            push.copy_within(80..88, 88);
        }
        self.finish_other(mark, 4);
        self.prep_finish(prep, PrepPhase::Parameters);
        prep = self.prep_mark();
        mark = self.other_mark();
        let uploaded = self.phase_clock();
        let draw_state = self.prep_mark();
        let viewport = raster_viewport(regs, d)?;
        let (near, far) = d.viewport.depth_range();
        let scissor = if mrt {
            scissor_within(d, width, height)
        } else {
            effective_scissor(d)
        };
        let target_ready = self.phase_clock();
        let mut depth_frame = if defer {
            None
        } else {
            depth_surface
                .map(|surface| {
                    DepthFrame::load(
                        maps,
                        backing,
                        ctx,
                        d,
                        surface,
                        htile_layout,
                        width,
                        height,
                        &mut self.host,
                        !self.cpu_tiling
                            && (!self.cpu_depth_stencil_tiling
                                || depth_format(d) == opgpu_vulkan::DepthFormat::D16),
                        None,
                    )
                })
                .transpose()?
        };
        let depth_pixels = if defer && db_active(d) {
            self.depth_resident
                .as_ref()
                .map(|r| r.frame.pixels.as_slice())
        } else {
            depth_frame.as_ref().map(|d| d.pixels.as_slice())
        };
        self.prep_finish(draw_state, PrepPhase::DrawState);
        let draw_diagnostic = self.prep_mark();
        // Prefer scalar promotion; retry driver compiler refusals with S21's
        // register array before recording a draw or committing attachments.
        let profile_key = if self.profile_draws {
            crate::shader::key_fingerprint(&(
                &shaders,
                d.raster.su_sc_mode_cntl,
                t.map(|t| (t.write_mask, t.blend)),
                d.blend.shader_mask,
                z_test(d),
                z_write(d),
                d.depth.depth_func(),
            ))
        } else {
            0
        };
        let guest_key = if self.profile_draws {
            let code: Vec<_> = programs.iter().map(|p| &p.insts).collect();
            let calls: Vec<Vec<_>> = subroutines
                .iter()
                .map(|s| s.iter().map(|(va, p)| (va, &p.insts)).collect())
                .collect();
            crate::shader::key_fingerprint(&(
                code,
                calls,
                d.raster.su_sc_mode_cntl,
                t.map(|t| (t.write_mask, t.blend)),
                d.blend.shader_mask,
                z_test(d),
                z_write(d),
                d.depth.depth_func(),
            ))
        } else {
            0
        };
        if self.diagnostic == DrawDiagnostic::TrivialFragment {
            let replacement = if let Some(module) = self.diagnostic_fragments.get(&shaders[1]) {
                module.clone()
            } else {
                let module: std::sync::Arc<[u32]> = crate::shader::diagnostic_fragment(&shaders[1])
                    .map_err(gpu_fault)?
                    .into();
                self.diagnostic_fragments
                    .insert(shaders[1].clone(), module.clone());
                module
            };
            shaders[1] = replacement;
            shader_shapes[1] = opgpu_gcn_spirv::shape::ShaderShape {
                spirv: opgpu_gcn_spirv::shape::SpirvShape::from_words(&shaders[1])
                    .expect("diagnostic fragment builder produced a valid module"),
                ..Default::default()
            };
        }
        self.prep_finish(draw_diagnostic, PrepPhase::DrawDiagnostic);
        let draw_depth = self.prep_mark();
        let depth_transfer = self
            .depth_resident
            .as_ref()
            .map(|r| &r.frame)
            .or(depth_frame.as_ref())
            .filter(|f| f.gpu_tiled)
            .map(|f| f.transfer_plan(width, height, defer))
            .transpose()
            .map_err(gpu_fault)?;
        let info = opgpu_vulkan::Draw {
            profile_key,
            guest_key,
            raster_discard: self.diagnostic == DrawDiagnostic::RasterDiscard,
            pipeline_fallback: Some(crate::spill::register_array),
            textures: [&native_bindings[0], &native_bindings[1]],
            vs: &shaders[0],
            ps: &shaders[1],
            push: &push,
            width,
            height,
            viewport,
            depth: [near, far],
            scissor,
            cull: raster_cull(d),
            clockwise: d.raster.su_sc_mode_cntl & 4 != 0,
            write_mask: if regs.get(0xa003).unwrap_or(0) & (1 << 10) != 0 {
                0 // DB_RENDER_OVERRIDE.FORCE_COLOR_KILL
            } else {
                t.map_or(0, |t| u32::from(t.write_mask) & d.blend.shader_mask & 15)
            },
            count: vertices.len() as u32,
            instances: d.draw.instances,
            blend: t
                .map(|t| opgpu_vulkan::BlendState::decode(t.blend, !t.blend_enabled()))
                .transpose()
                .map_err(DrawError::Skip)?
                .unwrap_or_default(),
            blend_constants: d.blend.constant,
            depth_buffer: depth_pixels.map(|pixels| opgpu_vulkan::DepthBuffer {
                pixels,
                tiling: depth_transfer.as_ref(),
                compare: d.depth.depth_func(),
                test: z_test(d),
                write: z_test(d) && z_write(d),
                format: depth_format(d),
                stencil: stencil_state(d).unwrap_or_else(|_| unreachable!("validated stencil")),
                bounds: depth_bounds(d).unwrap_or_else(|_| unreachable!("validated bounds")),
            }),
        };
        self.prep_finish(draw_depth, PrepPhase::DrawDepthPlan);
        let draw_call = self.prep_mark();
        self.native_attempts += 1;
        // Scalar counters avoid cloning the compilation history on cache hits.
        let before_compiles = self.profile_draws.then(|| {
            let stats = gpu.pipeline_stats();
            stats.pipelines_created + stats.pipeline_failures
        });
        let immediate_start = (!defer).then(|| self.phase_clock());
        backing.ensure_current()?;
        if self.preparation_epoch.invalidated(preparation_epoch) {
            return skip("retry_preparation");
        }
        let mut mrt_output = Vec::new();
        let draw_result = if mrt {
            let force_kill = regs.get(0xa003).unwrap_or(0) & (1 << 10) != 0;
            let attachments: Vec<_> = mrt_targets
                .iter()
                .zip(&mrt_loads)
                .map(|(target, load)| target.attachment(load, force_kill))
                .collect::<Result<_, _>>()?;
            gpu.draw_mrt(
                &info,
                &attachments,
                vertex_prepass
                    .as_ref()
                    .map(|(words, stride)| (words.as_ref(), *stride)),
                Some(&shaders),
            )
            .map(|out| {
                mrt_output = out.colour;
                out.depth
            })
        } else {
            gpu.draw_resident_launch_owned(
                &info,
                vertex_prepass
                    .as_ref()
                    .map(|(words, stride)| (words.as_ref(), *stride)),
                launch,
                Some(&shaders),
            )
        };
        if let Some(before) = before_compiles {
            let stats = gpu.pipeline_stats();
            if stats.pipelines_created + stats.pipeline_failures != before {
                let mut stages = vec![
                    crate::shader::StageShape {
                        stage: 1,
                        words: &shaders[0],
                        shape: shader_shapes[0],
                    },
                    crate::shader::StageShape {
                        stage: 16,
                        words: &shaders[1],
                        shape: shader_shapes[1],
                    },
                ];
                if let (Some((words, _)), Some(shape)) = (&vertex_prepass, vertex_prepass_shape) {
                    stages.push(crate::shader::StageShape {
                        stage: 32,
                        words,
                        shape,
                    });
                }
                for compilation in gpu.pipeline_compilations().iter().skip(before as usize) {
                    for line in
                        crate::shader::pipeline_shape_lines(profile_key, compilation, &stages)
                    {
                        profile_eprintln!("{line}");
                    }
                }
            }
        }
        let depth_output = draw_result.map_err(gpu_fault)?;
        if !defer {
            self.immediate_draws += 1;
        } else if htile_layout.is_some() {
            self.deferred_htile_draws += 1;
        }
        let mut fault = [0; 4];
        if !defer {
            heap.read(aligned + fault_offset, &mut fault)
                .map_err(gpu_fault)?;
            self.immediate_us += immediate_start.unwrap().elapsed().as_micros() as u64;
        }
        let flags = u32::from_le_bytes(fault);
        if flags & crate::shader::RESIDENT_FEEDBACK != 0 {
            return skip("retry_resident_feedback");
        }
        note_status(
            &mut self.coordinate_conversions,
            flags,
            d.shader(Stage::Ps).map_or(0, |s| s.addr),
        );
        if flags & !(crate::shader::REFUSALS | crate::shader::DIAGNOSTICS) != 0 {
            // Read details only for a fatal fault. Deferred failures replay
            // through this immediate path under the existing recovery policy.
            let mut detail = [0; 12];
            heap.read(aligned + fault_offset + 4, &mut detail)
                .map_err(gpu_fault)?;
            return Err(shader_fault(
                self.discovery_shader_faults,
                &mut self.discovery_shader_fault,
                flags,
                &detail,
            ));
        }
        if flags & crate::shader::LANE_DESCRIPTOR != 0 {
            return skip("skipped_graphics_ADD_TID_ENABLE");
        }
        if flags & crate::shader::NONFINITE_POSITION != 0 {
            return skip("skipped_PA_CL_NANINF_CNTL_nonfinite_position");
        }
        if flags & crate::shader::PARTIAL_MRT_EXPORT != 0 {
            return skip("skipped_mrt_partial_export");
        }
        if flags & crate::shader::NONFINITE_DEPTH_EXPORT != 0 {
            return skip("skipped_depth_export_nonfinite");
        }
        self.prep_finish(draw_call, PrepPhase::DrawCall);
        self.finish_other(mark, 5);
        self.prep_finish(prep, PrepPhase::Draw);
        let draw_commit = self.prep_mark();
        let rendered = self.phase_clock();
        let mut immediate_depth_aliases = Vec::new();
        if let Some(pixels) = depth_output {
            let store_start = (!defer).then(|| self.phase_clock());
            let frame = depth_frame.as_mut().unwrap();
            debug_assert_eq!(
                gpu.submitted_interval_count(),
                0,
                "immediate store before join"
            );
            frame.store(maps, backing.inner, ctx, &pixels, &mut self.host, Some(gpu))?;
            // DB/HTILE is already stored, but colour remains retained until a
            // dependency. Match deferred draws' attachment dependency tracking:
            // a CP reader of any written plane must also drain retained colour.
            // In particular READ_TAGS through an HTILE alias is such a reader.
            immediate_depth_aliases = frame.publication_aliases(maps, ctx)?;
            if let Some(start) = store_start {
                self.immediate_store_us += start.elapsed().as_micros() as u64;
            }
        }
        if !mrt {
            gpu.commit_target().map_err(gpu_fault)?;
        }
        self.last_textured = has_images;
        self.textured_executed += u64::from(has_images);
        if let Some(resident) = &mut self.resident {
            resident.dirty = true;
            resident.aliases.extend(immediate_depth_aliases);
            if defer && db_writes(d) {
                if let Some(depth) = &mut self.depth_resident {
                    if !depth.dirty {
                        resident.aliases.extend_from_slice(&depth.aliases);
                    }
                    depth.dirty = true;
                    if z_test(d) && z_write(d) {
                        if let Some(h) = &mut depth.frame.htile {
                            h.state = htile::State::Expanded;
                        }
                    }
                }
            }
        }
        if self.verbose && self.executed < 4 {
            let log_started = self.phase_clock();
            profile_eprintln!(
                "opgpu: draw phases ctx={ctx} cold_device={cold_device} translate_us={} mirror_us={} device_us={} upload_us={} target_read_detile_us={} vk_draw_us={} resident_commit_us={} pipelines={:?} translations={:?}",
                (translated - started).as_micros(),
                (mirrored - translated).as_micros(),
                (device_ready - mirrored).as_micros(),
                (uploaded - device_ready).as_micros(),
                (target_ready - uploaded).as_micros(),
                (rendered - target_ready).as_micros(),
                rendered.elapsed().as_micros(),
                gpu.pipeline_stats(),
                self.translations.stats
            );
            self.host.log_us += log_started.elapsed().as_micros() as u64;
        }
        self.prep_finish(draw_commit, PrepPhase::DrawCommit);
        let cleanup = self.prep_mark();
        // Make the major CPU-owned teardown visible instead of hiding it in
        // run_inner's return. None of these are retained GPU recovery owners.
        drop((
            programs,
            subroutines,
            native_bindings,
            geometry,
            feedback,
            reads,
            discoveries,
            aliases,
            depth_frame,
            heap,
        ));
        drop(prepared);
        // MRT colour publication, after depth (stored above) and after the
        // draw heap is released: the same CPU-wins merge a flush applies to
        // a resident colour target.
        for ((target, load), pixels) in mrt_targets.into_iter().zip(mrt_loads).zip(mrt_output) {
            let resident = target.resident(ctx, load, backing.revision());
            self.publish_target(maps, backing.inner, resident, pixels)?;
        }
        self.prep_finish(cleanup, PrepPhase::RunCleanup);
        if let Some(before) = detail_before {
            let log = self.phase_clock();
            let fields = self.preparation_profile.stats().selected_fields_since(
                before,
                &[
                    PrepPhase::VertexGeometry,
                    PrepPhase::VertexInput,
                    PrepPhase::VertexAliases,
                    PrepPhase::VertexFeedback,
                    PrepPhase::VertexMirror,
                    PrepPhase::VertexDependencies,
                    PrepPhase::VertexCoverage,
                    PrepPhase::Descriptor,
                    PrepPhase::DescriptorUpdate,
                    PrepPhase::ImportView,
                    PrepPhase::ImportAssembly,
                    PrepPhase::ImportJoin,
                ],
                &[
                    opgpu_vulkan::PrepCounter::GeometryHits,
                    opgpu_vulkan::PrepCounter::GeometryMisses,
                    opgpu_vulkan::PrepCounter::FeedbackHits,
                    opgpu_vulkan::PrepCounter::FeedbackMisses,
                    opgpu_vulkan::PrepCounter::DescriptorCacheHits,
                    opgpu_vulkan::PrepCounter::DescriptorCacheMisses,
                ],
            );
            profile_eprintln!(
                "opgpu: phase=draw_preparation ctx={ctx} draw={} primitive={} count={} {fields}",
                self.serial,
                d.primitive_type,
                d.draw.count
            );
            self.host.log_us += log.elapsed().as_micros() as u64;
        }
        Ok(())
    }
}

fn target_versions(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    base: u64,
    len: usize,
) -> Result<Vec<Option<u64>>, Fault> {
    maps.read_segments(ctx, base, len)?
        .into_iter()
        .map(|(id, off, len)| {
            backing
                .generation(id, off, len)
                .map_err(|e| Fault::address(base, len as u64, e))
        })
        .collect()
}

fn target_freshness(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    base: u64,
    len: usize,
    cpu_baseline: bool,
) -> Result<(Vec<Option<u64>>, Option<u64>), Fault> {
    // Faithful imported LOADs read current guest RAM in GPU order. Their reuse
    // path never compares a CPU baseline (see AttachmentColourCheck), so these
    // tokens have no consumer. Do not trigger a CPU harvest or walk the range
    // merely to discard them. Import permissions/capabilities are still checked
    // by import_range; copies and native retention still need freshness proofs.
    // Keep off/check hooks, including the byte oracle, exactly as before.
    if !cpu_baseline
        && opgpu_vhost::write_tracking::enabled()
        && !opgpu_vhost::write_tracking::check_mode()
    {
        return Ok((Vec::new(), None));
    }
    let versions = target_versions(maps, backing, ctx, base, len)?;
    Ok((versions, backing.revision()))
}

#[cfg(test)]
pub(crate) fn read_set(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    d: &DrawState,
    programs: &[&Program],
    subroutines: &[&BTreeMap<u64, Program>],
    aliases: &[(u64, u64)],
) -> Result<
    (
        crate::buffer_ranges::ReadSet,
        Vec<[Option<u64>; crate::buffer_ranges::SLOTS]>,
        u64,
    ),
    DrawError,
> {
    read_set_impl(maps, backing, ctx, d, programs, subroutines, aliases, None)
}
fn read_set_impl(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    d: &DrawState,
    programs: &[&Program],
    subroutines: &[&BTreeMap<u64, Program>],
    aliases: &[(u64, u64)],
    prepared: Option<&[std::sync::Arc<program_cache::Prepared>]>,
) -> Result<
    (
        crate::buffer_ranges::ReadSet,
        Vec<[Option<u64>; crate::buffer_ranges::SLOTS]>,
        u64,
    ),
    DrawError,
> {
    let mut reads = crate::buffer_ranges::ReadSet::default();
    let bases = d
        .shaders
        .iter()
        .zip(programs)
        .enumerate()
        .map(|(index, (shader, program))| {
            let discovery = if let Some(prepared) = prepared {
                let p = &prepared[index];
                crate::buffer_ranges::analyze_plan(
                    maps,
                    backing,
                    ctx,
                    shader,
                    &p.main.analysis,
                    &p.subanalyses,
                    aliases,
                )
            } else {
                crate::buffer_ranges::analyze(
                    maps,
                    backing,
                    ctx,
                    shader,
                    program,
                    &subroutines[index],
                    aliases,
                )
            };
            reads.merge(discovery.reads);
            discovery.bases
        })
        .collect();
    // CP IBs, host program discovery and indices already use ordered MAP reads,
    // independently of the shader mirror. Include active index/attachment
    // allocations conservatively, without refreshing unrelated context MAPs.
    if let Some(va) = d.draw.first_index_addr() {
        reads.add(
            va,
            u64::from(draw_input_count(d)) * u64::from(d.draw.index_bytes()),
        );
    }
    let mut attachments = crate::buffer_ranges::ReadSet::default();
    // Every bound target is read (LOAD) and may be written (MRT).
    for target in &d.targets {
        let surface =
            opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), target)
                .map_err(|_| DrawError::Skip("skipped_target_layout"))?;
        reads.add(surface.base, surface.bytes);
        attachments.add(surface.base, surface.bytes);
    }
    if let Some(depth) = resolve_depth(d)? {
        reads.add(
            u64::from(d.depth.target.unwrap().z_read_base) << 8,
            depth.bytes,
        );
        attachments.add(
            u64::from(d.depth.target.unwrap().z_read_base) << 8,
            depth.bytes,
        );
    }
    reads.normalize();
    attachments.normalize();
    let attachment_bytes = attachments.ranges.iter().map(|(lo, hi)| hi - lo).sum();
    Ok((reads, bases, attachment_bytes))
}

// A private index stream plus baseline 80-byte exports share a 64 MiB
// per-draw geometry budget. The old 65536 admission cap was unrelated to IB
// widths or shader arithmetic. Bound allocations before reading an indexed IB.
const GEOMETRY_BUDGET: u64 = 64 * 1024 * 1024;

/// Instance-major export records plus private record indices and the shared
/// input index stream. Check the entire product before comparing the budget.
fn geometry_bytes(vertices: u64, instances: u32, stride: usize, input: u32) -> Option<u64> {
    vertices
        .checked_mul(u64::from(instances.max(1)))?
        .checked_mul(u64::try_from(stride).ok()?.checked_add(4)?)?
        .checked_add(u64::from(input) * 4)
}
// Instanced draws count every instance's exports (the prepass writes one
// record block per instance); the index stream is shared by all instances.
fn draw_vertex_count(d: &DrawState) -> Result<u32, DrawError> {
    let n = u64::from(d.draw.count);
    let output = match d.primitive_type {
        4 => n / 3 * 3,
        6 => n.saturating_sub(2) * 3,
        17 => n / 3 * 6,
        _ => return skip("skipped_draw_class"),
    };
    if geometry_bytes(output, d.draw.instances, 80, d.draw.count)
        .is_none_or(|bytes| bytes > GEOMETRY_BUDGET)
    {
        return skip("skipped_geometry_resource_budget");
    }
    // The byte budget also bounds every instance's u32 record index, and the
    // expanded per-instance vertex count returned to Vulkan.
    Ok(output as u32)
}

/// Draw kinds and primitives the VS/PS path draws (run()).
fn draw_class(d: &DrawState) -> bool {
    (matches!(d.draw.kind, DrawKind::Auto) && d.draw.initiator == 2
        || matches!(
            d.draw.kind,
            DrawKind::IndexOffset2 { .. } | DrawKind::Index2 { .. }
        ) && d.draw.initiator == 0)
        && matches!(d.primitive_type, 4 | 6 | 17)
        && !d.draw.predicate
}

/// run()'s fixed-function admission of a VS/PS draw, without memory access:
/// draw class, instance step rates, the vertex budget and
/// `validate_state_route`. Used before a draw writes guest memory on its own
/// behalf (the CMASK expansion), so a draw that run() refuses here never
/// changes memory. A null-PS draw with colour targets is refused there too.
fn fixed_function_admits(regs: &opgpu_pm4::ShadowRegs, d: &DrawState) -> bool {
    !(d.null_ps && !d.targets.is_empty())
        && draw_class(d)
        && instance_step_rates(regs, d).is_ok()
        && matches!(draw_vertex_count(d), Ok(n) if n != 0)
        && validate_state_route(regs, d, false).is_ok()
}

/// run()'s surface of a draw: the first bound colour target, attached or not
/// (MRT draws too), under `colour_target_refusal`; a depth-only draw renders
/// into private scratch of the depth surface's extent.
fn first_target_surface(
    d: &DrawState,
    depth_surface: Option<&opgpu_surface::resolve::Resolved>,
) -> Result<opgpu_surface::resolve::Resolved, DrawError> {
    let Some(t) = d.targets.first() else {
        // Depth-only prepasses still rasterize and update DB. Their Vulkan
        // colour attachment is private scratch with every colour write masked.
        return Ok(depth_surface.unwrap().clone());
    };
    let surface = opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), t)
        .map_err(|_| DrawError::Skip("skipped_target_layout"))?;
    // INFO.FAST_CLEAR alone is ordinary here: execute_inner expanded every
    // cleared CMASK tile before run() (colour_block::expand_before_draw), so
    // memory holds every pixel.
    if let Some(reason) = colour_target_refusal(&surface) {
        return skip(reason);
    }
    Ok(surface)
}

/// Memory rules of one bound colour target (single or MRT slot): FMASK is not
/// modelled, and HTILE metadata and planes above 128 MiB are refused.
fn colour_target_refusal(surface: &opgpu_surface::resolve::Resolved) -> Option<&'static str> {
    if surface.metadata.fmask {
        Some("skipped_target_fmask")
    } else if surface.metadata.htile || surface.bytes > 128 * 1024 * 1024 {
        Some("skipped_target_metadata_or_extent")
    } else {
        None
    }
}

/// Host capabilities of a draw's attachments: depth format, depth bounds and
/// the colour targets (`mrt`: the attached MRT slots; otherwise the single
/// target). RGBA8 (B8G8R8A8_UNORM) is the backend's baseline attachment;
/// only the S35 formats need a host capability query.
fn attachment_capabilities(
    gpu: &opgpu_vulkan::Vk,
    d: &DrawState,
    mrt: Option<&[MrtTarget]>,
    layered: bool,
) -> Result<(), DrawError> {
    if db_active(d) && !gpu.supports_depth(depth_format(d)) {
        return skip("skipped_host_depth_attachment_format");
    }
    if bounds_test(d) && !gpu.supports_depth_bounds() {
        return skip("skipped_depth_bounds_device");
    }
    if let Some(targets) = mrt {
        mrt_capabilities(gpu, targets)?;
        if layered && !gpu.supports_layer_output() {
            return skip("skipped_host_shader_output_layer");
        }
    } else if let Some((t, format)) = d
        .targets
        .first()
        .and_then(|t| Some((t, colour::target_storage(t)?)))
        .filter(|(_, f)| *f != opgpu_vulkan::ColourFormat::Bgra8)
    {
        if !gpu.supports_colour(format, t.blend_enabled()) {
            return skip("skipped_host_colour_attachment_format");
        }
    }
    Ok(())
}

const VGT_INSTANCE_STEP_RATE_0: u32 = 0xa2a8;
const VGT_INSTANCE_STEP_RATE_1: u32 = 0xa2a9;

/// The step rates of an instanced VS/PS draw (`NUM_INSTANCES` > 1; None for one
/// instance). Only the step-rate VGPRs the VS launch loads read a register
/// (`v1`: `VGT_INSTANCE_STEP_RATE_0`; `v2` when `VGT_PRIMITIVEID_EN` is clear:
/// `_1`); the other rate is 1 and unused. A loaded rate that is unwritten or
/// zero is refused: the quotient by zero is not documented (shadPS4 supplies 0
/// there, an emulator choice, not a hardware fact). The ES path checks the same
/// registers (gs.rs `skipped_gs_step_rate`).
fn instance_step_rates(
    regs: &opgpu_pm4::ShadowRegs,
    d: &DrawState,
) -> Result<Option<[u32; 2]>, DrawError> {
    if d.draw.instances <= 1 {
        return Ok(None);
    }
    // A launch refusal is reported later with its detail.
    use opgpu_drawstate::launch;
    let Ok(vs) = d.launch(Stage::Vs) else {
        return Ok(Some([1, 1]));
    };
    let mut rates = [1, 1];
    for (k, input, register) in [
        (0, launch::VgprInput::InstanceIdStepRate0, VGT_INSTANCE_STEP_RATE_0),
        (1, launch::VgprInput::InstanceIdStepRate1, VGT_INSTANCE_STEP_RATE_1),
    ] {
        if vs.vgprs.iter().any(|(_, i)| *i == input) {
            rates[k] = match regs.get(register) {
                None => return skip("skipped_instance_step_rate_missing"),
                Some(0) => return skip("skipped_instance_step_rate_zero"),
                Some(rate) => rate,
            };
        }
    }
    Ok(Some(rates))
}

// READ: CIK PA_SU_SC_MODE_CNTL.CULL_FRONT/BACK explicitly select triangle
// face culling; DI_PT_RECTLIST is a separate primitive class. The triangles
// synthesized by this backend must not acquire triangle-only culling.
// https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/programmer-references/CIK_3D_registers_v2.pdf
fn raster_cull(d: &DrawState) -> u32 {
    if d.primitive_type == 17 {
        0
    } else {
        d.raster.su_sc_mode_cntl & 3
    }
}

fn validate_rectangle_interp(d: &DrawState, program: &Program) -> Result<(), DrawError> {
    if d.primitive_type == 17 {
        for (_, instruction) in &program.insts {
            if let Body::Vintrp { attr, .. } = instruction.body {
                if instruction.op == 2
                    && d.io
                        .ps_input_cntl
                        .get(usize::from(attr))
                        .is_some_and(|ctl| ctl & (1 << 10) == 0)
                {
                    // The second triangle's coefficients have another origin.
                    // P1/P2 interpolation compensates via barycentrics, but MOV
                    // exposes P0/P10/P20 directly. Refuse until both triangles
                    // expose the authored v0/v1/v2 basis, not synthesized v3.
                    return skip("skipped_rectangle_interp_mov_nonflat");
                }
            }
        }
    }
    Ok(())
}
fn draw_input_count(d: &DrawState) -> u32 {
    if d.primitive_type == 17 {
        d.draw.count / 3 * 3
    } else {
        d.draw.count
    }
}
/// Read MAP-backed indices, apply offsets, and build triangle source streams.
/// RECTLIST repeats each source triple; the export prepass synthesizes v3.
#[cfg(test)]
fn triangle_vertices(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    d: &DrawState,
) -> Result<Vec<u32>, DrawError> {
    let bytes = geometry::index_range(d)?
        .map(|(va, len)| {
            let mut bytes = vec![0; len];
            maps.read(backing, ctx, va, &mut bytes)?;
            Ok::<_, DrawError>(bytes)
        })
        .transpose()?;
    triangle_vertices_from(d, bytes.as_deref().unwrap_or_default())
}
fn triangle_vertices_from(d: &DrawState, bytes: &[u8]) -> Result<Vec<u32>, DrawError> {
    let output_count = draw_vertex_count(d)?;
    if output_count == 0 {
        return Ok(Vec::new());
    }
    let input_count = draw_input_count(d);
    let mut input = match d.draw.kind {
        DrawKind::Auto => (0..input_count).collect::<Vec<_>>(),
        DrawKind::IndexOffset2 { .. } | DrawKind::Index2 { .. } => {
            let size = d.draw.index_bytes() as usize;
            bytes
                .chunks_exact(size)
                .map(|b| {
                    if size == 2 {
                        u32::from(u16::from_le_bytes(b.try_into().unwrap()))
                    } else {
                        u32::from_le_bytes(b.try_into().unwrap())
                    }
                })
                .collect()
        }
        _ => return skip("skipped_draw_class"),
    };
    for index in &mut input {
        *index = index.wrapping_add(d.index_offset);
    }
    let mut output = Vec::with_capacity(output_count as usize);
    let last = d.raster.su_sc_mode_cntl & (1 << 19) != 0;
    let mut emit = |mut tri: [u32; 3], provoking: u32| {
        while tri[0] != provoking {
            tri.rotate_left(1);
        }
        output.extend(tri);
    };
    if d.primitive_type == 17 {
        for v in input.as_chunks::<3>().0 {
            output.extend_from_slice(v);
            output.extend_from_slice(v);
        }
    } else if d.primitive_type == 6 {
        for (n, v) in input.windows(3).enumerate() {
            let mut tri = [v[0], v[1], v[2]];
            if n % 2 != 0 {
                tri.swap(0, 1);
            }
            emit(tri, v[if last { 2 } else { 0 }]);
        }
    } else {
        for v in input.as_chunks::<3>().0 {
            emit([v[0], v[1], v[2]], v[if last { 2 } else { 0 }]);
        }
    }
    Ok(output)
}
fn validate_program(p: &Program) -> Result<(), DrawError> {
    let images = p.insts.iter().any(|(_, i)| i.format == Format::Mimg);
    if images {
        crate::textures::validate_masks(p).map_err(DrawError::Skip)?;
    }
    // Back edges require the dispatch watchdog (op-3yj.4); until then only a
    // counted uniform loop with a static termination proof is admitted
    // (chapter 09 amendment 2026-12-09, `loops::counted_loops`). Forward,
    // whole-wave SCC/VCC branches retain the recompiler's uniformity proof.
    if p.blocks.iter().any(|b| {
        b.term
            .successors()
            .iter()
            .any(|&to| p.blocks[to].start <= b.start)
    }) && loops::counted_loops(p).is_err()
    {
        return skip("skipped_graphics_loop");
    }
    let mut proved = None;
    for (_, i) in &p.insts {
        if let Some(reason) = instruction_refusal(i, images) {
            if BUFFER_EXEC_PROVABLE.contains(&reason)
                && *proved.get_or_insert_with(|| buffer_exec_proof(p).is_ok())
            {
                continue;
            }
            return skip(reason);
        }
    }
    Ok(())
}

/// Buffer-only EXEC refusals that the image programs' coverage allow-list
/// (`textures::validate_masks`) can discharge for a main program. CMPX and
/// WQM stay refused by name: the buffer-only ABI has no quad or helper model.
pub(crate) const BUFFER_EXEC_PROVABLE: [&str; 4] = [
    "skipped_graphics_exec_read",
    "skipped_graphics_exec_write",
    "skipped_graphics_exec_read_write",
    "skipped_graphics_exec_saveexec",
];

/// The EXEC proof of a buffer-only main program (S35 exec reads, op-1y2.22).
/// The host starts every graphics stage with EXEC all ones; the guest EXEC
/// holds the live lanes, never none, and a buffer-only host invocation is
/// always a live guest lane. `validate_masks` admits exactly the mask algebra,
/// saves, restores and branches for which that difference is unobservable, as
/// for image programs, and here no EXEC write may enable a lane outside the
/// launch EXEC: such a lane has no host invocation. A subroutine keeps the
/// categorical refusal: its entry EXEC is the caller's, not the launch value
/// the proof starts from. The callee side of the call contract
/// (`textures::coverage_callee_refusal`) is checked per draw, as for image
/// programs.
pub(crate) fn buffer_exec_proof(p: &Program) -> Result<(), crate::textures::MaskRefusal> {
    if p.kind != Kind::Shader {
        return Err(crate::textures::MaskRefusal {
            reason: "skipped_graphics_exec_subroutine",
            instruction: p
                .insts
                .iter()
                .find(|(_, i)| buffer_exec_refusal(i).is_some())
                .map_or(0, |(o, _)| *o),
            rule: "subroutine EXEC starts as the caller's, not the launch value",
        });
    }
    crate::textures::validate_live_lane_masks(p)
}

fn refusal_class(
    ctx: u32,
    reason: &str,
    regs: &opgpu_pm4::ShadowRegs,
    d: &DrawState,
    maps: &Mappings,
) -> String {
    let values = if reason.starts_with("skipped_PA_") || reason == "skipped_raster_state" {
        format!(
            "{:x?}/{:x?}",
            [
                d.raster.su_sc_mode_cntl,
                d.raster.aa_config,
                d.raster.sc_mode_cntl_0,
                d.raster.vs_out_cntl
            ],
            [0xa2f9, 0xa2fe, 0xa302, 0xa306, 0xa30a, 0xa30e, 0xa30f].map(|r| regs.get(r))
        )
    } else if reason.contains("mirror") || reason.contains("shader_page") {
        format!("{:?}", maps.entries(ctx))
    } else if reason.contains("missing") || reason.contains("clear_state") {
        format!("{:?}", d.missing)
    } else if reason.contains("shader")
        || reason.contains("images")
        || reason.contains("lds")
        || reason == "skipped_draw_class"
        || reason.contains("graphics_")
    {
        // Shader addresses/launch flags and packet class, not changing user
        // resource pointers, viewport positions or inactive stale index bases.
        format!(
            "{:?}/{}/{}/{} {:?}",
            std::mem::discriminant(&d.draw.kind),
            d.primitive_type,
            d.draw.initiator,
            d.draw.instances,
            d.shaders
                .iter()
                .map(|s| (s.stage, s.addr, s.rsrc1, s.rsrc2))
                .collect::<Vec<_>>()
        )
    } else {
        format!(
            "{:?}/{:?}/{:?}/{:?}/{:?}/{:?}",
            d.raster, d.depth, d.blend, d.targets, d.viewport, d.unknown
        )
    };
    format!("ctx={ctx} {reason} {values}")
}

fn refusal_detail(
    ctx: u32,
    reason: &str,
    regs: &opgpu_pm4::ShadowRegs,
    d: &DrawState,
    maps: &Mappings,
) -> String {
    let mut detail = format!(
        "draw refusal ctx={ctx} reason={reason} draw={:?} prim={} stages_en={:#x} su_sc_mode_cntl={:#010x} aa_config={:#010x} sc_mode_cntl_0={:#010x} vs_out_cntl={:#010x} cliprect_rule={:x?} naninf_cntl={:x?} raster={:?} viewport={:?} scissors={:?} depth={:?} blend={:?} targets={:?} io={:?} missing={:?} unknown={:?}",
        d.draw,
        d.primitive_type,
        d.stages_en.0,
        d.raster.su_sc_mode_cntl,
        d.raster.aa_config,
        d.raster.sc_mode_cntl_0,
        d.raster.vs_out_cntl,
        regs.get(0xa083),
        regs.get(0xa208),
        d.raster,
        d.viewport,
        d.scissors,
        d.depth,
        d.blend,
        d.targets,
        d.io,
        d.missing.iter().map(|m| m.name()).collect::<Vec<_>>(),
        d.unknown,
    );
    for s in &d.shaders {
        detail.push_str(&format!(
            " shader={:?}@{:#x} rsrc1={:#010x} rsrc2={:#010x}",
            s.stage, s.addr, s.rsrc1, s.rsrc2
        ));
    }
    for r in [0xa2f9, 0xa2fe, 0xa302, 0xa306, 0xa30a, 0xa30e, 0xa30f] {
        detail.push_str(&format!(" {}={:x?}", Missing::Reg(r).name(), regs.get(r)));
    }
    if matches!(
        reason,
        "skipped_no_colour_target" | "skipped_mrt_no_written_target"
    ) {
        for slot in 0..8 {
            let info = opgpu_drawstate::catalog::cb_color(reg::CB_COLOR0_INFO, slot);
            detail.push_str(&format!(" CB_COLOR{slot}_INFO={:x?}", regs.get(info)));
        }
    }
    if reason.contains("shader_page") || reason.contains("mirror") {
        if let Ok(entries) = maps.entries(ctx) {
            for m in entries.iter() {
                detail.push_str(&map_detail(m));
            }
        }
    }
    detail
}
fn map_detail(m: &crate::Map) -> String {
    format!(
        " MAP va={:#x} size={:#x} attr={:#x} backing={} backing_offset={:#x}",
        m.va, m.size, m.attr, m.backing, m.backing_offset
    )
}

/// Largest vertex-prepass record: the position and 32 parameters.
pub(crate) const MAX_VERTEX_RECORD_BYTES: usize = 33 * 16;

/// Chooses the varying route of a draw with device limits `vs`/`ps`: `false`
/// for the per-corner interface, `true` for stored corners when the corner
/// interface does not fit (or `force`). Both are exact; the stored route
/// replaces 3 Locations per parameter with one flat record index.
fn varying_route(d: &DrawState, vs: u32, ps: u32, force: bool) -> Result<bool, DrawError> {
    let corners = validate_varying_limits(&d.io, d.primitive_type == 17, vs, ps);
    if corners.is_ok() && !force || d.io.ps_inputs() == 0 {
        return corners.map(|()| false);
    }
    let (vertex, fragment) = crate::shader::stored_varying_components(&d.io);
    if vertex > vs || fragment > ps {
        return corners.and(skip("skipped_varying_storage_interface"));
    }
    if crate::shader::vertex_record_bytes(&d.io) > MAX_VERTEX_RECORD_BYTES {
        return skip("skipped_varying_storage_record");
    }
    Ok(true)
}

/// `draw_vertex_count` budgets 80-byte records (position and four
/// parameters). Larger records (more parameters through a prepass) are
/// checked here with their real size.
fn prepass_budget(d: &DrawState, stride: usize, stored: bool) -> Result<(), DrawError> {
    let output = u64::from(draw_vertex_count(d)?);
    if stride <= 80 {
        return Ok(());
    }
    // Records of every instance (instance-major); the index stream is shared.
    if stride > MAX_VERTEX_RECORD_BYTES
        || geometry_bytes(output, d.draw.instances, stride, d.draw.count)
            .is_none_or(|bytes| bytes > GEOMETRY_BUDGET)
    {
        return skip(if stored {
            "skipped_varying_storage_budget"
        } else {
            "skipped_geometry_resource_budget"
        });
    }
    Ok(())
}

/// The measurement behind a varying-limit refusal (S35 ln19): the corner
/// interface needs three Locations per PS-read VS parameter, plus two for the
/// barycentrics. `interp` lists every VINTRP (attr, channel mask) the PS
/// program reads, so a later capture shows whether dropping never-interpolated
/// inputs or packing unread channels could fit the device limit. Both are
/// reported, never applied: neither changes the interface today.
fn varying_refusal_detail(
    ctx: u32,
    d: &DrawState,
    ps: Option<(&state::Shader, &opgpu_gcn::cfg::Program)>,
    vertex_limit: u32,
    fragment_limit: u32,
) -> (String, String) {
    let rectlist = d.primitive_type == 17;
    let (vertex, fragment) = crate::shader::varying_components(&d.io, rectlist);
    let mut interp = std::collections::BTreeMap::<u8, u8>::new();
    if let Some((_, p)) = ps {
        for (_, i) in &p.insts {
            if let opgpu_gcn::decode::Body::Vintrp { attr, chan, .. } = i.body {
                *interp.entry(attr).or_default() |= 1 << (chan & 3);
            }
        }
    }
    let channels: u32 = interp.values().map(|m| m.count_ones()).sum();
    let shaders: Vec<_> = d.shaders.iter().map(|s| (s.stage, s.addr)).collect();
    let class = format!("varying ctx={ctx} {shaders:x?} {:#x}", d.io.ps_in_control);
    let detail = format!(
        "varying limit refusal ctx={ctx} shaders={shaders:x?} vs_exports={} num_interp={} read_parameters={} vertex_components={vertex}/{vertex_limit} fragment_components={fragment}/{fragment_limit} interpolated_attrs={} interpolated_channels={channels} packed_vertex_components={} interp(attr->chan_mask)={interp:?}",
        d.io.vs_exports(),
        d.io.ps_inputs(),
        crate::shader::parameter_mask(&d.io).count_ones(),
        interp.len(),
        (3 * channels.div_ceil(4) + 2) * 4,
    );
    (detail, class)
}

fn validate_varying_limits(
    io: &state::ShaderIo,
    rectlist: bool,
    vertex_limit: u32,
    fragment_limit: u32,
) -> Result<(), DrawError> {
    let (vertex, fragment) = crate::shader::varying_components(io, rectlist);
    if vertex > vertex_limit {
        return skip("skipped_maxVertexOutputComponents");
    }
    if fragment > fragment_limit {
        return skip("skipped_maxFragmentInputComponents");
    }
    Ok(())
}

/// The draw a null pixel shader (PS address 0, GNM's null PS) runs: its VS
/// alone. ASSUMED (docs/research/port-drawstate.md): the SPI launches no PS
/// wave for it, so nothing reads the PS interpolation/export registers; they
/// hold CLEAR_STATE or an earlier draw's values and are cleared here, so no
/// stale PS input asks the VS for parameters and no export format applies.
/// The fragment stage is `crate::shader::null_fragment`. Whether the draw has
/// an output at all is decided by `validate_state` (DB only, never CB).
fn vertex_only(d: &DrawState) -> DrawState {
    let mut v = d.clone();
    v.shaders.retain(|s| s.stage != Stage::Ps);
    v.io.ps_input_ena = 0;
    v.io.ps_input_addr = 0;
    v.io.ps_in_control = 0;
    v.io.baryc_cntl = 0;
    v.io.z_format = 0;
    v.io.col_format = 0;
    v.io.ps_input_cntl = Default::default();
    v
}

/// DB_SHADER_CONTROL fields that only a running pixel shader can satisfy:
/// exported Z/stencil/mask, kill, coverage-to-mask and the forced execution
/// controls. Z_ORDER, ALPHA_TO_MASK_DISABLE, DEPTH_BEFORE_SHADER and
/// CONSERVATIVE_Z_EXPORT (meaningful only with a Z export) do not change a
/// draw without a PS. gfx7.json DB_SHADER_CONTROL field definitions.
fn null_ps_shader_control_refusal(control: u32) -> bool {
    use fields::db_shader_control as c;
    let needs_ps = [
        c::Z_EXPORT_ENABLE,
        c::STENCIL_TEST_VAL_EXPORT_ENABLE,
        c::STENCIL_OP_VAL_EXPORT_ENABLE,
        c::KILL_ENABLE,
        c::COVERAGE_TO_MASK_ENABLE,
        c::MASK_EXPORT_ENABLE,
        c::EXEC_ON_HIER_FAIL,
        c::EXEC_ON_NOOP,
    ]
    .iter()
    .fold(0, |m, f| m | f.mask());
    control & needs_ps != 0
}

fn validate_state(regs: &opgpu_pm4::ShadowRegs, d: &DrawState) -> Result<(), DrawError> {
    validate_state_route(regs, d, false)
}

/// [`validate_state`] for a draw whose route may be a layered GS copy draw
/// (`layered`, `draw_gs.rs`): it takes the MRT admission with multi-slice views
/// (`colour::layered_slice_refusal`), and `PA_CL_VS_OUT_CNTL` must select exactly the
/// render-target index from a 4COMP POS1 (`layered_vs_out_cntl`).
pub(super) fn validate_state_route(
    regs: &opgpu_pm4::ShadowRegs,
    d: &DrawState,
    layered: bool,
) -> Result<(), DrawError> {
    // Depth register formats are immaterial with every DB test/write disabled;
    // PS inputs may be allocated but unread. Every effective raster/scissor input
    // must be present, either explicitly written or restored from the installed
    // CI image (READ amdgpu / ASSUMED PS4). Uncovered inputs remain unknown.
    let irrelevant = [
        reg::DB_Z_INFO,
        reg::DB_STENCIL_INFO,
        reg::VGT_PRIMITIVEID_EN,
        reg::SPI_BARYC_CNTL,
    ];
    let cp = [
        reg::DB_RENDER_CONTROL,
        reg::PA_SU_SC_MODE_CNTL,
        reg::VGT_SHADER_STAGES_EN,
        reg::CB_BLEND0_CONTROL,
        reg::PA_SC_WINDOW_OFFSET,
        reg::PA_SC_WINDOW_SCISSOR_TL,
        reg::PA_SC_WINDOW_SCISSOR_BR,
        reg::PA_SC_GENERIC_SCISSOR_TL,
        reg::PA_SC_GENERIC_SCISSOR_BR,
    ];
    if d.missing
        .iter()
        .any(|m| matches!(m,Missing::Reg(r) if cp.contains(r)))
    {
        return skip("skipped_clear_state_raster");
    }
    for missing in &d.missing {
        if let Missing::Reg(r) = missing {
            let absent_depth = d.depth.target.is_none_or(|t| t.z_format() == 0);
            let inactive_stencil = !stencil_used(d);
            if irrelevant.contains(r)
                || absent_depth && [reg::DB_DEPTH_BOUNDS_MIN, reg::DB_DEPTH_BOUNDS_MAX].contains(r)
                || inactive_stencil
                    && [
                        reg::DB_STENCIL_CONTROL,
                        reg::DB_STENCILREFMASK,
                        reg::DB_STENCILREFMASK_BF,
                        reg::DB_STENCIL_READ_BASE,
                        reg::DB_STENCIL_WRITE_BASE,
                    ]
                    .contains(r)
                || *r == reg::DB_STENCILREFMASK_BF
                    && effective_depth_control(d) & fields::db_depth_control::BACKFACE_ENABLE.mask()
                        == 0
            {
                continue;
            }
        }
        return skip("skipped_missing_draw_state");
    }
    if !d.unknown.is_empty() {
        return skip("skipped_unknown_draw_state");
    }
    if d.depth.depth_control != 0
        && [reg::DB_Z_INFO, reg::DB_STENCIL_INFO].iter().any(|r| {
            regs.get(*r).is_none()
                && (*r != reg::DB_STENCIL_INFO || d.depth.stencil_test() || s_clear(d))
        })
    {
        return skip("skipped_missing_depth_target_state");
    }
    // Comparison functions and backface selection cannot run while their
    // tests are disabled. With no DB target the disabled-Z write bit has no
    // destination either. Keep bounds/tests, colour gating and reserved bits
    // outside this no-depth path (GFX7 DB_DEPTH_CONTROL field definitions).
    let inactive_depth = fields::db_depth_control::ZFUNC.mask()
        | fields::db_depth_control::BACKFACE_ENABLE.mask()
        | fields::db_depth_control::STENCILFUNC.mask()
        | fields::db_depth_control::STENCILFUNC_BF.mask();
    let depth_bits = inactive_depth
        | fields::db_depth_control::Z_ENABLE.mask()
        | fields::db_depth_control::Z_WRITE_ENABLE.mask()
        | fields::db_depth_control::STENCIL_ENABLE.mask()
        | fields::db_depth_control::DEPTH_BOUNDS_ENABLE.mask();
    if !z_test(d) && z_write(d) && d.depth.target.is_some() {
        return skip("skipped_depth_stencil");
    }
    if effective_depth_control(d) & !depth_bits != 0 {
        return skip("skipped_depth_stencil");
    }
    depth_bounds(d)?;
    validate_db_render(d, regs)?;
    stencil_state(d)?;
    resolve_depth(d)?;
    htile::Layout::resolve(regs, d)?;
    if d.targets.is_empty() && !db_output(d) {
        return Ok(());
    }
    if d.null_ps {
        // No PS wave exports colour. What the CB would write for an enabled
        // target is not specified; refuse it instead of guessing.
        if !d.targets.is_empty() {
            return skip("skipped_null_ps_colour_output");
        }
        if null_ps_shader_control_refusal(d.depth.shader_control) {
            return skip("skipped_null_ps_shader_control");
        }
    }
    let mrt = colour::is_mrt(d) || layered;
    if mrt {
        colour::validate_mrt(d, regs.get(0xa2dc), layered)?;
    }
    // Host storage of the one admitted colour attachment (RGBA8 or S35 3a).
    let storage = d
        .targets
        .first()
        .filter(|_| !mrt)
        .and_then(colour::target_storage);
    if let Some(reason) = d
        .targets
        .first()
        .filter(|_| !mrt)
        .and_then(|t| target_format_refusal(t, d.blend.color_control))
    {
        return skip(reason);
    }
    if let Some(t) = d.targets.first().filter(|_| !mrt) {
        // READ: CIK CB_COLOR0_INFO.BLEND_OPT_DONT_RD_DST[22:20] and
        // BLEND_OPT_DISCARD_PIXEL[25:23]. AUTO (0) and FORCE_OPT_DISABLE (1)
        // preserve Vulkan's ordinary blend equation. Modes 2..7 force extra
        // destination-read/pixel-discard effects based on the blend inputs.
        // Inactive blending (also BLEND_BYPASS) makes these hints irrelevant.
        // https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/programmer-references/CIK_3D_registers_v2.pdf
        if t.blend_enabled()
            && (fields::cb_color0_info::BLEND_OPT_DONT_RD_DST.get(t.info) >= 2
                || fields::cb_color0_info::BLEND_OPT_DISCARD_PIXEL.get(t.info) >= 2)
        {
            return skip("skipped_CB_COLOR0_INFO_BLEND_OPT");
        }
        opgpu_vulkan::BlendState::decode(t.blend, !t.blend_enabled()).map_err(DrawError::Skip)?;
    }
    if !d.null_ps && d.io.z_format != 0 {
        validate_depth_export(d, regs)?;
    }
    match (d.targets.first(), storage) {
        // No PS: no interpolated input and no export format (vertex_only).
        _ if d.null_ps => {
            if d.io.ps_inputs() != 0 || !pos_format_admitted(d.io.pos_format) {
                return skip("skipped_graphics_io");
            }
        }
        // validate_mrt checked every attached slot's export format.
        _ if mrt => {
            if d.io.ps_inputs() > 32 || !pos_format_admitted(d.io.pos_format) {
                return skip("skipped_graphics_io");
            }
        }
        (Some(t), Some(format)) if format != opgpu_vulkan::ColourFormat::Bgra8 => {
            colour::validate(
                t,
                format,
                d.io.col_format,
                colour::effective_alpha_to_mask(d, regs.get(0xa2dc)),
            )?;
            if d.io.ps_inputs() > 32 || !pos_format_admitted(d.io.pos_format) {
                return skip("skipped_graphics_io");
            }
        }
        _ => {
            if d.io.ps_inputs() > 32
                || !pos_format_admitted(d.io.pos_format)
                || !matches!(d.io.col_format, 4 | 9)
            {
                return skip("skipped_graphics_io");
            }
        }
    }
    if d.io.ps_input_ena & 0xf00 != 0 && d.io.baryc_cntl & ((3 << 16) | (1 << 20)) != 0 {
        return skip("skipped_pixel_position_location");
    }
    if d.io.ps_inputs() != 0 {
        if d.io.vs_out_config & !0x3e != 0
            || d.io.ps_in_control & !0x403f != 0
            || d.io.baryc_cntl & !(1 << 24) != 0
            || d.raster.su_sc_mode_cntl & (1 << 20) != 0
        {
            return skip("skipped_interpolation_state");
        }
        let count = ((d.io.vs_out_config >> 1) & 31) + 1;
        for &ctl in &d.io.ps_input_cntl[..d.io.ps_inputs() as usize] {
            if ctl & !(31 | (1 << 10)) != 0 || ctl & 31 >= count {
                return skip("skipped_SPI_PS_INPUT_CNTL");
            }
        }
    }
    if regs.get(0xa083) != Some(0xffff) {
        return skip("skipped_cliprect_rule");
    }
    pixel_center_offset(regs)?;
    if layered {
        layered_vs_out_cntl(d)?;
        validate_raster(&state::Raster {
            vs_out_cntl: 0,
            ..d.raster
        })?;
    } else {
        validate_raster(&d.raster)?;
    }
    if d.raster.sc_mode_cntl_0 & 1 != 0 {
        // Vulkan's one sample is at pixel center. With MSAA enabled GFX7's
        // programmed sample-0 locations and the parity-specific masks matter.
        // Nonzero locations or a disabled sample need additional raster logic.
        for r in [0xa2fe, 0xa302, 0xa306, 0xa30a] {
            if !regs.get(r).is_some_and(|v| v & 255 == 0) {
                return skip("skipped_PA_SC_AA_SAMPLE_LOCS_single_sample");
            }
        }
        for r in [0xa30e, 0xa30f] {
            if !regs.get(r).is_some_and(|v| v & 0x10001 == 0x10001) {
                return skip("skipped_PA_SC_AA_MASK_single_sample");
            }
        }
    }
    if d.viewport.vte_cntl != 0x43f || d.viewport.clip_cntl & !(1 << 19) != 0 {
        return skip("skipped_viewport_clip");
    }
    let (x, y, w, h) = d.viewport.rect();
    let (a, b) = d.viewport.depth_range();
    if [x, y, w, h, a, b].iter().any(|x| !x.is_finite())
        || w <= 0.0
        || h == 0.0
        || !(0.0..=1.0).contains(&a)
        || !(0.0..=1.0).contains(&b)
    {
        return skip("skipped_viewport_range");
    }
    pixel_depth_inputs(d)?;
    // Window-relative scissors require raw TL flags, retained in the shadow.
    for r in [reg::PA_SC_WINDOW_SCISSOR_TL, reg::PA_SC_GENERIC_SCISSOR_TL] {
        if regs.get(r).unwrap() & 0x80000000 == 0 && d.scissors.window_offset != (0, 0) {
            return skip("skipped_scissor_offset");
        }
    }
    Ok(())
}

/// The exact subset of `POS_Z_FLOAT` / `POS_W_FLOAT` (`SPI_PS_INPUT_ENA` bits 10/11),
/// which the PS reads as Vulkan `FragCoord.z` and `1 / FragCoord.w` (`shader.rs`).
/// Runs after the pixel-centre location (`SPI_BARYC_CNTL`), single-sample and
/// `PA_CL_VTE_CNTL == 0x43f` checks of `validate_state`. Sources and the residual
/// host interpolation precision: `docs/research/s35-ps-pos-zw.md`.
pub(crate) fn pixel_depth_inputs(d: &DrawState) -> Result<(), DrawError> {
    use fields::pa_su_sc_mode_cntl as su;
    use fields::spi_ps_input_ena as e;
    let ena = d.io.ps_input_ena;
    if e::POS_Z_FLOAT_ENA.is_set(ena) {
        // Vulkan leaves open whether FragCoord.z includes the depth bias, and no
        // public GCN source says whether POS_Z does.
        let offset = su::POLY_OFFSET_FRONT_ENABLE.mask()
            | su::POLY_OFFSET_BACK_ENABLE.mask()
            | su::POLY_OFFSET_PARA_ENABLE.mask();
        if d.raster.su_sc_mode_cntl & offset != 0 {
            return skip("skipped_pos_z_polygon_offset");
        }
        // GL clip space reaches the host as z' = (z + w) / 2 with a doubled depth
        // scale: the same depth, rounded differently.
        if !fields::pa_cl_clip_cntl::DX_CLIP_SPACE_DEF.is_set(d.viewport.clip_cntl) {
            return skip("skipped_pos_z_clip_space");
        }
        // The host scale is maxDepth - minDepth = (zoffset + zscale) - zoffset;
        // admit only when that difference is the guest's zscale exactly.
        let (near, far) = d.viewport.depth_range();
        if f64::from(far) - f64::from(near) != f64::from(d.viewport.zscale)
            || near != d.viewport.zoffset
        {
            return skip("skipped_pos_z_viewport_scale");
        }
        // PA_SC_VPORT_ZMIN/ZMAX clamp the depth; whether POS_Z sees the clamp is not
        // documented, so admit only ranges the clamp cannot change.
        let (lo, hi) = (near.min(far), near.max(far));
        if !(d.viewport.zmin <= lo && hi <= d.viewport.zmax) {
            return skip("skipped_pos_z_viewport_clamp");
        }
    }
    if e::POS_W_FLOAT_ENA.is_set(ena) {
        // radeonsi si_state_shaders.cpp and radv_shader.c: POS_W_FLOAT requires
        // a perspective barycentric group; without one the value is undefined.
        let persp = e::PERSP_SAMPLE_ENA.mask()
            | e::PERSP_CENTER_ENA.mask()
            | e::PERSP_CENTROID_ENA.mask()
            | e::PERSP_PULL_MODEL_ENA.mask();
        if ena & persp == 0 {
            return skip("skipped_pos_w_without_perspective");
        }
        // Without perspective correction the hardware W is not documented.
        if su::PERSP_CORR_DIS.is_set(d.raster.su_sc_mode_cntl) {
            return skip("skipped_pos_w_perspective_disabled");
        }
        // The backend builds a rectangle's fourth corner as v1 + v2 - v0 in clip
        // space; how GCN fills that corner's W is not documented.
        if d.primitive_type == 17 {
            return skip("skipped_pos_w_rectlist");
        }
    }
    Ok(())
}
/// Triangle-list, no-interpolant, single-sample raster contract. Field definitions
/// are from the MIT Mesa gfx7 catalogue used by drawstate; no per-title policy.
fn validate_raster(r: &state::Raster) -> Result<(), DrawError> {
    let su = r.su_sc_mode_cntl;
    // CULL_FRONT/BACK map directly to Vulkan FRONT/BACK; FACE selects CW.
    // POLYMODE_FRONT/BACK_PTYPE have no effect with POLY_MODE disabled (the
    // captured 0x240 clear). Dual-mode triangle/triangle is ordinary filled
    // rasterization too; asymmetric points/lines need a different pipeline.
    match (su >> 3) & 3 {
        0 => (),
        1 if (su >> 5) & 7 == 2 && (su >> 8) & 7 == 2 => (),
        _ => return skip("skipped_PA_SU_SC_MODE_CNTL_polygon_mode"),
    }
    if su & 0x3800 != 0 {
        return skip("skipped_PA_SU_SC_MODE_CNTL_polygon_offset");
    }
    if su & (1 << 16) != 0 {
        return skip("skipped_PA_SU_SC_MODE_CNTL_window_offset");
    }
    // PROVOKING_VTX_LAST and PERSP_CORR_DIS cannot change a PS with no
    // parameters. MULTI_PRIM_IB_ENA cannot change a direct non-indexed draw.
    if su & !0x003907ff != 0 {
        return skip("skipped_PA_SU_SC_MODE_CNTL_bits");
    }
    // Sample counts are log2(encoded): zero is one sample, not no samples.
    // Centroid/max-distance/EQAA detail controls do not change this no-input,
    // one-detail/one-exposed-sample pipeline. Storage MSAA is refused separately.
    if r.aa_config & 0x00700007 != 0 {
        return skip("skipped_PA_SC_AA_CONFIG_sample_count");
    }
    if r.aa_config & !0x0371e017 != 0 {
        return skip("skipped_PA_SC_AA_CONFIG_bits");
    }
    // MSAA_ENABLE with one sample uses the same single-sample pipeline.
    // VPORT_SCISSOR_ENABLE is consumed by effective_scissor. LINE_STIPPLE is
    // inactive for filled triangles; SEND_UNLIT_STILES_TO_PKR is a work-routing
    // control with no output effect for this side-effect-free, no-input PS.
    if r.sc_mode_cntl_0 & !15 != 0 {
        return skip("skipped_PA_SC_MODE_CNTL_0_bits");
    }
    // Clip/cull distances and misc/viewport/layer/kill exports have real effects
    // and are not provided by this POS0-only graphics ABI. With the register 0 the
    // PA reads no POS1-3 vector, so the ABI drops those exports (pos_format_admitted).
    if r.vs_out_cntl != 0 {
        return skip("skipped_PA_CL_VS_OUT_CNTL_exports");
    }
    Ok(())
}
/// `PA_CL_VS_OUT_CNTL` of a layered GS copy draw: the render-target index from the
/// misc vector and nothing else. `VS_OUT_MISC_SIDE_BUS_ENA` only routes that vector
/// (radv `radv_shader.c` sets it with every misc-vector use); point size, edge flag,
/// viewport index, kill flag and clip/cull distances keep the generic refusal. The
/// layer is POS1.z (Mesa `ac_nir_export_position`), so POS1 must be 4COMP.
fn layered_vs_out_cntl(d: &DrawState) -> Result<(), DrawError> {
    use fields::pa_cl_vs_out_cntl as f;
    let layer = f::USE_VTX_RENDER_TARGET_INDX.mask() | f::VS_OUT_MISC_VEC_ENA.mask();
    if d.raster.vs_out_cntl & !f::VS_OUT_MISC_SIDE_BUS_ENA.mask() != layer {
        return skip("skipped_PA_CL_VS_OUT_CNTL_exports");
    }
    if (d.io.pos_format >> 4) & 0xf != 4 {
        return skip("skipped_gs_layer_pos_format");
    }
    Ok(())
}
/// `SPI_SHADER_POS_FORMAT`: POS0 is 4COMP; POS1-3 (bits 4-15) may hold any
/// `SPI_SHADER_FORMAT` (0 NONE .. 4 4COMP, Mesa `gfx7.json`). The PA consumes POS1 only
/// as the misc vector (`PA_CL_VS_OUT_CNTL.VS_OUT_MISC_VEC_ENA`: point size, edge flag,
/// render-target and viewport index) and POS2-3 only as clip/cull distances
/// (`VS_OUT_CCDIST0/1_VEC_ENA`); radeonsi `si_get_vs_out_cntl` and radv
/// `radv_get_num_pos_exports` export POS1-3 exactly for those uses. `validate_raster`
/// admits only `PA_CL_VS_OUT_CNTL == 0`, so admitted POS1-3 exports have no consumer
/// and the graphics ABI drops them (`shader.rs`, `GraphicsAbi::export`).
fn pos_format_admitted(pos_format: u32) -> bool {
    pos_format & 0xf == 4
        && pos_format >> 16 == 0
        && (1..4).all(|n| (pos_format >> (4 * n)) & 0xf <= 4)
}
fn effective_scissor(d: &DrawState) -> [u32; 4] {
    let (width, height) = if let Some(t) = d.targets.first() {
        (t.pitch_px(), t.height_px())
    } else {
        let depth = d.depth.target.as_ref().unwrap();
        (depth.pitch_px(), depth.height_px())
    };
    scissor_within(d, width, height)
}
/// The guest scissor rectangles clamped to a `width` x `height` framebuffer.
fn scissor_within(d: &DrawState, width: u32, height: u32) -> [u32; 4] {
    let mut s = d
        .scissors
        .screen
        .intersect(d.scissors.window)
        .intersect(d.scissors.generic);
    if d.scissors.viewport_enable {
        s = s.intersect(d.scissors.viewport);
    }
    s.x1 = s.x1.min(width);
    s.y1 = s.y1.min(height);
    [
        s.x0,
        s.y0,
        s.x1.saturating_sub(s.x0),
        s.y1.saturating_sub(s.y0),
    ]
}
/// Vulkan uses BGRA8 for its retained image. NORMAL RGBA targets need a
/// reversible conversion at upload/writeback, including RTT sampled through T#.
fn convert_component_order(pixels: &mut [u8], swap: u32) {
    if swap == 0 {
        for p in pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
    }
}

// READ: AMD CIK 3D Register Reference v1, PA_SU_VTX_CNTL, pp.66-67.
// https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/programmer-references/CIK_3D_registers_v2.pdf
// PIX_CENTER selects the incoming vertex convention; the rasterizer's sample
// stays at .5. Translate the viewport origin AFTER its negative-height mapping,
// leaving the clip volume, scissor and fragment-position input unchanged.
fn pixel_center_offset(regs: &opgpu_pm4::ShadowRegs) -> Result<f32, DrawError> {
    let vtx = regs
        .get(0xa2f9)
        .ok_or(DrawError::Skip("skipped_PA_SU_VTX_CNTL_missing"))?;
    // Vulkan exposes neither the float-to-fixed tie rule nor a selectable
    // fractional-bit count. Keep round-to-even/16.8; accepting other encodings
    // as aliases would change edge coverage. Shader snapping would also change
    // clipping and interpolants, so it is not a faithful general substitute.
    if (vtx >> 1) & 3 != 2 {
        return skip("skipped_PA_SU_VTX_CNTL_ROUND_MODE");
    }
    if (vtx >> 3) & 7 != 5 {
        return skip("skipped_PA_SU_VTX_CNTL_QUANT_MODE");
    }
    if vtx & !0x3f != 0 {
        return skip("skipped_PA_SU_VTX_CNTL_bits");
    }
    Ok(if vtx & 1 == 0 { 0.5 } else { 0.0 })
}

fn raster_viewport(regs: &opgpu_pm4::ShadowRegs, d: &DrawState) -> Result<[f32; 4], DrawError> {
    let (x, y, w, h) = d.viewport.rect();
    let offset = pixel_center_offset(regs)?;
    Ok([x + offset, y + offset, w, h])
}

fn z_clear(d: &DrawState) -> bool {
    d.depth.render_control & 1 != 0
}
fn s_clear(d: &DrawState) -> bool {
    d.depth.render_control & 2 != 0
}

// READ: CIK DB_RENDER_CONTROL, DB_DEPTH_CLEAR, DB_STENCIL_CLEAR and
// DB_RENDER_OVERRIDE(2), pp.208,213-216,219; gfx7.json field definitions:
// https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/registers/gfx7.json
// READ: Mesa radeonsi gfx6_clear (si_clear.c) sets these bits and clear values
// around a util_blitter draw. FAST_*_DISABLE only disables acceleration before
// detail rasterization. This is a covered-fragment operation, not an attachment
// load-op clear: clipping, scissor and culling must still apply.
// https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/si_clear.c
fn validate_db_render(d: &DrawState, regs: &opgpu_pm4::ShadowRegs) -> Result<(), DrawError> {
    if d.depth.render_control & !3 != 0 {
        return skip("skipped_depth_render_control");
    }
    if !z_clear(d) && !s_clear(d) {
        return Ok(());
    }
    if d.depth.target.is_some_and(|t| {
        (z_clear(d) && t.view & (1 << 24) != 0) || (s_clear(d) && t.view & (1 << 25) != 0)
    }) {
        return skip("skipped_depth_clear_read_only_view");
    }
    // Only the unambiguous unconditional draw-clear contract is implemented.
    // The public clear-bit descriptions do not specify priority vs failing
    // tests, partial stencil masks or shader kills. Do not guess those forms.
    let control = effective_depth_control(d);
    if (z_test(d) && d.depth.depth_func() != 7)
        || bounds_test(d)
        || (s_test(d)
            && ((control >> 8) & 7 != 7 || (control & 128 != 0 && (control >> 20) & 7 != 7)))
    {
        return skip("skipped_depth_clear_conditional_test");
    }
    if z_clear(d) {
        if !z_test(d) || !z_write(d) {
            return skip("skipped_depth_clear_without_writable_target");
        }
        if regs.get(reg::DB_DEPTH_CLEAR).is_none() {
            return skip("skipped_depth_clear_missing_value");
        }
        if !d.depth.depth_clear.is_finite() || !(0.0..=1.0).contains(&d.depth.depth_clear) {
            return skip("skipped_depth_clear_value_range");
        }
    }
    if s_clear(d) {
        if !s_test(d) {
            return skip("skipped_stencil_clear_without_writable_target");
        }
        if regs.get(reg::DB_STENCIL_CLEAR).is_none() {
            return skip("skipped_stencil_clear_missing_value");
        }
        if (d.depth.stencil_ref_mask >> 16) & 255 != 255
            || (control & 128 != 0 && (d.depth.stencil_ref_mask_bf >> 16) & 255 != 255)
        {
            return skip("skipped_stencil_clear_write_mask");
        }
    }
    if d.depth.shader_control & ((1 << 6) | (1 << 12)) != 0 {
        return skip("skipped_depth_clear_shader_order");
    }
    if !db_render_override_inert(regs) {
        return skip("skipped_depth_clear_render_override");
    }
    Ok(())
}

/// A pixel shader depth export the DB consumes: SPI_SHADER_Z_FORMAT and
/// DB_SHADER_CONTROL.Z_EXPORT_ENABLE (`validate_depth_export` admits it).
fn depth_export(d: &DrawState) -> bool {
    !d.null_ps
        && d.io.z_format != 0
        && fields::db_shader_control::Z_EXPORT_ENABLE.is_set(d.depth.shader_control)
}

/// ADR-019 amendment 2026-12-09 "pixel-shader depth export into 16-bit
/// depth" (S35 ln30, `docs/research/s35-zexport.md`): the admitted subset of
/// a pixel shader depth export. Everything else refuses by name. The program
/// side (one 32_R `exp mrtz` on every path, no EXEC write, no call) is
/// `draw_programs::depth_export_proof`.
fn validate_depth_export(d: &DrawState, regs: &opgpu_pm4::ShadowRegs) -> Result<(), DrawError> {
    use fields::db_shader_control as c;
    let control = d.depth.shader_control;
    // SPI exports a depth the DB ignores: no contract for that pairing.
    if !c::Z_EXPORT_ENABLE.is_set(control) {
        return skip("skipped_depth_export_disabled");
    }
    // SPI_SHADER_Z_FORMAT 32_R: the depth is the X component.
    if d.io.z_format != 1 {
        return skip("skipped_depth_export_format");
    }
    if c::STENCIL_TEST_VAL_EXPORT_ENABLE.is_set(control)
        || c::STENCIL_OP_VAL_EXPORT_ENABLE.is_set(control)
        || c::MASK_EXPORT_ENABLE.is_set(control)
    {
        return skip("skipped_depth_export_stencil_or_mask");
    }
    // Late Z only. With a shader depth export the DB cannot test early, so
    // EARLY_Z_THEN_LATE_Z tests late as well (Mesa radeonsi
    // si_state_shaders.cpp programs it for depth-writing pixel shaders;
    // only forced early tests override the order). Forced early Z
    // (DEPTH_BEFORE_SHADER), re-Z and conservative depth exports refuse.
    let order = c::Z_ORDER.get(control);
    if c::DEPTH_BEFORE_SHADER.is_set(control)
        || c::CONSERVATIVE_Z_EXPORT.get(control) != 0
        || !matches!(order, 0 | 1)
    {
        return skip("skipped_depth_export_order");
    }
    if z_clear(d) || s_clear(d) {
        return skip("skipped_depth_export_clear");
    }
    // The gap is for Z_16 targets. Z_32_FLOAT stores the clamped float as
    // is; that exact route (denormals, host flushing) is not implemented.
    match d.depth.target.map(|t| t.z_format()) {
        Some(1) if db_active(d) => (),
        Some(3) => return skip("skipped_depth_export_z32_float"),
        _ => return skip("skipped_depth_export_target"),
    }
    // Whether the DB offsets an exported depth is not documented.
    {
        use fields::pa_su_sc_mode_cntl as su;
        let offset = su::POLY_OFFSET_FRONT_ENABLE.mask()
            | su::POLY_OFFSET_BACK_ENABLE.mask()
            | su::POLY_OFFSET_PARA_ENABLE.mask();
        if d.raster.su_sc_mode_cntl & offset != 0 {
            return skip("skipped_depth_export_polygon_offset");
        }
    }
    // FORCE_SHADER_Z_ORDER and DISABLE_VIEWPORT_CLAMP among others. Also
    // FORCE_HIZ_ENABLE (bits 1:0) = FORCE_ENABLE, which the inert mask allows
    // for other draws: whether forced HiZ culls on the rasterized Z range
    // instead of the exported depth is not documented.
    if !db_render_override_inert(regs) || regs.get(0xa003).unwrap_or(0) & 3 == 1 {
        return skip("skipped_depth_export_render_override");
    }
    // The DB clamps the export to [ZMIN, ZMAX]; the clamped depth must lie in
    // the host viewport's depth range, outside which Vulkan leaves a
    // fragment depth undefined (no depth clamp is enabled on the host).
    let (zmin, zmax) = (d.viewport.zmin, d.viewport.zmax);
    let (near, far) = d.viewport.depth_range();
    if !(0.0 <= zmin && zmin <= zmax && zmax <= 1.0)
        || !(near.min(far) <= zmin && zmax <= near.max(far))
    {
        return skip("skipped_depth_export_viewport_clamp");
    }
    Ok(())
}

/// Whether DB_RENDER_OVERRIDE/OVERRIDE2 hold only controls that do not change
/// what a DB clear or in-place decompress writes.
fn db_render_override_inert(regs: &opgpu_pm4::ShadowRegs) -> bool {
    let over = regs.get(0xa003).unwrap_or(0);
    let over2 = regs.get(0xa004).unwrap_or(0);
    // Only optimization/queue controls and FORCE_COLOR_KILL are inert here.
    // FORCE_SHADER_Z_ORDER, viewport-clamp disabling and forced validity/dirty
    // or compression preservation need further contracts, so remain named.
    let allowed = 0x3f | (0x1ff << 7) | (0x1ff << 17);
    !(over & !allowed != 0
        || [0, 2, 4, 13].iter().any(|shift| (over >> shift) & 3 == 3)
        || over2 & !(0x7f | (1 << 8) | (1 << 10) | (1 << 23)) != 0)
}

fn resolve_depth(d: &DrawState) -> Result<Option<opgpu_surface::resolve::Resolved>, DrawError> {
    if !db_active(d) {
        return Ok(None);
    }
    let target = d
        .depth
        .target
        .as_ref()
        .ok_or(DrawError::Skip("skipped_depth_stencil"))?;
    if !matches!(target.z_format(), 1 | 3)
        || (stencil_used(d) && (target.z_format(), target.stencil_format()) != (3, 1))
    {
        return skip("skipped_depth_target_format");
    }
    // A DB_DEPTH_VIEW slice range other than the single slice 0 (array or cube
    // depth, layered rendering) is a view gap, not a format gap (S35 ln19).
    if target.slices() != (0, 1) {
        return skip("skipped_depth_target_slices");
    }
    if !target.size_consistent() {
        return skip("skipped_depth_target_slice_size");
    }
    if z_write(d) && target.z_read_base != target.z_write_base {
        return skip("skipped_depth_separate_read_write_planes");
    }
    let surface = opgpu_surface::resolve::depth_plane(&Tables::liverpool(RowSize::Kib2), target)
        .map_err(|_| DrawError::Skip("skipped_depth_target_layout"))?;
    if !(u64::from(target.z_read_base) << 8).is_multiple_of(u64::from(surface.levels[0].base_align))
    {
        return skip("skipped_depth_read_base_swizzle");
    }
    validate_depth_storage(&surface, false)?;
    if stencil_used(d) {
        resolve_stencil(d)?;
    }
    Ok(Some(surface))
}

// Bounded tiled baselines plus linear upload/readback copies. This is a host
// allocation budget, not a GFX7 dimension or format restriction.
const DEPTH_PLANE_BUDGET: u64 = 256 * 1024 * 1024;
fn validate_depth_storage(
    surface: &opgpu_surface::resolve::Resolved,
    stencil: bool,
) -> Result<(), DrawError> {
    // HTILE admission/decoding lives in draw_htile. Other metadata keeps its
    // original refusal. In particular combined stencil HTILE is not raw S8.
    let mut metadata = surface.metadata;
    metadata.htile = false;
    if metadata != Default::default() {
        return skip(if stencil {
            "skipped_stencil_target_metadata"
        } else {
            "skipped_depth_target_metadata"
        });
    }
    if surface.bytes > DEPTH_PLANE_BUDGET {
        return skip(if stencil {
            "skipped_stencil_target_resource_budget"
        } else {
            "skipped_depth_target_resource_budget"
        });
    }
    Ok(())
}
// READ: AMD CIK 3D Register Reference v1, DB_DEPTH_CONTROL, p.208:
// Z_ENABLE, STENCIL_ENABLE and DEPTH_BOUNDS_ENABLE are treated as disabled
// when their respective buffer is absent. FORMAT=0 is the invalid surface
// (DB_Z_INFO / DB_STENCIL_INFO). Base zero is not a substitute for FORMAT=0.
// https://docs.amd.com/v/u/en-US/CIK_3D_registers_v2
// Public AMD-authored copy, searchable DB_DEPTH_CONTROL table:
// https://www.scribd.com/document/622467575/CIK-3D-registers-v2
// READ: CIK DB_DEPTH_VIEW.Z_READ_ONLY prevents Z writes without disabling
// the depth test, regardless of DB_DEPTH_CONTROL.Z_WRITE_ENABLE.
// https://docs.amd.com/v/u/en-US/CIK_3D_registers_v2
fn effective_depth_control(d: &DrawState) -> u32 {
    let mut control = d.depth.depth_control;
    if d.depth.target.is_none_or(|t| t.z_format() == 0) {
        control &= !(fields::db_depth_control::Z_ENABLE.mask()
            | fields::db_depth_control::Z_WRITE_ENABLE.mask()
            | fields::db_depth_control::DEPTH_BOUNDS_ENABLE.mask());
    }
    if d.depth.target.is_none_or(|t| t.stencil_format() == 0) {
        control &= !fields::db_depth_control::STENCIL_ENABLE.mask();
    }
    if d.depth
        .target
        .is_some_and(|t| fields::db_depth_view::Z_READ_ONLY.is_set(t.view))
    {
        control &= !fields::db_depth_control::Z_WRITE_ENABLE.mask();
    }
    control
}
fn z_test(d: &DrawState) -> bool {
    effective_depth_control(d) & 2 != 0
}
/// DEPTH_BOUNDS_ENABLE with a Z plane (S35 ln19).
fn bounds_test(d: &DrawState) -> bool {
    fields::db_depth_control::DEPTH_BOUNDS_ENABLE.is_set(effective_depth_control(d))
}
// READ: CIK DB_DEPTH_CONTROL.DEPTH_BOUNDS_ENABLE and DB_DEPTH_BOUNDS_MIN/MAX
// (32-bit floats), p.208-209: the DB tests the depth already stored at the
// pixel against [MIN, MAX], independently of Z_ENABLE.
// https://docs.amd.com/v/u/en-US/CIK_3D_registers_v2
// READ: Mesa programs exactly these registers for the API tests, whose
// definitions compare the stored depth: radeonsi si_create_dsa_state /
// si_pm4_emit_dsa (DEPTH_BOUNDS_ENABLE, fui(depth_bounds_min/max)) and RADV
// radv_emit_depth_stencil_state (S_028800_DEPTH_BOUNDS_ENABLE and
// R_028020/R_028024 from depthBoundsTestEnable/minDepthBounds/maxDepthBounds).
// Vulkan "Depth Bounds Test" compares the attachment's stored value; the
// MoltenVK GPU test (setup_depth_bounds_gpu_test_the_stored_depth) checks it.
// https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/si_state.c
// https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/vulkan/radv_cmd_buffer.c
// Vulkan requires both bounds in [0, 1] without
// VK_EXT_depth_range_unrestricted; other values refuse by name.
fn depth_bounds(d: &DrawState) -> Result<Option<[f32; 2]>, DrawError> {
    if !bounds_test(d) {
        return Ok(None);
    }
    let (min, max) = d.depth.bounds;
    if ![min, max].iter().all(|v| (0.0..=1.0).contains(v)) {
        return skip("skipped_depth_bounds_range");
    }
    Ok(Some([min, max]))
}
fn z_write(d: &DrawState) -> bool {
    effective_depth_control(d) & 4 != 0
}
fn s_test(d: &DrawState) -> bool {
    effective_depth_control(d) & 1 != 0
}
// A declared S8 format does not activate stencil accesses. Keep resolution,
// alias tracking, retained-frame identity and Vulkan attachment format together.
fn stencil_used(d: &DrawState) -> bool {
    s_test(d) || s_clear(d)
}
fn db_active(d: &DrawState) -> bool {
    z_test(d) || s_test(d) || bounds_test(d)
}
/// Whether the DB produces any output: an enabled test, or a depth/stencil
/// clear enable. `validate_db_render` admits a clear only together with its
/// writable test, so the clear terms decide nothing today; they keep a clear
/// draw from ever reading as a draw without output (S35 ln10).
fn db_output(d: &DrawState) -> bool {
    db_active(d) || z_clear(d) || s_clear(d)
}
fn db_writes(d: &DrawState) -> bool {
    (z_test(d) && z_write(d)) || stencil_writes(d)
}
fn stencil_writes(d: &DrawState) -> bool {
    stencil_state(d).is_ok_and(|state| {
        state.enabled
            && [state.front, state.back].iter().any(|face| {
                face.write_mask != 0
                    && [face.fail_op, face.pass_op, face.depth_fail_op]
                        .iter()
                        .any(|op| op.as_raw() != 0)
            })
    })
}
fn depth_format(d: &DrawState) -> opgpu_vulkan::DepthFormat {
    use opgpu_vulkan::DepthFormat::*;
    match d.depth.target.map(|t| t.z_format()) {
        Some(3) if stencil_used(d) => D32S8,
        Some(3) => D32,
        _ => D16,
    }
}
fn stencil_state(d: &DrawState) -> Result<opgpu_vulkan::StencilState, DrawError> {
    if s_clear(d) {
        // Unconditional, full-mask clears are validated before this translation.
        // Replace with DB_STENCIL_CLEAR, never STENCILTESTVAL or STENCILOPVAL.
        let reference = 0x00ff_ff00 | (d.depth.stencil_clear & 255);
        return opgpu_vulkan::StencilState::decode(
            effective_depth_control(d),
            (3 << 4) | (3 << 16),
            reference,
            reference,
        )
        .map_err(DrawError::Skip);
    }
    // READ: CIK DB_DEPTH_VIEW.STENCIL_READ_ONLY suppresses stencil writes.
    // Mask both faces before decoding so Vulkan tests overlapping primitives
    // against the original stencil, and unused write operations stay inert.
    // https://docs.amd.com/v/u/en-US/CIK_3D_registers_v2
    let read_only = d
        .depth
        .target
        .is_some_and(|t| fields::db_depth_view::STENCIL_READ_ONLY.is_set(t.view));
    let front = if read_only {
        d.depth.stencil_ref_mask & !fields::db_stencilrefmask::STENCILWRITEMASK.mask()
    } else {
        d.depth.stencil_ref_mask
    };
    let back = if read_only {
        d.depth.stencil_ref_mask_bf & !fields::db_stencilrefmask_bf::STENCILWRITEMASK_BF.mask()
    } else {
        d.depth.stencil_ref_mask_bf
    };
    opgpu_vulkan::StencilState::decode(
        effective_depth_control(d),
        d.depth.stencil_control,
        front,
        back,
    )
    .map_err(DrawError::Skip)
}
fn resolve_stencil(d: &DrawState) -> Result<opgpu_surface::resolve::Resolved, DrawError> {
    let target = d
        .depth
        .target
        .as_ref()
        .ok_or(DrawError::Skip("skipped_stencil_without_attachment"))?;
    if target.stencil_format() != 1 {
        return skip("skipped_stencil_without_attachment");
    }
    if stencil_writes(d) && target.stencil_read_base != target.stencil_write_base {
        return skip("skipped_stencil_separate_read_write_planes");
    }
    let surface = opgpu_surface::resolve::stencil_plane(&Tables::liverpool(RowSize::Kib2), target)
        .map_err(|_| DrawError::Skip("skipped_stencil_target_layout"))?;
    if !(u64::from(target.stencil_read_base) << 8)
        .is_multiple_of(u64::from(surface.levels[0].base_align))
    {
        return skip("skipped_stencil_read_base_swizzle");
    }
    validate_depth_storage(&surface, true)?;
    Ok(surface)
}
#[derive(Clone)]
struct StencilFrame {
    surface: opgpu_surface::resolve::Resolved,
    read_base: u64,
    tiled: Vec<u8>,
}
#[derive(Clone)]
struct DepthFrame {
    attachment: Option<opgpu_vulkan::SurfaceResult>,
    htile: Option<htile::Frame>,
    stencil: Option<StencilFrame>,
    write_depth: bool,
    write_stencil: bool,
    source: Option<opgpu_vulkan::SurfaceSource>,
    plane_sources: Vec<(usize, opgpu_vulkan::ImportedRange)>,
    result: Option<opgpu_vulkan::SurfaceResult>,
    gpu_tiled: bool,
    surface: opgpu_surface::resolve::Resolved,
    tiled: Vec<u8>,
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}
impl DepthFrame {
    fn transfer_plan(
        &self,
        width: u32,
        height: u32,
        defer: bool,
    ) -> Result<opgpu_vulkan::TransferPlan, String> {
        let mut plan = opgpu_vulkan::TransferPlan::depth_planes(
            self.surface.levels[0].layout,
            self.stencil.as_ref().map(|s| s.surface.levels[0].layout),
            width,
            height,
        )?;
        plan.attachment = self.attachment;
        plan.source = self.source;
        if self.source.is_none() {
            plan.plane_sources = self.plane_sources.clone();
        }
        plan.depth_clear = if matches!(self.source, Some(opgpu_vulkan::SurfaceSource::Native(_))) {
            None
        } else {
            self.htile.as_ref().and_then(|h| h.clear)
        };
        if defer {
            plan.htile_bytes = self.htile.as_ref().map_or(0, |h| h.layout.bytes);
        }
        Ok(plan)
    }

    // Guest byte authority follows writes, not the logical native LOAD contents.
    fn byte_plane_writes(&self) -> Vec<bool> {
        Some(self.write_depth)
            .into_iter()
            .chain(self.stencil.as_ref().map(|_| self.write_stencil))
            .chain(self.htile.as_ref().map(|_| self.write_depth))
            .collect()
    }
    fn publication_aliases(&self, maps: &Mappings, ctx: u32) -> Result<Vec<(u64, u64)>, Fault> {
        let mut aliases = Vec::new();
        if self.write_depth {
            aliases.extend(maps.read_aliases(
                ctx,
                self.surface.base,
                self.surface.bytes as usize,
            )?);
            if let Some(h) = &self.htile {
                aliases.extend(maps.read_aliases(ctx, h.layout.base, h.layout.bytes)?);
            }
        }
        if let Some(s) = self.stencil.as_ref().filter(|_| self.write_stencil) {
            aliases.extend(maps.read_aliases(ctx, s.surface.base, s.surface.bytes as usize)?);
        }
        Ok(aliases)
    }

    fn load(
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
        surface: opgpu_surface::resolve::Resolved,
        htile_layout: Option<htile::Layout>,
        width: u32,
        height: u32,
        host: &mut HostStats,
        gpu_tiled: bool,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<Self, DrawError> {
        let htile = htile_layout
            .map(|layout| htile::Frame::load(layout, maps, backing, ctx, d, &surface))
            .transpose()?;
        let stencil_surface = if stencil_used(d) {
            Some(resolve_stencil(d)?)
        } else {
            None
        };
        let gpu_tiled = if !gpu_tiled {
            host.cpu_depth_tiling_control += 1;
            false
        } else if opgpu_vulkan::TransferPlan::depth_planes(
            surface.levels[0].layout,
            stencil_surface.as_ref().map(|s| s.levels[0].layout),
            width,
            height,
        )
        .is_err()
        {
            host.cpu_depth_tiling_plan += 1;
            false
        } else {
            true
        };
        let level = &surface.levels[0];
        if width > level.pitch || height > level.height {
            return skip("skipped_depth_target_extent");
        }
        let read_base = u64::from(d.depth.target.unwrap().z_read_base) << 8;
        let size = surface.bytes as usize;
        let source = if gpu_tiled
            && stencil_surface.is_none()
            && htile.is_none()
            && size.is_multiple_of(4)
        {
            if let Some(gpu) = gpu {
                let read = import_range(maps, backing, gpu, ctx, read_base, size, false)?;
                let writable = !z_write(d)
                    || import_range(maps, backing, gpu, ctx, surface.base, size, true)?.is_some();
                read.filter(|_| writable)
                    .map(opgpu_vulkan::SurfaceSource::Imported)
            } else {
                None
            }
        } else {
            None
        };
        let mut plane_sources = Vec::new();
        if gpu_tiled && source.is_none() {
            if let Some(gpu) = gpu {
                let mut ranges = vec![(0, read_base, size)];
                let mut offset = size;
                if let Some(s) = &stencil_surface {
                    ranges.push((
                        offset,
                        u64::from(d.depth.target.unwrap().stencil_read_base) << 8,
                        s.bytes as usize,
                    ));
                    offset += s.bytes as usize;
                }
                if let Some(h) = &htile {
                    ranges.push((offset, h.layout.base, h.layout.bytes));
                }
                for (offset, base, len) in ranges {
                    if let Some(range) = import_range(maps, backing, gpu, ctx, base, len, false)? {
                        plane_sources.push((offset, range));
                    } else {
                        plane_sources.clear();
                        break;
                    }
                }
            }
        }
        let imported = source.is_some() || !plane_sources.is_empty();
        let mut tiled = vec![0; if imported { 0 } else { size }];
        if !imported {
            let started = std::time::Instant::now();
            maps.read(backing, ctx, read_base, &mut tiled)?;
            let elapsed = started.elapsed().as_micros() as u64;
            host.refresh_us += elapsed;
            host.target_load_read_us += elapsed;
        }
        if z_write(d) {
            maps.check_write(backing, ctx, surface.base, size)?;
        }
        if let Some(clear) = htile.as_ref().filter(|_| !gpu_tiled).and_then(|h| h.clear) {
            for word in tiled.chunks_exact_mut(4) {
                word.copy_from_slice(&clear.to_le_bytes());
            }
        }
        let mut pixels = if gpu_tiled {
            tiled.clone()
        } else {
            let mut pixels = vec![
                0;
                width as usize
                    * height as usize
                    * (level.layout.surface().element_bytes as usize)
            ];
            let started = std::time::Instant::now();
            level
                .layout
                .detile(&tiled, width, height, 1, &mut pixels)
                .map_err(|_| DrawError::Skip("skipped_depth_target_detile"))?;
            let elapsed = started.elapsed().as_micros() as u64;
            host.tiling_us += elapsed;
            host.depth_detile_us += elapsed;
            pixels
        };
        // READ: Mesa ac_descriptors.c, ac_init_ds_surface, GFX6-8 DB bases;
        // depth and S8 are independent tiled planes, not interleaved pixels.
        // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/common/ac_descriptors.c
        let stencil = if let Some(surface) = stencil_surface {
            let read_base = u64::from(d.depth.target.unwrap().stencil_read_base) << 8;
            let mut tiled = vec![0; if imported { 0 } else { surface.bytes as usize }];
            if !imported {
                let started = std::time::Instant::now();
                maps.read(backing, ctx, read_base, &mut tiled)?;
                host.stencil_read_us += started.elapsed().as_micros() as u64;
            }
            if stencil_writes(d) {
                maps.check_write(backing, ctx, surface.base, surface.bytes as usize)?;
            }
            if gpu_tiled {
                pixels.extend_from_slice(&tiled);
            } else {
                let started = std::time::Instant::now();
                let mut linear = vec![0; width as usize * height as usize];
                surface.levels[0]
                    .layout
                    .detile(&tiled, width, height, 1, &mut linear)
                    .map_err(|_| DrawError::Skip("skipped_stencil_target_detile"))?;
                let elapsed = started.elapsed().as_micros() as u64;
                host.tiling_us += elapsed;
                host.depth_detile_us += elapsed;
                pixels.extend_from_slice(&linear);
            }
            Some(StencilFrame {
                surface,
                read_base,
                tiled,
            })
        } else {
            None
        };
        Ok(Self {
            attachment: None,
            htile,
            stencil,
            plane_sources,
            write_depth: z_test(d) && z_write(d),
            write_stencil: stencil_writes(d),
            source,
            result: None,
            gpu_tiled,
            surface,
            tiled,
            pixels,
            width,
            height,
        })
    }
    fn store(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        pixels: &[u8],
        host: &mut HostStats,
        gpu: Option<&opgpu_vulkan::Vk>,
    ) -> Result<(), DrawError> {
        let _scope = gpu.map(|g| g.host_read_scope("depth_plane_publication"));
        if !self.write_depth && !self.write_stencil {
            if let Some(result) = self.result.take() {
                gpu.ok_or_else(|| gpu_fault("missing imported depth device".into()))?
                    .discard_surface(result);
            }
            return Ok(());
        }
        if let Some(result) = self.result.take() {
            let gpu = gpu.ok_or_else(|| gpu_fault("missing imported depth device".into()))?;
            let published = (|| -> Result<(), DrawError> {
                let size = self.surface.bytes as usize;
                let mut planes = Vec::new();
                let mut imported = true;
                if self.write_depth {
                    if let Some(destination) =
                        import_range(maps, backing, gpu, ctx, self.surface.base, size, true)?
                    {
                        planes.push((0, destination, false));
                    } else {
                        imported = false;
                    }
                    if let Some(h) = &self.htile {
                        maps.check_write(backing, ctx, h.layout.base, h.layout.bytes)?;
                    }
                }
                if let Some(s) = self.stencil.as_ref().filter(|_| self.write_stencil) {
                    if let Some(destination) = import_range(
                        maps,
                        backing,
                        gpu,
                        ctx,
                        s.surface.base,
                        s.surface.bytes as usize,
                        true,
                    )? {
                        planes.push((size, destination, false));
                    } else {
                        imported = false;
                    }
                }
                if let Some(h) = self.htile.as_ref().filter(|_| self.write_depth) {
                    // Metadata publication reads current words for CPU-wins.
                    for (id, off, len) in maps.read_segments(ctx, h.layout.base, h.layout.bytes)? {
                        backing.check(id, off, len, false).map_err(gpu_fault)?;
                    }
                    if let Some(destination) =
                        import_range(maps, backing, gpu, ctx, h.layout.base, h.layout.bytes, true)?
                    {
                        let offset = size
                            + self
                                .stencil
                                .as_ref()
                                .map_or(0, |s| s.surface.bytes as usize);
                        planes.push((offset, destination, true));
                    } else {
                        imported = false;
                    }
                }
                if imported {
                    let writes = if opgpu_vhost::write_tracking::enabled() {
                        let mut spans = Vec::new();
                        if self.write_depth {
                            spans.extend(maps.write_segments(ctx, self.surface.base, size)?);
                            if let Some(h) = &self.htile {
                                spans.extend(maps.write_segments(
                                    ctx,
                                    h.layout.base,
                                    h.layout.bytes,
                                )?);
                            }
                        }
                        if let Some(s) = self.stencil.as_ref().filter(|_| self.write_stencil) {
                            spans.extend(maps.write_segments(
                                ctx,
                                s.surface.base,
                                s.surface.bytes as usize,
                            )?);
                        }
                        backing.begin_gpu_write(&spans)
                    } else {
                        None
                    };
                    gpu.publish_surface_planes(result, &planes)
                        .map_err(gpu_fault)?;
                    if let Some(writes) = writes {
                        writes.complete();
                    }
                    backing.publish().map_err(gpu_fault)?;
                } else {
                    let baseline = gpu.read_surface_baseline(result).map_err(gpu_fault)?;
                    self.tiled = baseline[..size].to_vec();
                    let mut at = size;
                    if let Some(s) = &mut self.stencil {
                        let end = at + s.surface.bytes as usize;
                        s.tiled = baseline[at..end].to_vec();
                        at = end;
                    }
                    if let Some(h) = &mut self.htile {
                        h.baseline = baseline[at..at + h.layout.bytes].to_vec();
                    }
                    self.pixels = baseline;
                    let output = gpu.read_surface(result).map_err(gpu_fault)?;
                    self.gpu_tiled = true;
                    self.store(maps, backing, ctx, &output, host, Some(gpu))?;
                }
                Ok(())
            })();
            gpu.discard_surface(result);
            return published;
        }
        if self.gpu_tiled {
            let depth_bytes = self.tiled.len();
            let stencil_bytes = self.stencil.as_ref().map_or(0, |s| s.tiled.len());
            let plane_bytes = depth_bytes + stencil_bytes;
            let metadata = self
                .htile
                .as_ref()
                .filter(|h| pixels.len() == plane_bytes + h.layout.bytes);
            if pixels.len() != plane_bytes && metadata.is_none() {
                return Err(gpu_fault("tiled depth/stencil output extent".into()));
            }
            // Validate all outputs before the first guest write, preserving the
            // CPU path's depth, stencil, metadata publication order.
            if self.write_depth {
                maps.check_write(backing, ctx, self.surface.base, depth_bytes)?;
            }
            if let Some(s) = self.stencil.as_ref().filter(|_| self.write_stencil) {
                maps.check_write(backing, ctx, s.surface.base, stencil_bytes)?;
            }
            if let Some(h) = self.htile.as_ref().filter(|_| self.write_depth) {
                maps.check_write(backing, ctx, h.layout.base, h.layout.bytes)?;
            }
            let metadata_started = std::time::Instant::now();
            let metadata_output = metadata
                .map(|h| {
                    let mut current = vec![0; h.layout.bytes];
                    maps.read(backing, ctx, h.layout.base, &mut current)?;
                    // A CPU metadata update supersedes the old interpretation as a
                    // whole word. Preserve it when draining before the next LOAD.
                    let mut output = pixels[plane_bytes..].to_vec();
                    for ((out, now), old) in output
                        .chunks_exact_mut(4)
                        .zip(current.chunks_exact(4))
                        .zip(h.baseline.chunks_exact(4))
                    {
                        if now != old {
                            out.copy_from_slice(now);
                        }
                    }
                    Ok::<_, DrawError>(output)
                })
                .transpose()?;
            if metadata_output.is_some() {
                let elapsed = metadata_started.elapsed().as_micros() as u64;
                host.refresh_us += elapsed;
                host.publication_read_us += elapsed;
            }
            let started = std::time::Instant::now();
            if self.write_depth && (self.htile.is_some() || pixels[..depth_bytes] != self.tiled) {
                self.tiled.copy_from_slice(&pixels[..depth_bytes]);
                maps.write(backing, ctx, self.surface.base, &self.tiled)?;
                host.target_written_bytes += depth_bytes as u64;
            } else if self.write_depth {
                host.unchanged_publications += 1;
            }
            if let Some(s) = self.stencil.as_mut().filter(|_| self.write_stencil) {
                if pixels[depth_bytes..plane_bytes] != s.tiled {
                    s.tiled.copy_from_slice(&pixels[depth_bytes..plane_bytes]);
                    maps.write(backing, ctx, s.surface.base, &s.tiled)?;
                    host.target_written_bytes += stencil_bytes as u64;
                }
            }
            if let Some(h) = self.htile.as_ref().filter(|_| self.write_depth) {
                if let Some(output) = &metadata_output {
                    maps.write(backing, ctx, h.layout.base, output)?;
                    host.target_written_bytes += h.layout.bytes as u64;
                } else {
                    h.store(maps, backing, ctx, host)?;
                }
            }
            host.writeback_us += started.elapsed().as_micros() as u64;
            return Ok(());
        }
        if self.stencil.is_some() || self.surface.format.data_format == 3 {
            let depth_bytes = self.width as usize * self.height as usize * 4;
            if pixels.len()
                != depth_bytes
                    + if self.stencil.is_some() {
                        depth_bytes / 4
                    } else {
                        0
                    }
            {
                return Err(gpu_fault("D32/S8 output extent".into()));
            }
            // Validate every write before publishing either plane. Read-only
            // planes and off-viewport/padded elements keep their original bits.
            if self.write_depth {
                maps.check_write(backing, ctx, self.surface.base, self.tiled.len())?;
            }
            if let Some(stencil) = self.stencil.as_ref().filter(|_| self.write_stencil) {
                maps.check_write(backing, ctx, stencil.surface.base, stencil.tiled.len())?;
            }
            if let Some(htile) = self.htile.as_ref().filter(|_| self.write_depth) {
                maps.check_write(backing, ctx, htile.layout.base, htile.layout.bytes)?;
            }
            if self.write_depth
                && (self.htile.is_some() || pixels[..depth_bytes] != self.pixels[..depth_bytes])
            {
                let started = std::time::Instant::now();
                self.surface.levels[0]
                    .layout
                    .tile(
                        &pixels[..depth_bytes],
                        self.width,
                        self.height,
                        1,
                        &mut self.tiled,
                    )
                    .map_err(|_| DrawError::Skip("skipped_depth_target_tile"))?;
                let elapsed = started.elapsed().as_micros() as u64;
                host.tiling_us += elapsed;
                host.depth_tile_us += elapsed;
                maps.write(backing, ctx, self.surface.base, &self.tiled)?;
                host.target_written_bytes += self.tiled.len() as u64;
            }
            if let Some(stencil) = self.stencil.as_mut().filter(|_| self.write_stencil) {
                if pixels[depth_bytes..] != self.pixels[depth_bytes..] {
                    let started = std::time::Instant::now();
                    stencil.surface.levels[0]
                        .layout
                        .tile(
                            &pixels[depth_bytes..],
                            self.width,
                            self.height,
                            1,
                            &mut stencil.tiled,
                        )
                        .map_err(|_| DrawError::Skip("skipped_stencil_target_tile"))?;
                    let elapsed = started.elapsed().as_micros() as u64;
                    host.tiling_us += elapsed;
                    host.depth_tile_us += elapsed;
                    maps.write(backing, ctx, stencil.surface.base, &stencil.tiled)?;
                    host.target_written_bytes += stencil.tiled.len() as u64;
                }
            }
            if let Some(htile) = self.htile.as_ref().filter(|_| self.write_depth) {
                htile.store(maps, backing, ctx, host)?;
            }
            return Ok(());
        }
        // A completed GPU draw can leave DB unchanged (depth disabled writes,
        // rejected fragments, or equal depth). Do not retile/write it then.
        maps.check_write(backing, ctx, self.surface.base, self.tiled.len())?;
        if pixels == self.pixels {
            host.unchanged_publications += 1;
            return Ok(());
        }
        let started = std::time::Instant::now();
        self.surface.levels[0]
            .layout
            .tile(pixels, self.width, self.height, 1, &mut self.tiled)
            .map_err(|_| DrawError::Skip("skipped_depth_target_tile"))?;
        let elapsed = started.elapsed().as_micros() as u64;
        host.tiling_us += elapsed;
        host.depth_tile_us += elapsed;
        let started = std::time::Instant::now();
        maps.write(backing, ctx, self.surface.base, &self.tiled)?;
        host.target_written_bytes += self.tiled.len() as u64;
        host.writeback_us += started.elapsed().as_micros() as u64;
        Ok(())
    }
}

/// Diagnostic fetch-target admission using the same pointer and CFG gates as
/// live preparation. Keep this CFG scan off the live path: live draws iterate
/// cached `Analyzed.calls` and insert incrementally, avoiding a temporary vector
/// from `collect::<Result<BTreeMap<_, _>, _>>()`. The structural guard in
/// tests/inventory_disabled.rs protects that separation and gate equivalence.
pub(crate) fn resolve_subroutines<'a, T: 'a>(
    shader: &'a state::Shader,
    program: &'a Program,
    mut read: impl FnMut(u64) -> Result<T, Fault> + 'a,
) -> impl Iterator<Item = Result<(u64, T), DrawError>> + 'a {
    program.calls().map(move |block| {
        let Terminator::Call { target, .. } = program.blocks[block].term else {
            unreachable!()
        };
        let va = shader
            .user_pointer(target as usize)
            .ok_or(DrawError::Skip("skipped_fetch_target_not_user_pointer"))?;
        let sub = read(va).map_err(|e| match e {
            Fault::BadPacket { .. } => DrawError::Skip("skipped_fetch_shader_cfg"),
            _ => DrawError::Fault(e),
        })?;
        Ok((va, sub))
    })
}

pub fn read_program(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
) -> Result<Program, Fault> {
    read_program_kind(maps, backing, ctx, va, Kind::Shader)
}
/// The longest shader or subroutine the backend decodes, in dwords (32 KiB).
/// It bounds the decoding cost of an unterminated or hostile program. UE4's
/// largest global pixel shaders on PS4 are about 4,900 dwords (S35 ln30,
/// `docs/research/s35-io-loops.md`), past the earlier 16 KiB bound.
pub(crate) const MAX_PROGRAM_WORDS: usize = 8192;
/// Diagnostic census: the program with exactly the words it was built from,
/// so a cached copy can be revalidated by comparing current bytes.
pub(crate) fn read_program_words(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
    subroutine: bool,
) -> Result<(Program, Vec<u32>), Fault> {
    let kind = if subroutine {
        Kind::Subroutine
    } else {
        Kind::Shader
    };
    Ok(
        read_program_prefix_words(maps, backing, ctx, va, kind, MAX_PROGRAM_WORDS)?
            .expect("the full program budget returns a program or a fault"),
    )
}
/// Read a fetch subroutine's reachable extent through the same MAP boundary.
pub fn read_subroutine(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
) -> Result<Program, Fault> {
    read_program_kind(maps, backing, ctx, va, Kind::Subroutine)
}
fn read_program_kind(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
    kind: Kind,
) -> Result<Program, Fault> {
    Ok(
        read_program_prefix(maps, backing, ctx, va, kind, MAX_PROGRAM_WORDS)?
            .expect("the full program budget returns a program or a fault"),
    )
}
/// None means decoding needs bytes beyond the known-current prefix. Clamp
/// speculative growth too: even unused bytes must not be read while pending.
fn read_program_prefix(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
    kind: Kind,
    limit: usize,
) -> Result<Option<Program>, Fault> {
    Ok(read_program_prefix_words(maps, backing, ctx, va, kind, limit)?.map(|(program, _)| program))
}
/// The raw words (current guest bytes) and VOP3 fields of the instruction a
/// compile refusal names, when it lies in the main program at `va`. A refusal
/// inside a subroutine has another base; its opcode name then differs or the
/// offset is absent, and nothing is printed.
fn refused_instruction(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
    program: &Program,
    e: &opgpu_gcn_spirv::CompileError,
    mapped: &dyn Fn(usize) -> bool,
) -> String {
    let Some((offset, name)) = e.instruction() else {
        return String::new();
    };
    // S35: the per-lane SCC branch's scalar loads without a no-fault proof, each with
    // its words and where its base and offset registers come from.
    let smem = if e.reason() == opgpu_gcn_spirv::SCC_SCALAR_MEMORY {
        scc_scalar_loads(maps, backing, ctx, va, program, offset, mapped)
    } else if e.reason() == opgpu_gcn_spirv::SCC_OBSERVED {
        // S35: the access a lane of an empty quad may reach with EXEC set, and the
        // instructions outside the proof's closed effect model.
        opgpu_gcn_spirv::scc_observed_access(program, offset, mapped)
            .unwrap_or_else(|| " observed_dw=unlisted".into())
    } else {
        String::new()
    };
    let Ok(k) = program.insts.binary_search_by_key(&offset, |(o, _)| *o) else {
        return smem;
    };
    let i = &program.insts[k].1;
    if i.name() != name {
        return smem;
    }
    instruction_words(maps, backing, ctx, va, offset, i) + &smem
}

/// The refusal detail of the instruction at dword `offset` of the program at `va`.
fn instruction_words(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
    offset: usize,
    i: &opgpu_gcn::Instruction,
) -> String {
    let mut bytes = vec![0; usize::from(i.dwords) * 4];
    if maps
        .read(backing, ctx, va + offset as u64 * 4, &mut bytes)
        .is_err()
    {
        return " insn_words=unreadable".into();
    }
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    refusal_summary::instruction_detail(&words, i)
}

/// For the per-lane SCC branch at dword `branch`: each scalar load after it that has no
/// no-fault proof (at most eight), with its dword, words, base and offset registers and
/// their sources (`opgpu_gcn_spirv::unproven_scalar_loads`).
fn scc_scalar_loads(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
    program: &Program,
    branch: usize,
    mapped: &dyn Fn(usize) -> bool,
) -> String {
    let Some(list) = opgpu_gcn_spirv::unproven_scalar_loads(program, branch, mapped) else {
        return " smem_unproven=unlisted".into();
    };
    let mut out = format!(" smem_unproven={}", list.len());
    for (o, text) in list.iter().take(8) {
        let Ok(k) = program.insts.binary_search_by_key(o, |(x, _)| *x) else {
            continue;
        };
        let words = instruction_words(maps, backing, ctx, va, *o, &program.insts[k].1);
        out.push_str(&format!(" [smem_dw={o} {text}{words}]"));
    }
    out
}

fn read_program_prefix_words(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    va: u64,
    kind: Kind,
    limit: usize,
) -> Result<Option<(Program, Vec<u32>)>, Fault> {
    // Grow the prefix geometrically to bound decoding cost. Failed speculative
    // reads fall back to one word, so code ending before a MAP hole still works.
    // Only reachable instructions are part of Program, including when a prefix
    // also contains embedded vertex data. There is no identity VA access.
    let mut words = Vec::new();
    let mut goal = 1usize;
    loop {
        if words.len() == limit {
            return Ok(None);
        }
        goal = goal.min(limit);
        let mut bytes = vec![0; (goal - words.len()) * 4];
        let at = va
            .checked_add(words.len() as u64 * 4)
            .ok_or_else(|| Fault::packet(va, "shader address overflow"))?;
        if let Err(error) = maps.read(backing, ctx, at, &mut bytes) {
            if goal > words.len() + 1 {
                goal = words.len() + 1;
                continue;
            }
            return Err(error.into());
        }
        words.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| u32::from_le_bytes(*v)),
        );
        match Program::build(&words, kind) {
            Ok(p) => {
                words.truncate(p.extent());
                return Ok(Some((p, words)));
            }
            Err(opgpu_gcn::cfg::CfgError::RunsOffEnd { .. })
            | Err(opgpu_gcn::cfg::CfgError::TargetOutOfRange { target: 0.., .. })
            | Err(opgpu_gcn::cfg::CfgError::Decode {
                error: opgpu_gcn::decode::DecodeError::Truncated { .. },
                ..
            }) => (),
            Err(e) => return Err(Fault::packet(va, format!("shader CFG: {e:?}")).into()),
        }
        if words.len() == MAX_PROGRAM_WORDS {
            return Err(Fault::packet(va, "shader CFG exceeds 32 KiB").into());
        }
        goal = (words.len() * 2).min(MAX_PROGRAM_WORDS);
    }
}

/// Skip reason of a discovery-mode run-time shader fault. The executor adds
/// the fault message from `DrawEngine::discovery_shader_fault`.
pub(crate) const DISCOVERY_SHADER_FAULT: &str = "skipped_shader_runtime_fault";

/// Skip reason of a discovery-mode shader program (or fetch subroutine) whose
/// code cannot be read: its address is unmapped or not GPU-readable. Only the
/// host's read of the program converts; a guest access fault stays fatal. The
/// executor adds the message from `DrawEngine::discovery_shader_fault`.
pub(crate) const DISCOVERY_PROGRAM_UNREADABLE: &str = "skipped_shader_program_unreadable";

/// Discovery only: the message of a program read that failed on its address
/// (`Fault::BadAddress`). `None` keeps the fault: every other fault, and every
/// fault outside discovery, where the submit fails as before.
pub(crate) fn discovery_program_unreadable(
    discovery: bool,
    what: &str,
    va: u64,
    e: &Fault,
) -> Option<String> {
    (discovery && matches!(e, Fault::BadAddress { .. }))
        .then(|| format!("{what} program va={va:#x} unreadable: {e}"))
}

/// Whether an `execute` outcome completed the packet's whole effect: an
/// executed draw, or a CB/DB block operation done in packet order, including
/// its no-op outcomes (nothing compressed, already expanded). Every other
/// outcome is a refusal; discovery records only those as skips.
pub(crate) fn completed_action(action: &str) -> bool {
    action == "draw_executed"
        || colour_block::COMPLETED.contains(&action)
        || depth_block::COMPLETED.contains(&action)
}

/// Whether a discovery skip reason carries the message left in
/// `DrawEngine::discovery_shader_fault`.
pub(crate) fn discovery_skip_has_detail(reason: &str) -> bool {
    reason == DISCOVERY_SHADER_FAULT || reason == DISCOVERY_PROGRAM_UNREADABLE
}

/// Discovery continues after value/control-flow/image faults of one draw.
/// Fault::Memory (an unmapped or unpermitted access) and bits outside the
/// recompiler's catalogue keep failing the submit.
pub(crate) fn discovery_skips_shader_fault(flags: u32) -> bool {
    use opgpu_gcn_spirv::abi::Fault;
    let known = Fault::ALL
        .iter()
        .fold(crate::shader::REFUSALS, |m, f| m | f.bit());
    flags & !known == 0 && flags & Fault::Memory.bit() == 0
}

/// A fatal run-time shader fault, reported after the draw ran on the GPU.
/// Discovery (OPGPU_DISCOVERY=1) records non-memory faults as a skip of this
/// draw; memory-safety and uncatalogued fault bits still fail.
#[cold]
fn shader_fault(
    discovery: bool,
    message_slot: &mut Option<String>,
    flags: u32,
    detail: &[u8; 12],
) -> DrawError {
    let message = crate::shader::fault_message(flags, detail);
    if discovery && discovery_skips_shader_fault(flags) {
        *message_slot = Some(message);
        return DrawError::Skip(DISCOVERY_SHADER_FAULT);
    }
    gpu_fault(message)
}

fn gpu_fault(e: String) -> DrawError {
    DrawError::Fault(Fault::packet(0, e))
}
#[derive(Debug)]
pub(crate) enum DrawError {
    Skip(&'static str),
    Fault(Fault),
}
impl From<Fault> for DrawError {
    fn from(f: Fault) -> Self {
        Self::Fault(f)
    }
}
pub(crate) fn skip<T>(s: &'static str) -> Result<T, DrawError> {
    Err(DrawError::Skip(s))
}

fn buffer_exec_refusal(i: &opgpu_gcn::decode::Instruction) -> Option<&'static str> {
    if i.name().starts_with("v_cmpx") {
        return Some("skipped_graphics_exec_cmpx");
    }
    if i.name().contains("saveexec") {
        return Some("skipped_graphics_exec_saveexec");
    }
    if i.name().contains("wqm") {
        return Some("skipped_graphics_exec_wqm");
    }
    match exec_access(i.body) {
        (true, true) => Some("skipped_graphics_exec_read_write"),
        (true, false) => Some("skipped_graphics_exec_read"),
        (false, true) => Some("skipped_graphics_exec_write"),
        _ => None,
    }
}

pub(crate) fn explicit_exec(body: Body) -> bool {
    let (read, write) = exec_access(body);
    read || write
}

fn exec_access(body: Body) -> (bool, bool) {
    let is_exec = |o: Operand| matches!(o, Operand::ExecLo | Operand::ExecHi | Operand::Execz);
    match body {
        Body::Sop1 { sdst, ssrc0 } => (is_exec(ssrc0), is_exec(sdst)),
        Body::Sop2 { sdst, ssrc0, ssrc1 } => (is_exec(ssrc0) || is_exec(ssrc1), is_exec(sdst)),
        Body::Sopc { ssrc0, ssrc1 } => (is_exec(ssrc0) || is_exec(ssrc1), false),
        Body::Sopk { sdst, .. } => (false, is_exec(sdst)),
        Body::Smrd { sdst, offset, .. } => (
            matches!(offset, opgpu_gcn::decode::SmrdOffset::Sgpr(o) if is_exec(o)),
            is_exec(sdst),
        ),
        Body::Vop1 { vdst, src0 } => (is_exec(src0), is_exec(vdst)),
        Body::Vop2 {
            vdst, src0, vsrc1, ..
        } => (is_exec(src0) || is_exec(vsrc1), is_exec(vdst)),
        Body::Vop3 {
            vdst, sdst, src, ..
        } => (
            src.into_iter().any(is_exec),
            is_exec(vdst) || sdst.is_some_and(is_exec),
        ),
        Body::Buffer { soffset, .. } => (is_exec(soffset), false),
        _ => (false, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depth_view_state() -> DrawState {
        let mut d = state::derive(
            &opgpu_pm4::ShadowRegs::new(),
            &PacketState::default(),
            DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            },
        );
        d.depth.target = Some(state::DepthTarget {
            z_info: 3 | (5 << 20),
            stencil_info: 1 | (5 << 20),
            depth_info: 0xc20,
            z_read_base: 0x1000,
            z_write_base: 0x1000,
            stencil_read_base: 0x2000,
            stencil_write_base: 0x2000,
            size: 7 | (7 << 11),
            slice: 63,
            view: 0,
            htile_base: 0x3000,
        });
        d
    }

    #[test]
    fn depth_publication_tracks_effective_writes_and_prior_unpublished_planes() {
        let pending = |d: &DrawState| Pending {
            serial: 1,
            ctx: 1,
            regs: Default::default(),
            packets: Default::default(),
            packet: DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            },
            key: (1, "auto", 4, 3, 1),
            textured: false,
            refusals: Default::default(),
            depth_write: db_writes(d),
            z_write: z_test(d) && z_write(d),
            stencil_write: stencil_writes(d),
        };
        let mut d = depth_view_state();
        d.depth.depth_control = 0x36;
        let writer_state = d.clone();
        let writer = || pending(&writer_state);
        assert!(writer().depth_write);
        d.depth.target.as_mut().unwrap().view = fields::db_depth_view::Z_READ_ONLY.mask();
        let reader_state = d.clone();
        let reader = || pending(&reader_state);
        assert!(!reader().depth_write);
        assert_eq!(
            depth_publication_writes((false, false), &[reader()]),
            (false, false)
        );
        assert_eq!(
            depth_publication_writes((true, false), &[reader()]),
            (true, false)
        );
        assert_eq!(
            depth_publication_writes((false, true), &[reader()]),
            (false, true)
        );
        assert_eq!(
            depth_publication_writes((false, false), &[writer(), reader()]),
            (true, false)
        );
        assert_eq!(
            depth_publication_writes((false, false), &[reader(), writer()]),
            (true, false)
        );
        // Recovery of a nonwriting prefix cannot inherit speculative suffix writes.
        assert_eq!(
            depth_publication_writes((false, false), &[reader()]),
            (false, false)
        );
        d.depth.target.as_mut().unwrap().view = 0;
        d.depth.depth_control = 0x72; // Z test, writes disabled
        assert!(!pending(&d).depth_write);
        d.depth.depth_control |= 1; // stencil test, KEEP on every outcome
        d.depth.stencil_control = 0;
        d.depth.stencil_ref_mask = 0x00ff_ff00;
        assert!(!pending(&d).depth_write);
        d.depth.stencil_control = 3 << 4; // REPLACE
        assert!(pending(&d).stencil_write);
        d.depth.stencil_ref_mask = 0x0000_ff00; // zero write mask
        assert!(!pending(&d).depth_write);
        d.depth.render_control = 2; // accepted stencil clear uses a full-mask REPLACE
        assert!(pending(&d).stencil_write);
        d.depth.render_control = 1;
        d.depth.depth_control = 0x76; // accepted Z clear also expands HTILE
        assert!(pending(&d).z_write);
        // Other compression/resummarization controls are refused before admission.
        d.depth.render_control = 1 << 2;
        assert!(matches!(
            validate_db_render(&d, &Default::default()),
            Err(DrawError::Skip("skipped_depth_render_control"))
        ));
    }

    #[test]
    fn nonwriting_d16_uses_only_read_plane_and_never_stores() {
        for read_only_view in [false, true] {
            let mut d = depth_view_state();
            d.depth.depth_control = if read_only_view { 0x66 } else { 0x62 };
            let target = d.depth.target.as_mut().unwrap();
            target.z_info = 1 | (5 << 20);
            target.z_write_base = 0x4000; // Unmapped, separate from the read plane.
            target.view = if read_only_view {
                fields::db_depth_view::Z_READ_ONLY.mask()
            } else {
                0
            };
            let read_base = u64::from(target.z_read_base) << 8;
            let depth = resolve_depth(&d).ok().flatten().unwrap();
            let original = vec![0xa5; depth.bytes as usize];
            let mut maps = Mappings::default();
            maps.create(2).unwrap();
            maps.map(
                2,
                crate::Map {
                    va: read_base,
                    size: depth.bytes,
                    attr: crate::GPU_READ,
                    backing: 100,
                    backing_offset: 0,
                },
            )
            .unwrap();
            let mut pages = crate::PageImages::default();
            pages.insert(100, 0, original.clone()).unwrap();
            let (reads, _, attachment_bytes) = read_set(&maps, &pages, 2, &d, &[], &[], &[])
                .unwrap_or_else(|_| panic!("read set"));
            assert_eq!(reads.ranges, [(read_base, read_base + depth.bytes)]);
            assert_eq!(attachment_bytes, depth.bytes);
            let mut host = HostStats::default();
            let mut frame = DepthFrame::load(
                &maps, &pages, 2, &d, depth, None, 64, 64, &mut host, false, None,
            )
            .unwrap_or_else(|_| panic!("read-only D16 load"));
            // Even a changed result must not probe or publish the write plane.
            frame
                .store(&maps, &mut pages, 2, &vec![0; 64 * 64 * 2], &mut host, None)
                .unwrap_or_else(|_| panic!("read-only D16 store"));
            let mut actual = vec![0; original.len()];
            maps.read(&pages, 2, read_base, &mut actual).unwrap();
            assert_eq!(actual, original);
            assert_eq!(host.target_written_bytes, 0);
        }
    }

    #[test]
    fn z_read_only_view_preserves_depth_and_cleared_htile_publication() {
        for htile in [false, true] {
            let mut d = depth_view_state();
            d.depth.depth_control = 0x36; // Z enabled, LEQUAL, write enabled.
            d.depth.target.as_mut().unwrap().view = fields::db_depth_view::Z_READ_ONLY.mask();
            let mut regs = opgpu_pm4::ShadowRegs::new();
            if htile {
                let tables = Tables::liverpool(RowSize::Kib2);
                let layout = opgpu_tiling::Layout::new(
                    &tables,
                    opgpu_tiling::Surface {
                        tile_index: 0,
                        element_bytes: 4,
                        pitch: 256,
                        height: 256,
                    },
                )
                .unwrap();
                let b = layout.macro_geometry().unwrap().banks;
                let target = d.depth.target.as_mut().unwrap();
                target.z_info = 0xa0000003;
                target.stencil_info = 0x20000001;
                target.depth_info = 0xc40
                    | b.bank_width.trailing_zeros() << 13
                    | b.bank_height.trailing_zeros() << 15
                    | b.macro_aspect.trailing_zeros() << 17
                    | (b.banks.trailing_zeros() - 1) << 19;
                target.size = 31 | (31 << 11);
                target.slice = 1023;
                regs.write(reg::DB_HTILE_SURFACE, [8]).unwrap();
                regs.write(reg::DB_DEPTH_CLEAR, [0.75f32.to_bits()])
                    .unwrap();
            }
            assert!(z_test(&d));
            assert_eq!(d.depth.depth_func(), 3);
            assert!(!z_write(&d));
            assert!(!db_writes(&d));
            let depth = resolve_depth(&d).ok().flatten().unwrap();
            let metadata = htile::Layout::resolve(&regs, &d).ok().flatten();
            assert_eq!(metadata.is_some(), htile);
            let mut maps = Mappings::default();
            maps.create(2).unwrap();
            let mut pages = crate::PageImages::default();
            let original = vec![0xa5; depth.bytes as usize];
            let tags = ((0x2fffu32 << 4) | (0x2fff << 18)).to_le_bytes();
            let mut planes = vec![(100, depth.base, original.clone())];
            if let Some(metadata) = metadata {
                planes.push((101, metadata.base, tags.repeat(metadata.bytes / 4)));
            }
            for (id, va, bytes) in &planes {
                maps.map(
                    2,
                    crate::Map {
                        va: *va,
                        size: bytes.len() as u64,
                        attr: crate::GPU_READ, // Read-only views require no guest write permission.
                        backing: *id,
                        backing_offset: 0,
                    },
                )
                .unwrap();
                pages.insert(*id, 0, bytes.clone()).unwrap();
            }
            let mut host = HostStats::default();
            let mut frame = DepthFrame::load(
                &maps, &pages, 2, &d, depth, metadata, 64, 64, &mut host, false, None,
            )
            .unwrap_or_else(|_| panic!("read-only load htile={htile}"));
            assert!(!frame.write_depth);
            assert!(frame.byte_plane_writes().iter().all(|written| !written));
            if htile {
                assert_eq!(frame.pixels, 0.75f32.to_le_bytes().repeat(64 * 64));
            }
            // Simulate a changed GPU result: publication must preserve every
            // guest byte, including the raw plane hidden by a fast-clear tag.
            let pixels = 0.5f32.to_le_bytes().repeat(64 * 64);
            frame
                .store(&maps, &mut pages, 2, &pixels, &mut host, None)
                .unwrap_or_else(|_| panic!("read-only store htile={htile}"));
            for (_, va, bytes) in planes {
                let mut actual = vec![0; bytes.len()];
                maps.read(&pages, 2, va, &mut actual).unwrap();
                assert_eq!(actual, bytes);
            }
            assert_eq!(host.target_written_bytes, 0);
        }
    }

    #[test]
    fn stencil_read_only_view_masks_both_faces_and_preserves_plane() {
        let mut d = depth_view_state();
        d.depth.depth_control = 0x007007f1; // Both faces ALWAYS, Z off.
        d.depth.stencil_control = (5 << 4) | (3 << 16); // INCR / REPLACE.
        d.depth.stencil_ref_mask = 0x01ff_ff2a;
        d.depth.stencil_ref_mask_bf = 0x01ff_ff63;
        assert!(stencil_writes(&d));
        assert!(db_writes(&d));
        d.depth.target.as_mut().unwrap().view = fields::db_depth_view::STENCIL_READ_ONLY.mask();
        let stencil = stencil_state(&d).unwrap_or_else(|_| panic!("stencil state"));
        assert!(stencil.enabled);
        for (face, reference) in [(stencil.front, 42), (stencil.back, 99)] {
            assert_eq!(face.write_mask, 0);
            assert_eq!(face.compare_mask, 255);
            assert_eq!(face.reference, reference);
        }
        assert!(!stencil_writes(&d));
        assert!(!db_writes(&d));
        let depth = resolve_depth(&d).ok().flatten().unwrap();
        let stencil = resolve_stencil(&d).ok().unwrap();
        let mut maps = Mappings::default();
        maps.create(2).unwrap();
        let mut pages = crate::PageImages::default();
        for (id, plane, bytes) in [
            (
                100,
                &depth,
                0.25f32.to_le_bytes().repeat(depth.bytes as usize / 4),
            ),
            (101, &stencil, vec![7; stencil.bytes as usize]),
        ] {
            maps.map(
                2,
                crate::Map {
                    va: plane.base,
                    size: plane.bytes,
                    attr: crate::GPU_READ,
                    backing: id,
                    backing_offset: 0,
                },
            )
            .unwrap();
            pages.insert(id, 0, bytes).unwrap();
        }
        let mut host = HostStats::default();
        let mut frame = DepthFrame::load(
            &maps, &pages, 2, &d, depth, None, 64, 64, &mut host, false, None,
        )
        .unwrap_or_else(|_| panic!("stencil load"));
        assert!(!frame.write_stencil);
        let mut pixels = frame.pixels.clone();
        pixels[64 * 64 * 4..].fill(42);
        frame
            .store(&maps, &mut pages, 2, &pixels, &mut host, None)
            .unwrap_or_else(|_| panic!("stencil store"));
        let mut actual = vec![0; stencil.bytes as usize];
        maps.read(&pages, 2, stencil.base, &mut actual).unwrap();
        assert_eq!(actual, vec![7; stencil.bytes as usize]);
        assert_eq!(host.target_written_bytes, 0);
    }

    #[test]
    fn uploads_round_partial_words_and_merge_overlapping_fixups_once() {
        assert_eq!(
            upload_ranges(vec![(0, 64), (8, 8), (63, 1), (64, 8), (101, 1)], 128),
            [(0, 72), (100, 4)]
        );
        assert!(upload_ranges(vec![(3, 0)], 128).is_empty());
    }

    #[test]
    fn refusal_details_include_values_and_map_permissions_and_classes_deduplicate() {
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::PA_SU_SC_MODE_CNTL, [0x240]).unwrap();
        let mut d = state::derive(
            &regs,
            &PacketState::default(),
            DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            },
        );
        let mut maps = Mappings::default();
        maps.create(2).unwrap();
        maps.map(
            2,
            crate::Map {
                va: 0x4003,
                size: 9,
                attr: crate::GPU_WRITE,
                backing: 7,
                backing_offset: 13,
            },
        )
        .unwrap();
        let text = refusal_detail(2, "skipped_partial_shader_page", &regs, &d, &maps);
        for expected in [
            "su_sc_mode_cntl=0x00000240",
            "aa_config=0x00000000",
            "sc_mode_cntl_0=0x00000000",
            "vs_out_cntl=0x00000000",
            "MAP va=0x4003 size=0x9 attr=0x20 backing=7 backing_offset=0xd",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        let mut engine = DrawEngine::default();
        let a = refusal_class(2, "skipped_raster_state", &regs, &d, &maps);
        engine.report_class(a.clone(), text.clone());
        // Inactive index bases / moving viewport don't create new raster classes.
        d.draw.index_base = 12345;
        d.viewport.xoffset = 11.;
        let b = refusal_class(2, "skipped_raster_state", &regs, &d, &maps);
        assert_eq!(a, b);
        engine.report_class(b, text.clone());
        assert_eq!(engine.reported.len(), 1);
        d.raster.su_sc_mode_cntl = 0x800;
        engine.report_class(
            refusal_class(2, "skipped_raster_state", &regs, &d, &maps),
            text,
        );
        assert_eq!(engine.reported.len(), 2);
    }
    #[test]
    fn offset2_indices_are_elements_and_strips_preserve_winding_and_provoking_vertex() {
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::VGT_PRIMITIVE_TYPE, [6]).unwrap();
        let mut d = state::derive(
            &regs,
            &PacketState::default(),
            DrawPacket {
                kind: DrawKind::Auto,
                count: 4,
                initiator: 2,
                predicate: false,
            },
        );
        let mut maps = Mappings::default();
        maps.create(2).unwrap();
        let mut pages = crate::PageImages::default();
        for index_type in [0, 1] {
            let values = [99u32, 98, 3, 5, 7, 9];
            let bytes: Vec<_> = values
                .into_iter()
                .flat_map(|n| {
                    if index_type == 0 {
                        (n as u16).to_le_bytes().to_vec()
                    } else {
                        n.to_le_bytes().to_vec()
                    }
                })
                .collect();
            let va = 0x4000 + u64::from(index_type) * 0x4000;
            maps.map(
                2,
                crate::Map {
                    va,
                    size: bytes.len() as u64,
                    attr: crate::GPU_READ,
                    backing: index_type,
                    backing_offset: 0,
                },
            )
            .unwrap();
            pages.insert(index_type, 0, bytes).unwrap();
            d.draw.kind = DrawKind::IndexOffset2 {
                offset: 2,
                max_size: 6,
            };
            d.draw.index_base = va;
            d.draw.index_type = index_type;
            d.index_offset = 10;
            d.raster.su_sc_mode_cntl = 0;
            let indices =
                triangle_vertices(&maps, &pages, 2, &d).unwrap_or_else(|_| panic!("indices"));
            assert_eq!(indices, [13, 15, 17, 15, 19, 17]);
            d.draw.kind = DrawKind::Index2 {
                index_addr: va + 2 * u64::from(d.draw.index_bytes()),
                max_size: 4,
            };
            // DRAW_INDEX_2 owns its address; stale INDEX_BASE is irrelevant.
            d.draw.index_base = 0xdead0000;
            assert_eq!(
                triangle_vertices(&maps, &pages, 2, &d)
                    .unwrap_or_else(|_| panic!("Index2 indices")),
                indices
            );
            d.draw.kind = DrawKind::Index2 {
                index_addr: va,
                max_size: 3,
            };
            assert!(matches!(
                triangle_vertices(&maps, &pages, 2, &d),
                Err(DrawError::Skip("skipped_index_extent"))
            ));
            d.draw.kind = DrawKind::IndexOffset2 {
                offset: 2,
                max_size: 6,
            };
            d.draw.index_base = va;
            d.raster.su_sc_mode_cntl = 1 << 19;
            let indices =
                triangle_vertices(&maps, &pages, 2, &d).unwrap_or_else(|_| panic!("indices"));
            assert_eq!(indices, [17, 13, 15, 19, 17, 15]);
            d.draw.kind = DrawKind::IndexOffset2 {
                offset: 3,
                max_size: 6,
            };
            assert!(matches!(
                triangle_vertices(&maps, &pages, 2, &d),
                Err(DrawError::Skip("skipped_index_extent"))
            ));
            d.draw.kind = DrawKind::IndexOffset2 {
                offset: 2,
                max_size: 6,
            };
            d.restart_index = Some(65535);
            assert!(matches!(
                triangle_vertices(&maps, &pages, 2, &d),
                Err(DrawError::Skip("skipped_index_type_or_restart"))
            ));
            d.restart_index = None;
        }
    }
    fn raster(su: u32, aa: u32, sc: u32, vs: u32) -> state::Raster {
        state::Raster {
            su_sc_mode_cntl: su,
            aa_config: aa,
            sc_mode_cntl_0: sc,
            vs_out_cntl: vs,
            sc_mode_cntl_1: 0,
            poly_offset: [0.; 4],
            poly_offset_db_fmt_cntl: 0,
        }
    }
    #[test]
    fn triangle_raster_honours_cull_face_and_disabled_polygon_fields() {
        for winding_cull in 0..8 {
            let r = raster(0x240 | winding_cull, 0, 0, 0);
            assert!(validate_raster(&r).is_ok());
            // These are the exact selectors passed to Vulkan, no mask swap.
            assert_eq!(r.cull_front(), winding_cull & 1 != 0);
            assert_eq!(r.cull_back(), winding_cull & 2 != 0);
            assert_eq!(r.front_cw(), winding_cull & 4 != 0);
        }
        for su in [4, 0x240, 0x248, 0x380240] {
            assert!(validate_raster(&raster(su, 0, 0, 0)).is_ok());
        }
        assert!(matches!(
            validate_raster(&raster(8, 0, 0, 0)),
            Err(DrawError::Skip("skipped_PA_SU_SC_MODE_CNTL_polygon_mode"))
        ));
        assert!(matches!(
            validate_raster(&raster(0x240 | 0x800, 0, 0, 0)),
            Err(DrawError::Skip("skipped_PA_SU_SC_MODE_CNTL_polygon_offset"))
        ));
        assert!(matches!(
            validate_raster(&raster(1 << 16, 0, 0, 0)),
            Err(DrawError::Skip("skipped_PA_SU_SC_MODE_CNTL_window_offset"))
        ));
    }
    #[test]
    fn single_sample_control_bits_are_distinguished_from_real_unsupported_outputs() {
        assert!(validate_raster(&raster(0x240, 0x0301e010, 15, 0)).is_ok());
        for aa in [1, 2, 3, 1 << 20] {
            assert!(matches!(
                validate_raster(&raster(0, aa, 0, 0)),
                Err(DrawError::Skip("skipped_PA_SC_AA_CONFIG_sample_count"))
            ));
        }
        assert!(matches!(
            validate_raster(&raster(0, 8, 0, 0)),
            Err(DrawError::Skip("skipped_PA_SC_AA_CONFIG_bits"))
        ));
        assert!(matches!(
            validate_raster(&raster(0, 0, 16, 0)),
            Err(DrawError::Skip("skipped_PA_SC_MODE_CNTL_0_bits"))
        ));
        for vs in [1, 1 << 8, 1 << 16, 1 << 20, 1 << 24] {
            assert!(matches!(
                validate_raster(&raster(0, 0, 0, vs)),
                Err(DrawError::Skip("skipped_PA_CL_VS_OUT_CNTL_exports"))
            ));
        }
    }
    #[test]
    fn buffer_exec_refusals_distinguish_each_predicate_operation() {
        // Authored LLVM gfx701 instructions, one operation plus s_endpgm.
        // The read is a population count of EXEC: no coverage proof admits a
        // numeric observation (`buffer_exec_proof`).
        for (word, name) in [
            (0xbe8a107e, "read"),
            (0xbefe0400, "write"),
            (0x87fe007e, "read_write"),
            (0xbe80246a, "saveexec"),
            (0xbefe0a7e, "wqm"),
            (0x7c220300, "cmpx"),
        ] {
            let p = Program::build(&[word, 0xbf810000], Kind::Shader).unwrap();
            let expected = format!("skipped_graphics_exec_{name}");
            assert_eq!(DrawEngine::program_refusal(&p), Some(expected.as_str()));
        }
    }
    /// Authored LLVM gfx701 words (llvm-mc -mcpu=gfx701). The LN26 vertex
    /// shapes (docs/research/s35-exec-reads.md): a uniform condition widened
    /// to a lane mask with `s_cselect_b64 s, exec, 0`, a per-lane if/else with
    /// saveexec, ANDN2 else and restore, and a save/restore around a VCC branch.
    const FETCH: [u32; 3] = [0xe00c2000, 0x80000400, 0xbf8c0f70];
    const EXP_END: [u32; 3] = [0xf80008cf, 0x07060504, 0xbf810000];
    fn vertex(body: &[u32]) -> Program {
        let words = [&FETCH[..], body, &EXP_END].concat();
        Program::build(&words, Kind::Shader).unwrap()
    }
    const UNIFORM_SELECT: [u32; 9] = [
        0xbf078008, // s_cmp_lg_u32 s8, 0
        0x858a807e, // s_cselect_b64 s[10:11], exec, 0
        0xbeea040a, // s_mov_b64 vcc, s[10:11]
        0xbf860001, // s_cbranch_vccz +1
        0x100808f0, // v_mul_f32 v4, 0.5, v4
        0x87ea0a7e, // s_and_b64 vcc, exec, s[10:11]
        0xbf860001, // s_cbranch_vccz +1
        0x100a0af0, // v_mul_f32 v5, 0.5, v5
        0xbf800000, // s_nop
    ];
    const IF_ELSE: [u32; 6] = [
        0x7c080880, // v_cmp_gt_f32 vcc, 0, v4
        0xbeea246a, // s_and_saveexec_b64 vcc, vcc
        0x100a0af0, // v_mul_f32 v5, 0.5, v5
        0x8afe7e6a, // s_andn2_b64 exec, vcc, exec
        0x100808f0, // v_mul_f32 v4, 0.5, v4
        0xbefe046a, // s_mov_b64 exec, vcc
    ];
    const SKIP_IF: [u32; 5] = [
        0x7c0808f5, // v_cmp_gt_f32 vcc, -2.0, v4
        0xbe8c246a, // s_and_saveexec_b64 s[12:13], vcc
        0xbf880001, // s_cbranch_execz +1
        0x100a0af0, // v_mul_f32 v5, 0.5, v5
        0xbefe040c, // s_mov_b64 exec, s[12:13]
    ];
    const SAVE_RESTORE: [u32; 6] = [
        0xbe98047e, // s_mov_b64 s[24:25], exec
        0xd00c006a, 0x00010008, // v_cmp_ge_f32_e64 vcc, s8, 0
        0xbf860001, // s_cbranch_vccz +1
        0x100808f0, // v_mul_f32 v4, 0.5, v4
        0xbefe0418, // s_mov_b64 exec, s[24:25]
    ];

    #[test]
    fn buffer_exec_proof_admits_the_exact_vertex_shapes() {
        for body in [&UNIFORM_SELECT[..], &IF_ELSE, &SKIP_IF, &SAVE_RESTORE] {
            let p = vertex(body);
            assert!(p
                .insts
                .iter()
                .any(|(_, i)| buffer_exec_refusal(i).is_some()));
            assert_eq!(DrawEngine::program_refusal(&p), None, "{body:x?}");
            assert_eq!(buffer_exec_proof(&p), Ok(()));
        }
    }

    #[test]
    fn buffer_exec_proof_keeps_unproved_shapes_refused_by_name() {
        for (body, reason) in [
            // Dead lanes are observable: !EXEC is zero on the host only.
            (
                &[0x898ac17e, 0xbf850001, 0x100808f0][..],
                "skipped_graphics_exec_read",
            ),
            // SCC from EXEC itself selects: the host and guest choices may differ.
            (
                &[0x878cc17e, 0x858a807e, 0x87ea0a7e, 0xbf860001, 0x100808f0],
                "skipped_graphics_exec_read",
            ),
            // A mask from user data is not a coverage pattern.
            (&[0xbefe0408], "skipped_graphics_exec_write"),
            // Lanes outside the launch EXEC have no host invocation.
            (&[0x88fec17e], "skipped_graphics_exec_read_write"),
            (&[0xbefe04c1], "skipped_graphics_exec_write"),
            // ANDN2-saveexec of all ones: !old_EXEC, the op-pm5 reviewer case.
            (&[0xbe8c27c1, 0xbefe040c], "skipped_graphics_exec_saveexec"),
            // CMPX and WQM keep their categorical refusals.
            (&[0x7c220300], "skipped_graphics_exec_cmpx"),
            (&[0xbefe0a7e], "skipped_graphics_exec_wqm"),
            // After a provable save, WQM of EXEC leaves the launch EXEC: the
            // proof refuses, so the first reason (the read) is counted.
            (
                &[0xbe98047e, 0xbefe0a7e, 0xbefe0418],
                "skipped_graphics_exec_read",
            ),
        ] {
            assert_eq!(
                DrawEngine::program_refusal(&vertex(body)),
                Some(reason),
                "{body:x?}"
            );
        }
        // A subroutine's entry EXEC is the caller's: categorical refusal.
        let sub = Program::build(&[0xbe98047e, 0xbefe0418, 0xbe802006], Kind::Subroutine).unwrap();
        assert_eq!(
            DrawEngine::program_refusal(&sub),
            Some("skipped_graphics_exec_read")
        );
        assert_eq!(
            buffer_exec_proof(&sub).unwrap_err().reason,
            "skipped_graphics_exec_subroutine"
        );
    }

    #[test]
    fn explicit_exec_reads_and_writes_are_outside_virtual_lane_slice() {
        assert_eq!(
            exec_access(Body::Sop1 {
                sdst: Operand::Sgpr(0),
                ssrc0: Operand::ExecLo
            }),
            (true, false)
        );
        assert_eq!(
            exec_access(Body::Sop1 {
                sdst: Operand::ExecLo,
                ssrc0: Operand::Sgpr(0)
            }),
            (false, true)
        );
        assert_eq!(
            exec_access(Body::Sop1 {
                sdst: Operand::VccHi,
                ssrc0: Operand::Sgpr(0)
            }),
            (false, false)
        );
    }
}

/// Import only after full MAP/backing validation. An immutable translation view
/// joins physical fragments without granting access to holes or other MAPs.
pub(crate) fn import_range(
    maps: &Mappings,
    backing: &impl Backing,
    gpu: &opgpu_vulkan::Vk,
    ctx: u32,
    va: u64,
    len: usize,
    write: bool,
) -> Result<Option<opgpu_vulkan::ImportedRange>, Fault> {
    let profile = gpu.preparation_profile();
    let mark = profile.mark();
    let result = import_range_inner(maps, backing, gpu, ctx, va, len, write);
    profile.finish(mark, PrepPhase::ImportView, 0);
    result
}
fn import_range_inner(
    maps: &Mappings,
    backing: &impl Backing,
    gpu: &opgpu_vulkan::Vk,
    ctx: u32,
    va: u64,
    len: usize,
    write: bool,
) -> Result<Option<opgpu_vulkan::ImportedRange>, Fault> {
    let profile = gpu.preparation_profile();
    let mark = profile.mark();
    let segments = if write {
        maps.write_segments(ctx, va, len)?
    } else {
        maps.read_segments(ctx, va, len)?
    };
    profile.finish(mark, PrepPhase::ImportMapping, 0);
    let mark = profile.mark();
    for &(id, off, n) in &segments {
        backing
            .check(id, off, n, write)
            .map_err(|e| Fault::address(va, len as u64, e))?;
    }
    profile.finish(mark, PrepPhase::ImportBacking, 0);
    if write {
        // A scatter compute store must not race another virtual word mapped
        // onto the same physical bytes. Preserve ordered CPU publication for
        // self-aliasing destinations.
        let mut physical = segments.clone();
        physical.sort_unstable();
        if physical
            .windows(2)
            .any(|p| p[0].0 == p[1].0 && p[0].1 + p[0].2 as u64 > p[1].1)
        {
            gpu.record_host_import_fallback("overlapping_publication_fragments", len);
            return Ok(None);
        }
    }
    // A write hit still obtains the direct-store capability for every current
    // physical span. In particular AdmittedBacking must reject root-IB overlaps
    // before cached address assembly can bypass its CPU patch bookkeeping.
    let shared_layout = backing.shared_regions().filter(|_| {
        !write
            || segments.iter().all(|&(id, off, n)| {
                backing
                    .shared_write_region(id, off, n)
                    .ok()
                    .zip(backing.shared_region(id, off, n))
                    .is_some_and(|(w, r)| {
                        std::sync::Arc::ptr_eq(&w.file, &r.file)
                            && (w.region_offset, w.region_len, w.offset, w.len)
                                == (r.region_offset, r.region_len, r.offset, r.len)
                    })
            })
    });
    if let Some(layout) = &shared_layout {
        if let Some(view) = gpu.cached_read_import(&segments, (va & 4095) as usize, layout) {
            return Ok(Some(view));
        }
    }
    let assembly = profile.mark();
    let mut parts = Vec::new();
    let mut offset = 0usize;
    for &(id, off, n) in &segments {
        let mut used = 0;
        while used < n {
            // Import allocation alignment is independent of translation size:
            // 16 KiB shared windows can serve unrelated physical 4 KiB pages.
            let count = (4096 - ((va + offset as u64) & 4095) as usize).min(n - used);
            let region = if write {
                backing.shared_write_region(id, off + used as u64, count)
            } else {
                backing
                    .shared_region(id, off + used as u64, count)
                    .ok_or("backing_range_unavailable")
            };
            let region = match region {
                Ok(region) => region,
                Err(reason) => {
                    gpu.record_host_import_fallback(reason, len);
                    return Ok(None);
                }
            };
            let Some(part) = gpu.import_shared(&region) else {
                return Ok(None);
            };
            parts.push(part);
            used += count;
            offset += count;
        }
    }
    profile.finish(assembly, PrepPhase::ImportAssembly, 0);
    let join = profile.mark();
    let result = gpu
        .join_imports(&parts, (va & 4095) as usize)
        .map_err(|e| Fault::packet(va, e))?;
    profile.finish(join, PrepPhase::ImportJoin, 0);
    if let (Some(layout), Some(view)) = (shared_layout, result) {
        gpu.cache_read_import(&segments, (va & 4095) as usize, layout, view)
            .map_err(|e| Fault::packet(va, e))?;
    }
    Ok(result)
}

#[cfg(test)]
#[path = "draw_interval_read_tests.rs"]
mod interval_read_tests;

#[cfg(test)]
impl DrawEngine {
    pub(crate) fn test_seal_checkpoint_interval(&mut self, serial: u64) {
        let mut target = host_tests::resident_fixture(1);
        target.baseline.clear();
        target.baseline_pixels.clear();
        self.intervals.push(DrawInterval {
            target,
            depth: None,
            pending: vec![Pending {
                serial,
                ctx: 1,
                regs: Default::default(),
                packets: Default::default(),
                packet: DrawPacket {
                    kind: DrawKind::Auto,
                    count: 3,
                    initiator: 2,
                    predicate: false,
                },
                key: (1, "auto", 4, 3, 1),
                textured: false,
                refusals: Default::default(),
                depth_write: false,
                z_write: false,
                stencil_write: false,
            }],
            reason: "acquire_mem",
            keep_native: false,
            outputs: [None, None],
            spans: vec![],
            submitted: false,
            gpu_writes: None,
        });
    }
}

/// Per-instruction part of the live graphics gate; safe to inspect past refusal.
#[inline]
pub(crate) fn instruction_refusal(
    i: &opgpu_gcn::Instruction,
    images: bool,
) -> Option<&'static str> {
    if i.format == Format::Ds || matches!(i.body, Body::Buffer { lds: true, .. }) {
        return Some("skipped_lds_8f");
    }
    // Batched rollback is valid because shaders write only private colour,
    // depth and status storage. Guest stores/atomics need a new commit
    // contract before this gate can be broadened.
    if [
        "store",
        "atomic",
        "sendmsg",
        "mbcnt",
        "readlane",
        "readfirstlane",
        "writelane",
    ]
    .iter()
    .any(|n| i.name().contains(n))
    {
        return Some("skipped_graphics_lane_or_write_slice");
    }
    if !images {
        if let Some(reason) = buffer_exec_refusal(i) {
            return Some(reason);
        }
    }
    None
}

/// Colour format/view gate of the one non-MRT colour target, independent of
/// earlier raster/depth refusals. MRT draws use `colour::validate_mrt` instead.
#[inline]
pub(crate) fn target_format_refusal(
    t: &opgpu_drawstate::state::ColorTarget,
    color_control: u32,
) -> Option<&'static str> {
    if t.info & 3 != 0 {
        return Some("skipped_CB_COLOR0_INFO_ENDIAN");
    }
    let storage = colour::target_storage(t);
    // GFX7 ROUND_MODE=1 is ROUND_TRUNCATE. Vulkan's UNORM conversion
    // cannot implement it (e.g. 0.5 must become 127, not 128). Mesa sets
    // it for every non-normalized type. Half-float conversion and blend
    // rounding are checked separately in the non-RGBA8 admission.
    if t.info & (1 << 18) != 0 && !storage.is_some_and(|f| f.is_float()) {
        return Some("skipped_CB_COLOR0_INFO_ROUND_MODE");
    }
    // Sub-reasons of skipped_target_format_or_blend (colour::FORMAT_OR_BLEND).
    if t.slot != 0 {
        return Some("skipped_target_format_or_blend_slot");
    }
    if storage.is_none() {
        return Some(colour::storage_refusal(t.format(), t.number_type()));
    }
    if let Some(reason) = colour::color_control_refusal(color_control) {
        return Some(reason);
    }
    colour::slice_refusal(t)
}

/// The same software graphics ABI for live translation and static admission.
#[inline]
pub(crate) fn shader_abi(
    shader: opgpu_drawstate::state::Shader,
    launch: opgpu_drawstate::Launch,
    d: &DrawState,
) -> crate::shader::GraphicsAbi {
    crate::shader::GraphicsAbi::new(shader, launch, d.io.col_format, true)
        .with_io(d.io)
        .with_rectlist(
            d.primitive_type == 17,
            d.raster.su_sc_mode_cntl & (1 << 19) != 0,
        )
        .with_dx_clip(d.viewport.clip_cntl & (1 << 19) != 0)
        .with_depth_before_shader(
            fields::db_shader_control::DEPTH_BEFORE_SHADER.get(d.depth.shader_control) != 0,
        )
        .with_depth_clear(z_clear(d).then_some(d.depth.depth_clear))
        .with_depth_export(depth_export(d).then_some((d.viewport.zmin, d.viewport.zmax)))
        .with_export_rounding(colour::export_rounding(d))
}

/// CB_COLOR_CONTROL colour-block mode. Live execution dispatches these before
/// the ordinary draw gates and never reads the pixel shader.
#[inline]
pub(crate) fn colour_block_mode(d: &DrawState) -> Option<u32> {
    colour_block::operation(d)
}
