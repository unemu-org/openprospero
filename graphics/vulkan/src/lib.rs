// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Headless Vulkan draw device. Reuses the reviewed port-8d device setup.
use std::{ffi::CStr, sync::Mutex};

mod batch;
mod command_reuse;
mod environment;
#[path = "../../float_mode.rs"]
mod float_mode;
pub use command_reuse::CommandLifecycleStats;
mod wait_attribution;
pub use wait_attribution::WaitScope;
mod context_heaps;
mod cpu_profile;
pub use cpu_profile::{PrepCounter, PrepMark, PrepPhase, PrepStats, PreparationProfile};
mod gfx7;
pub mod profile_log;
pub mod trace;
pub use gfx7::{BlendState, ColourFormat, DepthFormat, StencilState};
mod guest_compute;
pub use guest_compute::{GuestComputeBuffers, GuestComputeLimits, GUEST_COMPUTE_PUSH_BYTES};
mod guest_surface;
pub use guest_surface::{
    ResidencyReservation, SurfaceResult, SurfaceSource, NATIVE_RESIDENCY_LIMIT,
    NATIVE_RESIDENCY_PRESSURE,
};
mod host_import;
#[path = "../../host_sched.rs"]
mod host_sched;
#[cfg(target_os = "linux")]
mod udmabuf;
pub use host_import::{
    HostImportFallbackStats, HostImportStats, ImportPin, ImportRelease, ImportedRange,
    SharedImportStatus, SharedRegion, RELEASE_AGE as IMPORT_RELEASE_AGE,
};
mod depth_image_pool;
mod memory_budget;
pub use memory_budget::{
    Heap as MemoryHeap, MemoryReport, Plan as MemoryPlan, Sample as MemorySample,
};
mod mrt;
pub use mrt::{mrt_needs_independent_blend, MrtAttachment, MrtOutput, MAX_COLOUR_TARGETS};
mod pipeline;
mod preparation;
mod reuse;
pub use preparation::PreparationCacheStats;
mod target_cache;
use target_cache::TargetCache;
mod texture;
mod tiling;
pub use batch::{
    draw_failed, BatchResult, CompletedInterval, EagerSubmit, LaunchSnapshot, PhaseStats,
    DIAGNOSTIC_STATUS,
};
use batch::{Batch, Command, Prepared, VertexPrepass};
use pipeline::PipelineStore;
pub use pipeline::{PipelineCompilation, PipelineKeyStats, PipelineShaderInput, PipelineStats};
pub use texture::{
    host_layout, host_level_bytes, host_texture_format, packed_layout, packed_level_bytes,
    texture_format, texture_layout, TextureBinding, TextureData, TextureSampler, TextureShape,
    TextureStats, TextureView, MAX_NATIVE_TEXTURE_BYTES,
};
pub use tiling::{SurfaceStats, TiledData, TransferConversion, TransferPlan, TransferRole};

use ash::vk;

/// Process startup control, sampled with the other engine environment settings.
pub fn attachment_copy_reference_from_env() -> bool {
    environment::settings().attachment_copy_reference
}

/// One execution lane on the existing worker. No second lane is admitted in S4a.
/// Device caches are shared; every interval, heap and scratch target is lane-owned.
pub struct Vk {
    // Drop all lane fields before releasing the last shared device owner.
    lane: Lane,
    shared: std::sync::Arc<Device>,
}

/// Immutable Vulkan handles/capabilities plus explicitly locked shared caches.
/// Ash device calls use Vulkan's object-specific synchronization: queue submission
/// takes `queue`; pipeline/texture/import mutations take their respective locks.
/// `submission` remains the existing coarse execution gate in S4a (including
/// waits); S4b must narrow it before enabling overlapping lane execution.
///
/// Lock order for shared state: submission -> textures -> compute/imports ->
/// reuse pools; pipeline/render-pass cache guards are released before taking the
/// texture guard. Budget and queue are leaf locks. The queue guard covers only
/// vkQueueSubmit, never a fence wait or compilation. MAP metadata guards are
/// released before any Vulkan call. Lane-local locks are never acquired by a
/// different lane: existing paths can take batch/target/surface guards on either
/// side of a shared cache guard (e.g. texture staging's batch safety check).
/// S4b must keep that single-owner rule, release our output and all locks before
/// a cross-lane wait, and audit shared import view retirement across ALL lanes.
/// See runtime::executor::Lane for the S4b memory-ordering prerequisites.
pub struct Device {
    _entry: ash::Entry,
    instance: ash::Instance,
    device: ash::Device,
    queue: Mutex<vk::Queue>,
    family: u32,
    timestamp_bits: u32,
    memory: vk::PhysicalDeviceMemoryProperties,
    limits: vk::PhysicalDeviceLimits,
    /// Device heap budget at creation. Recording admission and the texture
    /// device bound derive from it; the live budget never lowers it.
    recording_heap_bytes: Mutex<u64>,
    /// Live budget scale of the idle pool caps, in parts per million. Leaf.
    memory_scale_ppm: std::sync::atomic::AtomicU64,
    /// Leaf lock; never held across a Vulkan call or another lock.
    memory_budget: Mutex<memory_budget::State>,
    native_residency: std::sync::Arc<Mutex<guest_surface::ResidencyBudget>>,
    submission: std::sync::Mutex<()>,
    buffer_pool: std::sync::Arc<Mutex<reuse::Pool<reuse::BufferKey, CachedBuffer>>>,
    staging_pool: std::sync::Arc<Mutex<reuse::Pool<reuse::BufferKey, CachedBuffer>>>,
    buffer_storage: std::sync::Arc<Mutex<reuse::BufferStorage>>,
    depth_image_pool: std::sync::Arc<Mutex<depth_image_pool::Pool>>,
    native_colour_image_pool: std::sync::Arc<Mutex<depth_image_pool::Pool>>,
    descriptor_pool: std::sync::Arc<Mutex<reuse::Pool<u32, vk::DescriptorPool>>>,
    command_cache: command_reuse::Shared,
    pipelines: Mutex<PipelineStore>,
    depth_renderpasses: Mutex<
        preparation::Cache<(vk::Format, vk::Format), std::sync::Arc<preparation::RenderPass>, 8>,
    >,
    /// Multiple-render-target passes keyed by per-location colour formats
    /// (UNDEFINED = unused) and the depth format (UNDEFINED = none).
    mrt_renderpasses: Mutex<
        preparation::Cache<
            (Vec<vk::Format>, vk::Format),
            std::sync::Arc<preparation::RenderPass>,
            16,
        >,
    >,
    /// `independentBlend`: MRT attachments may use different blend states
    /// and write masks (enabled whenever the device reports it).
    independent_blend: bool,
    /// `depthBounds`: the DB depth-bounds test (S35 ln19), enabled whenever
    /// the device reports it; without it such draws refuse by name.
    depth_bounds: bool,
    /// `VK_EXT_shader_viewport_index_layer` (S35 layered GS copy draws): a vertex
    /// shader writes `Layer`. Enabled whenever the device lists it; the instance
    /// is Vulkan 1.1, so the promoted 1.2 `shaderOutputLayer` feature is not used.
    layer_output: bool,
    textures: Mutex<texture::Textures>,
    compute: Mutex<tiling::ComputeStore>,
    depth_formats: [bool; 3],
    /// Optimal-tiling features per `ColourFormat::ALL` entry.
    colour_formats: [vk::FormatFeatureFlags; ColourFormat::ALL.len()],
    sampled_formats: std::collections::HashMap<i32, vk::FormatFeatureFlags>,
    bda: ash::khr::buffer_device_address::Device,
    external_host: Option<ash::ext::external_memory_host::Device>,
    dynamic_blend: Option<ash::ext::extended_dynamic_state3::Device>,
    #[cfg(target_os = "linux")]
    dma_import: Option<udmabuf::Importer>,
    import_alignment: u64,
    import_contract: Option<host_import::SharedAliasContract>,
    identity: u64,
    imports: Mutex<host_import::Imports>,
    pub name: String,
    pub fragment_quads: bool,
    sampler_anisotropy: bool,
    shader_resource_min_lod: bool,
    image_cube_array: bool,
}

/// All mutable execution state whose retirement depends on this lane's Batch.
/// In particular, retention uses only this lane's mirror LRU: sharing the heap
/// table would let another lane evict allocations still referenced by this batch
/// (review finding 3). Reuse pools may be shared because checked-out owners stay
/// private through confirmed completion; heap/target scratch caches may not.
#[derive(Default)]
struct Lane {
    attachment_copy_reference: bool,
    identity: LaneIdentity,
    preparation_profile: std::sync::Arc<PreparationProfile>,
    heap_cache: std::sync::Mutex<Option<CachedBuffer>>,
    context_heaps: Mutex<context_heaps::ContextHeaps<CachedBuffer>>,
    target_cache: std::sync::Mutex<TargetCache>,
    batch: Mutex<Batch>,
    wait_attribution: std::sync::Arc<Mutex<wait_attribution::Attribution>>,
    command_profile: std::sync::Arc<Mutex<CommandLifecycleStats>>,
    buffer_allocs: std::sync::atomic::AtomicU64,
    buffer_alloc_us: std::sync::atomic::AtomicU64,
    guest_surfaces: Mutex<guest_surface::GuestSurfaces>,
    guest_compute: Mutex<guest_compute::State>,
}

// Surface tokens name lane-local stores, whereas imported ranges name Device.
// Keeping those authorities distinct prevents identical per-lane result indices
// from accepting another lane's token after Device is shared.
struct LaneIdentity(u64);
impl Default for LaneIdentity {
    fn default() -> Self {
        Self(next_identity())
    }
}

// Keep the existing Vulkan entry points as a lane facade. Field lookup through
// Deref reaches only shared Device state; lane accesses are explicit below.
impl std::ops::Deref for Vk {
    type Target = Device;
    fn deref(&self) -> &Device {
        &self.shared
    }
}

fn next_identity() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
fn err(what: &str) -> impl Fn(vk::Result) -> String + '_ {
    move |e| format!("{what}: {e:?}")
}

/// A submitted command owns resources the driver may still be using. On any
/// unconfirmed completion, retain those owners without running destructors and
/// fail-stop the runtime. In particular, unwinding into device_wait_idle is not
/// recovery: it can block transport stop/remap forever. The outer MAP mirror
/// heap and device remain owned on the caller's stack until process exit too.
fn finish_submission<T>(owners: T, wait: impl FnOnce(&T) -> Result<(), vk::Result>) -> T {
    if let Err(error) = wait(&owners) {
        let _quarantine = std::mem::ManuallyDrop::new(owners);
        fatal_in_flight(error);
    }
    owners
}

fn fatal_in_flight(_error: vk::Result) -> ! {
    // Status 70 is fatal_gpu_unconfirmed_completion. Do not even attempt a
    // diagnostic: stderr can be closed, full, locked, or backed by a blocking
    // device. Formatting/panicking could unwind past quarantined Objects and
    // free the caller's device-address heap. _exit also bypasses exit handlers
    // and stdio flushing; nothing on this path allocates, locks or unwinds.
    // SAFETY: immediate process termination intentionally retains all GPU owners.
    unsafe { libc::_exit(70) }
}

/// The Vulkan loader: the default search, then the Homebrew location on macOS.
fn load() -> Result<ash::Entry, String> {
    // SAFETY: loading the system Vulkan loader; its entry points are only called through
    // ash's typed wrappers.
    if let Ok(e) = unsafe { ash::Entry::load() } {
        return Ok(e);
    }
    let mut tried = Vec::new();
    for p in [
        std::env::var("OPGPU_VULKAN_LIB").unwrap_or_default(),
        "/opt/homebrew/lib/libvulkan.1.dylib".to_string(),
        "/usr/local/lib/libvulkan.1.dylib".to_string(),
    ] {
        if p.is_empty() {
            continue;
        }
        // SAFETY: as above.
        match unsafe { ash::Entry::load_from(&p) } {
            Ok(e) => return Ok(e),
            Err(e) => tried.push(format!("{p}: {e}")),
        }
    }
    Err(format!("no Vulkan loader ({})", tried.join("; ")))
}

impl Device {
    fn destroy_resource_pools(&self) {
        // All queued/image/surface owners must be released before this drain.
        // Use the same teardown in host lifetime tests and whole-device Drop.
        let mut buffers: Vec<_> = self.buffer_pool.lock().unwrap().drain().collect();
        buffers.extend(self.staging_pool.lock().unwrap().drain());
        let pools: Vec<_> = self.descriptor_pool.lock().unwrap().drain().collect();
        let mut images: Vec<_> = self.depth_image_pool.lock().unwrap().drain().collect();
        images.extend(self.native_colour_image_pool.lock().unwrap().drain());
        unsafe {
            for buffer in buffers {
                buffer.destroy(&self.device);
            }
            for pool in pools {
                self.device.destroy_descriptor_pool(pool, None);
            }
            for image in images {
                image.destroy(&self.device);
            }
        }
    }
}

impl Vk {
    /// Differential oracle for deferred colour rendering. Configure before use.
    pub fn set_attachment_copy_reference(&mut self, enabled: bool) {
        self.lane.attachment_copy_reference = enabled;
    }
    pub fn set_preparation_profile(&mut self, profile: std::sync::Arc<PreparationProfile>) {
        self.lane.preparation_profile = profile;
    }
    pub fn preparation_profile(&self) -> &PreparationProfile {
        &self.lane.preparation_profile
    }
    /// Vulkan feature enabled for the SPIR-V MinLod operand.
    pub fn supports_shader_resource_min_lod(&self) -> bool {
        self.shader_resource_min_lod
    }

    /// Whether the device enabled `depthBounds` (DB_DEPTH_CONTROL.DEPTH_BOUNDS_ENABLE).
    pub fn supports_depth_bounds(&self) -> bool {
        self.depth_bounds
    }
    pub fn supports_anisotropy(&self, ratio: u32) -> bool {
        ratio == 0
            || (self.sampler_anisotropy && ratio as f32 <= self.limits.max_sampler_anisotropy)
    }
    pub fn begin_submit(&self) {
        self.discard_intervals_at_boundary();
        self.lane.batch.lock().expect("batch poisoned").completed = None;
        self.lane.wait_attribution.lock().unwrap().begin_submit();
        self.textures
            .lock()
            .expect("texture cache poisoned")
            .begin_submit();
        self.pipelines
            .lock()
            .expect("pipeline cache poisoned")
            .begin_submit();
    }

    pub fn wait_scope(
        &self,
        reason: &'static str,
        host_read: &'static str,
        overlap: &'static str,
        draw: u64,
    ) -> WaitScope {
        wait_attribution::scope(
            &self.lane.wait_attribution,
            reason,
            host_read,
            overlap,
            draw,
        )
    }

    pub fn advance_wait_interval(&self) {
        self.lane
            .wait_attribution
            .lock()
            .unwrap()
            .advance_interval();
    }

    /// Device limits for the translated VS-to-PS interface.
    pub fn graphics_interface_limits(&self) -> (u32, u32) {
        (
            self.limits.max_vertex_output_components,
            self.limits.max_fragment_input_components,
        )
    }

    /// Current SUBMIT only; unlike PhaseStats, cleared by begin_submit().
    pub fn wait_origin_summary(&self) -> String {
        self.lane.wait_attribution.lock().unwrap().summary()
    }
    /// Microseconds inside successful fence waits, keyed exactly like counts.
    pub fn wait_origin_us_summary(&self) -> String {
        self.lane
            .wait_attribution
            .lock()
            .unwrap()
            .duration_summary()
    }
    pub fn join_origin_summary(&self) -> String {
        self.lane.wait_attribution.lock().unwrap().join_summary()
    }

    /// Sum of the current SUBMIT's origin counters, including recovery waits.
    pub fn attributed_waits(&self) -> u64 {
        self.lane.wait_attribution.lock().unwrap().count()
    }

    /// Seed the first draw when the device was created during this SUBMIT.
    pub fn prepare_wait_draw(&self, draw: u64) {
        self.lane
            .wait_attribution
            .lock()
            .unwrap()
            .prepare_draw(draw);
    }

    pub fn host_read_scope(&self, category: &'static str) -> WaitScope {
        wait_attribution::host_read_scope(&self.lane.wait_attribution, category)
    }

    pub fn recovery_wait_scope(&self) -> WaitScope {
        wait_attribution::recovery_scope(&self.lane.wait_attribution)
    }

    pub fn end_submit(&self) {
        self.discard_intervals_at_boundary();
        self.age_import_windows();
        // Driver samples are rate-limited (memory_budget::REFRESH); import
        // changes replan from the cache. Apply caps before the texture trim.
        self.refresh_memory_budget(false);
        // READ: idle image destruction never waits on a fence. Trim once here,
        // after completion releases draw owners, outside per-draw preparation.
        {
            let mut textures = self.textures.lock().expect("texture cache poisoned");
            let limit = self.texture_idle_limit_for(textures.working_set_bytes());
            textures.evict_idle(limit);
        }
        let (buffers, before, after, idle_count) = {
            let mut pool = self.buffer_pool.lock().unwrap();
            let before = pool.stats;
            let buffers = pool.end_submit();
            (buffers, before, pool.stats, pool.len())
        };
        self.lane
            .preparation_profile
            .count_buffer_pool_trims(before, after);
        if self.lane.preparation_profile.enabled() {
            // Trimming happens after draw_batch's profile window. Report the
            // cumulative causes here too, so age losses cannot go unseen.
            crate::profile_eprintln!("opgpu: phase=buffer_pool_storage idle_bytes={} idle_count={idle_count} trim_bytes_total={} trim_count_total={} trim_age_total={} reject_bytes_total={} reject_count_total={}",
                after.bytes, after.trim_bytes, after.trim_count, after.trim_age,
                after.reject_bytes, after.reject_count);
        }
        let (staging, staging_before, staging_after, staging_idle_count) = {
            let mut pool = self.staging_pool.lock().unwrap();
            let before = pool.stats;
            let staging = pool.end_submit();
            (staging, before, pool.stats, pool.len())
        };
        self.lane
            .preparation_profile
            .count_buffer_pool_trims(staging_before, staging_after);
        let descriptors = self.descriptor_pool.lock().unwrap().end_submit();
        let mut images = {
            let mut pool = self.depth_image_pool.lock().unwrap();
            let images = pool.end_submit();
            if self.lane.preparation_profile.enabled() {
                crate::profile_eprintln!("opgpu: phase=depth_image_pool idle_bytes={} idle_count={} hits_total={} misses_total={} trims_total={}",
                    pool.stats.bytes, pool.len(), pool.stats.hits, pool.stats.misses, pool.stats.trims);
            }
            images
        };
        {
            let mut pool = self.native_colour_image_pool.lock().unwrap();
            images.extend(pool.end_submit());
            if self.lane.preparation_profile.enabled() {
                crate::profile_eprintln!("opgpu: phase=native_colour_image_pool idle_bytes={} idle_count={} hits_total={} misses_total={} trims_total={}",
                    pool.stats.bytes, pool.len(), pool.stats.hits, pool.stats.misses, pool.stats.trims);
            }
        }
        unsafe {
            for buffer in buffers.into_iter().chain(staging) {
                buffer.trace_pool(&self.lane.preparation_profile, "age");
                buffer.destroy(&self.device);
            }
            for pool in descriptors {
                self.device.destroy_descriptor_pool(pool, None);
            }
            for image in images {
                image.destroy(&self.device);
            }
        }
        if self.lane.preparation_profile.enabled() {
            self.profile_target_cache_storage();
            let live = self.buffer_storage.lock().unwrap();
            // Gauges, not per-submit deltas. Counts owned vkMapMemory BOs;
            // externally mapped host/DMA-BUF imports are excluded.
            crate::profile_eprintln!("opgpu: phase=staging_storage live_staging_bytes={} staging_bo_count={} mapped_bo_count={} mapped_buffer_bytes={} staging_byte_limit={} staging_bo_limit={} idle_staging_bytes={} idle_staging_bo_count={} trim_bytes_total={} trim_count_total={} trim_age_total={} reject_bytes_total={} reject_count_total={} replay_reserved_bytes={} replay_reserved_bos={}",
                live.staging_bytes, live.staging_bos, live.mapped_bos, live.mapped_bytes,
                reuse::MAX_STAGING_BYTES, reuse::MAX_STAGING_BUFFERS,
                staging_after.bytes, staging_idle_count, staging_after.trim_bytes,
                staging_after.trim_count, staging_after.trim_age,
                staging_after.reject_bytes, staging_after.reject_count,
                live.replay_bytes, live.replay_bos);
        }
    }

    fn trim_idle_staging(&self) {
        let idle: Vec<_> = self.staging_pool.lock().unwrap().drain().collect();
        for raw in idle {
            unsafe { raw.destroy(&self.device) };
        }
    }

    pub fn pipeline_key_histogram(&self) -> PipelineKeyStats {
        self.pipelines
            .lock()
            .expect("pipeline cache poisoned")
            .key_stats()
    }
    pub fn pipeline_stats(&self) -> PipelineStats {
        self.pipelines
            .lock()
            .expect("pipeline cache poisoned")
            .stats
    }

    pub fn pipeline_compilations(&self) -> Vec<PipelineCompilation> {
        self.pipelines
            .lock()
            .expect("pipeline cache poisoned")
            .compilations
            .clone()
    }
    /// Flush the optional driver cache without waiting for device destruction.
    pub fn save_pipeline_cache(&self) -> Result<(), String> {
        self.pipelines
            .lock()
            .map_err(|_| "pipeline cache poisoned")?
            .save(&self.device)
    }
    fn log_dynamic_blend(
        blend_extension: bool,
        blend_features: &vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT<'_>,
        dynamic_blend_enabled: bool,
    ) {
        if environment::settings().profile_sync {
            crate::profile_eprintln!(
                "opgpu: dynamic_blend extension={blend_extension} color_blend_enable={} color_blend_equation={} color_write_mask={} enabled={dynamic_blend_enabled}",
                blend_features.extended_dynamic_state3_color_blend_enable != 0,
                blend_features.extended_dynamic_state3_color_blend_equation != 0,
                blend_features.extended_dynamic_state3_color_write_mask != 0,
            );
        }
    }

    pub fn new() -> Result<Self, String> {
        Self::new_with_import_probe(true)
    }

    fn new_with_import_probe(probe: bool) -> Result<Self, String> {
        let _ = environment::settings();
        let entry = load()?;
        let portability = c"VK_KHR_portability_enumeration";
        // SAFETY: plain Vulkan calls with valid create infos; every handle is destroyed in
        // `Drop` or before `run` returns.
        unsafe {
            let have: Vec<String> = entry
                .enumerate_instance_extension_properties(None)
                .map_err(err("instance extensions"))?
                .iter()
                .map(|p| {
                    CStr::from_ptr(p.extension_name.as_ptr())
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            let port = have.iter().any(|e| e == "VK_KHR_portability_enumeration");
            let exts = if port {
                vec![portability.as_ptr()]
            } else {
                vec![]
            };
            let app = vk::ApplicationInfo::default().api_version(vk::make_api_version(0, 1, 1, 0));
            let mut ici = vk::InstanceCreateInfo::default()
                .application_info(&app)
                .enabled_extension_names(&exts);
            if port {
                ici = ici.flags(vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR);
            }
            let instance = entry
                .create_instance(&ici, None)
                .map_err(err("create instance"))?;
            let mut instance_guard = InstanceGuard(Some(instance.clone()));
            let pd = *instance
                .enumerate_physical_devices()
                .map_err(err("physical devices"))?
                .first()
                .ok_or("no Vulkan device")?;
            let props = instance.get_physical_device_properties(pd);
            let mut identity = vk::PhysicalDeviceIDProperties::default();
            let mut subgroups = vk::PhysicalDeviceSubgroupProperties::default();
            let mut properties = vk::PhysicalDeviceProperties2::default()
                .push_next(&mut subgroups)
                .push_next(&mut identity);
            instance.get_physical_device_properties2(pd, &mut properties);
            let fragment_quads = subgroups
                .supported_stages
                .contains(vk::ShaderStageFlags::FRAGMENT)
                && subgroups
                    .supported_operations
                    .contains(vk::SubgroupFeatureFlags::BASIC | vk::SubgroupFeatureFlags::QUAD);
            let name = CStr::from_ptr(props.device_name.as_ptr())
                .to_string_lossy()
                .into_owned();
            let feats = instance.get_physical_device_features(pd);
            if feats.shader_int64 == 0
                || feats.fragment_stores_and_atomics == 0
                || feats.vertex_pipeline_stores_and_atomics == 0
            {
                return Err(format!(
                    "{name}: shaderInt64 and graphics stores/atomics required"
                ));
            }
            let mut supported_bda = vk::PhysicalDeviceBufferDeviceAddressFeatures::default();
            let mut supported =
                vk::PhysicalDeviceFeatures2::default().push_next(&mut supported_bda);
            instance.get_physical_device_features2(pd, &mut supported);
            if supported_bda.buffer_device_address == 0 {
                return Err(format!("{name}: bufferDeviceAddress feature unavailable"));
            }
            let family = instance
                .get_physical_device_queue_family_properties(pd)
                .iter()
                .position(|q| {
                    q.queue_flags
                        .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
                })
                .ok_or("no graphics queue")? as u32;
            let timestamp_bits = instance.get_physical_device_queue_family_properties(pd)
                [family as usize]
                .timestamp_valid_bits;
            let dexts: Vec<String> = instance
                .enumerate_device_extension_properties(pd)
                .map_err(err("device extensions"))?
                .iter()
                .map(|p| {
                    CStr::from_ptr(p.extension_name.as_ptr())
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            let blend_extension = dexts.iter().any(|e| e == "VK_EXT_extended_dynamic_state3");
            let mut blend_features = vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT::default();
            if blend_extension {
                let mut features =
                    vk::PhysicalDeviceFeatures2::default().push_next(&mut blend_features);
                instance.get_physical_device_features2(pd, &mut features);
            }
            let dynamic_blend_enabled =
                pipeline::dynamic_blend_supported(blend_extension, &blend_features);
            let barycentric_extension = dexts
                .iter()
                .any(|e| e == "VK_KHR_fragment_shader_barycentric");
            let mut barycentric = vk::PhysicalDeviceFragmentShaderBarycentricFeaturesKHR::default();
            if barycentric_extension {
                let mut features =
                    vk::PhysicalDeviceFeatures2::default().push_next(&mut barycentric);
                instance.get_physical_device_features2(pd, &mut features);
            }
            crate::profile_eprintln!("opgpu: vertex_coefficients barycentric_extension={barycentric_extension} barycentric_feature={} path=compute_exports_existing_barycentric_basis", barycentric.fragment_shader_barycentric != 0);
            // Identify the driver through its supported Vulkan properties.
            // Apple hosts fail closed even if an older driver omits driverID:
            // this backend uses MoltenVK there, including Intel/AMD GPUs.
            let mut driver_info = vk::PhysicalDeviceDriverProperties::default();
            if props.api_version >= vk::API_VERSION_1_2
                || dexts.iter().any(|e| e == "VK_KHR_driver_properties")
            {
                let mut p = vk::PhysicalDeviceProperties2::default().push_next(&mut driver_info);
                instance.get_physical_device_properties2(pd, &mut p);
            }
            let moltenvk =
                cfg!(target_vendor = "apple") || driver_info.driver_id == vk::DriverId::MOLTENVK;
            let subset = c"VK_KHR_portability_subset";
            let mut dext = if dexts.iter().any(|e| e == "VK_KHR_portability_subset") {
                vec![subset.as_ptr()]
            } else {
                vec![]
            };
            if dynamic_blend_enabled {
                dext.push(c"VK_EXT_extended_dynamic_state3".as_ptr());
            }
            // Layered GS copy draws (S35): Layer from the vertex stage. No feature
            // struct; the extension alone enables the SPIR-V capability.
            let layer_output = dexts
                .iter()
                .any(|e| e == "VK_EXT_shader_viewport_index_layer");
            if layer_output {
                dext.push(c"VK_EXT_shader_viewport_index_layer".as_ptr());
            }
            Self::log_dynamic_blend(blend_extension, &blend_features, dynamic_blend_enabled);
            // Live heap budget/usage for the idle pool caps (memory_budget.rs).
            let memory_budget_extension = dexts.iter().any(|e| e == "VK_EXT_memory_budget");
            if memory_budget_extension {
                dext.push(c"VK_EXT_memory_budget".as_ptr());
            }
            // Port 8d: guest memory through buffer device addresses (MAP table).
            if !dexts.iter().any(|e| e == "VK_KHR_buffer_device_address") {
                return Err(format!("{name}: no VK_KHR_buffer_device_address"));
            }
            dext.push(c"VK_KHR_buffer_device_address".as_ptr());
            // Separate mmap aliases require a platform contract and a startup
            // probe; HOST_COHERENT alone is insufficient (t5-host-import.md).
            let import_setting = std::env::var_os("OPGPU_HOST_IMPORT");
            #[cfg(target_os = "linux")]
            let mut udmabuf_device = if driver_info.driver_id == vk::DriverId::MESA_RADV
                && props.vendor_id == 0x1002
                && props.device_type == vk::PhysicalDeviceType::INTEGRATED_GPU
                && import_setting.as_deref() != Some(std::ffi::OsStr::new("off"))
                && dexts.iter().any(|e| e == "VK_EXT_external_memory_dma_buf")
                && dexts.iter().any(|e| e == "VK_KHR_external_memory_fd")
            {
                match udmabuf::open() {
                    Ok(file) => Some(file),
                    Err(e) => {
                        crate::profile_eprintln!(
                            "opgpu: phase=dma_buf_import result=unavailable reason={e:?}"
                        );
                        None
                    }
                }
            } else {
                None
            };
            #[cfg(target_os = "linux")]
            let dma_available = udmabuf_device.is_some();
            #[cfg(not(target_os = "linux"))]
            let dma_available = false;
            let import_contract = host_import::shared_alias_contract(
                cfg!(all(target_os = "macos", target_arch = "aarch64")),
                driver_info.driver_id,
                props.vendor_id,
                props.device_type,
                dexts.iter().any(|e| e == "VK_EXT_external_memory_host") || dma_available,
                import_setting.as_deref(),
            );
            let mut import_reason = import_contract
                .as_ref()
                .err()
                .copied()
                .unwrap_or("probe_pending");
            let mut has_external_host = if import_contract.is_ok()
                && dexts.iter().any(|e| e == "VK_EXT_external_memory_host")
            {
                let info = vk::PhysicalDeviceExternalBufferInfo::default()
                    .usage(host_import::IMPORT_USAGE)
                    .handle_type(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT);
                let mut external = vk::ExternalBufferProperties::default();
                instance.get_physical_device_external_buffer_properties(pd, &info, &mut external);
                let p = external.external_memory_properties;
                let supported = p
                    .external_memory_features
                    .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
                    && !p
                        .external_memory_features
                        .contains(vk::ExternalMemoryFeatureFlags::DEDICATED_ONLY)
                    && p.compatible_handle_types
                        .contains(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT);
                if !supported {
                    import_reason = "external_host_buffer_incompatible";
                    crate::profile_eprintln!(
                        "opgpu: phase=host_import_external_buffer properties={p:?}"
                    );
                }
                supported
            } else {
                false
            };
            let mut import_alignment = 0;
            if has_external_host {
                let mut host = vk::PhysicalDeviceExternalMemoryHostPropertiesEXT::default();
                let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut host);
                instance.get_physical_device_properties2(pd, &mut props);
                import_alignment = host.min_imported_host_pointer_alignment;
                if !import_alignment.is_power_of_two() || import_alignment > usize::MAX as u64 {
                    has_external_host = false;
                    import_alignment = 0;
                    import_reason = "invalid_import_alignment";
                } else {
                    dext.push(c"VK_EXT_external_memory_host".as_ptr());
                }
            }
            #[cfg(target_os = "linux")]
            if udmabuf_device.is_some() {
                let info = vk::PhysicalDeviceExternalBufferInfo::default()
                    .usage(host_import::IMPORT_USAGE)
                    .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
                let mut external = vk::ExternalBufferProperties::default();
                instance.get_physical_device_external_buffer_properties(pd, &info, &mut external);
                let p = external.external_memory_properties;
                if p.external_memory_features
                    .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
                    && p.compatible_handle_types
                        .contains(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
                {
                    match udmabuf::page_size() {
                        Ok(alignment) => {
                            dext.push(c"VK_EXT_external_memory_dma_buf".as_ptr());
                            dext.push(c"VK_KHR_external_memory_fd".as_ptr());
                            import_alignment = alignment as u64;
                            import_reason = "dma_buf_probe_pending";
                        }
                        Err(reason) => {
                            crate::profile_eprintln!(
                                "opgpu: phase=dma_buf_import result=unavailable reason={reason:?}"
                            );
                            udmabuf_device = None;
                        }
                    }
                } else {
                    crate::profile_eprintln!("opgpu: phase=dma_buf_import result=unavailable reason=external_buffer_incompatible properties={p:?}");
                    udmabuf_device = None;
                }
            }
            #[cfg(target_os = "linux")]
            let dma_available = udmabuf_device.is_some();
            let import_backend = host_import::select_import_backend(
                import_contract.as_ref().ok().copied(),
                has_external_host,
                dma_available,
            );
            crate::profile_eprintln!("opgpu: phase=host_import_contract enabled=false eligible={eligible} backend={import_backend:?} reason={import_reason} contract={:?} driver={:?} vendor={:#x} device_type={:?} alignment={import_alignment}", import_contract.as_ref().ok(), driver_info.driver_id, props.vendor_id, props.device_type, eligible = import_backend.is_some());
            let prio = [1.0f32];
            let qci = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&prio)];
            let enabled = vk::PhysicalDeviceFeatures::default()
                .sampler_anisotropy(feats.sampler_anisotropy != 0)
                .shader_resource_min_lod(feats.shader_resource_min_lod != 0)
                // Host-decoded BCn textures (S35); without it they refuse by name.
                .texture_compression_bc(feats.texture_compression_bc != 0)
                // Cube-array views (S35); without it they refuse by name.
                .image_cube_array(feats.image_cube_array != 0)
                .independent_blend(feats.independent_blend != 0)
                .depth_bounds(feats.depth_bounds != 0)
                .shader_int64(true)
                .fragment_stores_and_atomics(true)
                .vertex_pipeline_stores_and_atomics(true);
            let mut bda_features = vk::PhysicalDeviceBufferDeviceAddressFeatures::default()
                .buffer_device_address(true);
            // Enable only the three queried blend features, not the other
            // optional states reported in blend_features.
            let mut enabled_blend = vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT::default()
                .extended_dynamic_state3_color_blend_enable(true)
                .extended_dynamic_state3_color_blend_equation(true)
                .extended_dynamic_state3_color_write_mask(true);
            let mut dci = vk::DeviceCreateInfo::default()
                .queue_create_infos(&qci)
                .enabled_extension_names(&dext)
                .enabled_features(&enabled)
                .push_next(&mut bda_features);
            if dynamic_blend_enabled {
                dci = dci.push_next(&mut enabled_blend);
            }
            let device = instance
                .create_device(pd, &dci, None)
                .map_err(err("create device"))?;
            let external_host = has_external_host
                .then(|| ash::ext::external_memory_host::Device::new(&instance, &device));
            let dynamic_blend = dynamic_blend_enabled
                .then(|| ash::ext::extended_dynamic_state3::Device::new(&instance, &device));
            let queue = device.get_device_queue(family, 0);
            let memory = instance.get_physical_device_memory_properties(pd);
            // Prefer the driver's current heap budget; heap size is the
            // portable fallback (including drivers without EXT_memory_budget).
            let sampled_at = std::time::Instant::now();
            let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
            if memory_budget_extension {
                let mut properties =
                    vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
                instance.get_physical_device_memory_properties2(pd, &mut properties);
            }
            let recording_heap_bytes = memory.memory_heaps[..memory.memory_heap_count as usize]
                .iter()
                .enumerate()
                .filter(|(_, h)| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
                .map(|(i, h)| {
                    if budget.heap_budget[i] != 0 {
                        budget.heap_budget[i].min(h.size)
                    } else {
                        h.size
                    }
                })
                .max()
                .unwrap_or(0);
            let bda = ash::khr::buffer_device_address::Device::new(&instance, &device);
            let pipelines =
                match PipelineStore::new(&device, &props, identity.driver_uuid, moltenvk) {
                    Ok(cache) => cache,
                    Err(error) => {
                        device.destroy_device(None);
                        return Err(error);
                    }
                };
            let sampled_formats = texture::formats()
                .into_iter()
                .map(|f| {
                    // A BCn format is usable only with textureCompressionBC
                    // enabled, whatever the driver reports for its features.
                    let block = texture::host_layout(f).is_some_and(|(edge, _)| edge == 4);
                    (
                        f,
                        if block && feats.texture_compression_bc == 0 {
                            vk::FormatFeatureFlags::empty()
                        } else {
                            instance
                                .get_physical_device_format_properties(pd, vk::Format::from_raw(f))
                                .optimal_tiling_features
                        },
                    )
                })
                .collect();
            // READ: MoltenVK MVKPixelFormats.mm maps D32_SFLOAT_S8_UINT to
            // Depth32Float_Stencil8. Query the actual device, including transfer
            // support, rather than assuming the mapping exists on every host.
            // https://github.com/KhronosGroup/MoltenVK/blob/main/MoltenVK/MoltenVK/GPUObjects/MVKPixelFormats.mm
            let depth_formats = [DepthFormat::D16, DepthFormat::D32, DepthFormat::D32S8].map(|f| {
                instance
                    .get_physical_device_format_properties(pd, f.vk())
                    .optimal_tiling_features
                    .contains(
                        vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT
                            | vk::FormatFeatureFlags::TRANSFER_SRC
                            | vk::FormatFeatureFlags::TRANSFER_DST,
                    )
            });
            let colour_formats = ColourFormat::ALL.map(|f| {
                instance
                    .get_physical_device_format_properties(pd, f.vk())
                    .optimal_tiling_features
            });
            #[cfg(target_os = "linux")]
            let dma_import = udmabuf_device.map(|file| udmabuf::Importer {
                file,
                external: ash::khr::external_memory_fd::Device::new(&instance, &device),
            });
            instance_guard.0 = None;
            let mut gpu = Vk {
                shared: std::sync::Arc::new(Device {
                    _entry: entry,
                    instance,
                    device,
                    queue: Mutex::new(queue),
                    family,
                    memory,
                    recording_heap_bytes: Mutex::new(recording_heap_bytes),
                    memory_scale_ppm: memory_budget::FULL_SCALE_PPM.into(),
                    memory_budget: Mutex::new(memory_budget::State {
                        source: Some(memory_budget::Source {
                            physical: pd,
                            live: memory_budget_extension,
                            unified: props.device_type == vk::PhysicalDeviceType::INTEGRATED_GPU
                                || memory.memory_heap_count == 1,
                        }),
                        sampled_at: Some(sampled_at),
                        sample: memory_budget::Sample::from_properties(
                            &memory,
                            memory_budget_extension.then_some(&budget),
                        ),
                        refreshes: 1,
                        ..Default::default()
                    }),
                    native_residency: guest_surface::process_residency(),
                    limits: props.limits,
                    timestamp_bits,
                    submission: std::sync::Mutex::new(()),
                    buffer_pool: std::sync::Arc::new(Mutex::new(reuse::Pool::new(
                        reuse::MAX_IDLE_BUFFER_BYTES,
                        reuse::MAX_IDLE_BUFFERS,
                    ))),
                    staging_pool: std::sync::Arc::new(Mutex::new(reuse::Pool::new(
                        reuse::MAX_IDLE_STAGING_BYTES,
                        reuse::MAX_IDLE_STAGING_BUFFERS,
                    ))),
                    buffer_storage: Default::default(),
                    descriptor_pool: std::sync::Arc::new(Mutex::new(reuse::Pool::new(0, 128))),
                    depth_image_pool: depth_image_pool::new(),
                    native_colour_image_pool: depth_image_pool::new(),
                    command_cache: command_reuse::new(),
                    textures: Mutex::new(texture::Textures::default()),
                    compute: Default::default(),
                    sampled_formats,
                    depth_formats,
                    colour_formats,
                    pipelines: Mutex::new(pipelines),
                    depth_renderpasses: Mutex::default(),
                    mrt_renderpasses: Mutex::default(),
                    independent_blend: feats.independent_blend != 0,
                    depth_bounds: feats.depth_bounds != 0,
                    layer_output,
                    bda,
                    external_host,
                    dynamic_blend,
                    #[cfg(target_os = "linux")]
                    dma_import,
                    import_alignment,
                    import_contract: import_contract.ok().filter(|_| import_backend.is_some()),
                    identity: next_identity(),
                    imports: Mutex::default(),
                    name,
                    fragment_quads,
                    sampler_anisotropy: feats.sampler_anisotropy != 0,
                    shader_resource_min_lod: feats.shader_resource_min_lod != 0,
                    image_cube_array: feats.image_cube_array != 0,
                }),
                lane: Lane::default(),
            };
            if probe {
                gpu.initialize_host_import()?;
            }
            // After the probe, whose windows were released.
            gpu.refresh_memory_budget(true);
            Ok(gpu)
        }
    }

    pub fn supports_depth(&self, format: DepthFormat) -> bool {
        self.depth_formats[match format {
            DepthFormat::D16 => 0,
            DepthFormat::D32 => 1,
            DepthFormat::D32S8 => 2,
        }]
    }

    fn prepare(
        &self,
        info: &Draw<'_>,
        renderpass: vk::RenderPass,
        colour_format: vk::Format,
        shader_owners: Option<&[std::sync::Arc<[u32]>]>,
        prepass: Option<(&[u32], usize)>,
        defer: bool,
        mrt: Option<&std::sync::Arc<pipeline::MrtLayout>>,
    ) -> Result<Prepared, String> {
        let mut prep = self.lane.preparation_profile.mark();
        let d = &self.device;
        // SAFETY: draw-local create infos and cache-owned handles remain live.
        unsafe {
            let mut pipelines = self
                .pipelines
                .lock()
                .map_err(|_| "pipeline cache poisoned")?;
            let modules = if let Some(words) = shader_owners {
                [
                    pipelines.shader_owned(d, &words[0])?,
                    pipelines.shader_owned(d, &words[1])?,
                ]
            } else {
                [pipelines.shader(d, info.vs)?, pipelines.shader(d, info.ps)?]
            };
            self.lane
                .preparation_profile
                .finish(prep, PrepPhase::ShaderModule, 0);
            prep = self.lane.preparation_profile.mark();
            let stencil = info
                .depth_buffer
                .map_or(StencilState::default(), |d| d.stencil);
            let viewport = [vk::Viewport {
                x: info.viewport[0],
                y: info.viewport[1],
                width: info.viewport[2],
                height: info.viewport[3],
                min_depth: info.depth[0],
                max_depth: info.depth[1],
            }];
            let scissor = [vk::Rect2D {
                offset: vk::Offset2D {
                    x: info.scissor[0] as i32,
                    y: info.scissor[1] as i32,
                },
                extent: vk::Extent2D {
                    width: info.scissor[2],
                    height: info.scissor[3],
                },
            }];
            let counts = info.textures.map(|s| s.len() as u32);
            let (layout, set_layouts) = pipelines.texture_layout(d, counts)?;
            let mut push: [u8; 96] = info.push.try_into().map_err(|_| "draw ABI extent")?;
            self.lane
                .preparation_profile
                .finish(prep, PrepPhase::PipelineKey, 0);
            prep = self.lane.preparation_profile.mark();
            let compile_before = pipelines.stats.compile_us;
            let vertex_prepass = if let Some((words, stride)) = prepass {
                // One dispatch row per instance (GlobalInvocationId.y); the
                // records are instance-major, `count` per instance.
                let groups = info.count.div_ceil(64);
                if groups == 0
                    || groups > self.limits.max_compute_work_group_count[0]
                    || info.instances == 0
                    || info.instances > self.limits.max_compute_work_group_count[1]
                    || !info.count.is_multiple_of(3)
                    // Position and up to 32 parameters per record (the
                    // runtime budgets records above 80 bytes per draw).
                    || !(16..=528).contains(&stride)
                    || !stride.is_multiple_of(16)
                {
                    return Err("vertex prepass extent".into());
                }
                let size = (info.count as usize)
                    .checked_mul(info.instances as usize)
                    .and_then(|n| n.checked_mul(stride))
                    .ok_or("vertex output extent")?;
                let mut output = Buffer::scratch_preparation_site(
                    self,
                    size,
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                    PrepCounter::VertexBufferAllocs,
                )?;
                let pipeline =
                    pipelines.request_compute(d, words, layout, info.pipeline_fallback, defer)?;
                push[36..40].copy_from_slice(&info.count.to_le_bytes());
                push[56..64].copy_from_slice(&output.address.to_le_bytes());
                Some(VertexPrepass {
                    device: d.clone(),
                    output: CachedBuffer {
                        buffer: std::mem::replace(&mut output.buffer, vk::Buffer::null()),
                        memory: std::mem::replace(&mut output.memory, vk::DeviceMemory::null()),
                        mapped: std::mem::take(&mut output.mapped),
                        size,
                        address: output.address,
                        generation: 0,
                        allocation: output.allocation.take(),
                    },
                    pipeline,
                    layout,
                    groups,
                    instances: info.instances,
                })
            } else {
                None
            };
            self.lane.preparation_profile.finish(
                prep,
                PrepPhase::VertexPrepass,
                pipelines.stats.compile_us - compile_before,
            );
            prep = self.lane.preparation_profile.mark();
            let recipe = pipeline::GraphicsRecipe::new(
                info,
                modules,
                layout,
                renderpass,
                colour_format,
                self.dynamic_blend.is_some(),
                mrt.cloned(),
            );
            self.lane
                .preparation_profile
                .finish(prep, PrepPhase::PipelineKey, 0);
            prep = self.lane.preparation_profile.mark();
            let compile_before = pipelines.stats.compile_us;
            let pipeline_result = pipelines.request_graphics(d, recipe, info, shader_owners, defer);
            self.lane.preparation_profile.finish(
                prep,
                PrepPhase::PipelineLookup,
                pipelines.stats.compile_us - compile_before,
            );
            let pipeline = pipeline_result?;
            drop(pipelines);
            let textures = self.texture_descriptors(info.textures, set_layouts)?;
            Ok(Prepared {
                blend: info
                    .blend
                    .0
                    .color_write_mask(vk::ColorComponentFlags::from_raw(info.write_mask)),
                mrt_blend: mrt.map(|m| m.blend.as_slice().into()),
                blend_constants: info.blend_constants,
                stencil_reference: [stencil.front.reference, stencil.back.reference],
                depth_bounds: info.depth_buffer.and_then(|d| d.bounds),
                profile_key: info.profile_key,
                guest_key: info.guest_key,
                textures,
                pipeline,
                layout,
                viewport: viewport[0],
                scissor: scissor[0],
                push,
                vertex_prepass,
                launch: None,
                count: info.count,
                instances: info.instances,
            })
        }
    }
    /// Single-heap differential control and low-level callers.
    pub fn heap(&self, size: usize) -> Result<Buffer<'_>, String> {
        self.heap_selected(size, None)
    }

    /// Retain exactly this lane's host-mirror context set. Removed owners remain alive
    /// through queued commands, completion and valid-prefix recovery.
    pub fn retain_context_heaps(&self, contexts: &[u32]) -> u64 {
        let removed = self
            .lane
            .context_heaps
            .lock()
            .expect("context heaps poisoned")
            .retain(contexts);
        let count = removed.len() as u64;
        for raw in removed {
            // SAFETY: retirement retains every queued user through recovery.
            unsafe { self.retire_buffer(raw) };
        }
        count
    }

    /// The runtime selects heaps only at drained context boundaries. Within a
    /// context, deferred uploads remain ordered with queued draws.
    pub fn context_heap(&self, ctx: u32, size: usize) -> Result<Buffer<'_>, String> {
        self.heap_selected(size, Some(ctx))
    }

    fn heap_selected(&self, size: usize, ctx: Option<u32>) -> Result<Buffer<'_>, String> {
        let prep = self.lane.preparation_profile.mark();
        let (slot, cached) = if let Some(ctx) = ctx {
            let (generation, cached) = self
                .lane
                .context_heaps
                .lock()
                .map_err(|_| "context heaps poisoned")?
                .take(ctx)
                .ok_or("context heap without retained mirror")?;
            (Some((ctx, generation)), cached)
        } else {
            (
                None,
                self.lane
                    .heap_cache
                    .lock()
                    .map_err(|_| "heap cache poisoned")?
                    .take(),
            )
        };
        if let Some(raw) = cached {
            let batch = self.lane.batch.lock().map_err(|_| "batch poisoned")?;
            // Queued draws may share a heap only through ordered GPU writes.
            // After leaving deferred mode a host write would overwrite their
            // inputs before they execute, even though no fence is pending yet.
            let reusable = batch.enabled || !batch.references_buffer(raw.buffer);
            drop(batch);
            if reusable && raw.size >= size + 16384 {
                self.lane.batch.lock().map_err(|_| "batch poisoned")?.heap =
                    Some((raw.buffer, raw.address, raw.size));
                self.lane
                    .preparation_profile
                    .count(PrepCounter::HeapHits, 1);
                self.lane
                    .preparation_profile
                    .finish(prep, PrepPhase::Heap, 0);
                return Ok(Buffer {
                    vk: self,
                    buffer: raw.buffer,
                    memory: raw.memory,
                    mapped: raw.mapped,
                    size: raw.size,
                    address: raw.address,
                    generation: raw.generation,
                    recycle: true,
                    context_slot: slot,
                    allocation: raw.allocation,
                });
            }
            // SAFETY: retain queued users until the batch fence completes.
            unsafe {
                self.retire_buffer(raw);
            }
        }
        let mut heap = Buffer::new_preparation(
            self,
            size + 16384,
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                | vk::BufferUsageFlags::TRANSFER_DST
                | vk::BufferUsageFlags::TRANSFER_SRC,
        )?;
        self.lane
            .preparation_profile
            .count(PrepCounter::HeapAllocs, 1);
        self.lane
            .preparation_profile
            .finish(prep, PrepPhase::Heap, 0);
        heap.recycle = true;
        heap.context_slot = slot;
        self.lane.batch.lock().map_err(|_| "batch poisoned")?.heap =
            Some((heap.buffer, heap.address, heap.size));
        Ok(heap)
    }

    /// Render to an optimal image with LOAD semantics, then wait and read it back.
    /// `push` is the executor's 96-byte ABI; no vertex input is bound.
    pub fn draw(&self, info: &Draw<'_>, pixels: &mut [u8]) -> Result<Option<Vec<u8>>, String> {
        self.load_target(info.width, info.height, pixels)?;
        let depth = self.draw_resident(info)?;
        self.commit_target()?;
        self.read_target(pixels)?;
        Ok(depth)
    }
    /// Immediate draws render into scratch; inspect shader status before commit.
    /// Deferred draws with an interval LOAD render in place and recover failures
    /// by restoring that LOAD and replaying the valid prefix before publication.
    /// Returns depth/stencil transfer bytes when attachment writes were enabled;
    /// the caller must discard them with the colour result on a shader refusal.
    pub fn draw_resident(&self, info: &Draw<'_>) -> Result<Option<Vec<u8>>, String> {
        self.draw_resident_prepass(info, None)
    }
    /// Optional guest VS pre-pass, in the same command buffer as the draw.
    pub fn draw_resident_prepass(
        &self,
        info: &Draw<'_>,
        prepass: Option<(&[u32], usize)>,
    ) -> Result<Option<Vec<u8>>, String> {
        self.draw_resident_launch(info, prepass, None)
    }
    /// Snapshot private inputs so queued draws can share one render pass without
    /// transfer commands resetting a shared status/parameter block between them.
    pub fn draw_resident_launch(
        &self,
        info: &Draw<'_>,
        prepass: Option<(&[u32], usize)>,
        launch: Option<LaunchSnapshot>,
    ) -> Result<Option<Vec<u8>>, String> {
        self.draw_resident_launch_owned(info, prepass, launch, None)
    }
    /// Immutable translation owners avoid hashing full SPIR-V on repeated draws.
    /// The slices must name the same allocations as the draw's VS and PS.
    pub fn draw_resident_launch_owned(
        &self,
        info: &Draw<'_>,
        prepass: Option<(&[u32], usize)>,
        launch: Option<LaunchSnapshot>,
        shader_owners: Option<&[std::sync::Arc<[u32]>]>,
    ) -> Result<Option<Vec<u8>>, String> {
        let validation = self.lane.preparation_profile.mark();
        if let Some(words) = shader_owners {
            if words.len() != 2
                || !std::ptr::eq(words[0].as_ref(), info.vs)
                || !std::ptr::eq(words[1].as_ref(), info.ps)
            {
                return Err("draw shader owner mismatch".into());
            }
        }
        let _queue_guard = self
            .submission
            .lock()
            .map_err(|_| "Vulkan queue mutex poisoned")?;
        self.check_draw_limits(info)?;
        let d = &self.device;
        if info.push.len() != 96 {
            return Err("draw ABI extent".into());
        }
        if let Some(depth) = info.depth_buffer {
            if let Some(p) = depth.tiling {
                p.validate_depth(depth.format, info.width, info.height)?;
                self.validate_native_plan(p, Some(depth.format))?;
            }
        }
        let target_guard = self
            .lane
            .target_cache
            .lock()
            .map_err(|_| "target cache poisoned")?;
        let target = target_guard.active.as_ref().ok_or("no resident target")?;
        if (target.key.width, target.key.height) != (info.width, info.height) {
            return Err("resident target extent".into());
        }
        self.lane
            .preparation_profile
            .finish(validation, PrepPhase::DrawValidation, 0);
        if self.deferred() {
            let prep = self.lane.preparation_profile.mark();
            let mut batch = self.lane.batch.lock().map_err(|_| "batch poisoned")?;
            // No shader binds the ping-pong source: destination reads belong to
            // fixed-function blending. LOAD and blending can use the same image.
            // Deferred failures restore LOAD snapshots and replay the valid
            // prefix; the immediate path still needs its speculative scratch.
            let replayable = batch
                .commands
                .iter()
                .any(|c| matches!(c, Command::Load { front, .. } if *front == target.front.image));
            let destination = if !self.lane.attachment_copy_reference && replayable {
                &target.front
            } else {
                &target.scratch
            };
            let (renderpass, framebuffer, depth_image) = if let Some(depth) = info.depth_buffer {
                if depth.compare > 7
                    || depth
                        .tiling
                        .map(|p| self.plan_source_len(p))
                        .transpose()?
                        .flatten()
                        .unwrap_or(depth.pixels.len())
                        != depth.tiling.map_or(
                            info.width as usize * info.height as usize * depth.format.bytes(),
                            |p| p.tiled_bytes(),
                        )
                {
                    return Err("depth attachment extent or comparison".into());
                }
                if batch.depth.is_none() {
                    let objects = self.image_objects(
                        info.width,
                        info.height,
                        depth.format.vk(),
                        depth.format.aspect(),
                        vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                    )?;
                    batch.commands.push(Command::DepthLoad {
                        publication_required: true,
                        image: objects.image,
                        format: depth.format,
                        pixels: depth.pixels.to_vec(),
                        tiling: depth.tiling.cloned(),
                        width: info.width,
                        height: info.height,
                    });
                    batch.depth = Some(objects);
                }
                let depth = batch.depth.as_ref().unwrap();
                let key = preparation::FramebufferKey {
                    color: destination.view,
                    depth: depth.view,
                    colour_format: target.key.format,
                    format: info.depth_buffer.unwrap().format.vk(),
                    width: info.width,
                    height: info.height,
                };
                let depth_image = depth.image;
                let (pass, framebuffer) = self.depth_framebuffer(&mut batch, key)?;
                (pass.handle, framebuffer, Some(depth_image))
            } else {
                (destination.renderpass, destination.framebuffer, None)
            };
            // Release the batch mutex while the pipeline cache compiles.
            drop(batch);
            self.lane
                .preparation_profile
                .finish(prep, PrepPhase::DrawAttachment, 0);
            let mut prepared = self.prepare(
                info,
                renderpass,
                target.key.format,
                shader_owners,
                prepass,
                true,
                None,
            )?;
            let enqueue = self.lane.preparation_profile.mark();
            prepared.launch = launch;
            let mut batch = self.lane.batch.lock().map_err(|_| "batch poisoned")?;
            let (buffer, address, size) = batch.heap.ok_or("batch heap missing")?;
            let status = u64::from_le_bytes(prepared.push[8..16].try_into().unwrap());
            let offset = status
                .checked_sub(address)
                .filter(|off| *off + 4 <= size as u64)
                .ok_or("batch status outside heap")?;
            batch.commands.push(Command::Draw {
                prepared,
                source: target.front.image,
                image: destination.image,
                renderpass,
                framebuffer,
                width: info.width,
                height: info.height,
                depth_image,
                status: (buffer, offset),
            });
            batch.stats.queued_draws += 1;
            self.lane
                .preparation_profile
                .finish(enqueue, PrepPhase::DrawEnqueue, 0);
            return Ok(None);
        }
        let immediate_attachment = self.lane.preparation_profile.mark();
        let mut objects = if info.depth_buffer.is_some() {
            self.image_objects(
                info.width,
                info.height,
                info.depth_buffer.unwrap().format.vk(),
                info.depth_buffer.unwrap().format.aspect(),
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
            )?
        } else {
            Objects::new(self)
        };
        let mut depth_transfer = if let Some(depth) = info.depth_buffer {
            if depth.compare > 7
                || depth.pixels.len()
                    != depth.tiling.map_or(
                        info.width as usize * info.height as usize * depth.format.bytes(),
                        |p| p.tiled_bytes(),
                    )
            {
                return Err("depth attachment extent or comparison".into());
            }
            let mut transfer = Buffer::scratch(
                self,
                depth.pixels.len().next_multiple_of(4),
                vk::BufferUsageFlags::TRANSFER_SRC
                    | vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::STORAGE_BUFFER
                    | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            )?;
            transfer.write(0, depth.pixels)?;
            Some(transfer)
        } else {
            None
        };
        // Keep LOAD's baseline separate from readback so crop/padding bytes survive.
        let depth_plan = info.depth_buffer.and_then(|d| d.tiling);
        let depth_linear = depth_plan
            .map(|p| {
                Buffer::scratch(
                    self,
                    p.linear_bytes().next_multiple_of(4),
                    vk::BufferUsageFlags::TRANSFER_SRC
                        | vk::BufferUsageFlags::TRANSFER_DST
                        | vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                )
            })
            .transpose()?;
        let depth_detile = depth_plan
            .map(|p| {
                self.surface_dispatch(
                    p,
                    0,
                    depth_transfer.as_ref().unwrap().address(),
                    depth_linear.as_ref().unwrap().address(),
                    0,
                )
            })
            .transpose()?;
        let depth_tile = depth_plan
            .map(|p| {
                self.surface_dispatch(
                    p,
                    1,
                    depth_linear.as_ref().unwrap().address(),
                    depth_transfer.as_ref().unwrap().address(),
                    0,
                )
            })
            .transpose()?;
        // SAFETY: all create infos refer to live local data; Objects owns handles in
        // reverse dependency order. Commands complete before any resource is retired.
        unsafe {
            let (renderpass, framebuffer) = if info.depth_buffer.is_some() {
                let pass = self.depth_renderpass_for(
                    target.key.format,
                    info.depth_buffer.unwrap().format.vk(),
                )?;
                objects.shared_renderpass = Some(pass.clone());
                let views = [target.scratch.view, objects.view];
                objects.framebuffer = d
                    .create_framebuffer(
                        &vk::FramebufferCreateInfo::default()
                            .render_pass(pass.handle)
                            .attachments(&views)
                            .width(info.width)
                            .height(info.height)
                            .layers(1),
                        None,
                    )
                    .map_err(err("depth framebuffer"))?;
                (pass.handle, objects.framebuffer)
            } else {
                (target.scratch.renderpass, target.scratch.framebuffer)
            };
            self.lane.preparation_profile.finish(
                immediate_attachment,
                PrepPhase::ImmediateAttachment,
                0,
            );
            let prepared = self.prepare(
                info,
                renderpass,
                target.key.format,
                shader_owners,
                prepass,
                false,
                None,
            )?;
            let immediate_record = self.lane.preparation_profile.mark();
            self.lane.batch.lock().unwrap().stats.command_buffers += 1;
            let cmd = objects.begin_commands(
                self,
                vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT,
                "command pool",
                "command buffer",
                "begin draw",
            )?;
            // Completed earlier draws can still have attachment writes in
            // caches. GENERAL keeps both images usable for transfers and LOAD.
            image_barrier(
                d,
                cmd,
                target.front.image,
                vk::ImageLayout::GENERAL,
                vk::AccessFlags::MEMORY_WRITE,
                vk::AccessFlags::TRANSFER_READ,
            );
            image_barrier(
                d,
                cmd,
                target.scratch.image,
                vk::ImageLayout::GENERAL,
                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                vk::AccessFlags::TRANSFER_WRITE,
            );
            let sub = vk::ImageSubresourceLayers::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .layer_count(1);
            let region = [vk::ImageCopy::default()
                .src_subresource(sub)
                .dst_subresource(sub)
                .extent(vk::Extent3D {
                    width: info.width,
                    height: info.height,
                    depth: 1,
                })];
            d.cmd_copy_image(
                cmd,
                target.front.image,
                vk::ImageLayout::GENERAL,
                target.scratch.image,
                vk::ImageLayout::GENERAL,
                &region,
            );
            image_barrier(
                d,
                cmd,
                target.scratch.image,
                vk::ImageLayout::GENERAL,
                vk::AccessFlags::TRANSFER_WRITE,
                vk::AccessFlags::COLOR_ATTACHMENT_READ | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
            );
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::HOST,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            let area = vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent: vk::Extent2D {
                    width: info.width,
                    height: info.height,
                },
            };
            if let Some(transfer) = &depth_transfer {
                image_barrier_aspect(
                    d,
                    cmd,
                    objects.image,
                    info.depth_buffer.unwrap().format.aspect(),
                    vk::ImageLayout::UNDEFINED,
                    vk::AccessFlags::empty(),
                    vk::AccessFlags::TRANSFER_WRITE,
                );
                let regions = info
                    .depth_buffer
                    .unwrap()
                    .format
                    .regions(info.width, info.height, 0);
                // HOST writes to the staging buffer were included in the host
                // barrier above; order them for the transfer stage as well.
                let host = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::HOST_WRITE)
                    .dst_access_mask(
                        vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE,
                    )];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::HOST,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &host,
                    &[],
                    &[],
                );
                if let Some(clear) = depth_plan.and_then(|p| p.depth_clear) {
                    d.cmd_fill_buffer(
                        cmd,
                        transfer.buffer,
                        0,
                        depth_plan.unwrap().layout.size_bytes(1),
                        clear,
                    );
                    let barrier = [vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::SHADER_READ)];
                    d.cmd_pipeline_barrier(
                        cmd,
                        vk::PipelineStageFlags::TRANSFER,
                        vk::PipelineStageFlags::COMPUTE_SHADER,
                        vk::DependencyFlags::empty(),
                        &barrier,
                        &[],
                        &[],
                    );
                }
                if let Some(dispatch) = &depth_detile {
                    dispatch.record(d, cmd);
                }
                d.cmd_copy_buffer_to_image(
                    cmd,
                    depth_linear.as_ref().map_or(transfer.buffer, |b| b.buffer),
                    objects.image,
                    vk::ImageLayout::GENERAL,
                    &regions,
                );
                image_barrier_aspect(
                    d,
                    cmd,
                    objects.image,
                    info.depth_buffer.unwrap().format.aspect(),
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ
                        | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                );
            }
            if let Some(textures) = &prepared.textures {
                textures.uploads(d, cmd, &mut Default::default());
            }
            prepared.record_vertex_prepass(d, cmd);
            if prepared.vertex_prepass.is_some() {
                self.lane.batch.lock().unwrap().stats.vertex_prepasses += 1;
            }
            d.cmd_begin_render_pass(
                cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(renderpass)
                    .framebuffer(framebuffer)
                    .render_area(area),
                vk::SubpassContents::INLINE,
            );
            prepared.record(d, self.dynamic_blend.as_ref(), cmd);
            d.cmd_end_render_pass(cmd);
            if info
                .depth_buffer
                .is_some_and(|depth| depth.write || depth.stencil.enabled)
            {
                let transfer = depth_transfer.as_ref().unwrap();
                image_barrier_aspect(
                    d,
                    cmd,
                    objects.image,
                    info.depth_buffer.unwrap().format.aspect(),
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                let regions = info
                    .depth_buffer
                    .unwrap()
                    .format
                    .regions(info.width, info.height, 0);
                d.cmd_copy_image_to_buffer(
                    cmd,
                    objects.image,
                    vk::ImageLayout::GENERAL,
                    depth_linear.as_ref().map_or(transfer.buffer, |b| b.buffer),
                    &regions,
                );
                if let Some(dispatch) = &depth_tile {
                    let barriers = [vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(
                            vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE,
                        )];
                    d.cmd_pipeline_barrier(
                        cmd,
                        vk::PipelineStageFlags::TRANSFER,
                        vk::PipelineStageFlags::COMPUTE_SHADER,
                        vk::DependencyFlags::empty(),
                        &barriers,
                        &[],
                        &[],
                    );
                    dispatch.record(d, cmd);
                }
            }
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            d.end_command_buffer(cmd).map_err(err("end draw"))?;
            objects.acquire_fence(self, "draw fence")?;
            let cmds = [cmd];
            let submit = [vk::SubmitInfo::default().command_buffers(&cmds)];
            self.lane
                .preparation_profile
                .finish(immediate_record, PrepPhase::ImmediateRecord, 0);
            // Device loss at queue_submit can also leave execution uncertain.
            // Treat submission and its completion as one ownership boundary.
            objects.in_flight = true;
            // Move every local submission owner into the completion boundary.
            // The caller retains the device-address heap throughout this call.
            let mut objects = finish_submission(objects, |objects| {
                self.submit_and_wait_at(
                    &submit,
                    objects.fence,
                    wait_attribution::Site::new(file!(), 1426),
                )
            });
            objects.completed();
            let immediate_release = self.lane.preparation_profile.mark();
            if let Some(textures) = &prepared.textures {
                textures.completed();
            }
            drop((objects, prepared));
            self.lane
                .preparation_profile
                .finish(immediate_release, PrepPhase::ImmediateRelease, 0);
        }
        let immediate_readback = self.lane.preparation_profile.mark();
        let result = if let Some(depth) = info
            .depth_buffer
            .filter(|depth| depth.write || depth.stencil.enabled)
        {
            let mut pixels = vec![0; depth.pixels.len()];
            depth_transfer.as_mut().unwrap().read(0, &mut pixels)?;
            Ok(Some(pixels))
        } else {
            Ok(None)
        };
        self.lane
            .preparation_profile
            .finish(immediate_readback, PrepPhase::ImmediateReadback, 0);
        result
    }
    /// Raster extents, viewport and scissor against the device limits, and
    /// the depth attachment format. Shared by single and MRT draws.
    fn check_draw_limits(&self, info: &Draw<'_>) -> Result<(), String> {
        let limits = &self.limits;
        let vp = info.viewport;
        let bound = limits.viewport_bounds_range;
        if info.width == 0
            || info.height == 0
            || info.width
                > limits
                    .max_framebuffer_width
                    .min(limits.max_image_dimension2_d)
            || info.height
                > limits
                    .max_framebuffer_height
                    .min(limits.max_image_dimension2_d)
            || vp.iter().any(|x| !x.is_finite())
            || vp[2] <= 0.0
            || vp[3] == 0.0
            || vp[2] > limits.max_viewport_dimensions[0] as f32
            || vp[3].abs() > limits.max_viewport_dimensions[1] as f32
            || [vp[0], vp[0] + vp[2], vp[1], vp[1] + vp[3]]
                .iter()
                .any(|v| *v < bound[0] || *v > bound[1])
            || info.scissor[0]
                .checked_add(info.scissor[2])
                .is_none_or(|v| v > limits.max_framebuffer_width)
            || info.scissor[1]
                .checked_add(info.scissor[3])
                .is_none_or(|v| v > limits.max_framebuffer_height)
        {
            return Err("draw exceeds Vulkan device raster limits".into());
        }
        if let Some(depth) = info.depth_buffer {
            if !self.supports_depth(depth.format) {
                return Err("unsupported Vulkan depth attachment format".into());
            }
        }
        Ok(())
    }
    /// Synchronous target upload. Call only on first use or after a CPU-visible
    /// boundary; the committed image is otherwise retained between draws.
    pub fn load_target(&self, width: u32, height: u32, pixels: &[u8]) -> Result<(), String> {
        self.load_target_format(ColourFormat::Bgra8, width, height, pixels)
    }
    /// Linear raw texels of `format` (BGRA order for `Bgra8`).
    pub fn load_target_format(
        &self,
        format: ColourFormat,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), String> {
        self.load_target_data(format, width, height, pixels, None, false)
    }
    pub fn load_target_tiled(&self, plan: &TransferPlan, pixels: &[u8]) -> Result<(), String> {
        self.validate_attachment_load(plan, None)?;
        self.load_target_data(
            plan.colour,
            plan.width,
            plan.height,
            pixels,
            Some(plan.clone()),
            false,
        )
    }
    /// Zero private colour scratch for a depth-only interval, without staging
    /// a host allocation. This image has no guest publication destination.
    pub fn clear_private_target(&self, width: u32, height: u32) -> Result<(), String> {
        if !self.deferred() {
            return Err("private clear requires a command batch".into());
        }
        self.load_target_data(ColourFormat::Bgra8, width, height, &[], None, true)
    }
    /// Host colour attachment capability for an admitted guest target format.
    /// Blending additionally needs COLOR_ATTACHMENT_BLEND (not mandatory for
    /// R32_SFLOAT in Vulkan's required format table).
    pub fn supports_colour(&self, format: ColourFormat, blend: bool) -> bool {
        let required = vk::FormatFeatureFlags::COLOR_ATTACHMENT
            | vk::FormatFeatureFlags::TRANSFER_SRC
            | vk::FormatFeatureFlags::TRANSFER_DST;
        let features = self.colour_formats[format.index()];
        features.contains(required)
            && (!blend || features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND))
    }
    fn load_target_data(
        &self,
        format: ColourFormat,
        width: u32,
        height: u32,
        pixels: &[u8],
        tiling: Option<TransferPlan>,
        clear: bool,
    ) -> Result<(), String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        if width == 0
            || height == 0
            || width > self.limits.max_image_dimension2_d
            || height > self.limits.max_image_dimension2_d
            || (!clear
                && tiling
                    .as_ref()
                    .and_then(|p| p.source)
                    .map(|source| self.surface_source_len(source))
                    .transpose()?
                    .unwrap_or(pixels.len())
                    != tiling
                        .as_ref()
                        .map_or(width as usize * height as usize * format.bytes(), |p| {
                            p.tiled_bytes()
                        }))
            || (clear && format != ColourFormat::Bgra8)
            || tiling.as_ref().is_some_and(|p| p.colour != format)
        {
            return Err("target upload extent".into());
        }
        let mut cache = self
            .lane
            .target_cache
            .lock()
            .map_err(|_| "target cache poisoned")?;
        let key = target_cache::Key::colour(width, height, format);
        if cache.active.as_ref().is_some_and(|t| t.key == key) {
            // Continuation of the current resident, with the same ordering and
            // recovery rules as before. Inactive storage is checked out below.
            self.lane
                .preparation_profile
                .count(PrepCounter::TargetCacheHits, 1);
        } else {
            // Take the requested idle pair before returning the old resident so
            // inserting at the bound cannot evict the very pair we need next.
            let mut batch = self.lane.batch.lock().map_err(|_| "batch poisoned")?;
            let next = cache.take(key);
            self.lane.preparation_profile.count(
                if next.is_some() {
                    PrepCounter::TargetCacheHits
                } else {
                    PrepCounter::TargetCacheMisses
                },
                1,
            );
            if let Some(old) = cache.active.take() {
                // Clear view lookups before retiring attachment owners. The
                // framebuffer Objects themselves remain owned through recovery.
                batch.framebuffers.clear();
                if batch.references_targets() {
                    batch.retired_targets.push(old);
                } else {
                    self.recycle_target(&mut cache, old);
                }
            }
            drop(batch);
            cache.active = Some(if let Some(target) = next {
                target
            } else {
                let creation = self
                    .lane
                    .preparation_profile
                    .enabled()
                    .then(std::time::Instant::now);
                let create = || {
                    let mut front = self.target_objects(width, height, format)?;
                    let mut scratch = self.target_objects(width, height, format)?;
                    Ok::<_, String>(CachedTarget {
                        front: CachedImage::take(&mut front),
                        scratch: CachedImage::take(&mut scratch),
                        key,
                        initialized: false,
                    })
                };
                let created = create().or_else(|error| {
                    // Idle pairs are optional storage. Release them and retry
                    // once before failing a LOAD under device memory pressure.
                    // Active command/recovery owners never enter this trim.
                    if self.trim_idle_targets(&mut cache) {
                        create()
                    } else {
                        Err(error)
                    }
                });
                if let Some(start) = creation {
                    self.lane.preparation_profile.count(
                        PrepCounter::TargetCreateNs,
                        start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64,
                    );
                }
                created?
            });
        }
        let target = cache.active.as_mut().unwrap();
        if self.deferred() {
            self.lane
                .batch
                .lock()
                .map_err(|_| "batch poisoned")?
                .commands
                .push(Command::Load {
                    front: target.front.image,
                    scratch: target.scratch.image,
                    initialized: target.initialized,
                    clear,
                    width,
                    height,
                    pixels: pixels.to_vec(),
                    tiling,
                });
            target.initialized = true;
            return Ok(());
        }
        let mut upload = Buffer::scratch(self, pixels.len(), vk::BufferUsageFlags::TRANSFER_SRC)?;
        upload.write(0, pixels)?;
        self.commands_at(
            wait_attribution::Site::new(file!(), 1561),
            |d, cmd| unsafe {
                let old = if target.initialized {
                    vk::ImageLayout::GENERAL
                } else {
                    vk::ImageLayout::UNDEFINED
                };
                image_barrier(
                    d,
                    cmd,
                    target.front.image,
                    old,
                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_WRITE,
                );
                if !target.initialized {
                    image_barrier(
                        d,
                        cmd,
                        target.scratch.image,
                        vk::ImageLayout::UNDEFINED,
                        vk::AccessFlags::empty(),
                        vk::AccessFlags::MEMORY_WRITE,
                    );
                }
                let host = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::HOST_WRITE)
                    .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::HOST,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &host,
                    &[],
                    &[],
                );
                d.cmd_copy_buffer_to_image(
                    cmd,
                    upload.buffer,
                    target.front.image,
                    vk::ImageLayout::GENERAL,
                    &copy_region(width, height),
                );
            },
        )?;
        target.initialized = true;
        Ok(())
    }
    pub fn commit_target(&self) -> Result<(), String> {
        let mut guard = self
            .lane
            .target_cache
            .lock()
            .map_err(|_| "target cache poisoned")?;
        let target = guard.active.as_mut().ok_or("no resident target")?;
        let in_place = self.deferred()
            && matches!(self.lane.batch.lock().unwrap().commands.last(),
                Some(Command::Draw { source, image, .. }) if source == image);
        if !in_place {
            std::mem::swap(&mut target.front, &mut target.scratch);
        }
        Ok(())
    }
    pub fn read_target(&self, pixels: &mut [u8]) -> Result<(), String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        let guard = self
            .lane
            .target_cache
            .lock()
            .map_err(|_| "target cache poisoned")?;
        let target = guard.active.as_ref().ok_or("no resident target")?;
        let texel = ColourFormat::ALL
            .into_iter()
            .find(|f| f.vk() == target.key.format)
            .ok_or("resident target format")?
            .bytes() as u64;
        if pixels.len() as u64 != u64::from(target.key.width) * u64::from(target.key.height) * texel {
            return Err("target readback extent".into());
        }
        let mut readback = Buffer::scratch(self, pixels.len(), vk::BufferUsageFlags::TRANSFER_DST)?;
        self.commands_at(
            wait_attribution::Site::new(file!(), 1628),
            |d, cmd| unsafe {
                image_barrier(
                    d,
                    cmd,
                    target.front.image,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                d.cmd_copy_image_to_buffer(
                    cmd,
                    target.front.image,
                    vk::ImageLayout::GENERAL,
                    readback.buffer,
                    &copy_region(target.key.width, target.key.height),
                );
                let host = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::HOST_READ)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::HOST,
                    vk::DependencyFlags::empty(),
                    &host,
                    &[],
                    &[],
                );
            },
        )?;
        readback.read(0, pixels)
    }
    // Called only inside finish_submission, which fail-stops without dropping
    // in-flight resource owners on any unconfirmed completion.
    #[cfg(test)]
    #[track_caller]
    fn submit_and_wait(
        &self,
        submit: &[vk::SubmitInfo<'_>],
        fence: vk::Fence,
    ) -> Result<(), vk::Result> {
        self.submit_and_wait_at(submit, fence, std::panic::Location::caller())
    }
    fn submit_and_wait_at(
        &self,
        submit: &[vk::SubmitInfo<'_>],
        fence: vk::Fence,
        site: impl Into<wait_attribution::Site>,
    ) -> Result<(), vk::Result> {
        let timing = self.enqueue_commands(submit, fence)?;
        self.observe_commands(fence, timing, site)
    }
    fn enqueue_commands(
        &self,
        submit: &[vk::SubmitInfo<'_>],
        fence: vk::Fence,
    ) -> Result<(std::time::Instant, u64), vk::Result> {
        let started = std::time::Instant::now();
        {
            let mut batch = self.lane.batch.lock().unwrap();
            if let Some(completed) = batch.completed.take() {
                batch.stats.queue_idle_us += started.duration_since(completed).as_micros() as u64;
            }
        }
        trace::mark("gpu_enqueue", "");
        unsafe {
            let queue = self.queue.lock().unwrap();
            self.device.queue_submit(*queue, submit, fence)?;
        }
        let waiting = std::time::Instant::now();
        let submit_us = waiting.duration_since(started).as_micros() as u64;
        let mut batch = self.lane.batch.lock().unwrap();
        batch.stats.queue_submit_us += submit_us;
        batch.stats.queue_submissions += 1;
        Ok((waiting, submit_us))
    }
    fn observe_commands(
        &self,
        fence: vk::Fence,
        _timing: (std::time::Instant, u64),
        site: impl Into<wait_attribution::Site>,
    ) -> Result<(), vk::Result> {
        let waiting = std::time::Instant::now();
        unsafe {
            // No diagnostics on failure: finish_submission must reach _exit(70)
            // without allocating, blocking on stdio, or unwinding GPU owners.
            self.device.wait_for_fences(&[fence], true, 5_000_000_000)?;
        }
        let completed = std::time::Instant::now();
        let wait_us = completed.duration_since(waiting).as_micros() as u64;
        self.lane
            .wait_attribution
            .lock()
            .unwrap()
            .record(site, wait_us);
        trace::mark("gpu_completion", "");
        let mut batch = self.lane.batch.lock().unwrap();
        batch.stats.fence_waits += 1;
        batch.stats.wait_us += wait_us;
        batch.completed = Some(completed);
        Ok(())
    }
    #[track_caller]
    fn commands(&self, record: impl FnOnce(&ash::Device, vk::CommandBuffer)) -> Result<(), String> {
        self.commands_at(std::panic::Location::caller(), record)
    }
    fn commands_at(
        &self,
        site: impl Into<wait_attribution::Site>,
        record: impl FnOnce(&ash::Device, vk::CommandBuffer),
    ) -> Result<(), String> {
        self.chain_commands(&mut Vec::new(), record, |commands| {
            self.complete_commands(commands, site)
        })
    }
    // Immediate commands retain their owners until observed completion.
    fn chain_commands<R>(
        &self,
        commands: &mut Vec<vk::CommandBuffer>,
        record: impl FnOnce(&ash::Device, vk::CommandBuffer),
        next: impl FnOnce(&mut Vec<vk::CommandBuffer>) -> Result<R, String>,
    ) -> Result<R, String> {
        let (_objects, cmd) = self.record_commands(record)?;
        commands.push(cmd);
        let result = next(commands);
        commands.pop();
        result
    }
    fn record_commands(
        &self,
        record: impl FnOnce(&ash::Device, vk::CommandBuffer),
    ) -> Result<(Objects, vk::CommandBuffer), String> {
        let d = &self.device;
        self.lane.batch.lock().unwrap().stats.command_buffers += 1;
        let mut objects = Objects::new(self);
        unsafe {
            let cmd = objects.begin_commands(
                self,
                vk::CommandBufferUsageFlags::empty(),
                "transfer pool",
                "transfer command",
                "begin transfer",
            )?;
            let started = std::time::Instant::now();
            record(d, cmd);
            d.end_command_buffer(cmd).map_err(err("end transfer"))?;
            self.lane.batch.lock().unwrap().stats.record_us += started.elapsed().as_micros() as u64;
            Ok((objects, cmd))
        }
    }
    fn complete_commands(
        &self,
        commands: &[vk::CommandBuffer],
        site: impl Into<wait_attribution::Site>,
    ) -> Result<(), String> {
        if commands.is_empty() {
            return Ok(());
        }
        let mut objects = Objects::new(self);
        objects.acquire_fence(self, "transfer fence")?;
        let submit = [vk::SubmitInfo::default().command_buffers(commands)];
        objects.in_flight = true;
        // Every enclosing chain frame remains on the stack. An unconfirmed
        // submission exits without unwinding any of those resource owners.
        let mut objects = finish_submission(objects, |objects| {
            self.submit_and_wait_at(&submit, objects.fence, site)
        });
        objects.completed();
        Ok(())
    }
    fn image_objects(
        &self,
        width: u32,
        height: u32,
        format: vk::Format,
        aspect: vk::ImageAspectFlags,
        usage: vk::ImageUsageFlags,
    ) -> Result<Objects, String> {
        let d = &self.device;
        let mut objects = Objects::new(self);
        // Depth and retained colour attachment storage use separate bounded
        // pools. Each caller establishes contents with a LOAD or a full native
        // copy before use. Target pairs have their own lane-local cache. Reuse
        // preserves no guest data and the existing UNDEFINED transition discards
        // the previous layout, just as for a fresh allocation.
        let key = depth_image_pool::Key {
            width,
            height,
            format,
            aspect,
            usage,
        };
        let pool = if usage == vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT {
            Some(&self.depth_image_pool)
        } else if usage == vk::ImageUsageFlags::COLOR_ATTACHMENT {
            Some(&self.native_colour_image_pool)
        } else {
            None
        };
        if let Some(pool) = pool {
            let image = pool.lock().unwrap().take(key);
            self.lane.preparation_profile.count(
                if image.is_some() {
                    PrepCounter::AttachmentImagePoolHits
                } else {
                    PrepCounter::AttachmentImagePoolMisses
                },
                1,
            );
            if let Some(image) = image {
                objects.image = image.image;
                objects.memory = image.memory;
                objects.memory_bytes = image.bytes as usize;
                objects.view = image.view;
                objects.depth_allocation = Some(depth_image_pool::Allocation {
                    key,
                    pool: std::sync::Arc::downgrade(pool),
                });
                return Ok(objects);
            }
        }
        // SAFETY: checked device extents; Objects owns every partially created handle.
        unsafe {
            objects.image = d
                .create_image(
                    &vk::ImageCreateInfo::default()
                        .image_type(vk::ImageType::TYPE_2D)
                        .format(format)
                        .extent(vk::Extent3D {
                            width,
                            height,
                            depth: 1,
                        })
                        .mip_levels(1)
                        .array_layers(1)
                        .samples(vk::SampleCountFlags::TYPE_1)
                        .tiling(vk::ImageTiling::OPTIMAL)
                        .usage(
                            usage
                                | vk::ImageUsageFlags::TRANSFER_SRC
                                | vk::ImageUsageFlags::TRANSFER_DST,
                        )
                        .sharing_mode(vk::SharingMode::EXCLUSIVE),
                    None,
                )
                .map_err(err("draw image"))?;
            let req = d.get_image_memory_requirements(objects.image);
            let ty = (0..self.memory.memory_type_count)
                .find(|i| req.memory_type_bits & (1 << i) != 0)
                .ok_or("image memory type")?;
            objects.memory = d
                .allocate_memory(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(req.size)
                        .memory_type_index(ty),
                    None,
                )
                .map_err(err("image memory"))?;
            objects.memory_bytes = req.size as usize;
            d.bind_image_memory(objects.image, objects.memory, 0)
                .map_err(err("bind image"))?;
            let range = vk::ImageSubresourceRange::default()
                .aspect_mask(aspect)
                .level_count(1)
                .layer_count(1);
            objects.view = d
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(objects.image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(format)
                        .subresource_range(range),
                    None,
                )
                .map_err(err("draw view"))?;
        }
        // Partial creation failures destroy their handles directly, never pool
        // an unbound image or one without a view.
        if let Some(pool) = pool {
            objects.depth_allocation = Some(depth_image_pool::Allocation {
                key,
                pool: std::sync::Arc::downgrade(pool),
            });
        }
        Ok(objects)
    }
    fn target_objects(
        &self,
        width: u32,
        height: u32,
        format: ColourFormat,
    ) -> Result<Objects, String> {
        let d = &self.device;
        let key = target_cache::Key::colour(width, height, format);
        let mut objects = self.image_objects(
            width,
            height,
            key.format,
            vk::ImageAspectFlags::COLOR,
            key.usage,
        )?;
        // SAFETY: local attachment descriptions and owned image view.
        unsafe {
            let att = [vk::AttachmentDescription::default()
                .format(key.format)
                .samples(key.samples)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)
                .initial_layout(vk::ImageLayout::GENERAL)
                .final_layout(vk::ImageLayout::GENERAL)];
            let reference = [vk::AttachmentReference::default()
                .attachment(0)
                .layout(vk::ImageLayout::GENERAL)];
            let sub = [vk::SubpassDescription::default()
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .color_attachments(&reference)];
            objects.renderpass = d
                .create_render_pass(
                    &vk::RenderPassCreateInfo::default()
                        .attachments(&att)
                        .subpasses(&sub),
                    None,
                )
                .map_err(err("render pass"))?;
            let views = [objects.view];
            objects.framebuffer = d
                .create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(objects.renderpass)
                        .attachments(&views)
                        .width(width)
                        .height(height)
                        .layers(1),
                    None,
                )
                .map_err(err("framebuffer"))?;
        }
        Ok(objects)
    }
}

#[derive(Clone, Copy)]
pub struct DepthBuffer<'a> {
    /// Linear depth followed by S8, or guest tiled planes when `tiling` is set.
    /// A combined transfer concatenates depth and stencil allocations, with padding.
    pub pixels: &'a [u8],
    pub tiling: Option<&'a TransferPlan>,
    /// GFX7 CompareFrag and Vulkan CompareOp have the same 0..7 order.
    pub compare: u32,
    pub test: bool,
    pub write: bool,
    pub format: DepthFormat,
    pub stencil: StencilState,
    /// The depth-bounds test range `[min, max]` (compared with the stored
    /// depth), or None when the test is off. Requires `supports_depth_bounds`.
    pub bounds: Option<[f32; 2]>,
}

pub struct Draw<'a> {
    /// Stable original shader/fixed-state fingerprint, only for timestamp logs.
    pub profile_key: u64,
    /// Original guest programs/fixed state: stable across compiler optimizations.
    pub guest_key: u64,
    /// Explicit benchmark diagnostic, disabled for every live draw.
    pub raster_discard: bool,
    /// Exact alternate register representation after a driver compiler refusal.
    pub pipeline_fallback: Option<fn(&[u32]) -> Result<Vec<u32>, String>>,
    pub vs: &'a [u32],
    pub ps: &'a [u32],
    pub push: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub viewport: [f32; 4],
    pub depth: [f32; 2],
    pub scissor: [u32; 4],
    pub cull: u32,
    pub clockwise: bool,
    pub write_mask: u32,
    pub count: u32,
    pub instances: u32,
    pub blend: BlendState,
    pub blend_constants: [f32; 4],
    pub depth_buffer: Option<DepthBuffer<'a>>,
    pub textures: [&'a [TextureBinding]; 2],
}

/// A coherent host-visible buffer. Only checked copies expose mapped memory.
pub struct Buffer<'a> {
    vk: &'a Vk,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    // Host address travels with allocation ownership, including idle pool entries.
    // Access is externally synchronized exactly like the Vulkan buffer handles.
    mapped: usize,
    size: usize,
    address: u64,
    generation: u64,
    recycle: bool,
    context_slot: Option<(u32, u64)>,
    allocation: Option<BufferAllocation>,
}
// A temporary handle view must drop its metadata without releasing the GPU
// allocation. In particular, ManuallyDrop<Buffer> would leak pool Weak handles.
struct BufferView<'a>(Buffer<'a>);
impl<'a> std::ops::Deref for BufferView<'a> {
    type Target = Buffer<'a>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for BufferView<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Drop for BufferView<'_> {
    fn drop(&mut self) {
        self.0.buffer = vk::Buffer::null();
        self.0.memory = vk::DeviceMemory::null();
    }
}
impl<'a> Buffer<'a> {
    fn into_cached(mut self) -> CachedBuffer {
        self.take_cached()
    }
    fn take_cached(&mut self) -> CachedBuffer {
        assert!(!self.recycle && self.context_slot.is_none());
        CachedBuffer {
            buffer: std::mem::replace(&mut self.buffer, vk::Buffer::null()),
            memory: std::mem::replace(&mut self.memory, vk::DeviceMemory::null()),
            mapped: std::mem::take(&mut self.mapped),
            size: self.size,
            address: self.address,
            generation: self.generation,
            allocation: self.allocation.take(),
        }
    }
    fn from_cached(gpu: &'a Vk, raw: CachedBuffer) -> Self {
        Self {
            vk: gpu,
            buffer: raw.buffer,
            memory: raw.memory,
            mapped: raw.mapped,
            size: raw.size,
            address: raw.address,
            generation: raw.generation,
            allocation: raw.allocation,
            recycle: false,
            context_slot: None,
        }
    }
    // Only preparation callers use this clock. Buffer allocations inside the
    // existing staging/readback clocks must not be attributed to other_us.
    fn new_preparation(
        gpu: &'a Vk,
        size: usize,
        usage: vk::BufferUsageFlags,
    ) -> Result<Self, String> {
        let prep = gpu.lane.preparation_profile.mark();
        let result = Self::new(gpu, size, usage);
        gpu.lane
            .preparation_profile
            .finish(prep, PrepPhase::Alloc, 0);
        result
    }

    fn scratch_preparation(
        gpu: &'a Vk,
        size: usize,
        usage: vk::BufferUsageFlags,
    ) -> Result<Self, String> {
        let mark = gpu.lane.preparation_profile.mark();
        let result = Self::scratch(gpu, size, usage);
        gpu.lane
            .preparation_profile
            .finish(mark, PrepPhase::Alloc, 0);
        result
    }

    fn scratch_preparation_site(
        gpu: &'a Vk,
        size: usize,
        usage: vk::BufferUsageFlags,
        site: PrepCounter,
    ) -> Result<Self, String> {
        let before = gpu.lane.preparation_profile.enabled().then(|| {
            gpu.lane
                .buffer_allocs
                .load(std::sync::atomic::Ordering::Relaxed)
        });
        let result = Self::scratch_preparation(gpu, size, usage);
        if let Some(before) = before {
            gpu.lane.preparation_profile.count(
                site,
                gpu.lane
                    .buffer_allocs
                    .load(std::sync::atomic::Ordering::Relaxed)
                    - before,
            );
        }
        result
    }

    /// Private scratch only. Contents are unspecified, exactly as for new Vulkan
    /// memory: callers must establish every consumed byte before its first read.
    /// No CPU clearing, no queue operation and no implicit freshness assertion.
    fn scratch(gpu: &'a Vk, size: usize, usage: vk::BufferUsageFlags) -> Result<Self, String> {
        Self::scratch_pool(gpu, size, usage, false, None)
    }

    fn staging(gpu: &'a Vk, size: usize, usage: vk::BufferUsageFlags) -> Result<Self, String> {
        Self::scratch_pool(gpu, size, usage, true, None)
    }

    // Transient copy staging is allocated without a pool. Once assembled,
    // only its Vulkan handles remain owned until completion/recovery; it must
    // neither retain a host mapping nor enter a persistent staging size class.
    fn finish_copy_staging(&mut self) {
        assert!(self.mapped != 0);
        assert!(self.allocation.as_ref().unwrap().pool.upgrade().is_none());
        // SAFETY: the unsubmitted buffer owns this mapping exclusively. Memory
        // is coherent, so all host writes are available to later submission.
        unsafe { self.vk.device.unmap_memory(self.memory) };
        self.mapped = 0;
        // Unpooled metadata owns only mapping accounting, not Vulkan handles.
        self.allocation.take();
    }

    fn staging_replay(
        gpu: &'a Vk,
        size: usize,
        usage: vk::BufferUsageFlags,
        replay: reuse::ReplayReservation,
    ) -> Result<Self, String> {
        if size > replay.capacity {
            return Err("replay staging exceeds original capacity".into());
        }
        Self::scratch_pool(gpu, size, usage, true, Some(replay))
    }

    fn reserve_replay(&self) -> Result<reuse::ReplayReservation, String> {
        let allocation = self
            .allocation
            .as_ref()
            .ok_or("staging allocation missing")?;
        let reserve = || {
            reuse::ReplayReservation::reserve(
                &self.vk.buffer_storage,
                allocation.bytes,
                allocation.key.capacity,
            )
        };
        reserve().or_else(|_| {
            self.vk.trim_idle_staging();
            reserve()
        })
    }

    fn scratch_pool(
        gpu: &'a Vk,
        size: usize,
        usage: vk::BufferUsageFlags,
        staging: bool,
        replay: Option<reuse::ReplayReservation>,
    ) -> Result<Self, String> {
        let pool = if staging {
            &gpu.staging_pool
        } else {
            &gpu.buffer_pool
        };
        let capacity = replay.as_ref().map(|r| r.capacity).or_else(|| {
            if staging {
                reuse::buffer_capacity(size)
            } else {
                reuse::scratch_capacity(size)
            }
        });
        let raw = capacity.and_then(|capacity| {
            // Whole native buffers are reused without rebinding memory. Every
            // entry already owns a compatible HOST_VISIBLE|HOST_COHERENT type
            // selected from this buffer's requirements; no new type is needed.
            pool.lock()
                .unwrap()
                .take_matching(|key| key.usage == usage.as_raw() && key.capacity == capacity)
        });
        if let Some(raw) = raw {
            gpu.lane
                .preparation_profile
                .count(PrepCounter::BufferPoolHits, 1);
            return Ok(Self {
                vk: gpu,
                buffer: raw.buffer,
                memory: raw.memory,
                mapped: raw.mapped,
                size,
                address: raw.address,
                generation: NEXT_BUFFER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                recycle: false,
                context_slot: None,
                allocation: raw.allocation,
            });
        }
        gpu.lane
            .preparation_profile
            .count(PrepCounter::BufferPoolMisses, 1);
        gpu.lane.preparation_profile.count(
            if capacity.is_some() {
                PrepCounter::BufferPoolMissNoKey
            } else {
                PrepCounter::BufferPoolMissOversize
            },
            1,
        );
        if gpu.lane.preparation_profile.enabled() && trace_buffer_pool() {
            let pool = pool.lock().unwrap();
            crate::profile_eprintln!("opgpu: phase=buffer_pool_miss reason={} request_bytes={size} capacity={} usage={:#x} idle_bytes={} idle_count={}",
                if capacity.is_some() { "no_key" } else { "oversize" },
                capacity.unwrap_or(0), usage.as_raw(), pool.stats.bytes, pool.len());
        }
        Self::allocate(gpu, size, usage, capacity, staging, replay)
    }

    fn new(gpu: &'a Vk, size: usize, usage: vk::BufferUsageFlags) -> Result<Self, String> {
        Self::allocate(gpu, size, usage, None, false, None)
    }
    fn allocate(
        gpu: &'a Vk,
        size: usize,
        usage: vk::BufferUsageFlags,
        capacity: Option<usize>,
        staging: bool,
        mut replay: Option<reuse::ReplayReservation>,
    ) -> Result<Self, String> {
        let started = std::time::Instant::now();
        let d = &gpu.device;
        // SAFETY: owned handles and requirements obtained from this device.
        unsafe {
            let buffer = d
                .create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(capacity.unwrap_or(size) as u64)
                        .usage(usage)
                        .sharing_mode(vk::SharingMode::EXCLUSIVE),
                    None,
                )
                .map_err(err("buffer"))?;
            let req = d.get_buffer_memory_requirements(buffer);
            // Prefer snooped (HOST_CACHED) coherent memory. On RADV APUs the first
            // HOST_VISIBLE|HOST_COHERENT type is write-combined GTT that the GPU
            // reads and writes without snooping; with other GPU processes running,
            // 64/128-byte runs of it read back as zeros (op-xe1.27).
            let coherent =
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let find = |want: vk::MemoryPropertyFlags| {
                (0..gpu.memory.memory_type_count).find(|i| {
                    req.memory_type_bits & (1 << i) != 0
                        && gpu.memory.memory_types[*i as usize]
                            .property_flags
                            .contains(want)
                })
            };
            let Some(ty) =
                find(coherent | vk::MemoryPropertyFlags::HOST_CACHED).or_else(|| find(coherent))
            else {
                d.destroy_buffer(buffer, None);
                return Err("coherent buffer memory unavailable".into());
            };
            // Evict only idle staging before reserving actual driver bytes.
            // Live ticket/recovery owners are never recycled to satisfy pressure.
            let mut reserve = || match replay.as_mut() {
                Some(replay) => replay.consume(req.size),
                None => reuse::BufferCharge::reserve(&gpu.buffer_storage, req.size, staging),
            };
            let charge = match reserve() {
                Ok(charge) => charge,
                Err(_) if staging => {
                    gpu.trim_idle_staging();
                    match reserve() {
                        Ok(charge) => charge,
                        Err(error) => {
                            d.destroy_buffer(buffer, None);
                            return Err(error);
                        }
                    }
                }
                Err(error) => {
                    d.destroy_buffer(buffer, None);
                    return Err(error);
                }
            };
            let mut flags = vk::MemoryAllocateFlagsInfo::default()
                .flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            let mut alloc = vk::MemoryAllocateInfo::default()
                .allocation_size(req.size)
                .memory_type_index(ty);
            if usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS) {
                alloc = alloc.push_next(&mut flags);
            }
            let memory = match d.allocate_memory(&alloc, None) {
                Ok(m) => m,
                Err(e) => {
                    d.destroy_buffer(buffer, None);
                    return Err(format!("buffer memory: {e:?}"));
                }
            };
            if let Err(e) = d.bind_buffer_memory(buffer, memory, 0) {
                d.destroy_buffer(buffer, None);
                d.free_memory(memory, None);
                return Err(format!("bind buffer: {e:?}"));
            }
            // Keep coherent allocations mapped through recording, completion,
            // recovery and idle pooling. Only final destruction unmaps them.
            let mapped = match d.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
            {
                Ok(p) => p as usize,
                Err(e) => {
                    d.destroy_buffer(buffer, None);
                    d.free_memory(memory, None);
                    return Err(format!("map buffer: {e:?}"));
                }
            };
            gpu.lane
                .preparation_profile
                .count(PrepCounter::BufferMaps, 1);
            let address = if usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS) {
                gpu.bda.get_buffer_device_address(
                    &vk::BufferDeviceAddressInfo::default().buffer(buffer),
                )
            } else {
                0
            };
            gpu.lane
                .preparation_profile
                .count(PrepCounter::BufferAllocs, 1);
            gpu.lane
                .preparation_profile
                .count(PrepCounter::BufferBytes, req.size);
            if gpu.lane.preparation_profile.enabled() && trace_buffer_pool() {
                crate::profile_eprintln!("opgpu: phase=buffer_allocation request_bytes={size} capacity={} usage={:#x} memory_type={ty} allocation_bytes={} pool_eligible={}",
                    capacity.unwrap_or(0), usage.as_raw(), req.size, capacity.is_some());
            }
            gpu.lane
                .buffer_allocs
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            gpu.lane.buffer_alloc_us.fetch_add(
                started.elapsed().as_micros() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
            Ok(Self {
                vk: gpu,
                buffer,
                memory,
                mapped,
                size,
                address,
                generation: NEXT_BUFFER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                recycle: false,
                context_slot: None,
                allocation: Some(BufferAllocation {
                    key: reuse::BufferKey {
                        usage: usage.as_raw(),
                        memory_type: ty,
                        capacity: capacity.unwrap_or(size),
                    },
                    bytes: req.size,
                    _charge: charge,
                    pool: if capacity.is_some() {
                        std::sync::Arc::downgrade(if staging {
                            &gpu.staging_pool
                        } else {
                            &gpu.buffer_pool
                        })
                    } else {
                        std::sync::Weak::new()
                    },
                    profile: std::sync::Arc::downgrade(&gpu.lane.preparation_profile),
                }),
            })
        }
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn address(&self) -> u64 {
        self.address
    }
    pub fn aligned_offset(&self) -> usize {
        ((16384 - self.address % 16384) % 16384) as usize
    }
    /// Ordered zero fills in the active draw batch. Clears use the same
    /// cancellation, snapshot and prefix-replay bookkeeping as staged writes.
    pub fn clear_ranges(&mut self, ranges: &[(usize, usize)]) -> Result<(), String> {
        if !self.vk.deferred() {
            return Err("buffer clears require a command batch".into());
        }
        for &(offset, len) in ranges {
            if !offset.is_multiple_of(4)
                || !len.is_multiple_of(4)
                || offset.checked_add(len).is_none_or(|end| end > self.size)
            {
                return Err("buffer clear extent/alignment".into());
            }
        }
        let mut batch = self.vk.lane.batch.lock().map_err(|_| "batch poisoned")?;
        for &(offset, len) in ranges.iter().filter(|(_, len)| *len != 0) {
            batch.commands.push(Command::Clear {
                buffer: self.buffer,
                offset: offset as u64,
                len,
            });
        }
        Ok(())
    }
    /// Upload explicit dirty ranges through the persistent coherent mapping.
    /// Only reusable heaps stage ordered writes. Private buffers (lookup tables,
    /// imports and synchronous transfer scratch) are initialized immediately:
    /// their owner can be dropped on preparation failure before the next batch.
    pub fn write_ranges(&mut self, ranges: &[(usize, &[u8])]) -> Result<(), String> {
        for &(offset, bytes) in ranges {
            if offset
                .checked_add(bytes.len())
                .is_none_or(|end| end > self.size)
            {
                return Err("buffer range extent".into());
            }
        }
        if ranges.iter().all(|(_, bytes)| bytes.is_empty()) {
            return Ok(());
        }
        if self.recycle && self.vk.deferred() {
            let mut batch = self.vk.lane.batch.lock().map_err(|_| "batch poisoned")?;
            for &(offset, bytes) in ranges.iter().filter(|(_, bytes)| !bytes.is_empty()) {
                batch.commands.push(Command::Upload {
                    buffer: self.buffer,
                    offset: offset as u64,
                    bytes: bytes.to_vec(),
                });
            }
            return Ok(());
        }
        debug_assert!(
            !self
                .vk
                .lane
                .batch
                .lock()
                .unwrap()
                .submitted_references_buffer(self.buffer),
            "CPU write to a buffer referenced by a recorded/submitted interval"
        );
        if self.recycle
            && self
                .vk
                .lane
                .batch
                .lock()
                .map_err(|_| "batch poisoned")?
                .references_buffer(self.buffer)
        {
            return Err("host write with queued heap users".into());
        }
        if self.mapped == 0 {
            return Err("buffer not host mapped".into());
        }
        // SAFETY: all ranges checked; caller has completed any prior GPU use.
        unsafe {
            let p = self.mapped as *mut u8;
            for &(offset, bytes) in ranges {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    p.cast::<u8>().add(offset),
                    bytes.len(),
                );
            }
        }
        Ok(())
    }
    fn initialize_scratch<T>(
        &mut self,
        initialize: impl FnOnce(&mut [u8]) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.mapped == 0
            || self.recycle
            || self
                .vk
                .lane
                .batch
                .lock()
                .map_err(|_| "batch poisoned")?
                .references_buffer(self.buffer)
        {
            return Err("host initialization with queued buffer users".into());
        }
        // SAFETY: this checkout exclusively owns the mapped allocation. Its
        // previous ticket released it only after completion and recovery. The
        // closure must initialize every byte its new GPU commands consume.
        initialize(unsafe { std::slice::from_raw_parts_mut(self.mapped as *mut u8, self.size) })
    }
    pub fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), String> {
        self.write_ranges(&[(offset, bytes)])
    }
    /// Read checked coherent bytes after the caller synchronizes GPU completion.
    pub fn read(&mut self, offset: usize, bytes: &mut [u8]) -> Result<(), String> {
        if offset
            .checked_add(bytes.len())
            .is_none_or(|end| end > self.size)
        {
            return Err("buffer read extent".into());
        }
        if self.mapped == 0 {
            return Err("buffer not host mapped".into());
        }
        #[cfg(test)]
        crate::lifetime_tests::observe_read(self.memory);
        // SAFETY: caller synchronizes GPU completion; mapped range is checked and copied.
        unsafe {
            let p = self.mapped as *mut u8;
            std::ptr::copy_nonoverlapping(
                p.cast::<u8>().add(offset),
                bytes.as_mut_ptr(),
                bytes.len(),
            );
        }
        Ok(())
    }
}
impl Drop for Buffer<'_> {
    fn drop(&mut self) {
        // Ownership transfers to cached images/imports leave an empty wrapper.
        if self.buffer == vk::Buffer::null() && self.memory == vk::DeviceMemory::null() {
            return;
        }
        let raw = CachedBuffer {
            buffer: self.buffer,
            memory: self.memory,
            mapped: self.mapped,
            size: self.size,
            address: self.address,
            generation: self.generation,
            allocation: self.allocation.take(),
        };
        if self.recycle {
            if let Some((ctx, generation)) = self.context_slot {
                let old = self
                    .vk
                    .lane
                    .context_heaps
                    .lock()
                    .expect("context heaps poisoned")
                    .put(ctx, generation, raw);
                if let Some(old) = old {
                    // SAFETY: revoked or displaced owners follow batch retirement.
                    unsafe { self.vk.retire_buffer(old) };
                }
                return;
            }
            if let Ok(mut cache) = self.vk.lane.heap_cache.lock() {
                if let Some(old) = cache.replace(raw) {
                    unsafe {
                        self.vk.retire_buffer(old);
                    }
                }
                return;
            }
        }
        unsafe {
            self.vk.retire_buffer(raw);
        }
    }
}
impl Drop for Vk {
    fn drop(&mut self) {
        self.discard_intervals_at_boundary();
        let device = &self.shared.device;
        self.lane.guest_surfaces.get_mut().unwrap().destroy(device);
        // SAFETY: every guest compute dispatch waited for its fence.
        unsafe { self.lane.guest_compute.get_mut().unwrap().destroy(device) };
        unsafe {
            // Every submitted batch completed, or the process exited with
            // retained ownership at the completion boundary. Unsubmitted owners
            // must also be retired before destroying their device.
            if let Ok(batch) = self.lane.batch.get_mut() {
                batch.commands.clear();
                batch.sealed.clear();
                batch.framebuffers.clear();
                batch.owners.clear();
                batch.depth = None;
                for target in batch.retired_targets.drain(..) {
                    target.destroy(device);
                }
                for heap in batch.retired.drain(..) {
                    heap.destroy(device);
                }
            }
            for heap in self.lane.context_heaps.get_mut().unwrap().retain(&[]) {
                heap.destroy(device);
            }
            if let Some(heap) = self.lane.heap_cache.get_mut().ok().and_then(Option::take) {
                heap.destroy(device);
            }
            if let Ok(cache) = self.lane.target_cache.get_mut() {
                for target in cache.drain() {
                    target.destroy(device);
                }
            }
        }
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        // Last lane has observed/discarded its intervals and retired its heaps.
        self.imports.get_mut().unwrap().destroy(&self.device);
        self.compute.get_mut().unwrap().destroy(&self.device);
        unsafe {
            if let Ok(textures) = self.textures.get_mut() {
                *textures = texture::Textures::default();
            }
            if let Ok(cache) = self.pipelines.get_mut() {
                if let Err(error) = cache.save(&self.device) {
                    crate::profile_eprintln!("opgpu: pipeline cache save failed: {error}");
                }
                cache.destroy(&self.device);
            }
            self.depth_renderpasses.get_mut().unwrap().clear();
            self.destroy_resource_pools();
            self.command_cache.lock().unwrap().destroy(&self.device);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}
struct Objects {
    device: ash::Device,
    image: vk::Image,
    memory: vk::DeviceMemory,
    memory_bytes: usize,
    view: vk::ImageView,
    renderpass: vk::RenderPass,
    shared_renderpass: Option<std::sync::Arc<preparation::RenderPass>>,
    framebuffer: vk::Framebuffer,
    commands: Option<command_reuse::Commands>,
    fence: vk::Fence,
    fence_allocation: Option<command_reuse::Fence>,
    in_flight: bool,
    depth_allocation: Option<depth_image_pool::Allocation>,
}
impl Objects {
    // Completion is established by the caller's successful wait/status query.
    fn completed(&mut self) {
        self.in_flight = false;
        if let Some(fence) = &mut self.fence_allocation {
            fence.completed();
        }
    }
    fn begin_commands(
        &mut self,
        gpu: &Vk,
        flags: vk::CommandBufferUsageFlags,
        pool_error: &str,
        buffer_error: &str,
        begin_error: &str,
    ) -> Result<vk::CommandBuffer, String> {
        self.commands = Some(command_reuse::Commands::acquire(
            gpu,
            pool_error,
            buffer_error,
        )?);
        self.commands.as_ref().unwrap().begin(flags, begin_error)
    }
    fn acquire_fence(&mut self, gpu: &Vk, what: &str) -> Result<(), String> {
        let allocation = command_reuse::Fence::acquire(gpu, what)?;
        self.fence = allocation.handle;
        self.fence_allocation = Some(allocation);
        Ok(())
    }
    fn new(gpu: &Vk) -> Self {
        Self {
            device: gpu.device.clone(),
            image: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            memory_bytes: 0,
            view: vk::ImageView::null(),
            renderpass: vk::RenderPass::null(),
            shared_renderpass: None,
            framebuffer: vk::Framebuffer::null(),
            commands: None,
            fence: vk::Fence::null(),
            fence_allocation: None,
            in_flight: false,
            depth_allocation: None,
        }
    }
}
impl Drop for Objects {
    fn drop(&mut self) {
        unsafe {
            let d = &self.device;
            if self.in_flight {
                // Also fail-stop if an unexpected unwind reaches this guard.
                fatal_in_flight(vk::Result::NOT_READY);
            }
            drop(self.fence_allocation.take());
            drop(self.commands.take());
            d.destroy_framebuffer(self.framebuffer, None);
            d.destroy_render_pass(self.renderpass, None);
            if let Some(allocation) = self.depth_allocation.take() {
                allocation.release(
                    depth_image_pool::Image {
                        image: self.image,
                        memory: self.memory,
                        bytes: self.memory_bytes as u64,
                        view: self.view,
                    },
                    d,
                );
                return;
            }
            d.destroy_image_view(self.view, None);
            d.destroy_image(self.image, None);
            d.free_memory(self.memory, None);
        }
    }
}

static NEXT_BUFFER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
// Detailed keys are deliberately separate from normal per-batch counters: a
// diagnostic run may log each miss/eviction, steady profiling need not do I/O.
fn trace_buffer_pool() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OPGPU_PROFILE_BUFFER_POOL").as_deref() == Ok("1"))
}
#[derive(Clone)]
struct BufferAllocation {
    key: reuse::BufferKey,
    bytes: u64,
    _charge: std::sync::Arc<reuse::BufferCharge>,
    // Weak avoids a cycle from idle allocations back to their own pool.
    pool: std::sync::Weak<Mutex<reuse::Pool<reuse::BufferKey, CachedBuffer>>>,
    profile: std::sync::Weak<PreparationProfile>,
}
#[derive(Default)]
struct CachedBuffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    // Host address travels with allocation ownership, including idle pool entries.
    // Access is externally synchronized exactly like the Vulkan buffer handles.
    mapped: usize,
    size: usize,
    address: u64,
    generation: u64,
    allocation: Option<BufferAllocation>,
}
impl CachedBuffer {
    fn view<'a>(&self, gpu: &'a Vk) -> BufferView<'a> {
        BufferView(Buffer::from_cached(
            gpu,
            CachedBuffer {
                buffer: self.buffer,
                memory: self.memory,
                mapped: self.mapped,
                size: self.size,
                address: self.address,
                generation: self.generation,
                allocation: self.allocation.clone(),
            },
        ))
    }

    fn trace_pool(&self, profile: &PreparationProfile, reason: &str) {
        if profile.enabled() && trace_buffer_pool() {
            if let Some(a) = &self.allocation {
                crate::profile_eprintln!("opgpu: phase=buffer_pool_trim reason={reason} capacity={} usage={:#x} memory_type={} allocation_bytes={}",
                    a.key.capacity, a.key.usage, a.key.memory_type, a.bytes);
            }
        }
    }
    /// Called only after the last queued, recovery or retained-snapshot owner
    /// releases this buffer. Pool exhaustion destroys idle allocations only.
    unsafe fn release(self, d: &ash::Device) {
        if let Some((pool, key, bytes)) = self
            .allocation
            .as_ref()
            .and_then(|a| a.pool.upgrade().map(|pool| (pool, a.key, a.bytes)))
        {
            let profile = self.allocation.as_ref().and_then(|a| a.profile.upgrade());
            let (removed, before, after) = {
                let mut pool = pool.lock().unwrap();
                let before = pool.stats;
                let removed = pool.put(key, self, bytes);
                (removed, before, pool.stats)
            };
            if let Some(profile) = &profile {
                profile.count_buffer_pool_trims(before, after);
            }
            for (index, old) in removed.into_iter().enumerate() {
                if let Some(profile) = &profile {
                    // put() resolves byte pressure first, then count pressure;
                    // a rejection returns only the incoming buffer.
                    let reason = if after.reject_bytes != before.reject_bytes {
                        "reject_bytes"
                    } else if after.reject_count != before.reject_count {
                        "reject_count"
                    } else if (index as u64) < after.trim_bytes - before.trim_bytes {
                        "bytes"
                    } else {
                        "count"
                    };
                    old.trace_pool(profile, reason);
                }
                unsafe { old.destroy(d) };
            }
        } else {
            unsafe { self.destroy(d) };
        }
    }

    unsafe fn destroy(self, d: &ash::Device) {
        unsafe {
            if self.mapped != 0 {
                d.unmap_memory(self.memory);
            }
            d.destroy_buffer(self.buffer, None);
            d.free_memory(self.memory, None);
        }
    }
}
struct CachedImage {
    image: vk::Image,
    memory: vk::DeviceMemory,
    memory_bytes: usize,
    view: vk::ImageView,
    renderpass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
}
impl CachedImage {
    fn take(o: &mut Objects) -> Self {
        Self {
            image: std::mem::replace(&mut o.image, vk::Image::null()),
            memory: std::mem::replace(&mut o.memory, vk::DeviceMemory::null()),
            memory_bytes: std::mem::take(&mut o.memory_bytes),
            view: std::mem::replace(&mut o.view, vk::ImageView::null()),
            renderpass: std::mem::replace(&mut o.renderpass, vk::RenderPass::null()),
            framebuffer: std::mem::replace(&mut o.framebuffer, vk::Framebuffer::null()),
        }
    }
    unsafe fn destroy(self, d: &ash::Device) {
        unsafe {
            d.destroy_framebuffer(self.framebuffer, None);
            d.destroy_render_pass(self.renderpass, None);
            d.destroy_image_view(self.view, None);
            d.destroy_image(self.image, None);
            d.free_memory(self.memory, None);
        }
    }
}
struct CachedTarget {
    front: CachedImage,
    scratch: CachedImage,
    key: target_cache::Key,
    initialized: bool,
}
impl CachedTarget {
    fn retained_bytes(&self) -> u64 {
        (self.front.memory_bytes as u64).saturating_add(self.scratch.memory_bytes as u64)
    }
    unsafe fn destroy(self, d: &ash::Device) {
        unsafe {
            self.front.destroy(d);
            self.scratch.destroy(d);
        }
    }
}
fn copy_region(width: u32, height: u32) -> [vk::BufferImageCopy; 1] {
    copy_region_aspect(width, height, vk::ImageAspectFlags::COLOR)
}
fn copy_region_aspect(
    width: u32,
    height: u32,
    aspect: vk::ImageAspectFlags,
) -> [vk::BufferImageCopy; 1] {
    [vk::BufferImageCopy::default()
        .image_subresource(
            vk::ImageSubresourceLayers::default()
                .aspect_mask(aspect)
                .layer_count(1),
        )
        .image_extent(vk::Extent3D {
            width,
            height,
            depth: 1,
        })]
}
unsafe fn image_barrier(
    d: &ash::Device,
    cmd: vk::CommandBuffer,
    image: vk::Image,
    old: vk::ImageLayout,
    src: vk::AccessFlags,
    dst: vk::AccessFlags,
) {
    unsafe {
        image_barrier_aspect(d, cmd, image, vk::ImageAspectFlags::COLOR, old, src, dst);
    }
}
#[allow(clippy::too_many_arguments)]
unsafe fn image_barrier_aspect(
    d: &ash::Device,
    cmd: vk::CommandBuffer,
    image: vk::Image,
    aspect: vk::ImageAspectFlags,
    old: vk::ImageLayout,
    src: vk::AccessFlags,
    dst: vk::AccessFlags,
) {
    let range = vk::ImageSubresourceRange::default()
        .aspect_mask(aspect)
        .level_count(1)
        .layer_count(1);
    let barriers = [vk::ImageMemoryBarrier::default()
        .image(image)
        .subresource_range(range)
        .old_layout(old)
        .new_layout(vk::ImageLayout::GENERAL)
        .src_access_mask(if old == vk::ImageLayout::UNDEFINED {
            vk::AccessFlags::empty()
        } else {
            src
        })
        .dst_access_mask(dst)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)];
    unsafe {
        d.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &barriers,
        );
    }
}

struct InstanceGuard(Option<ash::Instance>);
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Some(i) = self.0.take() {
            unsafe {
                i.destroy_instance(None);
            }
        }
    }
}

#[cfg(test)]
mod lifetime_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;

    #[test]
    fn completed_submission_releases_ownership() {
        let dropped = std::cell::Cell::new(false);
        struct Owner<'a>(&'a std::cell::Cell<bool>);
        impl Drop for Owner<'_> {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }
        let owners = finish_submission(Owner(&dropped), |_| Ok(()));
        assert!(!dropped.get());
        drop(owners);
        assert!(dropped.get());
    }

    #[test]
    fn unconfirmed_completion_quarantines_and_terminates_without_teardown() {
        const CHILD: &str = "OPGPU_TEST_UNCONFIRMED_FENCE";
        if let Ok(error) = std::env::var(CHILD) {
            let gpu = teardown_test_device();
            // The real caller-owned device-address Buffer must survive, even
            // when stderr makes the old eprintln! panic and unwind past the
            // quarantined Objects. Its driver destructor exits with status 99.
            let _heap = Buffer {
                vk: &gpu,
                buffer: vk::Buffer::from_raw(1),
                memory: vk::DeviceMemory::null(),
                mapped: 0,
                size: 16384,
                address: 16384,
                generation: 0,
                recycle: false,
                context_slot: None,
                allocation: None,
            };
            let mut objects = Objects::new(&gpu);
            objects.in_flight = true;
            if std::env::var("OPGPU_TEST_FATAL_STDERR").as_deref() == Ok("closed") {
                // Close after Rust runtime startup, which may sanitize missing
                // standard descriptors by opening /dev/null over them.
                unsafe { libc::close(libc::STDERR_FILENO) };
            }
            if error == "drop" {
                // Exercise the actual emergency Objects destructor as well as
                // the production submission completion/quarantine boundary.
                drop(objects);
            } else {
                let error = if error == "timeout" {
                    vk::Result::TIMEOUT
                } else {
                    vk::Result::ERROR_DEVICE_LOST
                };
                finish_submission(objects, |_| Err(error));
            }
            panic!("admitted work after unconfirmed completion");
        }
        use std::{os::fd::OwnedFd, process::Stdio};
        for error in ["timeout", "device_lost", "drop"] {
            for stderr in ["closed", "broken", "full"] {
                let (reader, writer) = test_pipe();
                let reader = if stderr == "broken" {
                    drop(reader);
                    None
                } else {
                    Some(reader)
                };
                if stderr == "full" {
                    use std::os::fd::AsRawFd;
                    let fd = writer.as_raw_fd();
                    // Fill with single-byte nonblocking writes so no space is
                    // left, then restore blocking mode. Keep the reader open
                    // without draining it until the child has exited.
                    unsafe {
                        assert_eq!(libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK), 0);
                        let byte = b"x";
                        while libc::write(fd, byte.as_ptr().cast(), 1) == 1 {}
                        assert_eq!(
                            std::io::Error::last_os_error().kind(),
                            std::io::ErrorKind::WouldBlock
                        );
                        assert_eq!(libc::fcntl(fd, libc::F_SETFL, 0), 0);
                    }
                }
                let mut command = std::process::Command::new(std::env::current_exe().unwrap());
                command
                    .args([
                        "--exact",
                        "tests::unconfirmed_completion_quarantines_and_terminates_without_teardown",
                        "--nocapture",
                    ])
                    .env(CHILD, error)
                    .env("OPGPU_TEST_FATAL_STDERR", stderr)
                    .stdout(Stdio::null())
                    .stderr(Stdio::from(writer));
                let mut child = command.spawn().unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                let status = loop {
                    if let Some(status) = child.try_wait().unwrap() {
                        break status;
                    }
                    if std::time::Instant::now() >= deadline {
                        child.kill().unwrap();
                        child.wait().unwrap();
                        panic!("fatal path hung: error={error} stderr={stderr}");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                };
                assert_eq!(status.code(), Some(70), "error={error} stderr={stderr}");
                drop(reader);
            }
        }

        fn test_pipe() -> (OwnedFd, OwnedFd) {
            use std::os::fd::FromRawFd;
            let mut fds = [-1; 2];
            // SAFETY: successful pipe creates two uniquely owned descriptors.
            unsafe {
                assert_eq!(libc::pipe(fds.as_mut_ptr()), 0);
                (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
            }
        }
    }

    /// No loader/device/GPU is needed: the real Objects/Buffer destructors use
    /// ash tables whose heap destruction callback is a test failure. No Vulkan
    /// command is submitted; only the uncertain-completion result is injected.
    pub(super) fn teardown_test_device() -> Vk {
        unsafe extern "system" fn no_instance_proc(
            _: vk::Instance,
            _: *const std::ffi::c_char,
        ) -> vk::PFN_vkVoidFunction {
            None
        }
        unsafe extern "system" fn no_device_proc(
            _: vk::Device,
            _: *const std::ffi::c_char,
        ) -> vk::PFN_vkVoidFunction {
            None
        }
        unsafe extern "system" fn destroyed_heap(
            _: vk::Device,
            _: vk::Buffer,
            _: *const vk::AllocationCallbacks<'_>,
        ) {
            unsafe { libc::_exit(99) }
        }
        // SAFETY: typed ash tables, no real driver calls. Only the deliberately
        // failing destroy_buffer callback can be called if ownership regresses.
        unsafe {
            let entry = ash::Entry::from_static_fn(ash::StaticFn {
                get_instance_proc_addr: no_instance_proc,
            });
            let instance = ash::Instance::load_with(
                |name| {
                    if name == c"vkGetDeviceProcAddr" {
                        no_device_proc as *const () as *const _
                    } else {
                        std::ptr::null()
                    }
                },
                vk::Instance::null(),
            );
            let device = ash::Device::load_with(
                |name| {
                    if name == c"vkDestroyBuffer" {
                        destroyed_heap as *const () as *const _
                    } else {
                        std::ptr::null()
                    }
                },
                vk::Device::null(),
            );
            let bda = ash::khr::buffer_device_address::Device::new(&instance, &device);
            Vk {
                shared: std::sync::Arc::new(Device {
                    _entry: entry,
                    instance,
                    device,
                    queue: Mutex::new(vk::Queue::null()),
                    family: 0,
                    timestamp_bits: 0,
                    memory: Default::default(),
                    recording_heap_bytes: Mutex::new(0),
                    memory_scale_ppm: memory_budget::FULL_SCALE_PPM.into(),
                    memory_budget: Default::default(),
                    native_residency: Default::default(),
                    limits: Default::default(),
                    submission: Default::default(),
                    buffer_pool: std::sync::Arc::new(Mutex::new(reuse::Pool::new(
                        reuse::MAX_IDLE_BUFFER_BYTES,
                        reuse::MAX_IDLE_BUFFERS,
                    ))),
                    staging_pool: std::sync::Arc::new(Mutex::new(reuse::Pool::new(
                        reuse::MAX_IDLE_STAGING_BYTES,
                        reuse::MAX_IDLE_STAGING_BUFFERS,
                    ))),
                    buffer_storage: Default::default(),
                    descriptor_pool: std::sync::Arc::new(Mutex::new(reuse::Pool::new(0, 128))),
                    depth_image_pool: depth_image_pool::new(),
                    native_colour_image_pool: depth_image_pool::new(),
                    command_cache: command_reuse::new(),
                    textures: Default::default(),
                    compute: Default::default(),
                    sampled_formats: Default::default(),
                    depth_formats: [false; 3],
                    colour_formats: [vk::FormatFeatureFlags::empty(); ColourFormat::ALL.len()],
                    pipelines: Mutex::new(PipelineStore::empty_for_teardown_test()),
                    depth_renderpasses: Mutex::default(),
                    mrt_renderpasses: Mutex::default(),
                    independent_blend: false,
                    depth_bounds: false,
                    layer_output: false,
                    bda,
                    external_host: None,
                    dynamic_blend: None,
                    #[cfg(target_os = "linux")]
                    dma_import: None,
                    import_alignment: 0,
                    import_contract: None,
                    identity: next_identity(),
                    imports: Mutex::default(),
                    name: String::new(),
                    fragment_quads: false,
                    sampler_anisotropy: false,
                    shader_resource_min_lod: false,
                    image_cube_array: false,
                }),
                lane: Lane::default(),
            }
        }
    }
}
