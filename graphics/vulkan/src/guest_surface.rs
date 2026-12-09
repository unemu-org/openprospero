// SPDX-License-Identifier: BSD-2-Clause
//! Private device snapshots and post-validation publication to imported RAM.
use super::*;
use std::collections::BTreeMap;

pub const NATIVE_RESIDENCY_LIMIT: u64 = 256 * 1024 * 1024;
pub const NATIVE_RESIDENCY_PRESSURE: &str = "native residency budget requires materialization";

#[derive(Default)]
pub(super) struct ResidencyBudget {
    bytes: u64,
    reserved: u64,
    entries: usize,
}
impl ResidencyBudget {
    pub(super) fn bytes(&self) -> u64 {
        self.bytes
    }
}
pub(super) fn process_residency() -> std::sync::Arc<Mutex<ResidencyBudget>> {
    static BUDGET: std::sync::OnceLock<std::sync::Arc<Mutex<ResidencyBudget>>> =
        std::sync::OnceLock::new();
    BUDGET.get_or_init(Default::default).clone()
}
// One charge per immutable allocation owner, independent of lane/command references.
struct ResidencyCharge {
    budget: std::sync::Arc<Mutex<ResidencyBudget>>,
    bytes: u64,
    reserved: u64,
    entries: usize,
}
impl ResidencyCharge {
    fn new(budget: &std::sync::Arc<Mutex<ResidencyBudget>>, bytes: u64) -> Result<Self, String> {
        Self::reserve(budget, bytes, 1)
    }
    fn reserve(
        budget: &std::sync::Arc<Mutex<ResidencyBudget>>,
        bytes: u64,
        entries: usize,
    ) -> Result<Self, String> {
        let mut usage = budget.lock().unwrap();
        if usage.entries + entries > 64
            || bytes > NATIVE_RESIDENCY_LIMIT.saturating_sub(usage.bytes)
        {
            return Err(NATIVE_RESIDENCY_PRESSURE.into());
        }
        usage.entries += entries;
        usage.bytes += bytes;
        Ok(Self {
            budget: budget.clone(),
            bytes,
            reserved: 0,
            entries,
        })
    }
    fn grow(&mut self, bytes: u64) -> Result<(), String> {
        let mut usage = self.budget.lock().unwrap();
        if bytes > NATIVE_RESIDENCY_LIMIT.saturating_sub(usage.bytes) {
            return Err(NATIVE_RESIDENCY_PRESSURE.into());
        }
        usage.bytes += bytes;
        self.bytes += bytes;
        Ok(())
    }
    fn reserve_conversion(&mut self, bytes: u64) -> Result<(), String> {
        self.grow(bytes)?;
        self.budget.lock().unwrap().reserved += bytes;
        self.reserved += bytes;
        Ok(())
    }
    fn consume_conversion(&mut self, bytes: u64) -> Result<(), String> {
        if bytes > self.reserved {
            self.grow(bytes - self.reserved)?;
        }
        let mut usage = self.budget.lock().unwrap();
        let unused = self.reserved.saturating_sub(bytes);
        usage.bytes -= unused;
        self.bytes -= unused;
        usage.reserved -= self.reserved;
        self.reserved = 0;
        Ok(())
    }
}
impl Drop for ResidencyCharge {
    fn drop(&mut self) {
        let mut usage = self.budget.lock().unwrap();
        usage.bytes -= self.bytes;
        usage.reserved -= self.reserved;
        usage.entries -= self.entries;
    }
}

/// Private host preimages share the native residency ceiling across contexts.
/// Holding this owner charges its bytes once, independently of command pins.
pub struct ResidencyReservation {
    _charge: ResidencyCharge,
}

#[cfg(test)]
mod residency_budget_tests {
    use super::*;

    fn plan() -> TransferPlan {
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 5,
                element_bytes: 4,
                pitch: 16,
                height: 16,
            },
        )
        .unwrap();
        TransferPlan::depth_planes(layout, None, 16, 16).unwrap()
    }

    #[test]
    fn eager_raw_output_moves_into_native_owner_and_survives_publication_until_unpinned() {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        for format in [None, Some(DepthFormat::D32), Some(DepthFormat::D32S8)] {
            let mut plan = plan();
            if format == Some(DepthFormat::D32S8) {
                let stencil = opgpu_tiling::Layout::new(
                    &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                    opgpu_tiling::Surface {
                        tile_index: 5,
                        element_bytes: 1,
                        pitch: 16,
                        height: 16,
                    },
                )
                .unwrap();
                plan.stencil_layout = Some(stencil);
            }
            let token = gpu.reserve_native_surface(&plan, format).unwrap();
            let mut output = Buffer::scratch(
                &gpu,
                plan.tiled_bytes(),
                vk::BufferUsageFlags::TRANSFER_SRC
                    | vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::STORAGE_BUFFER
                    | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            )
            .unwrap();
            let handle = output.buffer;
            let memory = output.memory;
            let payload = vec![0x93; output.size];
            output.write(0, &payload).unwrap();
            let bytes = gpu.native_surface_bytes();
            gpu.cache_eager_surface_output(token, &mut output).unwrap();
            assert_eq!(output.buffer, vk::Buffer::null());
            assert_eq!(output.memory, vk::DeviceMemory::null());
            assert!(gpu.native_surface_bytes() > bytes);
            {
                let store = gpu.lane.guest_surfaces.lock().unwrap();
                let snapshot = &store.results[&token.id];
                assert_eq!(snapshot.output.buffer, handle);
                assert_eq!(snapshot.output.memory, memory);
                assert!(snapshot.output_ready);
                assert_eq!(snapshot.native.as_ref().unwrap().format, format);
            }
            // Reading uses the existing raw allocation, with no conversion.
            assert_eq!(gpu.read_surface(token).unwrap(), payload);
            gpu.pin_surface(token).unwrap();
            gpu.discard_surface(token);
            assert!(gpu
                .lane
                .guest_surfaces
                .lock()
                .unwrap()
                .results
                .contains_key(&token.id));
            gpu.unpin_surface(token);
            assert!(!gpu
                .lane
                .guest_surfaces
                .lock()
                .unwrap()
                .results
                .contains_key(&token.id));
            assert_eq!(gpu.native_surface_bytes(), 0);
            assert_eq!(gpu.residency_reserved_bytes(), 0);
        }
    }

    #[test]
    fn pressure_releases_safe_oldest_but_preserves_pins_and_ordinary_sealing() {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        gpu.set_deferred(true);
        let mut plan = plan();
        let first = gpu
            .reserve_native_surface(&plan, Some(DepthFormat::D32))
            .unwrap();
        let committed = gpu.native_surface_bytes();
        let charged = gpu.native_residency.lock().unwrap().bytes;
        assert!(
            charged > committed,
            "publication capacity is reserved before admission"
        );
        let pressure =
            ResidencyCharge::new(&gpu.native_residency, NATIVE_RESIDENCY_LIMIT - charged).unwrap();
        gpu.pin_surface(first).unwrap();
        gpu.lane.guest_surfaces.lock().unwrap().retire(first);
        assert_eq!(
            gpu.reserve_native_surface(&plan, Some(DepthFormat::D32)),
            Err(NATIVE_RESIDENCY_PRESSURE.into())
        );
        assert_eq!(
            gpu.native_surface_bytes(),
            NATIVE_RESIDENCY_LIMIT - (charged - committed)
        );

        plan.source = Some(SurfaceSource::Imported(host_import::recording_test_range(
            plan.tiled_bytes(),
        )));
        let rendered = gpu
            .image_objects(
                16,
                16,
                DepthFormat::D32.vk(),
                DepthFormat::D32.aspect(),
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
            )
            .unwrap();
        let rendered_image = rendered.image;
        gpu.lane.batch.lock().unwrap().depth = Some(rendered);
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(Command::DepthLoad {
                publication_required: true,
                image: rendered_image,
                format: DepthFormat::D32,
                pixels: vec![],
                tiling: Some(plan),
                width: 16,
                height: 16,
            });
        let before = gpu.recorded_bytes();
        assert_eq!(
            gpu.seal_interval_with_depth(0, [None, None], vec![], None, false, true),
            Err(NATIVE_RESIDENCY_PRESSURE.into())
        );
        assert_eq!(
            gpu.lane.batch.lock().unwrap().commands.len(),
            1,
            "failed retention keeps active commands intact"
        );
        assert_eq!(
            gpu.lane.batch.lock().unwrap().depth.as_ref().unwrap().image,
            rendered_image,
            "residency refusal preserves the original rendered owner"
        );
        assert_eq!(gpu.recorded_bytes(), before);
        let ordinal = gpu
            .seal_interval_with_depth(0, [None, None], vec![], None, false, false)
            .unwrap();
        assert_eq!(gpu.sealed_native_surfaces(ordinal), [None, None]);
        assert!(gpu.recorded_bytes() > 0);
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        gpu.discard_batch();
        gpu.unpin_surface(first);
        drop(pressure);
        assert_eq!(gpu.native_surface_bytes(), 0);

        let oldest = gpu
            .reserve_native_surface(&self::plan(), Some(DepthFormat::D32))
            .unwrap();
        let charged = gpu.native_residency.lock().unwrap().bytes;
        let pressure =
            ResidencyCharge::new(&gpu.native_residency, NATIVE_RESIDENCY_LIMIT - charged).unwrap();
        // Published with no command/recovery pins: the next normal completion
        // boundary can release this oldest owner without extra publication.
        gpu.lane.guest_surfaces.lock().unwrap().retire(oldest);
        assert_eq!(
            gpu.reserve_native_surface(&self::plan(), Some(DepthFormat::D32)),
            Err(NATIVE_RESIDENCY_PRESSURE.into())
        );
        // Model the normal completion boundary, not mid-frame admission.
        gpu.collect_published_surfaces();
        let retry = gpu
            .reserve_native_surface(&self::plan(), Some(DepthFormat::D32))
            .unwrap();
        assert!(gpu
            .surface_source_len(SurfaceSource::Native(oldest))
            .is_err());
        assert_eq!(gpu.phase_stats().fence_waits, 0);
        gpu.discard_surface(retry);
        drop(pressure);
        assert_eq!(gpu.native_surface_bytes(), 0);
        gpu.destroy_resource_pools();
    }

    #[test]
    fn private_baselines_and_conversion_capacity_share_the_native_ceiling() {
        let budget = Default::default();
        let mut native = ResidencyCharge::new(&budget, 4096).unwrap();
        native.reserve_conversion(4096).unwrap();
        let host = ResidencyCharge::reserve(&budget, NATIVE_RESIDENCY_LIMIT - 8192, 0).unwrap();
        assert_eq!(
            budget.lock().unwrap().entries,
            1,
            "host bytes do not consume a second surface entry"
        );
        assert!(ResidencyCharge::reserve(&budget, 1, 0).is_err());
        native.consume_conversion(4096).unwrap();
        assert_eq!(budget.lock().unwrap().reserved, 0);
        assert_eq!(budget.lock().unwrap().bytes, NATIVE_RESIDENCY_LIMIT);
        drop(host);
        drop(native);
        assert_eq!(budget.lock().unwrap().bytes, 0);
    }

    #[test]
    fn shared_ceiling_counts_real_sizes_and_keeps_pinned_capacity_until_release() {
        let budget = Default::default();
        let mut oldest = ResidencyCharge::new(&budget, NATIVE_RESIDENCY_LIMIT - 8192).unwrap();
        let successor = ResidencyCharge::new(&budget, 4096).unwrap();
        assert!(ResidencyCharge::new(&budget, 4097).is_err());
        oldest.grow(4096).unwrap();
        assert_eq!(budget.lock().unwrap().bytes, NATIVE_RESIDENCY_LIMIT);
        assert!(successor.budget.lock().unwrap().bytes == NATIVE_RESIDENCY_LIMIT);
        assert!(oldest.grow(1).is_err());
        drop(oldest);
        let retry = ResidencyCharge::new(&budget, NATIVE_RESIDENCY_LIMIT - 4096).unwrap();
        drop(successor);
        drop(retry);
        assert_eq!(budget.lock().unwrap().bytes, 0);
        assert_eq!(budget.lock().unwrap().entries, 0);
    }

    #[test]
    fn entry_bound_refuses_without_disturbing_earlier_owners() {
        let budget = Default::default();
        let mut versions: Vec<_> = (0..64)
            .map(|_| ResidencyCharge::new(&budget, 1024).unwrap())
            .collect();
        assert!(ResidencyCharge::new(&budget, 1).is_err());
        assert_eq!(budget.lock().unwrap().bytes, 64 * 1024);
        versions.remove(0);
        versions.push(ResidencyCharge::new(&budget, 1024).unwrap());
        drop(versions);
        assert_eq!(budget.lock().unwrap().bytes, 0);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SurfaceResult {
    owner: u64,
    id: u64,
}
#[derive(Clone, Copy, Debug)]
pub enum SurfaceSource {
    Imported(ImportedRange),
    Retained(SurfaceResult),
    /// Immutable native image; LOAD uses its original guest baseline for padding.
    Native(SurfaceResult),
}
struct Snapshot {
    baseline: CachedBuffer,
    output: CachedBuffer,
    output_ready: bool,
    published: bool,
    pins: usize,
    native: Option<NativeSnapshot>,
    residency: Option<ResidencyCharge>,
}
pub(super) struct NativeSnapshot {
    pub image: Objects,
    pub plan: TransferPlan,
    pub format: Option<DepthFormat>,
}
#[derive(Default)]
pub(super) struct GuestSurfaces {
    next: u64,
    results: BTreeMap<u64, Snapshot>,
    module: vk::ShaderModule,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}
impl GuestSurfaces {
    pub(super) fn retire(&mut self, result: SurfaceResult) {
        if let Some(snapshot) = self.results.get_mut(&result.id) {
            snapshot.published = true;
        }
    }
    pub fn destroy(&mut self, d: &ash::Device) {
        for (_, s) in std::mem::take(&mut self.results) {
            unsafe {
                s.baseline.destroy(d);
                s.output.destroy(d);
            }
        }
        unsafe {
            d.destroy_pipeline(self.pipeline, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_shader_module(self.module, None);
        }
        self.module = vk::ShaderModule::null();
        self.pipeline = vk::Pipeline::null();
        self.layout = vk::PipelineLayout::null();
    }
    fn pipeline(&mut self, d: &ash::Device) -> Result<(), String> {
        if self.pipeline != vk::Pipeline::null() {
            return Ok(());
        }
        if self.module == vk::ShaderModule::null() {
            let code: Vec<_> = include_bytes!("../shaders/publish.spv")
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                .collect();
            self.module = unsafe {
                d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None)
            }
            .map_err(err("publication shader"))?;
        }
        if self.layout == vk::PipelineLayout::null() {
            let ranges = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
                .size(56)];
            self.layout = unsafe {
                d.create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&ranges),
                    None,
                )
            }
            .map_err(err("publication layout"))?;
        }
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(self.module)
            .name(c"main");
        self.pipeline = match unsafe {
            d.create_compute_pipelines(
                vk::PipelineCache::null(),
                &[vk::ComputePipelineCreateInfo::default()
                    .stage(stage)
                    .layout(self.layout)],
                None,
            )
        } {
            Ok(p) => p[0],
            Err((p, e)) => {
                for p in p {
                    unsafe {
                        d.destroy_pipeline(p, None);
                    }
                }
                return Err(format!("publication pipeline: {e:?}"));
            }
        };
        Ok(())
    }
}
impl Vk {
    pub fn reserve_residency_bytes(&self, bytes: u64) -> Result<ResidencyReservation, String> {
        Ok(ResidencyReservation {
            _charge: ResidencyCharge::reserve(&self.native_residency, bytes, 0)?,
        })
    }
    /// Native colour can be copied bit-for-bit to a raw sampled RGBA8 image.
    /// Reject reinterpretations, split tiles, offsets and missing pixels.
    pub fn native_texture_compatible(
        &self,
        result: SurfaceResult,
        plan: &TransferPlan,
        format: i32,
    ) -> bool {
        self.native_image(SurfaceSource::Native(result))
            .ok()
            .flatten()
            .is_some_and(|(_, source, depth)| {
                native_texture_plan_compatible(&source, depth, plan, format)
            })
    }
    pub(super) fn native_texture_source(
        &self,
        result: SurfaceResult,
        plan: &TransferPlan,
        format: i32,
    ) -> Result<(vk::Image, bool), String> {
        let (image, source, depth) = self
            .native_image(SurfaceSource::Native(result))?
            .ok_or("missing native texture")?;
        if !native_texture_plan_compatible(&source, depth, plan, format) {
            return Err("native texture plan mismatch".into());
        }
        Ok((image, source.swap_rb))
    }
    pub(super) fn native_image(
        &self,
        source: SurfaceSource,
    ) -> Result<Option<(vk::Image, TransferPlan, Option<DepthFormat>)>, String> {
        let SurfaceSource::Native(result) = source else {
            return Ok(None);
        };
        self.surface_source_len(source)?;
        let store = self
            .lane
            .guest_surfaces
            .lock()
            .map_err(|_| "surface store poisoned")?;
        let native = store
            .results
            .get(&result.id)
            .and_then(|s| s.native.as_ref())
            .ok_or("missing native image")?;
        Ok(Some((
            native.image.image,
            native.plan.clone(),
            native.format,
        )))
    }
    /// Preflight an attachment LOAD without allocating or recording commands.
    /// Optional reuse must pass this before replacing the ordinary RAM LOAD.
    pub fn validate_attachment_load(
        &self,
        plan: &TransferPlan,
        format: Option<DepthFormat>,
    ) -> Result<(), String> {
        if let Some(format) = format {
            plan.validate_depth(format, plan.width, plan.height)?;
            if !self.supports_depth(format) {
                return Err("unsupported Vulkan depth attachment format".into());
            }
        } else {
            plan.key(0)?;
            if !self.deferred()
                || plan.layout.surface().element_bytes as usize != plan.colour.bytes()
                || plan.slices != 1
                || plan.conversion.is_some()
            {
                return Err(
                    "tiled colour LOAD requires a batch surface of the attachment texel size"
                        .into(),
                );
            }
        }
        if plan.width > self.limits.max_image_dimension2_d
            || plan.height > self.limits.max_image_dimension2_d
            || self
                .plan_source_len(plan)?
                .is_some_and(|len| len != plan.tiled_bytes())
        {
            return Err("attachment LOAD extent".into());
        }
        self.validate_native_plan(plan, format)
    }

    pub(super) fn validate_native_plan(
        &self,
        plan: &TransferPlan,
        format: Option<DepthFormat>,
    ) -> Result<(), String> {
        if let Some((_, native, native_format)) = plan
            .native_source()
            .map(|s| self.native_image(s))
            .transpose()?
            .flatten()
        {
            let depth_projection = plan.attachment.is_some()
                && native_format == Some(DepthFormat::D32S8)
                && format == Some(DepthFormat::D32)
                && plan.stencil_layout.is_none();
            if (native_format != format && !depth_projection)
                || native.layout != plan.layout
                || (native.stencil_layout != plan.stencil_layout && !depth_projection)
                || if plan.attachment.is_some() && plan.role == TransferRole::Depth {
                    // Reattachment copies only the requested top-left region.
                    // Its raw ordered LOAD owns padding and recovery bytes.
                    native.width < plan.width || native.height < plan.height
                } else {
                    native.width != plan.width || native.height != plan.height
                }
                || native.slices != plan.slices
                || native.htile_bytes != plan.htile_bytes
                || native.role != plan.role
                || native.swap_rb != plan.swap_rb
                || native.colour != plan.colour
                || plan.conversion.is_some()
            {
                return Err("native surface plan mismatch".into());
            }
        }
        Ok(())
    }
    pub(super) fn retain_native_surface(
        &self,
        baseline: &mut Buffer<'_>,
        image: Objects,
        plan: TransferPlan,
        format: Option<DepthFormat>,
    ) -> Result<SurfaceResult, String> {
        let residency = self.native_surface_charge(baseline, image.memory_bytes)?;
        Ok(self.insert_native_surface(baseline, image, plan, format, residency))
    }
    fn native_surface_charge(
        &self,
        baseline: &Buffer<'_>,
        image_bytes: usize,
    ) -> Result<ResidencyCharge, String> {
        let baseline_bytes = baseline
            .allocation
            .as_ref()
            .map_or(baseline.size as u64, |a| a.bytes);
        // The eventual publication conversion uses the same scratch allocation
        // size/usage as the baseline. Reserve its driver requirement now, so a
        // full cache can always materialize its oldest version under pressure.
        let reserve = || {
            let mut charge =
                ResidencyCharge::new(&self.native_residency, baseline_bytes + image_bytes as u64)?;
            charge.reserve_conversion(baseline_bytes)?;
            Ok::<_, String>(charge)
        };
        // Pressure is an admission refusal, never a new synchronization or
        // pool-destruction point. Ordinary completion retires published owners
        // in allocation order after their command/recovery pins are released.
        let residency = reserve()?;
        Ok(residency)
    }
    fn insert_native_surface(
        &self,
        baseline: &mut Buffer<'_>,
        image: Objects,
        plan: TransferPlan,
        format: Option<DepthFormat>,
        residency: ResidencyCharge,
    ) -> SurfaceResult {
        let baseline = CachedBuffer {
            buffer: std::mem::replace(&mut baseline.buffer, vk::Buffer::null()),
            memory: std::mem::replace(&mut baseline.memory, vk::DeviceMemory::null()),
            mapped: std::mem::take(&mut baseline.mapped),
            size: baseline.size,
            address: baseline.address,
            generation: 0,
            allocation: baseline.allocation.take(),
        };
        let output = CachedBuffer {
            size: baseline.size,
            ..Default::default()
        };
        let mut store = self.lane.guest_surfaces.lock().unwrap();
        store.next += 1;
        let id = store.next;
        store.results.insert(
            id,
            Snapshot {
                baseline,
                output,
                output_ready: false,
                published: false,
                pins: 0,
                native: Some(NativeSnapshot {
                    image,
                    plan,
                    format,
                }),
                residency: Some(residency),
            },
        );
        SurfaceResult {
            owner: self.surface_owner(),
            id,
        }
    }
    pub(super) fn reserve_native_surface(
        &self,
        plan: &TransferPlan,
        format: Option<DepthFormat>,
    ) -> Result<SurfaceResult, String> {
        let mut baseline = Buffer::scratch(
            self,
            plan.tiled_bytes().next_multiple_of(4),
            vk::BufferUsageFlags::TRANSFER_SRC
                | vk::BufferUsageFlags::TRANSFER_DST
                | vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        )?;
        let image = self.image_objects(
            plan.width,
            plan.height,
            format.map_or(plan.colour.vk(), |f| f.vk()),
            format.map_or(vk::ImageAspectFlags::COLOR, |f| f.aspect()),
            format.map_or(vk::ImageUsageFlags::COLOR_ATTACHMENT, |_| {
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
            }),
        )?;
        let mut native_plan = plan.clone();
        if let Some((_, source, _)) = plan
            .source
            .map(|s| self.native_image(s))
            .transpose()?
            .flatten()
        {
            native_plan.depth_clear = source.depth_clear;
        }
        native_plan.source = None;
        native_plan.attachment = None;
        native_plan.plane_sources.clear();
        self.retain_native_surface(&mut baseline, image, native_plan, format)
    }
    /// Faithful retention transfers the rendered depth allocation itself. It is
    /// immutable after sealing, including while its valid prefix is recovered.
    /// Reserve everything before taking it so refusal preserves ordinary draws.
    pub(super) fn reserve_rendered_depth(
        &self,
        plan: &TransferPlan,
        format: DepthFormat,
    ) -> Result<SurfaceResult, String> {
        let has_depth = self.lane.batch.lock().unwrap().depth.is_some();
        if !has_depth {
            return self.reserve_native_surface(plan, Some(format));
        }
        let mut baseline = Buffer::scratch(
            self,
            plan.tiled_bytes().next_multiple_of(4),
            vk::BufferUsageFlags::TRANSFER_SRC
                | vk::BufferUsageFlags::TRANSFER_DST
                | vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        )?;
        let mut native_plan = plan.clone();
        if let Some((_, source, _)) = plan
            .source
            .map(|s| self.native_image(s))
            .transpose()?
            .flatten()
        {
            native_plan.depth_clear = source.depth_clear;
        }
        native_plan.source = None;
        native_plan.attachment = None;
        native_plan.plane_sources.clear();
        // Keep the reservation outside the batch lock, before ownership moves.
        let image_bytes = self
            .lane
            .batch
            .lock()
            .unwrap()
            .depth
            .as_ref()
            .unwrap()
            .memory_bytes;
        let charge = self.native_surface_charge(&baseline, image_bytes)?;
        let image = self.lane.batch.lock().unwrap().depth.take().unwrap();
        Ok(self.insert_native_surface(&mut baseline, image, native_plan, Some(format), charge))
    }
    /// The sealed interval owns this allocation through completion and replay.
    /// The wrapper borrows handles only; its BufferView caller never frees it.
    pub(super) fn borrow_surface_baseline(
        &self,
        result: SurfaceResult,
    ) -> Result<Buffer<'_>, String> {
        let store = self
            .lane
            .guest_surfaces
            .lock()
            .map_err(|_| "surface store poisoned")?;
        let s = store
            .results
            .get(&result.id)
            .ok_or("missing reserved baseline")?;
        let b = &s.baseline;
        Ok(Buffer {
            vk: self,
            buffer: b.buffer,
            memory: b.memory,
            mapped: b.mapped,
            size: b.size,
            address: b.address,
            generation: 0,
            recycle: false,
            context_slot: None,
            allocation: None,
        })
    }
    /// Convert a validated immutable image into a private GCN-layout buffer.
    /// No guest RAM is written; texture conversions can consume this buffer too.
    /// Caller serializes queue use, as for the other surface operations.
    pub(super) fn materialize_surface(&self, result: SurfaceResult) -> Result<(), String> {
        self.materialize_surface_mode(result, false)
    }
    fn materialize_surface_mode(
        &self,
        result: SurfaceResult,
        gpu_consumer: bool,
    ) -> Result<(), String> {
        self.surface_source_len(SurfaceSource::Retained(result))?;
        let store = self
            .lane
            .guest_surfaces
            .lock()
            .map_err(|_| "surface store poisoned")?;
        let snapshot = store
            .results
            .get(&result.id)
            .ok_or("missing surface result")?;
        if snapshot.output_ready {
            return Ok(());
        }
        let queued = self
            .lane
            .batch
            .lock()
            .unwrap()
            .recorded_commands()
            .any(|c| matches!(c, Command::SurfaceConversion(work) if work.result == result));
        if queued {
            return if gpu_consumer {
                Ok(())
            } else {
                Err("host read requires surface conversion completion".into())
            };
        }
        let native = snapshot
            .native
            .as_ref()
            .ok_or("uncompleted surface snapshot")?;
        let image = native.image.image;
        let format = native.format;
        let mut plan = native.plan.clone();
        plan.source = None;
        plan.attachment = None;
        let baseline = snapshot.baseline.buffer;
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST;
        let linear = Buffer::scratch(self, plan.linear_bytes().next_multiple_of(4), usage)?;
        let mut output = if snapshot.output.buffer == vk::Buffer::null() {
            Some(Buffer::scratch(
                self,
                plan.tiled_bytes().next_multiple_of(4),
                usage,
            )?)
        } else {
            None
        };
        let (output_buffer, output_address) = output
            .as_ref()
            .map_or((snapshot.output.buffer, snapshot.output.address), |b| {
                (b.buffer, b.address())
            });
        let dispatch = self.surface_dispatch(&plan, 1, linear.address(), output_address, 0)?;
        drop(store);
        if let Some(output) = output.as_mut() {
            let mut store = self.lane.guest_surfaces.lock().unwrap();
            let snapshot = store.results.get_mut(&result.id).unwrap();
            snapshot.residency.as_mut().unwrap().consume_conversion(
                output
                    .allocation
                    .as_ref()
                    .map_or(output.size as u64, |a| a.bytes),
            )?;
            snapshot.output = CachedBuffer {
                buffer: std::mem::replace(&mut output.buffer, vk::Buffer::null()),
                memory: std::mem::replace(&mut output.memory, vk::DeviceMemory::null()),
                mapped: std::mem::take(&mut output.mapped),
                size: output.size,
                address: output.address,
                generation: 0,
                allocation: output.allocation.take(),
            };
        }
        let work = Conversion::new(
            self,
            result,
            linear,
            image,
            baseline,
            output_buffer,
            plan,
            format,
            dispatch,
        );
        if gpu_consumer && self.deferred() {
            self.lane
                .batch
                .lock()
                .unwrap()
                .commands
                .push(Command::SurfaceConversion(work));
        } else {
            self.commands(|d, cmd| unsafe { work.record(d, cmd) })?;
            self.surface_conversion_completed(result);
        }
        Ok(())
    }
    /// Reuse the raw bytes already generated for eager publication. The runtime
    /// separately proves that the CPU-wins merge published this exact version.
    /// Moving the allocation avoids a second image readback/tile on a later LOAD.
    pub(super) fn cache_eager_surface_output(
        &self,
        result: SurfaceResult,
        output: &mut Buffer<'_>,
    ) -> Result<(), String> {
        let mut store = self.lane.guest_surfaces.lock().unwrap();
        let snapshot = store
            .results
            .get_mut(&result.id)
            .ok_or("missing native result")?;
        if snapshot.output.buffer != vk::Buffer::null() {
            return Ok(());
        }
        if output.size != snapshot.baseline.size {
            return Err("eager native output extent".into());
        }
        snapshot
            .residency
            .as_mut()
            .ok_or("missing native residency")?
            .consume_conversion(
                output
                    .allocation
                    .as_ref()
                    .map_or(output.size as u64, |a| a.bytes),
            )?;
        snapshot.output = CachedBuffer {
            buffer: std::mem::replace(&mut output.buffer, vk::Buffer::null()),
            memory: std::mem::replace(&mut output.memory, vk::DeviceMemory::null()),
            mapped: std::mem::take(&mut output.mapped),
            size: output.size,
            address: output.address,
            generation: 0,
            allocation: output.allocation.take(),
        };
        snapshot.output_ready = true;
        Ok(())
    }
    pub(super) fn native_surface_rewritten(&self, result: SurfaceResult) {
        if let Some(s) = self
            .lane
            .guest_surfaces
            .lock()
            .unwrap()
            .results
            .get_mut(&result.id)
        {
            s.output_ready = false;
        }
    }
    pub(super) fn surface_conversion_completed(&self, result: SurfaceResult) {
        if let Some(s) = self
            .lane
            .guest_surfaces
            .lock()
            .unwrap()
            .results
            .get_mut(&result.id)
        {
            s.output_ready = true;
        }
    }
    /// Snapshot the active native colour at its exact dependency point. Its
    /// private tiled output is filled on the GPU before a subsequent sampler.
    /// The runtime has checked MAP authority and CPU freshness of the baseline.
    pub fn snapshot_target_tiled(
        &self,
        plan: &TransferPlan,
        bytes: &[u8],
    ) -> Result<SurfaceResult, String> {
        if !self.deferred() || bytes.len() != plan.tiled_bytes() {
            return Err("native snapshot admission".into());
        }
        let (image, format) = self
            .lane
            .target_cache
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(|t| (t.front.image, t.key.format))
            .ok_or("snapshot target missing")?;
        if format != plan.colour.vk()
            || plan.layout.surface().element_bytes as usize != plan.colour.bytes()
        {
            return Err("native snapshot format".into());
        }
        self.snapshot_image_tiled(plan, bytes, image, None)
    }
    pub fn snapshot_depth_tiled(
        &self,
        plan: &TransferPlan,
        bytes: &[u8],
        format: DepthFormat,
    ) -> Result<SurfaceResult, String> {
        if !self.deferred() || bytes.len() != plan.tiled_bytes() {
            return Err("native depth snapshot admission".into());
        }
        let image = self
            .lane
            .batch
            .lock()
            .unwrap()
            .depth
            .as_ref()
            .ok_or("snapshot depth missing")?
            .image;
        self.snapshot_image_tiled(plan, bytes, image, Some(format))
    }
    fn snapshot_image_tiled(
        &self,
        plan: &TransferPlan,
        bytes: &[u8],
        image: vk::Image,
        format: Option<DepthFormat>,
    ) -> Result<SurfaceResult, String> {
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST;
        let mut baseline = Buffer::scratch(self, bytes.len().next_multiple_of(4), usage)?;
        baseline.write(0, bytes)?;
        let mut output = Buffer::scratch(self, bytes.len().next_multiple_of(4), usage)?;
        let linear = Buffer::scratch(self, plan.linear_bytes().next_multiple_of(4), usage)?;
        let dispatch = self.surface_dispatch(plan, 1, linear.address(), output.address(), 0)?;
        let (baseline_buffer, output_buffer) = (baseline.buffer, output.buffer);
        let result = self.retain_surface(&mut baseline, &mut output);
        self.lane
            .guest_surfaces
            .lock()
            .unwrap()
            .results
            .get_mut(&result.id)
            .unwrap()
            .output_ready = false;
        let work = Conversion::new(
            self,
            result,
            linear,
            image,
            baseline_buffer,
            output_buffer,
            plan.clone(),
            format,
            dispatch,
        );
        self.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(Command::SurfaceConversion(work));
        Ok(result)
    }
    /// Process-wide live residency: driver allocation sizes and private host
    /// preimages. Unallocated conversion capacity is reported separately.
    pub fn native_surface_bytes(&self) -> u64 {
        let budget = self.native_residency.lock().unwrap();
        budget.bytes - budget.reserved
    }
    pub fn residency_reserved_bytes(&self) -> u64 {
        self.native_residency.lock().unwrap().reserved
    }
    /// Charge retained token allocations, shared by LOADs, conversions and
    /// sampled descriptors, by their actual allocation identities.
    pub(super) fn surface_recording_bytes(
        &self,
        result: SurfaceResult,
        buffers: &mut std::collections::HashSet<vk::Buffer>,
        images: &mut std::collections::HashSet<vk::Image>,
    ) -> usize {
        let store = self.lane.guest_surfaces.lock().unwrap();
        let snapshot = &store.results[&result.id];
        if snapshot.residency.is_some() {
            // These allocations already belong to the process residency class.
            // Mark identities so later descriptor/conversion references agree.
            buffers.insert(snapshot.baseline.buffer);
            buffers.insert(snapshot.output.buffer);
            images.insert(snapshot.native.as_ref().unwrap().image.image);
            return 0;
        }
        let mut bytes = 0;
        for b in [&snapshot.baseline, &snapshot.output] {
            if b.buffer != vk::Buffer::null() && buffers.insert(b.buffer) {
                bytes += b.allocation.as_ref().map_or(b.size, |a| a.bytes as usize);
            }
        }
        if let Some(native) = &snapshot.native {
            if native.image.image != vk::Image::null() && images.insert(native.image.image) {
                bytes += unsafe {
                    self.device
                        .get_image_memory_requirements(native.image.image)
                        .size
                } as usize;
            }
        }
        bytes
    }
    /// A private conversion address, never a guest-memory publication.
    pub fn surface_address(&self, result: SurfaceResult) -> Result<u64, String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        self.surface_address_locked(result)
    }
    /// Caller already holds `submission` (draw preparation also uses this path).
    pub(super) fn surface_address_locked(&self, result: SurfaceResult) -> Result<u64, String> {
        self.materialize_surface_mode(result, true)?;
        Ok(self
            .lane
            .guest_surfaces
            .lock()
            .unwrap()
            .results
            .get(&result.id)
            .ok_or("missing surface result")?
            .output
            .address)
    }
    fn surface_owner(&self) -> u64 {
        self.lane.identity.0
    }
    pub fn surface_source_len(&self, source: SurfaceSource) -> Result<usize, String> {
        match source {
            SurfaceSource::Imported(range) => {
                self.validate_import(&range)?;
                if !range.is_word_aligned() || !range.len().is_multiple_of(4) {
                    return Err("unaligned surface import".into());
                }
                Ok(range.len())
            }
            SurfaceSource::Retained(result) | SurfaceSource::Native(result) => {
                if result.owner != self.surface_owner() {
                    return Err("foreign surface result".into());
                }
                let store = self
                    .lane
                    .guest_surfaces
                    .lock()
                    .map_err(|_| "surface store poisoned")?;
                Ok(store
                    .results
                    .get(&result.id)
                    .ok_or("missing surface result")?
                    .output
                    .size)
            }
        }
    }
    /// Validate the complete ordered LOAD capability, including independent
    /// depth planes. Imported bytes are captured on the queue, never on the CPU.
    pub(super) fn plan_source_len(&self, plan: &TransferPlan) -> Result<Option<usize>, String> {
        if !plan.plane_sources.is_empty() {
            plan.key(0)?;
            for (_, range) in &plan.plane_sources {
                self.surface_source_len(SurfaceSource::Imported(*range))?;
            }
            Ok(Some(plan.tiled_bytes()))
        } else {
            plan.source.map(|s| self.surface_source_len(s)).transpose()
        }
    }
    pub(super) fn surface_copies(
        &self,
        source: SurfaceSource,
    ) -> Result<Vec<(vk::Buffer, vk::BufferCopy)>, String> {
        self.surface_source_len(source)?;
        match source {
            SurfaceSource::Imported(range) => self.import_copies(&range),
            SurfaceSource::Native(result) => {
                let store = self
                    .lane
                    .guest_surfaces
                    .lock()
                    .map_err(|_| "surface store poisoned")?;
                let snapshot = store
                    .results
                    .get(&result.id)
                    .ok_or("missing native result")?;
                let baseline = &snapshot.baseline;
                Ok(vec![(
                    baseline.buffer,
                    vk::BufferCopy {
                        src_offset: 0,
                        dst_offset: 0,
                        size: baseline.size as u64,
                    },
                )])
            }
            SurfaceSource::Retained(result) => {
                self.materialize_surface(result)?;
                let store = self
                    .lane
                    .guest_surfaces
                    .lock()
                    .map_err(|_| "surface store poisoned")?;
                let snapshot = store
                    .results
                    .get(&result.id)
                    .ok_or("missing surface result")?;
                let output = &snapshot.output;
                Ok(vec![(
                    output.buffer,
                    vk::BufferCopy {
                        src_offset: 0,
                        dst_offset: 0,
                        size: output.size as u64,
                    },
                )])
            }
        }
    }
    pub(super) fn retain_surface(
        &self,
        baseline: &mut Buffer<'_>,
        output: &mut Buffer<'_>,
    ) -> SurfaceResult {
        let take = |b: &mut Buffer<'_>| CachedBuffer {
            buffer: std::mem::replace(&mut b.buffer, vk::Buffer::null()),
            memory: std::mem::replace(&mut b.memory, vk::DeviceMemory::null()),
            mapped: std::mem::take(&mut b.mapped),
            size: b.size,
            address: b.address,
            generation: 0,
            allocation: b.allocation.take(),
        };
        let mut store = self.lane.guest_surfaces.lock().unwrap();
        store.next += 1;
        let id = store.next;
        store.results.insert(
            id,
            Snapshot {
                baseline: take(baseline),
                output: take(output),
                output_ready: true,
                published: false,
                pins: 0,
                native: None,
                residency: None,
            },
        );
        SurfaceResult {
            owner: self.surface_owner(),
            id,
        }
    }
    /// Hold a sampled version during runtime planning, before a prepared draw
    /// can retain its source through the batch command list.
    pub fn pin_surface(&self, result: SurfaceResult) -> Result<(), String> {
        self.surface_source_len(SurfaceSource::Retained(result))?;
        self.lane
            .guest_surfaces
            .lock()
            .map_err(|_| "surface store poisoned")?
            .results
            .get_mut(&result.id)
            .ok_or("missing surface result")?
            .pins += 1;
        Ok(())
    }
    pub fn unpin_surface(&self, result: SurfaceResult) {
        let _queue = self.submission.lock().unwrap();
        let mut store = self.lane.guest_surfaces.lock().unwrap();
        if let Some(s) = store.results.get_mut(&result.id) {
            assert!(s.pins != 0);
            s.pins -= 1;
        }
        drop(store);
        self.collect_published_surfaces();
    }
    pub fn discard_surface(&self, result: SurfaceResult) {
        if result.owner != self.surface_owner() {
            return;
        }
        let _queue = self.submission.lock().unwrap();
        if let Some(s) = self
            .lane
            .guest_surfaces
            .lock()
            .unwrap()
            .results
            .get_mut(&result.id)
        {
            s.published = true;
        }
        // Queued LOAD commands can still refer to a discarded handoff source.
        // Retire it only after the command interval that owns that reference.
        self.collect_published_surfaces();
    }
    pub(super) fn collect_published_surfaces(&self) {
        let batch = self.lane.batch.lock().unwrap();
        if batch.executing_intervals {
            return;
        }
        let mut retained: Vec<_> = batch
            .recorded_commands()
            .filter_map(|c| {
                let p = match c {
                    Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => {
                        tiling.as_ref()
                    }
                    _ => None,
                };
                match p.and_then(|p| p.native_source()) {
                    Some(SurfaceSource::Retained(r) | SurfaceSource::Native(r)) => Some(r.id),
                    _ => None,
                }
            })
            .collect();
        for c in batch.recorded_commands() {
            if let Command::SurfaceConversion(work) = c {
                retained.push(work.result.id);
            }
            if let Command::Draw { prepared, .. } = c {
                if let Some(textures) = &prepared.textures {
                    retained.extend(textures.retained_sources().map(|r| r.id));
                }
            }
        }
        let mut store = self.lane.guest_surfaces.lock().unwrap();
        let dead: Vec<_> = store
            .results
            .iter()
            .filter(|(id, s)| s.published && s.pins == 0 && !retained.contains(id))
            .map(|(&id, _)| id)
            .collect();
        for id in dead {
            let s = store.results.remove(&id).unwrap();
            unsafe {
                s.baseline.release(&self.device);
                s.output.release(&self.device);
            }
        }
    }
    /// CPU fallback for a destination whose current backing cannot be imported.
    pub fn read_surface(&self, result: SurfaceResult) -> Result<Vec<u8>, String> {
        self.read_surface_buffer(result, false)
    }
    pub fn read_surface_baseline(&self, result: SurfaceResult) -> Result<Vec<u8>, String> {
        self.read_surface_buffer(result, true)
    }
    fn read_surface_buffer(
        &self,
        result: SurfaceResult,
        baseline: bool,
    ) -> Result<Vec<u8>, String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        if !baseline {
            self.materialize_surface(result)?;
        }
        let size = self.surface_source_len(SurfaceSource::Retained(result))?;
        let store = self
            .lane
            .guest_surfaces
            .lock()
            .map_err(|_| "surface store poisoned")?;
        let s = store
            .results
            .get(&result.id)
            .ok_or("missing surface result")?;
        let buffer = if baseline { &s.baseline } else { &s.output };
        let mut borrowed = Buffer {
            vk: self,
            buffer: buffer.buffer,
            memory: buffer.memory,
            mapped: buffer.mapped,
            size,
            address: buffer.address,
            generation: 0,
            recycle: false,
            context_slot: None,
            allocation: None,
        };
        let mut out = vec![0; size];
        let read = borrowed.read(0, &mut out);
        borrowed.buffer = vk::Buffer::null();
        borrowed.memory = vk::DeviceMemory::null();
        read?;
        Ok(out)
    }
    /// Called only after fault validation / valid-prefix replay and MAP checks.
    /// Colour uses the previous byte-wise CPU-wins merge. Depth retains its
    /// previous whole-plane store, suppressed if the GPU left it unchanged.
    pub fn publish_surface(
        &self,
        result: SurfaceResult,
        destination: ImportedRange,
        colour: bool,
    ) -> Result<(), String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        self.materialize_surface(result)?;
        let publication = self.retained_publication(result, destination, colour)?;
        self.commands(|d, cmd| unsafe { publication.record(d, cmd) })?;
        self.complete_surface_publication(result, destination);
        Ok(())
    }

    /// Independent Z/S/HTILE destinations from one validated depth version.
    /// Tuples contain byte offset, destination and whole-word CPU-wins policy.
    /// All views and extents are checked before the first guest store.
    pub fn publish_surface_planes(
        &self,
        result: SurfaceResult,
        destinations: &[(usize, ImportedRange, bool)],
    ) -> Result<(), String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        self.materialize_surface(result)?;
        let store = self
            .lane
            .guest_surfaces
            .lock()
            .map_err(|_| "surface store poisoned")?;
        let snapshot = store
            .results
            .get(&result.id)
            .ok_or("missing surface result")?;
        let (baseline, output, size) = (
            snapshot.baseline.address,
            snapshot.output.address,
            snapshot.output.size,
        );
        drop(store);
        let publications = destinations
            .iter()
            .map(|&(offset, destination, word_merge)| {
                if !offset.is_multiple_of(4)
                    || offset
                        .checked_add(destination.len())
                        .is_none_or(|end| end > size)
                {
                    return Err("depth plane publication extent".into());
                }
                let mut publication = self.surface_publication(
                    baseline + offset as u64,
                    output + offset as u64,
                    destination,
                    false,
                    0,
                    0,
                )?;
                publication.word_merge = word_merge;
                Ok(publication)
            })
            .collect::<Result<Vec<_>, String>>()?;
        self.commands(|d, cmd| unsafe {
            for publication in &publications {
                publication.record(d, cmd);
            }
        })?;
        self.imports.lock().unwrap().stats.published_bytes += destinations
            .iter()
            .map(|(_, d, _)| d.len() as u64)
            .sum::<u64>();
        self.lane
            .guest_surfaces
            .lock()
            .unwrap()
            .results
            .get_mut(&result.id)
            .unwrap()
            .published = true;
        self.collect_published_surfaces();
        Ok(())
    }
}

/// Owns publication scratch until its enclosing command buffer completes.
pub(super) struct Publication<'a> {
    changed: Buffer<'a>,
    baseline: u64,
    output: u64,
    destination: ImportedRange,
    colour: bool,
    pub(super) word_merge: bool,
    status: u64,
    count: u32,
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    gx: u32,
    gy: u32,
}
impl Vk {
    pub(super) fn retained_publication(
        &self,
        result: SurfaceResult,
        destination: ImportedRange,
        colour: bool,
    ) -> Result<Publication<'_>, String> {
        self.validate_import(&destination)?;
        if result.owner != self.surface_owner() {
            return Err("foreign surface result".into());
        }
        let mut store = self
            .lane
            .guest_surfaces
            .lock()
            .map_err(|_| "surface store poisoned")?;
        store.pipeline(&self.device)?;
        let s = store
            .results
            .get(&result.id)
            .ok_or("missing surface result")?;
        if !destination.is_word_aligned()
            || destination.len() != s.output.size
            || !destination.len().is_multiple_of(4)
        {
            return Err("publication import extent".into());
        }
        let (baseline, output) = (s.baseline.address, s.output.address);
        drop(store);
        self.surface_publication(baseline, output, destination, colour, 0, 0)
    }
    pub(super) fn complete_surface_publication(
        &self,
        result: SurfaceResult,
        destination: ImportedRange,
    ) {
        self.imports.lock().unwrap().stats.published_bytes += destination.len() as u64;
        self.lane
            .guest_surfaces
            .lock()
            .unwrap()
            .results
            .get_mut(&result.id)
            .unwrap()
            .published = true;
        self.collect_published_surfaces();
    }
    pub(super) fn surface_publication(
        &self,
        baseline: u64,
        output: u64,
        destination: ImportedRange,
        colour: bool,
        status: u64,
        count: u32,
    ) -> Result<Publication<'_>, String> {
        self.validate_import(&destination)?;
        if !destination.is_word_aligned() || !destination.len().is_multiple_of(4) {
            return Err("publication import extent".into());
        }
        let mut store = self
            .lane
            .guest_surfaces
            .lock()
            .map_err(|_| "surface store poisoned")?;
        store.pipeline(&self.device)?;
        let changed = Buffer::scratch(
            self,
            4,
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                | vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        let groups = (destination.len() as u32 / 4).div_ceil(256);
        let gx = groups.min(self.limits.max_compute_work_group_count[0]);
        let gy = groups.div_ceil(gx);
        if gy > self.limits.max_compute_work_group_count[1] {
            return Err("publication dispatch extent".into());
        }
        Ok(Publication {
            changed,
            baseline,
            output,
            destination,
            colour,
            word_merge: false,
            status,
            count,
            pipeline: store.pipeline,
            layout: store.layout,
            gx,
            gy,
        })
    }
}
impl<'a> Publication<'a> {
    pub(super) fn into_scratch(self) -> Buffer<'a> {
        self.changed
    }

    pub(super) unsafe fn record(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        let Self {
            changed,
            baseline,
            output,
            destination,
            colour,
            word_merge,
            status,
            count,
            pipeline,
            layout,
            gx,
            gy,
        } = self;
        let words = (destination.len() / 4) as u32;
        unsafe {
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE | vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::SHADER_WRITE
                        | vk::AccessFlags::TRANSFER_WRITE,
                )];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS | vk::PipelineStageFlags::HOST,
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, *pipeline);
            let push = |mode: u32| {
                let mut bytes = Vec::with_capacity(56);
                for a in [*baseline, *output, destination.address(), changed.address()] {
                    bytes.extend_from_slice(&a.to_le_bytes());
                }
                for v in [words, mode] {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
                bytes.extend_from_slice(&status.to_le_bytes());
                bytes.extend_from_slice(&count.to_le_bytes());
                bytes.extend_from_slice(&0u32.to_le_bytes());
                bytes
            };
            if !*colour && !*word_merge {
                d.cmd_fill_buffer(cmd, changed.buffer, 0, 4, 0);
                let b = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::DependencyFlags::empty(),
                    &b,
                    &[],
                    &[],
                );
                d.cmd_push_constants(cmd, *layout, vk::ShaderStageFlags::COMPUTE, 0, &push(0));
                d.cmd_dispatch(cmd, *gx, *gy, 1);
                let b = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::DependencyFlags::empty(),
                    &b,
                    &[],
                    &[],
                );
            }
            d.cmd_push_constants(
                cmd,
                *layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                &push(if *word_merge {
                    3
                } else if *colour {
                    1
                } else {
                    2
                }),
            );
            d.cmd_dispatch(cmd, *gx, *gy, 1);
            let b = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ | vk::AccessFlags::HOST_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &b,
                &[],
                &[],
            );
        }
    }
}

#[cfg(test)]
mod native_tests {
    use super::*;
    #[test]
    fn attachment_load_preflight_rejects_reuse_before_recording_and_allows_ram_load() {
        let mut gpu = crate::lifetime_tests::gpu_with_native_images();
        std::sync::Arc::get_mut(&mut gpu.shared)
            .unwrap()
            .depth_formats = [true; 3];
        gpu.set_deferred(true);
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let layout = |element_bytes| {
            opgpu_tiling::Layout::new(
                &tables,
                opgpu_tiling::Surface {
                    tile_index: 5,
                    element_bytes,
                    pitch: 16,
                    height: 16,
                },
            )
            .unwrap()
        };
        for format in [None, Some(DepthFormat::D32), Some(DepthFormat::D32S8)] {
            let ordinary = if format.is_some() {
                TransferPlan::depth_planes(
                    layout(4),
                    (format == Some(DepthFormat::D32S8)).then(|| layout(1)),
                    16,
                    16,
                )
                .unwrap()
            } else {
                TransferPlan::new(layout(4), 16, 16, 1).unwrap()
            };
            let token = gpu.reserve_native_surface(&ordinary, format).unwrap();
            let mut reuse = ordinary.clone();
            reuse.attachment = Some(token);
            reuse.source = Some(SurfaceSource::Retained(token));
            if format != Some(DepthFormat::D32S8) {
                gpu.validate_attachment_load(&reuse, format).unwrap();
            } else {
                // Independent stencil has the same Retained restriction as
                // HTILE; it must also reach ordinary LOAD through the guard.
                assert!(gpu.validate_attachment_load(&reuse, format).is_err());
            }
            for field in 0..4 {
                let mut wrong = reuse.clone();
                match field {
                    0 => {
                        wrong.width = 8;
                        // A direct native source requires the exact extent;
                        // attachment views intentionally allow depth crops.
                        wrong.attachment = None;
                        wrong.source = Some(SurfaceSource::Native(token));
                    }
                    1 => wrong.htile_bytes = 64,
                    2 => wrong.depth_clear = Some(0.75f32.to_bits()),
                    _ => wrong.height = 0, // plan construction/tiling rejection
                }
                assert!(
                    gpu.validate_attachment_load(&wrong, format).is_err(),
                    "format={format:?} field={field}"
                );
                if format.is_none() {
                    assert!(gpu.load_target_tiled(&wrong, &[]).is_err());
                }
                assert!(gpu.lane.batch.lock().unwrap().commands.is_empty());
                gpu.validate_attachment_load(&ordinary, format).unwrap();
            }
            gpu.discard_surface(token);
        }
        gpu.destroy_resource_pools();
    }

    #[test]
    fn native_depth_planes_validate_and_expand_without_changing_publication_baseline() {
        let gpu = crate::lifetime_tests::gpu();
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        let layout = |element_bytes| {
            opgpu_tiling::Layout::new(
                &tables,
                opgpu_tiling::Surface {
                    tile_index: 5,
                    element_bytes,
                    pitch: 64,
                    height: 64,
                },
            )
            .unwrap()
        };
        let mut plan = TransferPlan::depth_planes(layout(4), Some(layout(1)), 16, 16).unwrap();
        plan.htile_bytes = 16384;
        plan.depth_clear = Some(0.75f32.to_bits());
        let zbytes = plan.layout.size_bytes(1) as usize;
        let sbytes = plan.stencil_layout.unwrap().size_bytes(1) as usize;
        let mut original = 0.25f32.to_le_bytes().repeat(zbytes / 4);
        original.extend(vec![7; sbytes]);
        original.extend(vec![0; plan.htile_bytes]);
        let mut baseline = Buffer::scratch(
            &gpu,
            original.len(),
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
        )
        .unwrap();
        baseline.write(0, &original).unwrap();
        let token = gpu
            .retain_native_surface(
                &mut baseline,
                Objects::new(&gpu),
                plan.clone(),
                Some(DepthFormat::D32S8),
            )
            .unwrap();
        drop(baseline);
        plan.source = Some(SurfaceSource::Native(token));
        plan.depth_clear = None; // runtime does not reapply a clear to native LOAD
        plan.validate_depth(DepthFormat::D32S8, 16, 16).unwrap();
        gpu.validate_native_plan(&plan, Some(DepthFormat::D32S8))
            .unwrap();
        let mut wrong = plan.clone();
        wrong.width = 8; // same byte count, different native extent
        assert!(gpu
            .validate_native_plan(&wrong, Some(DepthFormat::D32S8))
            .is_err());
        // A depth-only producer can cover more pixels than the returning CB.
        // This is allowed only for a native attachment with a separate raw LOAD.
        wrong.attachment = Some(token);
        wrong.validate_depth(DepthFormat::D32S8, 8, 16).unwrap();
        gpu.validate_native_plan(&wrong, Some(DepthFormat::D32S8))
            .unwrap();
        wrong.height = 17;
        assert!(gpu
            .validate_native_plan(&wrong, Some(DepthFormat::D32S8))
            .is_err());
        wrong.height = 16;
        wrong.width = 17;
        assert!(gpu
            .validate_native_plan(&wrong, Some(DepthFormat::D32S8))
            .is_err());
        wrong.width = 8;
        wrong.layout = layout(2);
        assert!(gpu
            .validate_native_plan(&wrong, Some(DepthFormat::D32S8))
            .is_err());
        assert!(gpu
            .validate_native_plan(&plan, Some(DepthFormat::D32))
            .is_err());
        plan.source = Some(SurfaceSource::Retained(token));
        assert!(plan.validate_depth(DepthFormat::D32S8, 16, 16).is_err());
        let output = gpu.read_surface(token).unwrap();
        // Host dispatches do not tile pixels. Check the full logical allocation
        // prepared before that dispatch, including everything outside 16x16.
        assert_eq!(&output[..zbytes], 0.75f32.to_le_bytes().repeat(zbytes / 4));
        assert_eq!(&output[zbytes..zbytes + sbytes], vec![7; sbytes]);
        assert_eq!(
            &output[zbytes + sbytes..],
            0xfffc_000fu32.to_le_bytes().repeat(4096)
        );
        assert_eq!(gpu.read_surface_baseline(token).unwrap(), original);
        gpu.discard_surface(token);
        gpu.destroy_resource_pools();
    }
}

/// Owns conversion scratch until the shared fence and any replay. The immutable
/// baseline/output belong to the token, retained by this command and its draws.
pub(super) struct Conversion {
    pub result: SurfaceResult,
    device: ash::Device,
    linear: CachedBuffer,
    image: vk::Image,
    baseline: vk::Buffer,
    output: vk::Buffer,
    token_bytes: [usize; 2],
    plan: TransferPlan,
    format: Option<DepthFormat>,
    dispatch: tiling::SurfaceDispatch,
}
impl Conversion {
    fn new(
        gpu: &Vk,
        result: SurfaceResult,
        mut linear: Buffer<'_>,
        image: vk::Image,
        baseline: vk::Buffer,
        output: vk::Buffer,
        plan: TransferPlan,
        format: Option<DepthFormat>,
        dispatch: tiling::SurfaceDispatch,
    ) -> Self {
        let raw = CachedBuffer {
            buffer: std::mem::replace(&mut linear.buffer, vk::Buffer::null()),
            memory: std::mem::replace(&mut linear.memory, vk::DeviceMemory::null()),
            mapped: std::mem::take(&mut linear.mapped),
            size: linear.size,
            address: linear.address,
            generation: 0,
            allocation: linear.allocation.take(),
        };
        let store = gpu.lane.guest_surfaces.lock().unwrap();
        let snapshot = &store.results[&result.id];
        let capacity =
            |b: &CachedBuffer| b.allocation.as_ref().map_or(b.size, |a| a.bytes as usize);
        let token_bytes = if snapshot.residency.is_some() {
            [0, 0]
        } else {
            [capacity(&snapshot.baseline), capacity(&snapshot.output)]
        };
        Self {
            result,
            device: gpu.device.clone(),
            linear: raw,
            image,
            baseline,
            output,
            token_bytes,
            plan,
            format,
            dispatch,
        }
    }
    pub(super) fn references_buffer(&self, b: vk::Buffer) -> bool {
        [self.baseline, self.output, self.linear.buffer].contains(&b)
    }
    pub(super) fn pending_bytes(&self, seen: &mut std::collections::HashSet<vk::Buffer>) -> usize {
        [
            (self.baseline, self.token_bytes[0]),
            (self.output, self.token_bytes[1]),
            (
                self.linear.buffer,
                self.linear
                    .allocation
                    .as_ref()
                    .map_or(self.linear.size, |a| a.bytes as usize),
            ),
        ]
        .into_iter()
        .filter(|(buffer, _)| *buffer != vk::Buffer::null() && seen.insert(*buffer))
        .map(|(_, bytes)| bytes)
        .sum()
    }
    pub(super) unsafe fn record(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        unsafe {
            self.record_timed(d, cmd, None);
        }
    }
    pub(super) unsafe fn record_timed(
        &self,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        timer: Option<&mut tiling::SurfaceTimer>,
    ) {
        let (image, baseline, output, format) =
            (self.image, self.baseline, self.output, self.format);
        let (plan, linear, dispatch) = (&self.plan, &self.linear, &self.dispatch);
        unsafe {
            let aspect = format.map_or(vk::ImageAspectFlags::COLOR, |f| f.aspect());
            image_barrier_aspect(
                d,
                cmd,
                image,
                aspect,
                vk::ImageLayout::GENERAL,
                vk::AccessFlags::MEMORY_WRITE,
                vk::AccessFlags::TRANSFER_READ,
            );
            d.cmd_copy_image_to_buffer(
                cmd,
                image,
                vk::ImageLayout::GENERAL,
                linear.buffer,
                &format.map_or_else(
                    || copy_region(plan.width, plan.height).to_vec(),
                    |f| f.regions(plan.width, plan.height, 0),
                ),
            );
            d.cmd_copy_buffer(
                cmd,
                baseline,
                output,
                &[vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: 0,
                    size: plan.tiled_bytes() as u64,
                }],
            );
            let transfer = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &transfer,
                &[],
                &[],
            );
            // Reconstruct logical Z across the entire padded allocation before
            // tiling the cropped native image. The publication baseline stays raw.
            if let Some(clear) = plan.depth_clear {
                d.cmd_fill_buffer(cmd, output, 0, plan.layout.size_bytes(1), clear);
            }
            if plan.htile_bytes != 0 {
                d.cmd_fill_buffer(
                    cmd,
                    output,
                    (plan.tiled_bytes() - plan.htile_bytes) as u64,
                    plan.htile_bytes as u64,
                    0xfffc_000f,
                );
            }
            let barrier = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &barrier,
                &[],
                &[],
            );
            dispatch.record_timed(d, cmd, timer);
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ | vk::AccessFlags::MEMORY_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::ALL_COMMANDS | vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
        }
    }
}
impl Drop for Conversion {
    fn drop(&mut self) {
        unsafe {
            std::mem::take(&mut self.linear).release(&self.device);
        }
    }
}

// BGRA8 attachment bytes are copied, not numerically converted. A sampled UINT
// view restores guest channel order; the existing Raw shader performs exact GCN
// conversion/filtering. Height may differ only when it affects slice stride alone.
fn native_texture_plan_compatible(
    source: &TransferPlan,
    depth: Option<DepthFormat>,
    plan: &TransferPlan,
    format: i32,
) -> bool {
    let mut surface = plan.layout.surface();
    surface.height = source.layout.surface().height;
    // Only the BGRA8 attachment has a proven raw RGBA8_UINT copy (and swap
    // view). Other colour formats publish and sample through guest memory,
    // sRGB attachments included, so a texture of their memory reads the
    // stored (encoded) bytes once, never a decoded copy.
    depth.is_none()
        && source.colour == ColourFormat::Bgra8
        && format == vk::Format::R8G8B8A8_UINT.as_raw()
        && plan.conversion.is_none()
        && source.conversion.is_none()
        && source.role == TransferRole::Other
        && plan.role == TransferRole::Other
        && source.stencil_layout.is_none()
        && plan.stencil_layout.is_none()
        && source.slices == 1
        && plan.slices == 1
        && source.layout.surface() == surface
        && surface.element_bytes == 4
        && (source.layout.surface().height == plan.layout.surface().height
            || source
                .layout
                .macro_geometry()
                .is_none_or(|g| 64 * surface.element_bytes <= g.tile_split_bytes))
        && source.layout.tile_mode() == plan.layout.tile_mode()
        && source.layout.micro_order() == plan.layout.micro_order()
        && source.layout.macro_geometry() == plan.layout.macro_geometry()
        // A 2D slice view rotates banks even at the same byte base. Keep the
        // tiled conversion unless both layouts count from the same slice.
        && source.layout.first_slice() == plan.layout.first_slice()
        && source.width >= plan.width
        && source.height >= plan.height
}

#[cfg(test)]
mod native_sample_contract_tests {
    use super::*;
    fn plan(tile: u8, pitch: u32, height: u32) -> TransferPlan {
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: tile,
                element_bytes: 4,
                pitch,
                height,
            },
        )
        .unwrap();
        TransferPlan::new(layout, pitch, height, 1).unwrap()
    }
    #[test]
    fn native_sample_requires_raw_rgba_and_address_equivalent_layout() {
        let raw = vk::Format::R8G8B8A8_UINT.as_raw();
        for tile in [8, 13, 14] {
            let source = plan(tile, 128, 128);
            let view = plan(tile, 128, 64);
            assert!(native_texture_plan_compatible(&source, None, &view, raw));
            for y in 0..64 {
                for x in 0..128 {
                    assert_eq!(source.layout.offset(x, y, 0), view.layout.offset(x, y, 0));
                }
            }
            for swap in [false, true] {
                let mut source = source.clone();
                source.swap_rb = swap;
                assert!(native_texture_plan_compatible(&source, None, &view, raw));
            }
            for field in 0..8 {
                let mut wrong = view.clone();
                match field {
                    0 => wrong.width = 129,
                    1 => wrong.height = 129,
                    2 => wrong.slices = 2,
                    3 => wrong.layout = plan(tile, 256, 64).layout,
                    4 => {
                        wrong.conversion = Some(TransferConversion {
                            bits: 8,
                            components: 4,
                            integer: false,
                            lookup: true,
                        })
                    }
                    5 => wrong.role = TransferRole::Depth,
                    6 => wrong.stencil_layout = Some(wrong.layout),
                    _ => wrong.layout = plan(if tile == 13 { 8 } else { 13 }, 128, 64).layout,
                }
                assert!(
                    !native_texture_plan_compatible(&source, None, &wrong, raw),
                    "tile={tile} field={field}"
                );
            }
            for format in [
                vk::Format::R8G8B8A8_UNORM,
                vk::Format::R32G32B32A32_SFLOAT,
                vk::Format::R32_UINT,
            ] {
                assert!(!native_texture_plan_compatible(
                    &source,
                    None,
                    &view,
                    format.as_raw()
                ));
            }
            assert!(!native_texture_plan_compatible(
                &source,
                Some(DepthFormat::D32),
                &view,
                raw
            ));
            // An sRGB attachment is never sampled from its image: textures of
            // its memory (UNORM or sRGB T#) read the published raw bytes.
            for colour in [ColourFormat::Rgba8Srgb, ColourFormat::Bgra8Srgb] {
                let mut source = source.clone();
                source.colour = colour;
                assert!(!native_texture_plan_compatible(&source, None, &view, raw));
            }
        }
    }
    #[test]
    fn native_sample_slice_views_require_matching_bank_rotation() {
        let raw = vk::Format::R8G8B8A8_UINT.as_raw();
        for tile in [8, 13, 14] {
            let texture = plan(tile, 128, 64);
            for first in [1, 3] {
                let (delta, layout) = texture.layout.slice_view(first).unwrap();
                assert_eq!(delta, u64::from(first) * 32768);
                let source = TransferPlan::new(layout, 128, 64, 1).unwrap();
                let rotated = tile == 14;
                assert_eq!(
                    native_texture_plan_compatible(&source, None, &texture, raw),
                    !rotated,
                    "tile={tile} first={first}"
                );
                assert_eq!(
                    native_texture_plan_compatible(&texture, None, &source, raw),
                    !rotated
                );
                assert!(native_texture_plan_compatible(&source, None, &source, raw));
                if tile == 14 && first == 1 {
                    // Review 4: a target at B viewing slice 1 and a texture at
                    // B + 32768 have different relative addresses for (0, 0).
                    assert_eq!(source.layout.offset(0, 0, 0), 14336);
                    assert_eq!(texture.layout.offset(0, 0, 0), 0);
                }
                // Publication tiles using the producer view; fallback sampling
                // detiles those same bytes using the texture's own layout.
                let pixels: Vec<u8> = (0..source.linear_bytes() / 4)
                    .flat_map(|i| (i as u32).to_le_bytes())
                    .collect();
                let mut tiled = vec![0; source.tiled_bytes()];
                source.layout.tile(&pixels, 128, 64, 1, &mut tiled).unwrap();
                let mut sampled = vec![0; texture.linear_bytes()];
                texture
                    .layout
                    .detile(&tiled, 128, 64, 1, &mut sampled)
                    .unwrap();
                for y in 0..64 {
                    for x in 0..128 {
                        let at = texture.layout.offset(x, y, 0) as usize;
                        let pixel = ((y * 128 + x) * 4) as usize;
                        assert_eq!(&sampled[pixel..pixel + 4], &tiled[at..at + 4]);
                    }
                }
                assert_eq!(sampled == pixels, !rotated);
            }
        }
    }

    #[test]
    fn native_slice_identity_survives_retention_and_publication_planning() {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        gpu.set_deferred(true);
        let texture = plan(14, 128, 64);
        let raw = vk::Format::R8G8B8A8_UINT.as_raw();
        let mut source = texture.clone();
        source.layout = source.layout.slice_view(1).unwrap().1;
        let token = gpu.reserve_native_surface(&source, None).unwrap();
        assert!(gpu.native_texture_compatible(token, &source, raw));
        assert!(!gpu.native_texture_compatible(token, &texture, raw));
        assert!(gpu.native_texture_source(token, &texture, raw).is_err());
        let mut attachment = source.clone();
        attachment.attachment = Some(token);
        gpu.validate_native_plan(&attachment, None).unwrap();
        attachment.layout = texture.layout;
        assert!(gpu.validate_native_plan(&attachment, None).is_err());

        gpu.materialize_surface_mode(token, true).unwrap();
        let batch = gpu.lane.batch.lock().unwrap();
        let conversion = batch
            .recorded_commands()
            .find_map(|command| match command {
                Command::SurfaceConversion(work) if work.result == token => Some(work),
                _ => None,
            })
            .unwrap();
        assert_eq!(conversion.plan.layout, source.layout);
        assert_ne!(conversion.plan.key(0).unwrap(), texture.key(0).unwrap());
        assert_eq!(conversion.plan.key(0).unwrap()[19], 1);
        drop(batch);

        // Same-sized targets may share native storage, but every LOAD must
        // retain its own transfer layout, including the slice bank rotation.
        let pixels = vec![0; source.tiled_bytes()];
        gpu.load_target_tiled(&source, &pixels).unwrap();
        let handles = {
            let cache = gpu.lane.target_cache.lock().unwrap();
            let target = cache.active.as_ref().unwrap();
            (target.front.image, target.scratch.image)
        };
        gpu.load_target_tiled(&texture, &pixels).unwrap();
        let batch = gpu.lane.batch.lock().unwrap();
        let loads: Vec<_> = batch
            .recorded_commands()
            .filter_map(|command| match command {
                Command::Load {
                    front,
                    scratch,
                    tiling: Some(plan),
                    ..
                } => {
                    assert_eq!((*front, *scratch), handles);
                    Some(plan.layout)
                }
                _ => None,
            })
            .collect();
        assert_eq!(loads, [source.layout, texture.layout]);
    }

    #[test]
    fn d32s8_projection_requires_attachment_and_matching_z_metadata_and_crop() {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        let z = plan(5, 16, 16).layout;
        let stencil = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 5,
                element_bytes: 1,
                pitch: 16,
                height: 16,
            },
        )
        .unwrap();
        let mut source = TransferPlan::depth_planes(z, Some(stencil), 16, 16).unwrap();
        source.htile_bytes = 64;
        let token = gpu
            .reserve_native_surface(&source, Some(DepthFormat::D32S8))
            .unwrap();
        let mut view = TransferPlan::depth_planes(z, None, 8, 12).unwrap();
        view.htile_bytes = 64;
        view.attachment = Some(token);
        view.plane_sources
            .push((0, host_import::recording_test_range(view.tiled_bytes())));
        view.validate_depth(DepthFormat::D32, 8, 12).unwrap();
        gpu.validate_native_plan(&view, Some(DepthFormat::D32))
            .unwrap();
        for field in 0..5 {
            let mut wrong = view.clone();
            match field {
                0 => {
                    wrong.attachment = None;
                    wrong.source = Some(SurfaceSource::Native(token));
                }
                1 => wrong.width = 17,
                2 => wrong.htile_bytes = 0,
                3 => wrong.layout = plan(5, 32, 16).layout,
                _ => wrong.role = TransferRole::Other,
            }
            assert!(
                gpu.validate_native_plan(&wrong, Some(DepthFormat::D32))
                    .is_err(),
                "field={field}"
            );
        }
        assert!(gpu
            .validate_native_plan(&view, Some(DepthFormat::D16))
            .is_err());
        gpu.discard_surface(token);
        gpu.destroy_resource_pools();
    }
}
