// SPDX-License-Identifier: BSD-2-Clause
//! Private device snapshots and post-validation publication to imported RAM.
use super::*;
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceResult {
    owner: u64,
    id: u64,
}
#[derive(Clone, Copy, Debug)]
pub enum SurfaceSource {
    Imported(ImportedRange),
    Retained(SurfaceResult),
}
struct Snapshot {
    baseline: CachedBuffer,
    output: CachedBuffer,
    published: bool,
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
    fn surface_owner(&self) -> u64 {
        self.identity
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
            SurfaceSource::Retained(result) => {
                if result.owner != self.surface_owner() {
                    return Err("foreign surface result".into());
                }
                let store = self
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
    pub(super) fn surface_copies(
        &self,
        source: SurfaceSource,
    ) -> Result<Vec<(vk::Buffer, vk::BufferCopy)>, String> {
        self.surface_source_len(source)?;
        match source {
            SurfaceSource::Imported(range) => self.import_copies(&range),
            SurfaceSource::Retained(result) => {
                let store = self
                    .guest_surfaces
                    .lock()
                    .map_err(|_| "surface store poisoned")?;
                let output = &store
                    .results
                    .get(&result.id)
                    .ok_or("missing surface result")?
                    .output;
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
            size: b.size,
            address: b.address,
            generation: 0,
            allocation: b.allocation.take(),
        };
        let mut store = self.guest_surfaces.lock().unwrap();
        store.next += 1;
        let id = store.next;
        store.results.insert(
            id,
            Snapshot {
                baseline: take(baseline),
                output: take(output),
                published: false,
            },
        );
        SurfaceResult {
            owner: self.surface_owner(),
            id,
        }
    }
    pub fn discard_surface(&self, result: SurfaceResult) {
        if result.owner != self.surface_owner() {
            return;
        }
        let _queue = self.submission.lock().unwrap();
        if let Some(s) = self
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
        let batch = self.batch.lock().unwrap();
        let retained: Vec<_> = batch
            .commands
            .iter()
            .filter_map(|c| {
                let p = match c {
                    Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => {
                        tiling.as_ref()
                    }
                    _ => None,
                };
                match p.and_then(|p| p.source) {
                    Some(SurfaceSource::Retained(r)) => Some(r.id),
                    _ => None,
                }
            })
            .collect();
        let mut store = self.guest_surfaces.lock().unwrap();
        let dead: Vec<_> = store
            .results
            .iter()
            .filter(|(id, s)| s.published && !retained.contains(id))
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
        let size = self.surface_source_len(SurfaceSource::Retained(result))?;
        let store = self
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
        let publication = self.retained_publication(result, destination, colour)?;
        self.commands(|d, cmd| unsafe { publication.record(d, cmd) })?;
        self.complete_surface_publication(result, destination);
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
        self.guest_surfaces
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
            status,
            count,
            pipeline: store.pipeline,
            layout: store.layout,
            gx,
            gy,
        })
    }
}
impl Publication<'_> {
    pub(super) unsafe fn record(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        let Self {
            changed,
            baseline,
            output,
            destination,
            colour,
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
            if !*colour {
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
                &push(if *colour { 1 } else { 2 }),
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
