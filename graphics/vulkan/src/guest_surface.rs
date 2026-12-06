// SPDX-License-Identifier: BSD-2-Clause
//! Private device snapshots and post-validation publication to imported RAM.
use super::*;
use std::collections::BTreeMap;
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
    pub(super) fn validate_native_plan(
        &self,
        plan: &TransferPlan,
        format: Option<DepthFormat>,
    ) -> Result<(), String> {
        if let Some((_, native, native_format)) = plan
            .source
            .map(|s| self.native_image(s))
            .transpose()?
            .flatten()
        {
            if native_format != format
                || native.layout != plan.layout
                || native.stencil_layout != plan.stencil_layout
                || native.width != plan.width
                || native.height != plan.height
                || native.slices != plan.slices
                || native.htile_bytes != plan.htile_bytes
                || native.role != plan.role
                || native.swap_rb != plan.swap_rb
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
            format.map_or(vk::Format::B8G8R8A8_UNORM, |f| f.vk()),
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
        native_plan.plane_sources.clear();
        Ok(self.retain_native_surface(&mut baseline, image, native_plan, format))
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
            self.lane
                .guest_surfaces
                .lock()
                .unwrap()
                .results
                .get_mut(&result.id)
                .unwrap()
                .output = CachedBuffer {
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
        let image = self
            .lane
            .target_cache
            .lock()
            .unwrap()
            .active
            .as_ref()
            .ok_or("snapshot target missing")?
            .front
            .image;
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
    /// Allocation requirements of retained native images and their private buffers.
    pub fn native_surface_bytes(&self) -> u64 {
        self.lane
            .guest_surfaces
            .lock()
            .unwrap()
            .results
            .values()
            .filter(|s| s.native.is_some())
            .map(|s| {
                let buffer =
                    |b: &CachedBuffer| b.allocation.as_ref().map_or(b.size as u64, |a| a.bytes);
                buffer(&s.baseline)
                    + if s.output.buffer == vk::Buffer::null() {
                        0
                    } else {
                        buffer(&s.output)
                    }
                    + unsafe {
                        self.device
                            .get_image_memory_requirements(s.native.as_ref().unwrap().image.image)
                            .size
                    }
            })
            .sum()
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
                match p.and_then(|p| p.source) {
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
        let token = gpu.retain_native_surface(
            &mut baseline,
            Objects::new(&gpu),
            plan.clone(),
            Some(DepthFormat::D32S8),
        );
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
        let token_bytes = [capacity(&snapshot.baseline), capacity(&snapshot.output)];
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
