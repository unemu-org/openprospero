// SPDX-License-Identifier: BSD-2-Clause
//! Opt-in, exclusive CPU preparation accounting. Never used for cache identity.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use std::time::Instant;

#[derive(Clone, Copy)]
#[repr(usize)]
pub enum PrepPhase {
    State,
    Program,
    TextureDiscovery,
    TextureLookup,
    Translation,
    Attachment,
    Vertex,
    ReadSet,
    Device,
    Heap,
    Parameters,
    Draw,
    Publication,
    ShaderModule,
    PipelineKey,
    PipelineLookup,
    Descriptor,
    TextureBind,
    VertexPrepass,
    RunRest,
    TranslationKey,
    Packet,
    Retire,
    Alloc,
    DrawState,
    DrawDiagnostic,
    DrawDepthPlan,
    DrawCall,
    DrawCommit,
    RunCleanup,
    AttachmentAlias,
    AttachmentColourCheck,
    AttachmentDepthCheck,
    AttachmentDepthLoad,
    DeviceCapabilities,
    DeviceLoad,
    ImportMapping,
    ImportBacking,
    ImportView,
    PublicationCheck,
    PublicationExecute,
    BatchPlan,
    BatchRelease,
    DrawValidation,
    DrawAttachment,
    DrawEnqueue,
    AttachmentDepthVersions,
    AttachmentStencilCheck,
    AttachmentDepthPermission,
    DescriptorPool,
    DescriptorSets,
    DescriptorReset,
    ImmediateAttachment,
    ImmediateRecord,
    ImmediateRelease,
    ImmediateReadback,
    VertexGeometry,
    VertexInput,
    VertexAliases,
    VertexFeedback,
    VertexMirror,
    DescriptorUpdate,
    ImportAssembly,
    ImportJoin,
    VertexDependencies,
    VertexCoverage,
}
const N: usize = 66;
const NAMES: [&str; N] = [
    "state",
    "program",
    "texture_discovery",
    "texture_lookup",
    "translation",
    "attachment",
    "vertex",
    "read_set",
    "device",
    "heap",
    "parameters",
    "draw",
    "publication",
    "shader_module",
    "pipeline_key",
    "pipeline_lookup",
    "descriptor",
    "texture_bind",
    "vertex_prepass",
    "run_rest",
    "translation_key",
    "packet",
    "retire",
    "alloc",
    "draw_state",
    "draw_diagnostic",
    "draw_depth_plan",
    "draw_call",
    "draw_commit",
    "run_cleanup",
    "attachment_alias",
    "attachment_colour_check",
    "attachment_depth_check",
    "attachment_depth_load",
    "device_capabilities",
    "device_load",
    "import_mapping",
    "import_backing",
    "import_view",
    "publication_check",
    "publication_execute",
    "batch_plan",
    "batch_release",
    "draw_validation",
    "draw_attachment",
    "draw_enqueue",
    "attachment_depth_versions",
    "attachment_stencil_check",
    "attachment_depth_permission",
    "descriptor_pool",
    "descriptor_sets",
    "descriptor_reset",
    "immediate_attachment",
    "immediate_record",
    "immediate_release",
    "immediate_readback",
    "vertex_geometry",
    "vertex_input",
    "vertex_aliases",
    "vertex_feedback",
    "vertex_mirror",
    "descriptor_update",
    "import_assembly",
    "import_join",
    "vertex_dependencies",
    "vertex_coverage",
];
#[derive(Clone, Copy)]
#[repr(usize)]
pub enum PrepCounter {
    DescriptorPools,
    DescriptorSets,
    DescriptorWrites,
    HeapAllocs,
    HeapHits,
    BufferAllocs,
    BufferBytes,
    TextureHits,
    TextureMisses,
    TranslationFingerprintBytes,
    TextureFreshnessPieces,
    TranslationHits,
    TranslationMisses,
    NativeCacheHits,
    NativeCacheMisses,
    TextureBufferAllocs,
    VertexBufferAllocs,
    BufferPoolHits,
    BufferPoolMisses,
    DescriptorPoolHits,
    BufferPoolMissOversize,
    BufferPoolMissNoKey,
    BufferPoolTrimBytes,
    BufferPoolTrimCount,
    BufferPoolTrimAge,
    BufferPoolRejectBytes,
    BufferPoolRejectCount,
    GeometryHits,
    GeometryMisses,
    FeedbackHits,
    FeedbackMisses,
    DescriptorCacheHits,
    DescriptorCacheMisses,
    BufferMaps,
    StagingCopyBytes,
    LaunchCopyBytes,
    LaunchStorageHits,
    LaunchStorageMisses,
    BufferTableHits,
    BufferTableMisses,
    TargetCacheHits,
    TargetCacheMisses,
    TargetCacheEvictions,
    /// Allocation bytes of evicted or rejected idle pairs.
    TargetCacheEvictedBytes,
    /// Overlaps DeviceLoad; kept as a counter to preserve its existing clock.
    TargetCreateNs,
    NativeSurfaceReservations,
    /// Overlaps Publication: includes both native allocation and depth handoff.
    NativeSurfaceReservationNs,
    AttachmentImagePoolHits,
    AttachmentImagePoolMisses,
}
const COUNTERS: [&str; 49] = [
    "descriptor_pools",
    "descriptor_sets",
    "descriptor_writes",
    "heap_allocs",
    "heap_hits",
    "buffer_allocs",
    "buffer_bytes",
    "texture_hits",
    "texture_misses",
    "translation_fingerprint_bytes",
    "texture_freshness_pieces",
    "translation_hits",
    "translation_misses",
    "native_cache_hits",
    "native_cache_misses",
    "texture_buffer_allocs",
    "vertex_buffer_allocs",
    "buffer_pool_hits",
    "buffer_pool_misses",
    "descriptor_pool_hits",
    "buffer_pool_miss_oversize",
    "buffer_pool_miss_no_key",
    "buffer_pool_trim_bytes",
    "buffer_pool_trim_count",
    "buffer_pool_trim_age",
    "buffer_pool_reject_bytes",
    "buffer_pool_reject_count",
    "geometry_hits",
    "geometry_misses",
    "feedback_hits",
    "feedback_misses",
    "descriptor_cache_hits",
    "descriptor_cache_misses",
    "buffer_maps",
    "staging_copy_bytes",
    "launch_copy_bytes",
    "launch_storage_hits",
    "launch_storage_misses",
    "buffer_table_hits",
    "buffer_table_misses",
    "target_cache_hits",
    "target_cache_misses",
    "target_cache_evictions",
    "target_cache_evicted_bytes",
    "target_create_ns",
    "native_surface_reservations",
    "native_surface_reservation_ns",
    "attachment_image_pool_hits",
    "attachment_image_pool_misses",
];
#[derive(Clone, Copy)]
pub struct PrepStats {
    ns: [u128; N],
    counters: [u64; COUNTERS.len()],
}
impl Default for PrepStats {
    fn default() -> Self {
        Self {
            ns: [0; N],
            counters: [0; COUNTERS.len()],
        }
    }
}
/// One serial execution lane. Scopes may nest, but must finish in stack order.
/// No clocks, locks, allocations or counter updates when disabled.
#[derive(Default)]
pub struct PreparationProfile {
    enabled: AtomicBool,
    stats: Mutex<PrepStats>,
}
pub struct PrepMark {
    start: Instant,
    children: u128,
}
impl PreparationProfile {
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }
    pub fn stats(&self) -> PrepStats {
        *self.stats.lock().expect("preparation profile poisoned")
    }
    pub fn mark(&self) -> Option<PrepMark> {
        if !self.enabled() {
            return None;
        }
        let children = self.stats().ns.iter().sum();
        Some(PrepMark {
            start: Instant::now(),
            children,
        })
    }
    pub fn finish(&self, mark: Option<PrepMark>, phase: PrepPhase, excluded_us: u64) {
        if let Some(mark) = mark {
            let elapsed = mark.start.elapsed().as_nanos();
            self.finish_ns(mark.children, elapsed, phase, excluded_us);
        }
    }
    fn finish_ns(&self, before: u128, elapsed: u128, phase: PrepPhase, excluded_us: u64) {
        let mut stats = self.stats.lock().expect("preparation profile poisoned");
        let children = stats.ns.iter().sum::<u128>().saturating_sub(before);
        stats.ns[phase as usize] +=
            elapsed.saturating_sub(children + u128::from(excluded_us) * 1000);
    }
    pub fn count(&self, counter: PrepCounter, value: u64) {
        if self.enabled() {
            self.stats
                .lock()
                .expect("preparation profile poisoned")
                .counters[counter as usize] += value;
        }
    }
    pub(super) fn count_buffer_pool_trims(
        &self,
        before: super::reuse::Stats,
        after: super::reuse::Stats,
    ) {
        if !self.enabled() || after.trims == before.trims {
            // The warm path returns buffers without any eviction or lock in
            // the preparation profiler.
            return;
        }
        let mut stats = self.stats.lock().expect("preparation profile poisoned");
        for (counter, delta) in [
            (
                PrepCounter::BufferPoolTrimBytes,
                after.trim_bytes - before.trim_bytes,
            ),
            (
                PrepCounter::BufferPoolTrimCount,
                after.trim_count - before.trim_count,
            ),
            (
                PrepCounter::BufferPoolTrimAge,
                after.trim_age - before.trim_age,
            ),
            (
                PrepCounter::BufferPoolRejectBytes,
                after.reject_bytes - before.reject_bytes,
            ),
            (
                PrepCounter::BufferPoolRejectCount,
                after.reject_count - before.reject_count,
            ),
        ] {
            stats.counters[counter as usize] += delta;
        }
    }
}
impl PrepStats {
    /// Small opt-in per-draw reports use the same exclusive clocks as submit
    /// totals, so the 22 draws can be inspected without another timing system.
    pub fn selected_fields_since(
        &self,
        before: Self,
        phases: &[PrepPhase],
        counters: &[PrepCounter],
    ) -> String {
        phases
            .iter()
            .map(|p| {
                let i = *p as usize;
                format!(
                    "prep_{}_us={}",
                    NAMES[i],
                    self.ns[i].saturating_sub(before.ns[i]) / 1000
                )
            })
            .chain(counters.iter().map(|c| {
                let i = *c as usize;
                format!(
                    "prep_{}={}",
                    COUNTERS[i],
                    self.counters[i].saturating_sub(before.counters[i])
                )
            }))
            .collect::<Vec<_>>()
            .join(" ")
    }
    /// The budget is the unchanged legacy other_us. Independent microsecond
    /// clocks can round across boundaries. Keep raw attribution and use a signed
    /// remainder; a negative remainder also appears as prep_overlap_us.
    pub fn fields_since(&self, before: Self, budget_us: u128) -> String {
        let mut attributed = 0;
        let mut fields = Vec::new();
        for (i, name) in NAMES.iter().enumerate() {
            let raw = self.ns[i].saturating_sub(before.ns[i]) / 1000;
            attributed += raw;
            fields.push(format!("prep_{name}_us={raw}"));
        }
        fields.push(format!(
            "other_rest_us={}",
            budget_us as i128 - attributed as i128
        ));
        fields.push(format!(
            "prep_overlap_us={}",
            attributed.saturating_sub(budget_us)
        ));
        for (i, name) in COUNTERS.iter().enumerate() {
            fields.push(format!(
                "prep_{name}={}",
                self.counters[i].saturating_sub(before.counters[i])
            ));
        }
        fields.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pool_trim_deltas_are_opt_in_and_keep_each_primary_cause() {
        let p = PreparationProfile::default();
        let before = super::super::reuse::Stats {
            trim_bytes: 4,
            trim_count: 6,
            trim_age: 8,
            reject_bytes: 10,
            reject_count: 12,
            ..Default::default()
        };
        let after = super::super::reuse::Stats {
            trims: 15,
            trim_bytes: 5,
            trim_count: 8,
            trim_age: 11,
            reject_bytes: 14,
            reject_count: 17,
            ..Default::default()
        };
        p.count_buffer_pool_trims(before, after);
        assert_eq!(p.stats().counters, [0; COUNTERS.len()]);
        p.set_enabled(true);
        let baseline = p.stats();
        p.count_buffer_pool_trims(before, after);
        let fields = p.stats().fields_since(baseline, 0);
        for field in [
            "prep_buffer_pool_trim_bytes=1",
            "prep_buffer_pool_trim_count=2",
            "prep_buffer_pool_trim_age=3",
            "prep_buffer_pool_reject_bytes=4",
            "prep_buffer_pool_reject_count=5",
        ] {
            assert!(fields.split_whitespace().any(|f| f == field), "{fields}");
        }
    }
    #[test]
    fn disabled_and_nested_accounting_and_budget() {
        let p = PreparationProfile::default();
        assert!(p.mark().is_none());
        p.count(PrepCounter::DescriptorSets, 2);
        assert_eq!(p.stats().counters, [0; COUNTERS.len()]);
        p.set_enabled(true);
        p.finish_ns(0, 4000, PrepPhase::Descriptor, 0);
        // A 10 us outer scope includes 4 us of children and 2 us of old phases.
        p.finish_ns(0, 10000, PrepPhase::Draw, 2);
        assert_eq!(p.stats().ns.iter().sum::<u128>(), 8000);
        let fields = p.stats().fields_since(PrepStats::default(), 7);
        let get = |name: &str| {
            fields
                .split_whitespace()
                .find_map(|f| f.strip_prefix(name))
                .unwrap()
                .parse::<i128>()
                .unwrap()
        };
        let sum: i128 = NAMES.iter().map(|n| get(&format!("prep_{n}_us="))).sum();
        assert_eq!(sum + get("other_rest_us="), 7);
        assert_eq!(get("prep_overlap_us="), 1);
    }
}
