// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Synchronous guest compute dispatch (S35 GPU compute, phase 1;
//! docs/research/s35-gpu-compute.md).
//!
//! The runtime owns the meaning of every byte: this module only keeps two coherent,
//! device-addressed buffers per lane (a heap for the read-only MAP mirror and launch
//! words, and a scratch buffer the module stages its stores in), a push-constant-only
//! pipeline per SPIR-V module, and runs one dispatch to observed completion. Modules
//! reach both buffers through device addresses in the push constants; no descriptor is
//! bound. A dispatch never overlaps draw work: the runtime drains draws before it and
//! this call returns only after the fence, so host reads of either buffer afterwards
//! see the device's writes.
use super::*;
use std::sync::Arc;

/// Push-constant bytes of a guest compute module.
pub const GUEST_COMPUTE_PUSH_BYTES: usize = 128;
// Compiled modules retained per lane; each owns one shader module and pipeline.
const MAX_PIPELINES: usize = 64;

/// Device limits the runtime checks before choosing the GPU route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestComputeLimits {
    pub max_local_size: [u32; 3],
    pub max_local_invocations: u32,
    pub max_groups: [u32; 3],
}

/// Device addresses of the lane's guest compute buffers. A new heap generation means
/// the heap was reallocated: its contents are undefined until written again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestComputeBuffers {
    pub heap_address: u64,
    pub heap_generation: u64,
    pub scratch_address: u64,
}

#[derive(Default)]
pub(super) struct State {
    layout: vk::PipelineLayout,
    // Most recently used last.
    pipelines: Vec<(Arc<[u32]>, vk::ShaderModule, vk::Pipeline)>,
    heap: Option<CachedBuffer>,
    scratch: Option<CachedBuffer>,
}
impl State {
    /// Only after every submitted dispatch completed (each run waits for its fence).
    pub(super) unsafe fn destroy(&mut self, d: &ash::Device) {
        unsafe {
            for (_, module, pipeline) in self.pipelines.drain(..) {
                d.destroy_pipeline(pipeline, None);
                d.destroy_shader_module(module, None);
            }
            if self.layout != vk::PipelineLayout::null() {
                d.destroy_pipeline_layout(self.layout, None);
                self.layout = vk::PipelineLayout::null();
            }
            if let Some(heap) = self.heap.take() {
                heap.destroy(d);
            }
            if let Some(scratch) = self.scratch.take() {
                scratch.destroy(d);
            }
        }
    }
}

fn usage() -> vk::BufferUsageFlags {
    vk::BufferUsageFlags::STORAGE_BUFFER
        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
        | vk::BufferUsageFlags::TRANSFER_DST
        | vk::BufferUsageFlags::TRANSFER_SRC
}

impl Vk {
    pub fn guest_compute_limits(&self) -> GuestComputeLimits {
        GuestComputeLimits {
            max_local_size: self.limits.max_compute_work_group_size,
            max_local_invocations: self.limits.max_compute_work_group_invocations,
            max_groups: self.limits.max_compute_work_group_count,
        }
    }

    /// Ensure the heap holds at least `heap_bytes` and the scratch buffer at least
    /// `scratch_bytes`. Growth reallocates (a new heap generation); the old buffers
    /// have no queued users because every dispatch completed before returning.
    pub fn guest_compute_buffers(
        &self,
        heap_bytes: usize,
        scratch_bytes: usize,
    ) -> Result<GuestComputeBuffers, String> {
        let mut guard = self
            .lane
            .guest_compute
            .lock()
            .map_err(|_| "guest compute poisoned")?;
        let state = &mut *guard;
        for (slot, bytes) in [
            (&mut state.heap, heap_bytes),
            (&mut state.scratch, scratch_bytes),
        ] {
            if slot.as_ref().is_some_and(|b| b.size >= bytes) {
                continue;
            }
            if let Some(old) = slot.take() {
                // SAFETY: no dispatch is in flight (each run waited for its fence).
                unsafe { old.destroy(&self.device) };
            }
            // Headroom keeps a slowly growing mirror from reallocating every dispatch.
            let size = bytes.max(4096).next_multiple_of(1 << 20);
            *slot = Some(Buffer::new(self, size, usage())?.into_cached());
        }
        let (heap, scratch) = (
            state.heap.as_ref().unwrap(),
            state.scratch.as_ref().unwrap(),
        );
        Ok(GuestComputeBuffers {
            heap_address: heap.address,
            heap_generation: heap.generation,
            scratch_address: scratch.address,
        })
    }

    /// Host writes into the heap, before the dispatch that reads them.
    pub fn guest_compute_write_heap(&self, ranges: &[(usize, &[u8])]) -> Result<(), String> {
        let state = self
            .lane
            .guest_compute
            .lock()
            .map_err(|_| "guest compute poisoned")?;
        let heap = state.heap.as_ref().ok_or("guest compute heap missing")?;
        heap.view(self).write_ranges(ranges)
    }

    /// Read heap (`heap`) or scratch bytes after a completed dispatch.
    pub fn guest_compute_read(
        &self,
        heap: bool,
        offset: usize,
        out: &mut [u8],
    ) -> Result<(), String> {
        let state = self
            .lane
            .guest_compute
            .lock()
            .map_err(|_| "guest compute poisoned")?;
        let buffer = if heap { &state.heap } else { &state.scratch };
        buffer
            .as_ref()
            .ok_or("guest compute buffer missing")?
            .view(self)
            .read(offset, out)
    }

    /// Zero the first `clear` scratch bytes, run `module` over `groups` workgroups and
    /// wait for completion. Module compilation failures are errors, never a skip.
    pub fn guest_compute_dispatch(
        &self,
        module: &Arc<[u32]>,
        push: &[u8; GUEST_COMPUTE_PUSH_BYTES],
        groups: [u32; 3],
        clear: usize,
    ) -> Result<(), String> {
        let limits = self.guest_compute_limits();
        if groups
            .iter()
            .zip(limits.max_groups)
            .any(|(&g, max)| g == 0 || g > max)
        {
            return Err("guest compute group count outside the device limits".into());
        }
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        let mut state = self
            .lane
            .guest_compute
            .lock()
            .map_err(|_| "guest compute poisoned")?;
        let pipeline = self.guest_compute_pipeline(&mut state, module)?;
        let layout = state.layout;
        let scratch = state
            .scratch
            .as_ref()
            .ok_or("guest compute scratch missing")?;
        if clear > scratch.size || clear % 4 != 0 {
            return Err("guest compute scratch clear extent".into());
        }
        let scratch = scratch.buffer;
        self.commands(|d, cmd| unsafe {
            if clear != 0 {
                d.cmd_fill_buffer(cmd, scratch, 0, clear as u64, 0);
            }
            let before = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::HOST,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &before,
                &[],
                &[],
            );
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, pipeline);
            d.cmd_push_constants(cmd, layout, vk::ShaderStageFlags::COMPUTE, 0, push);
            d.cmd_dispatch(cmd, groups[0], groups[1], groups[2]);
            let after = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &after,
                &[],
                &[],
            );
        })
    }

    fn guest_compute_pipeline(
        &self,
        state: &mut State,
        module: &Arc<[u32]>,
    ) -> Result<vk::Pipeline, String> {
        let d = &self.device;
        if let Some(at) = state
            .pipelines
            .iter()
            .position(|(words, ..)| words == module)
        {
            let entry = state.pipelines.remove(at);
            let pipeline = entry.2;
            state.pipelines.push(entry);
            return Ok(pipeline);
        }
        // SAFETY: handles are created and owned here; evicted pipelines have no queued
        // users because every dispatch completed before returning.
        unsafe {
            if state.layout == vk::PipelineLayout::null() {
                let ranges = [vk::PushConstantRange::default()
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
                    .offset(0)
                    .size(GUEST_COMPUTE_PUSH_BYTES as u32)];
                state.layout = d
                    .create_pipeline_layout(
                        &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&ranges),
                        None,
                    )
                    .map_err(err("guest compute layout"))?;
            }
            let shader = d
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(module), None)
                .map_err(err("guest compute module"))?;
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(shader)
                .name(c"main");
            let info = vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(state.layout);
            let pipeline =
                match d.create_compute_pipelines(vk::PipelineCache::null(), &[info], None) {
                    Ok(p) => p[0],
                    Err((partial, e)) => {
                        for p in partial {
                            d.destroy_pipeline(p, None);
                        }
                        d.destroy_shader_module(shader, None);
                        return Err(format!("guest compute pipeline: {e:?}"));
                    }
                };
            if state.pipelines.len() == MAX_PIPELINES {
                let (_, old_module, old) = state.pipelines.remove(0);
                d.destroy_pipeline(old, None);
                d.destroy_shader_module(old_module, None);
            }
            state.pipelines.push((module.clone(), shader, pipeline));
            Ok(pipeline)
        }
    }
}
