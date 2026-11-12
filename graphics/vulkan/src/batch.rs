// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Attachment work, recorded once per dependency interval. Imported publication
//! is predicated on every draw status being clear. On a shader refusal/fault,
//! replay only the completed prefix from retained LOAD/upload commands before
//! exposing any attachment bytes through the synchronous publication path.
use super::*;

// Only instantiated during profiling. The batch submission's fail-stop path
// exits without unwinding this owner if GPU completion is uncertain.
struct Timestamps {
    device: ash::Device,
    pool: vk::QueryPool,
}
impl Drop for Timestamps {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_query_pool(self.pool, None);
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct PhaseStats {
    pub queued_draws: u64,
    pub vertex_prepasses: u64,
    pub render_passes: u64,
    pub attachment_copies: u64,
    pub merged_draws: u64,
    pub batches: u64,
    pub buffer_allocs: u64,
    /// Successful Buffer::new time, overlapping the existing host phase clocks.
    pub buffer_alloc_us: u64,
    pub command_buffers: u64,
    pub fence_waits: u64,
    pub recovery_waits: u64,
    pub staged_bytes: u64,
    /// GPU heap zero-fill bytes, including valid-prefix replay.
    pub cleared_bytes: u64,
    pub staging_us: u64,
    pub record_us: u64,
    pub wait_us: u64,
    /// Host time inside vkQueueSubmit, separate from fence waiting.
    pub queue_submit_us: u64,
    /// CPU gap from a completed fence to the next queue submission in a submit.
    /// Our queue has no work in flight in these intervals; overlaps CPU phases.
    pub queue_idle_us: u64,
    /// Sum of pre-pass and raster timestamp intervals (opt-in OPGPU_GPU_TIMESTAMPS).
    pub gpu_draw_ns: u64,
    /// Complete GPU intervals including uploads, copies and readback.
    pub gpu_batch_ns: u64,
    pub readback_us: u64,
}
#[derive(Default)]
pub(super) struct Batch {
    pub enabled: bool,
    pub heap: Option<(vk::Buffer, u64, usize)>,
    pub commands: Vec<Command>,
    pub depth: Option<Objects>,
    pub owners: Vec<Objects>,
    pub framebuffers: preparation::Cache<
        preparation::FramebufferKey,
        (std::sync::Arc<preparation::RenderPass>, vk::Framebuffer),
        64,
    >,
    pub retired: Vec<CachedBuffer>,
    pub retired_targets: Vec<CachedTarget>,
    // Upload snapshots cancelled before execution or undone by prefix recovery.
    // The CPU mirror may already contain these bytes; force their next upload.
    invalid_uploads: Vec<(vk::Buffer, u64, usize)>,
    pub stats: PhaseStats,
    pub completed: Option<std::time::Instant>,
}
impl Batch {
    pub(super) fn references_buffer(&self, buffer: vk::Buffer) -> bool {
        self.commands.iter().any(|c| match c {
            Command::Upload { buffer: used, .. } | Command::Clear { buffer: used, .. } => {
                *used == buffer
            }
            // The status word and guest translation root share the draw heap.
            Command::Draw { status, .. } => status.0 == buffer,
            _ => false,
        })
    }
}
pub struct BatchResult {
    pub flags: Vec<u32>,
    pub first_bad: Option<usize>,
    pub depth: Option<Vec<u8>>,
    pub colour_gpu: Option<SurfaceResult>,
    pub depth_gpu: Option<SurfaceResult>,
    pub colour_published: bool,
    pub depth_published: bool,
}
struct Execution<'a> {
    flags: Vec<u32>,
    depth: Option<Vec<u8>>,
    colour_gpu: Option<Buffer<'a>>,
    depth_gpu: Option<Buffer<'a>>,
    native_colour: Option<guest_surface::NativeSnapshot>,
    native_depth: Option<guest_surface::NativeSnapshot>,
}
/// Immutable private launch data for one queued draw. Guest translation remains
/// rooted in the MAP mirror; only compiler-owned pointers are relocated here.
pub struct LaunchSnapshot {
    pub bytes: Vec<u8>,
    pub address: u64,
    /// (pointer word offset, target byte offset), both relative to bytes.
    pub fixups: Vec<(usize, usize)>,
}
impl LaunchSnapshot {
    fn relocate(&self, address: u64, push: &mut [u8; 96]) -> Result<Vec<u8>, String> {
        let mut bytes = self.bytes.clone();
        for &(at, target) in &self.fixups {
            if at.checked_add(8).is_none_or(|n| n > bytes.len()) || target >= bytes.len() {
                return Err("draw launch relocation extent".into());
            }
            bytes[at..at + 8].copy_from_slice(&(address + target as u64).to_le_bytes());
        }
        for at in [8, 16, 24, 40, 48, 80, 88] {
            let old = u64::from_le_bytes(push[at..at + 8].try_into().unwrap());
            if old == 0 && at == 48 {
                continue;
            }
            let offset = old
                .checked_sub(self.address)
                .filter(|n| *n < bytes.len() as u64)
                .ok_or("draw launch push outside snapshot")?;
            push[at..at + 8].copy_from_slice(&(address + offset).to_le_bytes());
        }
        Ok(bytes)
    }
}
pub(super) struct Prepared {
    pub blend_constants: [f32; 4],
    pub stencil_reference: [u32; 2],
    pub profile_key: u64,
    pub guest_key: u64,
    pub textures: Option<texture::Descriptors>,
    pub pipeline: vk::Pipeline,
    pub layout: vk::PipelineLayout,
    pub viewport: vk::Viewport,
    pub scissor: vk::Rect2D,
    pub push: [u8; 96],
    pub count: u32,
    pub instances: u32,
    pub vertex_prepass: Option<VertexPrepass>,
    pub launch: Option<LaunchSnapshot>,
}
pub(super) struct VertexPrepass {
    pub device: ash::Device,
    pub output: CachedBuffer,
    pub pipeline: vk::Pipeline,
    pub layout: vk::PipelineLayout,
    pub groups: u32,
}
impl Drop for VertexPrepass {
    fn drop(&mut self) {
        unsafe {
            std::mem::take(&mut self.output).release(&self.device);
        }
    }
}
impl Prepared {
    /// Runs outside the render pass. Its exports are private and complete before
    /// rasterization; all three coefficient reads use these identical bits.
    pub unsafe fn record_vertex_prepass(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        unsafe {
            self.record_vertex_prepass_push(d, cmd, &self.push);
        }
    }
    unsafe fn record_vertex_prepass_push(
        &self,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        push: &[u8; 96],
    ) {
        if let Some(p) = &self.vertex_prepass {
            unsafe {
                let before = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::MEMORY_WRITE | vk::AccessFlags::HOST_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::ALL_COMMANDS | vk::PipelineStageFlags::HOST,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::DependencyFlags::empty(),
                    &before,
                    &[],
                    &[],
                );
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, p.pipeline);
                d.cmd_push_constants(
                    cmd,
                    p.layout,
                    vk::ShaderStageFlags::VERTEX
                        | vk::ShaderStageFlags::FRAGMENT
                        | vk::ShaderStageFlags::COMPUTE,
                    0,
                    push,
                );
                d.cmd_dispatch(cmd, p.groups, 1, 1);
                let after = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::PipelineStageFlags::VERTEX_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &after,
                    &[],
                    &[],
                );
            }
        }
    }
    pub unsafe fn record(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        unsafe {
            self.record_push(d, cmd, &self.push);
        }
    }
    unsafe fn record_push(&self, d: &ash::Device, cmd: vk::CommandBuffer, push: &[u8; 96]) {
        unsafe {
            if let Some(textures) = &self.textures {
                textures.bind(d, cmd, self.layout);
            }
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
            d.cmd_set_viewport(cmd, 0, &[self.viewport]);
            d.cmd_set_scissor(cmd, 0, &[self.scissor]);
            d.cmd_set_blend_constants(cmd, &self.blend_constants);
            d.cmd_set_stencil_reference(
                cmd,
                vk::StencilFaceFlags::FRONT,
                self.stencil_reference[0],
            );
            d.cmd_set_stencil_reference(cmd, vk::StencilFaceFlags::BACK, self.stencil_reference[1]);
            d.cmd_set_depth_bias(cmd, 0.0, 0.0, 0.0);
            d.cmd_push_constants(
                cmd,
                self.layout,
                vk::ShaderStageFlags::VERTEX
                    | vk::ShaderStageFlags::FRAGMENT
                    | vk::ShaderStageFlags::COMPUTE,
                0,
                push,
            );
            d.cmd_draw(cmd, self.count, self.instances, 0, 0);
        }
    }
}
pub(super) enum Command {
    Clear {
        buffer: vk::Buffer,
        offset: u64,
        len: usize,
    },
    Upload {
        buffer: vk::Buffer,
        offset: u64,
        bytes: Vec<u8>,
    },
    Load {
        front: vk::Image,
        scratch: vk::Image,
        initialized: bool,
        clear: bool,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        tiling: Option<TransferPlan>,
    },
    DepthLoad {
        image: vk::Image,
        format: DepthFormat,
        pixels: Vec<u8>,
        tiling: Option<TransferPlan>,
        width: u32,
        height: u32,
    },
    Draw {
        prepared: Prepared,
        source: vk::Image,
        image: vk::Image,
        renderpass: vk::RenderPass,
        framebuffer: vk::Framebuffer,
        width: u32,
        height: u32,
        status: (vk::Buffer, u64),
        depth_image: Option<vk::Image>,
    },
}
impl Command {
    fn written_range(&self) -> Option<(vk::Buffer, u64, usize)> {
        match self {
            Self::Upload {
                buffer,
                offset,
                bytes,
            } => Some((*buffer, *offset, bytes.len())),
            Self::Clear {
                buffer,
                offset,
                len,
            } => Some((*buffer, *offset, *len)),
            _ => None,
        }
    }
}
// Include zero fills: cancelled or replayed writes must invalidate the CPU's
// residency bookkeeping regardless of whether staging held any payload.
fn upload_ranges(commands: &[Command]) -> impl Iterator<Item = (vk::Buffer, u64, usize)> + '_ {
    commands.iter().filter_map(Command::written_range)
}

// A mirror upload can be ignored only if an earlier retained write establishes
// exactly those bytes and no intervening write overlaps them. Private launch
// records ensure shaders cannot modify these mirror bytes. Legacy draws keep
// their old shared status word and therefore invalidate this knowledge.
fn redundant_writes(commands: &[Command]) -> Vec<bool> {
    let mut known: Vec<&Command> = Vec::new();
    commands
        .iter()
        .map(|c| {
            let Some((buffer, lo, len)) = c.written_range() else {
                if matches!(c, Command::Draw { prepared, .. } if prepared.launch.is_none()) {
                    known.clear();
                }
                return false;
            };
            let hi = lo + len as u64;
            let redundant = known.iter().any(|old| {
                let (b, a, n) = old.written_range().unwrap();
                if b != buffer || a > lo || a + (n as u64) < hi {
                    return false;
                }
                let prior = match old {
                    Command::Upload { bytes, .. } => {
                        Some(&bytes[(lo - a) as usize..(hi - a) as usize])
                    }
                    _ => None,
                };
                match (c, prior) {
                    (Command::Upload { bytes, .. }, Some(prior)) => bytes == prior,
                    (Command::Upload { bytes, .. }, None) => bytes.iter().all(|v| *v == 0),
                    (Command::Clear { .. }, Some(prior)) => prior.iter().all(|v| *v == 0),
                    _ => true,
                }
            });
            if !redundant {
                known.retain(|old| {
                    let (b, a, n) = old.written_range().unwrap();
                    b != buffer || a >= hi || a + n as u64 <= lo
                });
                known.push(c);
            }
            redundant
        })
        .collect()
}
fn compatible_draws(a: &Command, b: &Command) -> bool {
    match (a, b) {
        (
            Command::Draw {
                prepared: pa,
                source: sa,
                image: ia,
                width: wa,
                height: ha,
                depth_image: da,
                ..
            },
            Command::Draw {
                prepared: pb,
                source: sb,
                image: ib,
                width: wb,
                height: hb,
                depth_image: db,
                ..
            },
        ) => {
            pa.launch.is_some()
                && pb.launch.is_some()
                && wa == wb
                && ha == hb
                && da == db
                && sa == ib
                && ia == sb
        }
        _ => false,
    }
}
/// Only immutable preparation can move before a pass. A real heap change or
/// attachment LOAD remains an ordering boundary, including on prefix recovery.
fn render_groups(commands: &[Command], redundant: &[bool]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut adjacent = false;
    for (i, c) in commands.iter().enumerate() {
        if redundant[i] {
            continue;
        }
        if matches!(c, Command::Draw { .. }) {
            if adjacent && compatible_draws(&commands[*groups.last().unwrap().last().unwrap()], c) {
                groups.last_mut().unwrap().push(i);
            } else {
                groups.push(vec![i]);
            }
            adjacent = true;
        } else {
            adjacent = false;
        }
    }
    groups
}

// Only bytes first overwritten after a draw need an initial-value snapshot.
// Prefix uploads and fills restore everything they initialized before draw 0.
fn backup_ranges(commands: &[Command]) -> Vec<(vk::Buffer, u64, u64)> {
    let mut initialized: Vec<(vk::Buffer, u64, u64)> = Vec::new();
    let mut ranges = Vec::new();
    let mut drawn = false;
    for c in commands {
        if matches!(c, Command::Draw { .. }) {
            drawn = true;
        }
        let Some((buffer, offset, len)) = c.written_range() else {
            continue;
        };
        if len == 0 {
            continue;
        }
        let span = (buffer, offset, offset + len as u64);
        if !drawn {
            initialized.push(span);
            continue;
        }
        let mut uncovered = vec![(span.1, span.2)];
        for &(b, lo, hi) in &initialized {
            if b != buffer {
                continue;
            }
            uncovered = uncovered
                .into_iter()
                .flat_map(|(a, z)| {
                    let mut out = Vec::new();
                    if z <= lo || a >= hi {
                        out.push((a, z));
                    } else {
                        if a < lo {
                            out.push((a, lo));
                        }
                        if z > hi {
                            out.push((hi, z));
                        }
                    }
                    out
                })
                .collect();
        }
        ranges.extend(uncovered.into_iter().map(|(a, z)| (buffer, a, z)));
    }
    use ash::vk::Handle;
    ranges.sort_by_key(|(b, a, _)| (b.as_raw(), *a));
    let mut merged: Vec<(vk::Buffer, u64, u64)> = Vec::new();
    for (b, a, z) in ranges {
        if let Some(last) = merged.last_mut().filter(|s| s.0 == b && a <= s.2) {
            last.2 = last.2.max(z);
        } else {
            merged.push((b, a, z));
        }
    }
    merged
}
impl Vk {
    pub(super) unsafe fn retire_buffer(&self, heap: CachedBuffer) {
        let mut batch = self.batch.lock().expect("batch poisoned");
        if batch.references_buffer(heap.buffer) {
            // finish_batch holds these allocations through its submission fence
            // and any prefix replay. Cancellation releases unsubmitted users.
            batch.retired.push(heap);
        } else {
            batch.invalid_uploads.retain(|r| r.0 != heap.buffer);
            unsafe {
                heap.release(&self.device);
            }
        }
    }

    pub fn recorded_bytes(&self) -> usize {
        let mut textures = std::collections::HashSet::new();
        self.batch
            .lock()
            .expect("batch poisoned")
            .commands
            .iter()
            .map(|c| match c {
                Command::Upload { bytes, .. } => bytes.len(),
                Command::Clear { .. } => 0,
                Command::Load { pixels, .. } | Command::DepthLoad { pixels, .. } => pixels.len(),
                Command::Draw { prepared, .. } => {
                    prepared.launch.as_ref().map_or(0, |l| l.bytes.len())
                        + prepared
                            .vertex_prepass
                            .as_ref()
                            .map_or(0, |p| p.output.size)
                        + prepared
                            .textures
                            .as_ref()
                            .map_or(0, |d| d.pending_bytes(&mut textures))
                }
            })
            .sum()
    }

    pub fn discard_unfinished_draw(&self) -> bool {
        let mut batch = self.batch.lock().expect("batch poisoned");
        let keep = batch
            .commands
            .iter()
            .rposition(|c| matches!(c, Command::Draw { .. }))
            .map_or(0, |i| i + 1);
        let changed = batch.commands.len() != keep;
        let uninitialized_load = batch.commands[keep..].iter().any(|c| {
            matches!(
                c,
                Command::Load {
                    initialized: false,
                    ..
                }
            )
        });
        let removed: Vec<_> = upload_ranges(&batch.commands[keep..]).collect();
        batch.invalid_uploads.extend(removed);
        batch.commands.truncate(keep);
        if !batch
            .commands
            .iter()
            .any(|c| matches!(c, Command::DepthLoad { .. }))
        {
            batch.framebuffers.clear();
            batch.depth = None;
        }
        drop(batch);
        if uninitialized_load {
            if let Some(target) = self.target_cache.lock().unwrap().as_mut() {
                target.initialized = false;
            }
        }
        changed
    }

    pub fn take_invalidated_uploads(&self, heap: &Buffer<'_>) -> Vec<(usize, usize)> {
        let mut batch = self.batch.lock().expect("batch poisoned");
        let mut invalid = Vec::new();
        batch.invalid_uploads.retain(|&(buffer, offset, len)| {
            if buffer == heap.buffer {
                invalid.push((offset as usize, len));
                false
            } else {
                true
            }
        });
        invalid
    }

    pub fn deferred(&self) -> bool {
        self.batch.lock().expect("batch poisoned").enabled
    }
    pub fn set_deferred(&self, enabled: bool) {
        self.batch.lock().expect("batch poisoned").enabled = enabled;
    }
    pub fn phase_stats(&self) -> PhaseStats {
        let mut stats = self.batch.lock().expect("batch poisoned").stats;
        stats.buffer_allocs = self
            .buffer_allocs
            .load(std::sync::atomic::Ordering::Relaxed);
        stats.buffer_alloc_us = self
            .buffer_alloc_us
            .load(std::sync::atomic::Ordering::Relaxed);
        stats
    }
    pub fn discard_batch(&self) {
        let mut b = self.batch.lock().expect("batch poisoned");
        let invalid: Vec<_> = upload_ranges(&b.commands).collect();
        b.invalid_uploads.extend(invalid);
        b.commands.clear();
        b.framebuffers.clear();
        b.owners.clear();
        b.depth = None;
        for target in b.retired_targets.drain(..) {
            unsafe {
                target.destroy(&self.device);
            }
        }
        let retired = std::mem::take(&mut b.retired);
        for heap in retired {
            b.invalid_uploads.retain(|r| r.0 != heap.buffer);
            unsafe {
                heap.release(&self.device);
            }
        }
        drop(b);
        if let Some(target) = self.target_cache.lock().unwrap().as_mut() {
            target.initialized = false;
        }
    }

    /// Drain into one primary command buffer, including uploads, colour LOAD,
    /// draws, per-draw status capture and final readback, with one fence wait.
    /// On error, the extra wait replays only the good prefix. No speculative
    /// attachment result is ever published to the guest.
    pub fn finish_batch(&self, pixels: &mut [u8]) -> Result<BatchResult, String> {
        self.finish_batch_publishing(pixels, [None, None], None)
    }
    /// Destinations have already passed the runtime's publication MAP checks.
    /// GPU status predication permits publication in the draw command buffer;
    /// failures retain private outputs for the ordinary valid-prefix path.
    /// Held depth is already validated and publishes before the new LOADs.
    pub fn finish_batch_publishing(
        &self,
        pixels: &mut [u8],
        destinations: [Option<ImportedRange>; 2],
        held_depth: Option<(SurfaceResult, ImportedRange)>,
    ) -> Result<BatchResult, String> {
        self.finish_batch_mode(pixels, destinations, held_depth, false)
    }
    /// Complete and validate a prefix, retaining its native attachment versions.
    pub fn finish_batch_retaining(&self) -> Result<BatchResult, String> {
        self.finish_batch_mode(&mut [], [None, None], None, true)
    }
    fn finish_batch_mode(
        &self,
        pixels: &mut [u8],
        destinations: [Option<ImportedRange>; 2],
        held_depth: Option<(SurfaceResult, ImportedRange)>,
        retaining: bool,
    ) -> Result<BatchResult, String> {
        let plan_mark = self.preparation_profile.mark();
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        let (commands, enabled, _owners, _depth, retired, retired_targets) = {
            let mut batch = self.batch.lock().map_err(|_| "batch poisoned")?;
            batch.framebuffers.clear();
            let enabled = batch.enabled;
            batch.enabled = false;
            (
                std::mem::take(&mut batch.commands),
                enabled,
                std::mem::take(&mut batch.owners),
                batch.depth.take(),
                std::mem::take(&mut batch.retired),
                std::mem::take(&mut batch.retired_targets),
            )
        };
        let result = (|| {
            if commands.is_empty() {
                return Ok(BatchResult {
                    flags: vec![],
                    first_bad: None,
                    depth: None,
                    colour_gpu: None,
                    depth_gpu: None,
                    colour_published: false,
                    depth_published: false,
                });
            }
            if !commands.iter().any(|c| matches!(c, Command::Load { .. })) {
                return Err("batch missing retained target LOAD".into());
            }
            let ranges = backup_ranges(&commands);
            let size = ranges.iter().map(|(_, a, z)| z - a).sum::<u64>() as usize;
            let backup = Buffer::scratch_preparation(
                self,
                size.max(4),
                vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
            )?;
            // GPU LOAD snapshots are made once and reused unchanged by prefix
            // recovery. No imported destination is written by speculative draws.
            let mut snapshots: Vec<Option<Buffer<'_>>> = commands
                .iter()
                .map(|c| {
                    let plan = match c {
                        Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => {
                            tiling.as_ref()
                        }
                        _ => None,
                    };
                    plan.filter(|p| p.source.is_some() || retaining)
                        .map(|p| {
                            Buffer::scratch_preparation(
                                self,
                                p.tiled_bytes().next_multiple_of(4),
                                vk::BufferUsageFlags::TRANSFER_SRC
                                    | vk::BufferUsageFlags::TRANSFER_DST
                                    | vk::BufferUsageFlags::STORAGE_BUFFER
                                    | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                            )
                        })
                        .transpose()
                })
                .collect::<Result<_, _>>()?;
            let held_publication = held_depth
                .map(|(result, destination)| self.retained_publication(result, destination, false))
                .transpose()?;
            self.preparation_profile
                .finish(plan_mark, PrepPhase::BatchPlan, 0);
            let mut executed = self.execute_batch(
                &commands,
                None,
                pixels,
                &backup,
                &ranges,
                &snapshots,
                destinations,
                held_publication.as_ref(),
                retaining,
            )?;
            let flags = executed.flags.clone();
            let first_bad = flags.iter().position(|v| *v != 0);
            if let Some(bad) = first_bad {
                let end = commands
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| matches!(c, Command::Draw { .. }))
                    .nth(bad)
                    .unwrap()
                    .0;
                // Recovery includes uploads before the rejected draw. Anything
                // after it is undone, although the CPU mirror already advanced.
                let invalid: Vec<_> = upload_ranges(&commands[end..]).collect();
                self.batch.lock().unwrap().invalid_uploads.extend(invalid);
                self.batch.lock().unwrap().stats.recovery_waits += 1;
                executed = self.execute_batch(
                    &commands,
                    Some(bad),
                    pixels,
                    &backup,
                    &ranges,
                    &snapshots,
                    [None, None],
                    None,
                    retaining,
                )?;
                let source = commands
                    .iter()
                    .filter_map(|c| match c {
                        Command::Draw { source, .. } => Some(*source),
                        _ => None,
                    })
                    .nth(bad)
                    .unwrap();
                let mut target = self
                    .target_cache
                    .lock()
                    .map_err(|_| "target cache poisoned")?;
                let t = target.as_mut().ok_or("batch target missing")?;
                if t.front.image != source {
                    std::mem::swap(&mut t.front, &mut t.scratch);
                }
            }
            self.batch.lock().unwrap().stats.batches += 1;
            let mut colour_gpu = None;
            let mut depth_gpu = None;
            let mut published = [false; 2];
            for (i, c) in commands.iter().enumerate() {
                let output = match c {
                    Command::Load { .. } => executed.colour_gpu.as_mut(),
                    Command::DepthLoad { .. } => executed.depth_gpu.as_mut(),
                    _ => None,
                };
                let native = match c {
                    Command::Load { .. } => executed.native_colour.take(),
                    Command::DepthLoad { .. } => executed.native_depth.take(),
                    _ => None,
                };
                if let Some(native) = native {
                    let token = self.retain_native_surface(
                        snapshots[i].as_mut().ok_or("native baseline missing")?,
                        native.image,
                        native.plan,
                        native.format,
                    );
                    if matches!(c, Command::Load { .. }) {
                        colour_gpu = Some(token)
                    } else {
                        depth_gpu = Some(token)
                    }
                }
                if let (Some(output), Some(baseline)) = (output, snapshots[i].as_mut()) {
                    let plane = usize::from(matches!(c, Command::DepthLoad { .. }));
                    if first_bad.is_none() && destinations[plane].is_some() {
                        published[plane] = true;
                        self.imports.lock().unwrap().stats.published_bytes +=
                            destinations[plane].unwrap().len() as u64;
                        continue;
                    }
                    let token = self.retain_surface(baseline, output);
                    if matches!(c, Command::Load { .. }) {
                        colour_gpu = Some(token);
                    } else {
                        depth_gpu = Some(token);
                    }
                }
            }
            if let Some((result, destination)) = held_depth {
                self.complete_surface_publication(result, destination);
            }
            Ok(BatchResult {
                flags,
                first_bad,
                depth: executed.depth,
                colour_gpu,
                depth_gpu,
                colour_published: published[0],
                depth_published: published[1],
            })
        })();
        self.batch.lock().map_err(|_| "batch poisoned")?.enabled = enabled;
        if result.is_err() {
            // Admission has already advanced the CPU mirror. A known failure
            // before completion must not make cancelled uploads look resident
            // on the next submit (unconfirmed GPU completion fail-stops).
            self.batch
                .lock()
                .unwrap()
                .invalid_uploads
                .extend(upload_ranges(&commands));
            if let Some(target) = self.target_cache.lock().unwrap().as_mut() {
                target.initialized = false;
            }
        }
        let release_mark = self.preparation_profile.mark();
        // Drop recorded draw owners only after both speculative and prefix
        // submissions completed. Snapshots have moved to GuestSurfaces or died.
        drop(commands);
        drop(_owners);
        drop(_depth);
        for target in retired_targets {
            unsafe {
                target.destroy(&self.device);
            }
        }
        for heap in retired {
            self.batch
                .lock()
                .unwrap()
                .invalid_uploads
                .retain(|r| r.0 != heap.buffer);
            unsafe {
                heap.release(&self.device);
            }
        }
        self.collect_published_surfaces();
        self.preparation_profile
            .finish(release_mark, PrepPhase::BatchRelease, 0);
        result
    }
    fn execute_batch<'a>(
        &'a self,
        commands: &[Command],
        prefix: Option<usize>,
        pixels: &mut [u8],
        backup: &Buffer<'_>,
        ranges: &[(vk::Buffer, u64, u64)],
        snapshots: &[Option<Buffer<'_>>],
        destinations: [Option<ImportedRange>; 2],
        held_publication: Option<&guest_surface::Publication<'_>>,
        retaining: bool,
    ) -> Result<Execution<'a>, String> {
        let stage_started = std::time::Instant::now();
        let end = prefix
            .and_then(|n| {
                commands
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| matches!(c, Command::Draw { .. }))
                    .nth(n)
                    .map(|(i, _)| i)
            })
            .unwrap_or(commands.len());
        let commands = &commands[..end];
        let count = commands
            .iter()
            .filter(|c| matches!(c, Command::Draw { .. }))
            .count();
        let redundant = redundant_writes(commands);
        let groups = render_groups(commands, &redundant);
        let mut group_at = vec![None; commands.len()];
        for (g, draws) in groups.iter().enumerate() {
            group_at[draws[0]] = Some(g);
        }
        // Disjoint status, indices, SGPRs and feedback for each draw. No
        // transfer is needed between draws sharing a render pass.
        let launch_size: usize = commands
            .iter()
            .filter_map(|c| match c {
                Command::Draw { prepared, .. } => prepared
                    .launch
                    .as_ref()
                    .map(|l| l.bytes.len().next_multiple_of(8)),
                _ => None,
            })
            .sum();
        {
            let mut batch = self.batch.lock().unwrap();
            batch.stats.render_passes += groups.len() as u64;
            batch.stats.merged_draws += (count - groups.len()) as u64;
            batch.stats.attachment_copies += groups
                .iter()
                .filter(|g| {
                    let Command::Draw { source, .. } = &commands[g[0]] else {
                        unreachable!()
                    };
                    let Command::Draw { image, .. } = &commands[*g.last().unwrap()] else {
                        unreachable!()
                    };
                    source != image
                })
                .count() as u64;
        }
        self.batch.lock().unwrap().stats.vertex_prepasses += commands.iter()
            .filter(|c| matches!(c, Command::Draw { prepared, .. } if prepared.vertex_prepass.is_some())).count() as u64;
        let mut size = 0usize;
        for c in commands {
            match c {
                Command::Clear { offset, len, .. } => {
                    if !offset.is_multiple_of(4) || !len.is_multiple_of(4) {
                        return Err("unaligned batch clear".into());
                    }
                }
                Command::Upload { bytes, offset, .. } => {
                    if !offset.is_multiple_of(4) || !bytes.len().is_multiple_of(4) {
                        return Err("unaligned batch upload".into());
                    }
                    size = size.next_multiple_of(4) + bytes.len();
                }
                Command::Load { pixels, .. } | Command::DepthLoad { pixels, .. } => {
                    size = size.next_multiple_of(4) + pixels.len()
                }
                _ => (),
            }
        }
        let compute_usage =
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        // Append launch records to the existing host-visible staging buffer.
        // Payload copies only read its prefix; shaders update disjoint status
        // words in the suffix. This needs no second allocation or mapping.
        let launch_start = size.next_multiple_of(8);
        let mut staging = Buffer::scratch(
            self,
            (launch_start + launch_size).max(8),
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST | compute_usage,
        )?;
        let mut pushes = vec![[0; 96]; commands.len()];
        let mut launch_bytes = Vec::with_capacity(launch_size);
        for (i, c) in commands.iter().enumerate() {
            if let Command::Draw { prepared, .. } = c {
                pushes[i] = prepared.push;
                if let Some(launch) = &prepared.launch {
                    let bytes = launch.relocate(
                        staging.address + launch_start as u64 + launch_bytes.len() as u64,
                        &mut pushes[i],
                    )?;
                    launch_bytes.extend_from_slice(&bytes);
                    launch_bytes.resize(launch_bytes.len().next_multiple_of(8), 0);
                }
            }
        }
        let mut offsets = Vec::with_capacity(commands.len());
        let mut at = 0usize;
        let mut uploads = Vec::new();
        for c in commands {
            at = at.next_multiple_of(4);
            offsets.push(at);
            let bytes = match c {
                Command::Upload { bytes, .. } => bytes.as_slice(),
                Command::Load { pixels, .. } | Command::DepthLoad { pixels, .. } => {
                    pixels.as_slice()
                }
                _ => continue,
            };
            uploads.push((at, bytes));
            at += bytes.len();
        }
        uploads.push((launch_start, &launch_bytes));
        staging.write_ranges(&uploads)?;
        self.batch.lock().unwrap().stats.staged_bytes += (launch_start + launch_size) as u64;
        self.batch.lock().unwrap().stats.cleared_bytes += commands
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                if redundant[i] {
                    return None;
                }
                if let Command::Clear { len, .. } = c {
                    Some(*len as u64)
                } else {
                    None
                }
            })
            .sum::<u64>();
        let mut status = Buffer::scratch(
            self,
            (count * 4).max(4),
            vk::BufferUsageFlags::TRANSFER_DST | compute_usage,
        )?;
        let imported_colour = commands.iter().find_map(|c| {
            if let Command::Load {
                tiling: Some(p), ..
            } = c
            {
                p.source.map(|_| p.tiled_bytes())
            } else {
                None
            }
        });
        let mut readback = Buffer::scratch(
            self,
            imported_colour
                .filter(|_| !retaining)
                .unwrap_or(pixels.len())
                .max(4)
                .next_multiple_of(4),
            vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC | compute_usage,
        )?;
        let depth = commands.iter().find_map(|c| {
            if let Command::DepthLoad {
                image,
                width,
                height,
                format,
                ..
            } = c
            {
                Some((*image, *width, *height, *format))
            } else {
                None
            }
        });
        let depth_format = depth.map(|(_, _, _, f)| f);
        let mut depth_readback = depth
            .filter(|_| !retaining)
            .map(|(_, w, h, format)| {
                Buffer::scratch(
                    self,
                    w as usize * h as usize * format.bytes(),
                    vk::BufferUsageFlags::TRANSFER_DST,
                )
            })
            .transpose()?;
        let mut load_linear = Vec::with_capacity(commands.len());
        let mut load_dispatch = Vec::with_capacity(commands.len());
        let mut logical_inputs = Vec::with_capacity(commands.len());
        let mut load_clears = Vec::with_capacity(commands.len());
        let mut colour_output = None;
        let mut depth_output = None;
        for (i, c) in commands.iter().enumerate() {
            let plan = match c {
                Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => tiling.as_ref(),
                _ => None,
            };
            if let Some(plan) = plan {
                let native = plan
                    .source
                    .map(|s| self.native_image(s))
                    .transpose()?
                    .flatten();
                let clear = native
                    .as_ref()
                    .map_or(plan.depth_clear, |(_, p, _)| p.depth_clear);
                let linear = native
                    .is_none()
                    .then(|| {
                        Buffer::scratch(
                            self,
                            plan.linear_bytes().next_multiple_of(4),
                            compute_usage
                                | vk::BufferUsageFlags::TRANSFER_SRC
                                | vk::BufferUsageFlags::TRANSFER_DST,
                        )
                    })
                    .transpose()?;
                // Fast-clear is logical input, distinct from the immutable raw
                // baseline used for CPU-wins publication and prefix recovery.
                let logical = clear
                    .filter(|_| native.is_none() || !retaining)
                    .map(|_| {
                        Buffer::scratch(
                            self,
                            plan.tiled_bytes().next_multiple_of(4),
                            compute_usage
                                | vk::BufferUsageFlags::TRANSFER_SRC
                                | vk::BufferUsageFlags::TRANSFER_DST,
                        )
                    })
                    .transpose()?;
                let dispatch = linear
                    .as_ref()
                    .map(|linear| {
                        self.surface_dispatch(
                            plan,
                            0,
                            logical
                                .as_ref()
                                .or(snapshots[i].as_ref())
                                .map_or(staging.address() + offsets[i] as u64, |b| b.address()),
                            linear.address(),
                            0,
                        )
                    })
                    .transpose()?;
                if matches!(c, Command::Load { .. }) {
                    colour_output = Some((i, plan));
                } else {
                    depth_output = Some((i, plan));
                }
                load_linear.push(linear);
                load_dispatch.push(dispatch);
                logical_inputs.push(logical);
                load_clears.push(clear);
            } else {
                load_linear.push(None);
                load_dispatch.push(None);
                logical_inputs.push(None);
                load_clears.push(None);
            }
        }
        let colour_linear = colour_output
            .filter(|_| !retaining)
            .map(|(_, p)| {
                Buffer::scratch(
                    self,
                    p.linear_bytes().next_multiple_of(4),
                    compute_usage | vk::BufferUsageFlags::TRANSFER_DST,
                )
            })
            .transpose()?;
        let colour_tile = colour_output
            .filter(|_| !retaining)
            .map(|(_, p)| {
                self.surface_dispatch(
                    p,
                    1,
                    colour_linear.as_ref().unwrap().address(),
                    readback.address(),
                    0,
                )
            })
            .transpose()?;
        let depth_linear = depth_output
            .filter(|_| !retaining)
            .map(|(_, p)| {
                Buffer::scratch(
                    self,
                    p.linear_bytes().next_multiple_of(4),
                    compute_usage | vk::BufferUsageFlags::TRANSFER_DST,
                )
            })
            .transpose()?;
        // The host-visible output contains guest-layout bytes, including padding.
        if let Some((_, p)) = depth_output.filter(|_| !retaining) {
            depth_readback = Some(Buffer::scratch(
                self,
                p.tiled_bytes().next_multiple_of(4),
                compute_usage
                    | vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::TRANSFER_SRC,
            )?);
        }
        let depth_tile = depth_output
            .filter(|_| !retaining)
            .map(|(_, p)| {
                self.surface_dispatch(
                    p,
                    1,
                    depth_linear.as_ref().unwrap().address(),
                    depth_readback.as_ref().unwrap().address(),
                    0,
                )
            })
            .transpose()?;
        let native = |plan: &TransferPlan,
                      format: Option<DepthFormat>|
         -> Result<guest_surface::NativeSnapshot, String> {
            let image = self.image_objects(
                plan.width,
                plan.height,
                format.map_or(vk::Format::B8G8R8A8_UNORM, |f| f.vk()),
                format.map_or(vk::ImageAspectFlags::COLOR, |f| f.aspect()),
                format.map_or(vk::ImageUsageFlags::COLOR_ATTACHMENT, |_| {
                    vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                }),
            )?;
            let mut plan = plan.clone();
            // Native reuse changes the cropped image only. Keep the original
            // full-allocation clear state through every retained generation.
            if let Some((_, source, _)) = plan
                .source
                .map(|s| self.native_image(s))
                .transpose()?
                .flatten()
            {
                plan.depth_clear = source.depth_clear;
            }
            plan.source = None;
            Ok(guest_surface::NativeSnapshot {
                image,
                plan,
                format,
            })
        };
        let native_colour = colour_output
            .filter(|_| retaining)
            .map(|(_, p)| native(p, None))
            .transpose()?;
        let native_depth = depth_output
            .filter(|_| retaining)
            .map(|(_, p)| native(p, depth_format))
            .transpose()?;
        let native_sources: Vec<_> = commands
            .iter()
            .map(|c| match c {
                Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => tiling
                    .as_ref()
                    .and_then(|p| p.source)
                    .map(|s| self.native_image(s))
                    .transpose()
                    .map(Option::flatten),
                _ => Ok(None),
            })
            .collect::<Result<_, _>>()?;
        for (c, source) in commands.iter().zip(&native_sources) {
            if let Some((_, plan, format)) = source {
                let compatible = match c {
                    Command::Load { width, height, .. } => {
                        format.is_none() && (*width, *height) == (plan.width, plan.height)
                    }
                    Command::DepthLoad {
                        width,
                        height,
                        format: f,
                        ..
                    } => *format == Some(*f) && (*width, *height) == (plan.width, plan.height),
                    _ => false,
                };
                if !compatible {
                    return Err("native LOAD view mismatch".into());
                }
            }
        }
        // Preserve depth-before-colour publication, including overlapping guest
        // ranges. Both dispatches gate every store on the complete status array.
        let publications = [
            (
                depth_output,
                depth_readback.as_ref(),
                destinations[1],
                false,
            ),
            (colour_output, Some(&readback), destinations[0], true),
        ]
        .into_iter()
        .map(
            |(output, buffer, destination, colour)| match (output, buffer, destination) {
                (Some((i, plan)), Some(buffer), Some(destination)) if plan.source.is_some() => {
                    if destination.len() != plan.tiled_bytes() {
                        return Err("batch publication extent".into());
                    }
                    Ok(Some(
                        self.surface_publication(
                            snapshots[i]
                                .as_ref()
                                .ok_or("publication baseline")?
                                .address(),
                            buffer.address(),
                            destination,
                            colour,
                            status.address(),
                            count as u32,
                        )?,
                    ))
                }
                (_, _, Some(_)) => Err("batch publication missing imported output".into()),
                _ => Ok(None),
            },
        )
        .collect::<Result<Vec<_>, String>>()?;
        self.batch.lock().unwrap().stats.staging_us += stage_started.elapsed().as_micros() as u64;
        let requested = std::env::var_os("OPGPU_GPU_TIMESTAMPS").is_some();
        if requested && self.timestamp_bits == 0 {
            return Err("GPU timestamps unavailable on graphics queue".into());
        }
        let timed = count != 0 && requested;
        let timing = if timed {
            Some(Timestamps {
                device: self.device.clone(),
                pool: unsafe {
                    self.device.create_query_pool(
                        &vk::QueryPoolCreateInfo::default()
                            .query_type(vk::QueryType::TIMESTAMP)
                            .query_count((count * 4 + 2) as u32),
                        None,
                    )
                }
                .map_err(err("draw timestamps"))?,
            })
        } else {
            None
        };
        let queries = timing.as_ref().map_or(vk::QueryPool::null(), |t| t.pool);
        let mut surface_timer = if timed {
            Some(self.surface_timer((commands.len() * 4 + count * 32 + 8) as u32)?)
        } else {
            None
        };
        let sources: Vec<_> = commands
            .iter()
            .map(|c| {
                let p = match c {
                    Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => {
                        tiling.as_ref()
                    }
                    _ => None,
                };
                p.and_then(|p| p.source)
                    .map(|source| self.surface_source_len(source))
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        let source_copies: Vec<_> = commands
            .iter()
            .map(|command| {
                let source = match command {
                    Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => {
                        tiling.as_ref().and_then(|p| p.source)
                    }
                    _ => None,
                };
                source
                    .map(|source| {
                        let mut groups: std::collections::BTreeMap<
                            vk::Buffer,
                            Vec<vk::BufferCopy>,
                        > = std::collections::BTreeMap::new();
                        for (buffer, region) in self.surface_copies(source)? {
                            groups.entry(buffer).or_default().push(region);
                        }
                        Ok::<_, String>(groups.into_iter().collect::<Vec<_>>())
                    })
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        if prefix.is_none() {
            self.imports.lock().unwrap().stats.attachment_bytes +=
                sources.iter().flatten().map(|s| *s as u64).sum::<u64>();
        }
        self.commands(|d, cmd| unsafe {
            if let Some(t) = &surface_timer {
                t.reset(d, cmd);
            }
            if timed {
                d.cmd_reset_query_pool(cmd, queries, 0, (count * 4 + 2) as u32);
                d.cmd_write_timestamp(
                    cmd,
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    queries,
                    (count * 4) as u32,
                );
            }
            // This depth belongs to the preceding, already validated interval.
            // Publish before the new LOAD snapshots and shader reads, even if
            // this interval later fails. Recovery must not publish it twice.
            if let Some(publication) = held_publication {
                publication.record(d, cmd);
            }
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE | vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::TRANSFER_READ
                        | vk::AccessFlags::TRANSFER_WRITE
                        | vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::SHADER_WRITE,
                )];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::HOST | vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            let barrier = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE | vk::AccessFlags::MEMORY_READ)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &barrier,
                &[],
                &[],
            );
            let mut saved = 0;
            for &(buffer, lo, hi) in ranges {
                let region = vk::BufferCopy {
                    src_offset: if prefix.is_some() { saved } else { lo },
                    dst_offset: if prefix.is_some() { lo } else { saved },
                    size: hi - lo,
                };
                if prefix.is_some() {
                    d.cmd_copy_buffer(cmd, backup.buffer, buffer, &[region]);
                } else {
                    d.cmd_copy_buffer(cmd, buffer, backup.buffer, &[region]);
                }
                saved += hi - lo;
            }
            let barrier = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &barrier,
                &[],
                &[],
            );
            let mut seen_textures = std::collections::HashSet::new();
            let mut draw = 0;
            let mut final_image = vk::Image::null();
            let mut extent = (0, 0);
            for (i, c) in commands.iter().enumerate() {
                if redundant[i] {
                    continue;
                }
                match c {
                    Command::Upload { buffer, offset, .. }
                    | Command::Clear { buffer, offset, .. } => {
                        let len = c.written_range().unwrap().2;
                        if len == 0 {
                            continue;
                        }
                        let barrier = [vk::MemoryBarrier::default()
                            .src_access_mask(
                                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                            )
                            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)];
                        d.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::DependencyFlags::empty(),
                            &barrier,
                            &[],
                            &[],
                        );
                        if matches!(c, Command::Clear { .. }) {
                            d.cmd_fill_buffer(cmd, *buffer, *offset, len as u64, 0);
                        } else {
                            d.cmd_copy_buffer(
                                cmd,
                                staging.buffer,
                                *buffer,
                                &[vk::BufferCopy {
                                    src_offset: offsets[i] as u64,
                                    dst_offset: *offset,
                                    size: len as u64,
                                }],
                            );
                        }
                        let barrier = [vk::MemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                            .dst_access_mask(
                                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                            )];
                        d.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::DependencyFlags::empty(),
                            &barrier,
                            &[],
                            &[],
                        );
                    }
                    Command::Load {
                        front,
                        scratch,
                        initialized,
                        clear,
                        width,
                        height,
                        ..
                    } => {
                        image_barrier(
                            d,
                            cmd,
                            *front,
                            if *initialized {
                                vk::ImageLayout::GENERAL
                            } else {
                                vk::ImageLayout::UNDEFINED
                            },
                            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                            vk::AccessFlags::TRANSFER_WRITE,
                        );
                        if !initialized {
                            image_barrier(
                                d,
                                cmd,
                                *scratch,
                                vk::ImageLayout::UNDEFINED,
                                vk::AccessFlags::empty(),
                                vk::AccessFlags::MEMORY_WRITE,
                            );
                        }
                        if *clear {
                            let range = [vk::ImageSubresourceRange::default()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .level_count(1)
                                .layer_count(1)];
                            d.cmd_clear_color_image(
                                cmd,
                                *front,
                                vk::ImageLayout::GENERAL,
                                &vk::ClearColorValue { uint32: [0; 4] },
                                &range,
                            );
                            final_image = *front;
                            extent = (*width, *height);
                            continue;
                        }
                        if prefix.is_none() {
                            if source_copies[i].is_none() {
                                if let Some(snapshot) = &snapshots[i] {
                                    d.cmd_copy_buffer(
                                        cmd,
                                        staging.buffer,
                                        snapshot.buffer,
                                        &[vk::BufferCopy {
                                            src_offset: offsets[i] as u64,
                                            dst_offset: 0,
                                            size: snapshot.size as u64,
                                        }],
                                    );
                                    let barrier = [vk::MemoryBarrier::default()
                                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                        .dst_access_mask(
                                            vk::AccessFlags::SHADER_READ
                                                | vk::AccessFlags::TRANSFER_READ,
                                        )];
                                    d.cmd_pipeline_barrier(
                                        cmd,
                                        vk::PipelineStageFlags::TRANSFER,
                                        vk::PipelineStageFlags::COMPUTE_SHADER
                                            | vk::PipelineStageFlags::TRANSFER,
                                        vk::DependencyFlags::empty(),
                                        &barrier,
                                        &[],
                                        &[],
                                    );
                                }
                            }
                            if let (Some(copies), Some(snapshot)) =
                                (source_copies[i].as_ref(), snapshots[i].as_ref())
                            {
                                for (source, regions) in copies {
                                    d.cmd_copy_buffer(cmd, *source, snapshot.buffer, regions);
                                }
                                let b = [vk::MemoryBarrier::default()
                                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                    .dst_access_mask(
                                        vk::AccessFlags::SHADER_READ
                                            | vk::AccessFlags::TRANSFER_READ,
                                    )];
                                d.cmd_pipeline_barrier(
                                    cmd,
                                    vk::PipelineStageFlags::TRANSFER,
                                    vk::PipelineStageFlags::COMPUTE_SHADER
                                        | vk::PipelineStageFlags::TRANSFER,
                                    vk::DependencyFlags::empty(),
                                    &b,
                                    &[],
                                    &[],
                                );
                            }
                        }
                        if let Some((source, _, _)) = &native_sources[i] {
                            copy_native_image(
                                d,
                                cmd,
                                *source,
                                *front,
                                vk::ImageAspectFlags::COLOR,
                                *width,
                                *height,
                                false,
                            );
                            final_image = *front;
                            extent = (*width, *height);
                            continue;
                        }
                        let mut region = copy_region(*width, *height);
                        let source = if let Some(dispatch) = &load_dispatch[i] {
                            dispatch.record_timed(d, cmd, surface_timer.as_mut());
                            region[0].buffer_offset = 0;
                            load_linear[i].as_ref().unwrap().buffer
                        } else {
                            region[0].buffer_offset = offsets[i] as u64;
                            staging.buffer
                        };
                        d.cmd_copy_buffer_to_image(
                            cmd,
                            source,
                            *front,
                            vk::ImageLayout::GENERAL,
                            &region,
                        );
                        final_image = *front;
                        extent = (*width, *height);
                    }
                    Command::DepthLoad {
                        image,
                        format,
                        width,
                        height,
                        ..
                    } => {
                        image_barrier_aspect(
                            d,
                            cmd,
                            *image,
                            format.aspect(),
                            vk::ImageLayout::UNDEFINED,
                            vk::AccessFlags::empty(),
                            vk::AccessFlags::TRANSFER_WRITE,
                        );
                        if prefix.is_none() {
                            if source_copies[i].is_none() {
                                if let Some(snapshot) = &snapshots[i] {
                                    d.cmd_copy_buffer(
                                        cmd,
                                        staging.buffer,
                                        snapshot.buffer,
                                        &[vk::BufferCopy {
                                            src_offset: offsets[i] as u64,
                                            dst_offset: 0,
                                            size: snapshot.size as u64,
                                        }],
                                    );
                                    let barrier = [vk::MemoryBarrier::default()
                                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                        .dst_access_mask(
                                            vk::AccessFlags::SHADER_READ
                                                | vk::AccessFlags::TRANSFER_READ,
                                        )];
                                    d.cmd_pipeline_barrier(
                                        cmd,
                                        vk::PipelineStageFlags::TRANSFER,
                                        vk::PipelineStageFlags::COMPUTE_SHADER
                                            | vk::PipelineStageFlags::TRANSFER,
                                        vk::DependencyFlags::empty(),
                                        &barrier,
                                        &[],
                                        &[],
                                    );
                                }
                            }
                            if let (Some(copies), Some(snapshot)) =
                                (source_copies[i].as_ref(), snapshots[i].as_ref())
                            {
                                for (source, regions) in copies {
                                    d.cmd_copy_buffer(cmd, *source, snapshot.buffer, regions);
                                }
                                let b = [vk::MemoryBarrier::default()
                                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                    .dst_access_mask(
                                        vk::AccessFlags::SHADER_READ
                                            | vk::AccessFlags::TRANSFER_READ,
                                    )];
                                d.cmd_pipeline_barrier(
                                    cmd,
                                    vk::PipelineStageFlags::TRANSFER,
                                    vk::PipelineStageFlags::COMPUTE_SHADER
                                        | vk::PipelineStageFlags::TRANSFER,
                                    vk::DependencyFlags::empty(),
                                    &b,
                                    &[],
                                    &[],
                                );
                            }
                        }
                        // Rebuild logical input on both initial execution and
                        // prefix replay; never expand the raw publication snapshot.
                        if let Some(logical) = &logical_inputs[i] {
                            let plan = depth_output.unwrap().1;
                            let snapshot = snapshots[i].as_ref();
                            d.cmd_copy_buffer(
                                cmd,
                                snapshot.map_or(staging.buffer, |b| b.buffer),
                                logical.buffer,
                                &[vk::BufferCopy {
                                    src_offset: if snapshot.is_some() {
                                        0
                                    } else {
                                        offsets[i] as u64
                                    },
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
                            d.cmd_fill_buffer(
                                cmd,
                                logical.buffer,
                                0,
                                plan.layout.size_bytes(1),
                                load_clears[i].unwrap(),
                            );
                            let barrier = [vk::MemoryBarrier::default()
                                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                .dst_access_mask(
                                    vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_READ,
                                )];
                            d.cmd_pipeline_barrier(
                                cmd,
                                vk::PipelineStageFlags::TRANSFER,
                                vk::PipelineStageFlags::COMPUTE_SHADER
                                    | vk::PipelineStageFlags::TRANSFER,
                                vk::DependencyFlags::empty(),
                                &barrier,
                                &[],
                                &[],
                            );
                        }
                        if let Some((source, _, _)) = &native_sources[i] {
                            copy_native_image(
                                d,
                                cmd,
                                *source,
                                *image,
                                format.aspect(),
                                *width,
                                *height,
                                false,
                            );
                            continue;
                        }
                        let regions = format.regions(
                            *width,
                            *height,
                            if load_dispatch[i].is_some() {
                                0
                            } else {
                                offsets[i] as u64
                            },
                        );
                        let source = if let Some(dispatch) = &load_dispatch[i] {
                            dispatch.record_timed(d, cmd, surface_timer.as_mut());
                            load_linear[i].as_ref().unwrap().buffer
                        } else {
                            staging.buffer
                        };
                        d.cmd_copy_buffer_to_image(
                            cmd,
                            source,
                            *image,
                            vk::ImageLayout::GENERAL,
                            &regions,
                        );
                    }
                    Command::Draw { .. } => {
                        let Some(g) = group_at[i] else {
                            continue;
                        };
                        let indices = &groups[g];
                        let Command::Draw { source, .. } = &commands[indices[0]] else {
                            unreachable!()
                        };
                        // Admission still uses front/scratch handles. Choose the
                        // final draw's destination so commit and recovery retain
                        // exactly their existing meaning; even groups draw in place.
                        let Command::Draw {
                            image,
                            renderpass,
                            framebuffer,
                            width,
                            height,
                            depth_image,
                            ..
                        } = &commands[*indices.last().unwrap()]
                        else {
                            unreachable!()
                        };
                        for &index in indices {
                            let Command::Draw { prepared, .. } = &commands[index] else {
                                unreachable!()
                            };
                            if let Some(textures) = &prepared.textures {
                                textures.uploads_timed(
                                    d,
                                    cmd,
                                    &mut seen_textures,
                                    surface_timer.as_mut(),
                                );
                            }
                        }
                        if source != image {
                            image_barrier(
                                d,
                                cmd,
                                *source,
                                vk::ImageLayout::GENERAL,
                                vk::AccessFlags::MEMORY_WRITE,
                                vk::AccessFlags::TRANSFER_READ,
                            );
                            image_barrier(
                                d,
                                cmd,
                                *image,
                                vk::ImageLayout::GENERAL,
                                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                                vk::AccessFlags::TRANSFER_WRITE,
                            );
                            let sub = vk::ImageSubresourceLayers::default()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .layer_count(1);
                            d.cmd_copy_image(
                                cmd,
                                *source,
                                vk::ImageLayout::GENERAL,
                                *image,
                                vk::ImageLayout::GENERAL,
                                &[vk::ImageCopy::default()
                                    .src_subresource(sub)
                                    .dst_subresource(sub)
                                    .extent(vk::Extent3D {
                                        width: *width,
                                        height: *height,
                                        depth: 1,
                                    })],
                            );
                        }
                        image_barrier(
                            d,
                            cmd,
                            *image,
                            vk::ImageLayout::GENERAL,
                            vk::AccessFlags::MEMORY_WRITE,
                            vk::AccessFlags::COLOR_ATTACHMENT_READ
                                | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                        );
                        if let Some(depth) = depth_image {
                            image_barrier_aspect(
                                d,
                                cmd,
                                *depth,
                                depth_format
                                    .map_or(vk::ImageAspectFlags::DEPTH, |f: DepthFormat| {
                                        f.aspect()
                                    }),
                                vk::ImageLayout::GENERAL,
                                vk::AccessFlags::MEMORY_WRITE,
                                vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ
                                    | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                            );
                        }
                        // Texture snapshots and guest reads are immutable until
                        // publication. All producers may run before this pass.
                        for (n, &index) in indices.iter().enumerate() {
                            let Command::Draw { prepared, .. } = &commands[index] else {
                                unreachable!()
                            };
                            if timed {
                                d.cmd_write_timestamp(
                                    cmd,
                                    vk::PipelineStageFlags::TOP_OF_PIPE,
                                    queries,
                                    ((draw + n) * 4) as u32,
                                );
                            }
                            prepared.record_vertex_prepass_push(d, cmd, &pushes[index]);
                            if timed {
                                d.cmd_write_timestamp(
                                    cmd,
                                    if prepared.vertex_prepass.is_some() {
                                        vk::PipelineStageFlags::BOTTOM_OF_PIPE
                                    } else {
                                        vk::PipelineStageFlags::TOP_OF_PIPE
                                    },
                                    queries,
                                    ((draw + n) * 4 + 1) as u32,
                                );
                            }
                        }
                        let area = vk::Rect2D {
                            offset: vk::Offset2D::default(),
                            extent: vk::Extent2D {
                                width: *width,
                                height: *height,
                            },
                        };
                        if timed {
                            d.cmd_write_timestamp(
                                cmd,
                                vk::PipelineStageFlags::TOP_OF_PIPE,
                                queries,
                                (draw * 4 + 2) as u32,
                            );
                        }
                        d.cmd_begin_render_pass(
                            cmd,
                            &vk::RenderPassBeginInfo::default()
                                .render_pass(*renderpass)
                                .framebuffer(*framebuffer)
                                .render_area(area),
                            vk::SubpassContents::INLINE,
                        );
                        for (n, &index) in indices.iter().enumerate() {
                            let Command::Draw { prepared, .. } = &commands[index] else {
                                unreachable!()
                            };
                            if timed && n != 0 {
                                d.cmd_write_timestamp(
                                    cmd,
                                    vk::PipelineStageFlags::TOP_OF_PIPE,
                                    queries,
                                    ((draw + n) * 4 + 2) as u32,
                                );
                            }
                            prepared.record_push(d, cmd, &pushes[index]);
                            if timed && n + 1 != indices.len() {
                                d.cmd_write_timestamp(
                                    cmd,
                                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                                    queries,
                                    ((draw + n) * 4 + 3) as u32,
                                );
                            }
                        }
                        d.cmd_end_render_pass(cmd);
                        if timed {
                            d.cmd_write_timestamp(
                                cmd,
                                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                                queries,
                                ((draw + indices.len() - 1) * 4 + 3) as u32,
                            );
                        }
                        let barrier = [vk::MemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
                        d.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::DependencyFlags::empty(),
                            &barrier,
                            &[],
                            &[],
                        );
                        // Separate status words survive until the end of the
                        // pass. No per-draw status copy or reset splits the encoder.
                        let mut copies = Vec::new();
                        for (n, &index) in indices.iter().enumerate() {
                            let Command::Draw {
                                prepared,
                                status: (heap, offset),
                                ..
                            } = &commands[index]
                            else {
                                unreachable!()
                            };
                            let private = prepared.launch.is_some();
                            let region = vk::BufferCopy {
                                src_offset: if private {
                                    // Status need not be the first word for public backend callers.
                                    u64::from_le_bytes(pushes[index][8..16].try_into().unwrap())
                                        - staging.address
                                } else {
                                    *offset
                                },
                                dst_offset: ((draw + n) * 4) as u64,
                                size: 4,
                            };
                            if private {
                                copies.push(region);
                            } else {
                                d.cmd_copy_buffer(cmd, *heap, status.buffer, &[region]);
                            }
                        }
                        if !copies.is_empty() {
                            d.cmd_copy_buffer(cmd, staging.buffer, status.buffer, &copies);
                        }
                        draw += indices.len();
                        final_image = *image;
                        extent = (*width, *height);
                    }
                }
            }
            if let Some(native) = &native_colour {
                copy_native_image(
                    d,
                    cmd,
                    final_image,
                    native.image.image,
                    vk::ImageAspectFlags::COLOR,
                    extent.0,
                    extent.1,
                    true,
                );
            }
            if let (Some(native), Some((image, w, h, format))) = (&native_depth, depth) {
                copy_native_image(
                    d,
                    cmd,
                    image,
                    native.image.image,
                    format.aspect(),
                    w,
                    h,
                    true,
                );
            }
            if !retaining && (!pixels.is_empty() || imported_colour.is_some()) {
                image_barrier(
                    d,
                    cmd,
                    final_image,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                d.cmd_copy_image_to_buffer(
                    cmd,
                    final_image,
                    vk::ImageLayout::GENERAL,
                    colour_linear.as_ref().map_or(readback.buffer, |b| b.buffer),
                    &copy_region(extent.0, extent.1),
                );
            }
            if let (Some((image, w, h, format)), Some(readback)) = (depth, depth_readback.as_ref())
            {
                image_barrier_aspect(
                    d,
                    cmd,
                    image,
                    format.aspect(),
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                d.cmd_copy_image_to_buffer(
                    cmd,
                    image,
                    vk::ImageLayout::GENERAL,
                    depth_linear.as_ref().map_or(readback.buffer, |b| b.buffer),
                    &format.regions(w, h, 0),
                );
            }
            for ((output, dispatch), buffer) in [
                (colour_output, colour_tile.as_ref(), Some(&readback)),
                (depth_output, depth_tile.as_ref(), depth_readback.as_ref()),
            ]
            .into_iter()
            .map(|(a, b, c)| ((a, b), c))
            {
                if let (Some((i, plan)), Some(dispatch), Some(buffer)) = (output, dispatch, buffer)
                {
                    d.cmd_copy_buffer(
                        cmd,
                        logical_inputs[i]
                            .as_ref()
                            .or(snapshots[i].as_ref())
                            .map_or(staging.buffer, |b| b.buffer),
                        buffer.buffer,
                        &[vk::BufferCopy {
                            src_offset: if logical_inputs[i].is_some() || snapshots[i].is_some() {
                                0
                            } else {
                                offsets[i] as u64
                            },
                            dst_offset: 0,
                            size: (plan.tiled_bytes() - plan.htile_bytes).next_multiple_of(4)
                                as u64,
                        }],
                    );
                    if plan.htile_bytes != 0 {
                        // Private output only: faults cannot expose speculative
                        // expansion. CPU publication follows recovered statuses.
                        d.cmd_fill_buffer(
                            cmd,
                            buffer.buffer,
                            (plan.tiled_bytes() - plan.htile_bytes) as u64,
                            plan.htile_bytes as u64,
                            0xfffc_000f,
                        );
                    }
                    let b = [vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(
                            vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE,
                        )];
                    d.cmd_pipeline_barrier(
                        cmd,
                        vk::PipelineStageFlags::TRANSFER,
                        vk::PipelineStageFlags::COMPUTE_SHADER,
                        vk::DependencyFlags::empty(),
                        &b,
                        &[],
                        &[],
                    );
                    dispatch.record_timed(d, cmd, surface_timer.as_mut());
                }
            }
            for publication in publications.iter().flatten() {
                publication.record(d, cmd);
            }
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            if timed {
                d.cmd_write_timestamp(
                    cmd,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    queries,
                    (count * 4 + 1) as u32,
                );
            }
        })?;
        if let Some(t) = surface_timer {
            t.finish()?;
        }
        if timed {
            let executed = prefix.unwrap_or(count).min(count);
            let mut ticks = vec![0u64; executed * 4 + 2];
            if !ticks.is_empty() {
                unsafe {
                    self.device.get_query_pool_results(
                        queries,
                        0,
                        &mut ticks,
                        vk::QueryResultFlags::TYPE_64,
                    )
                }
                .map_err(err("draw timestamp results"))?;
                let mask = u64::MAX >> (64 - self.timestamp_bits);
                let mut total = 0;
                for (draw, pair) in ticks[..executed * 4].chunks_exact(4).enumerate() {
                    let prepass_ns = ((pair[1].wrapping_sub(pair[0]) & mask) as f64
                        * self.limits.timestamp_period as f64)
                        as u64;
                    let raster_ns = ((pair[3].wrapping_sub(pair[2]) & mask) as f64
                        * self.limits.timestamp_period as f64)
                        as u64;
                    let ns = prepass_ns + raster_ns;
                    total += ns;
                    let Command::Draw {
                        prepared,
                        width,
                        height,
                        ..
                    } = commands
                        .iter()
                        .filter(|c| matches!(c, Command::Draw { .. }))
                        .nth(draw)
                        .unwrap()
                    else {
                        unreachable!()
                    };
                    eprintln!("opgpu: phase=gpu_draw batch={} draw={draw} pipeline={:?} profile_key={:016x} guest_key={:016x} vertices={} instances={} extent={}x{} recovery={} gpu_ns={ns} prepass_ns={prepass_ns} raster_ns={raster_ns}",
                        self.phase_stats().batches, prepared.pipeline, prepared.profile_key, prepared.guest_key, prepared.count, prepared.instances, width, height, prefix.is_some());
                }
                let batch_ns = ((ticks[executed * 4 + 1].wrapping_sub(ticks[executed * 4]) & mask)
                    as f64
                    * self.limits.timestamp_period as f64) as u64;
                eprintln!("opgpu: phase=gpu_batch batch={} recovery={} draws={executed} gpu_ns={batch_ns}",self.phase_stats().batches,prefix.is_some());
                let mut batch = self.batch.lock().unwrap();
                batch.stats.gpu_draw_ns += total;
                batch.stats.gpu_batch_ns += batch_ns;
            }
        }
        for c in commands {
            if let Command::Draw { prepared, .. } = c {
                if let Some(textures) = &prepared.textures {
                    textures.completed();
                }
            }
        }
        let read_started = std::time::Instant::now();
        if !retaining && imported_colour.is_none() {
            readback.read(0, pixels)?;
        }
        let mut bytes = vec![0; count * 4];
        status.read(0, &mut bytes)?;
        let imported_depth = depth_output.is_some_and(|(_, p)| p.source.is_some());
        let depth_pixels =
            if let Some((_, w, h, format)) = depth.filter(|_| !imported_depth && !retaining) {
                let mut p = vec![
                    0;
                    depth_output
                        .map_or(w as usize * h as usize * format.bytes(), |(_, p)| p
                            .tiled_bytes())
                ];
                depth_readback.as_mut().unwrap().read(0, &mut p)?;
                Some(p)
            } else {
                None
            };
        self.batch.lock().unwrap().stats.readback_us += read_started.elapsed().as_micros() as u64;
        Ok(Execution {
            flags: bytes
                .chunks_exact(4)
                .map(|v| u32::from_le_bytes(v.try_into().unwrap()))
                .collect(),
            depth: depth_pixels,
            colour_gpu: imported_colour.filter(|_| !retaining).map(|_| readback),
            depth_gpu: if imported_depth && !retaining {
                depth_readback
            } else {
                None
            },
            native_colour,
            native_depth,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;
    #[test]
    fn fast_clear_detiles_logical_input_and_replays_from_the_raw_snapshot() {
        use crate::lifetime_tests::{events, Event};
        let gpu = crate::lifetime_tests::gpu();
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 5,
                element_bytes: 4,
                pitch: 64,
                height: 64,
            },
        )
        .unwrap();
        let mut plan = TransferPlan::depth_planes(layout, None, 16, 16).unwrap();
        let clear = 0.75f32.to_bits();
        plan.depth_clear = Some(clear);
        plan.htile_bytes = 16384;
        let zbytes = layout.size_bytes(1) as usize;
        let mut raw = 0.25f32.to_le_bytes().repeat(zbytes / 4);
        raw.extend(vec![0; plan.htile_bytes]);
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST;
        let mut snapshots = vec![None, Some(Buffer::scratch(&gpu, raw.len(), usage).unwrap())];
        let backup = Buffer::scratch(&gpu, 4, usage).unwrap();
        let commands = vec![
            Command::Load {
                front: vk::Image::from_raw(10),
                scratch: vk::Image::from_raw(11),
                initialized: true,
                clear: false,
                width: 16,
                height: 16,
                pixels: vec![17; 16 * 16 * 4],
                tiling: None,
            },
            Command::DepthLoad {
                image: vk::Image::from_raw(12),
                format: DepthFormat::D32,
                pixels: raw.clone(),
                tiling: Some(plan),
                width: 16,
                height: 16,
            },
        ];
        for (count, prefix) in [None, Some(0)].into_iter().enumerate() {
            let executed = gpu
                .execute_batch(
                    &commands,
                    prefix,
                    &mut [0; 16 * 16 * 4],
                    &backup,
                    &[],
                    &snapshots,
                    [None, None],
                    None,
                    false,
                )
                .unwrap();
            assert_eq!(
                events()
                    .iter()
                    .filter(|e| **e == Event::Object("surface_source", clear as u64))
                    .count(),
                count + 1,
                "real detile dispatch must read logical Z, also on prefix replay"
            );
            let output = executed.depth.unwrap();
            assert_eq!(&output[..zbytes], 0.75f32.to_le_bytes().repeat(zbytes / 4));
            assert_eq!(&output[zbytes..], 0xfffc_000fu32.to_le_bytes().repeat(4096));
            let mut baseline = vec![0; raw.len()];
            snapshots[1]
                .as_mut()
                .unwrap()
                .read(0, &mut baseline)
                .unwrap();
            assert_eq!(
                baseline, raw,
                "publication/recovery baseline must stay physical"
            );
        }
        drop((snapshots, backup));
        gpu.destroy_resource_pools();
    }
    fn draw() -> Command {
        Command::Draw {
            prepared: Prepared {
                blend_constants: [0.; 4],
                stencil_reference: [0; 2],
                profile_key: 0,
                guest_key: 0,
                textures: None,
                pipeline: vk::Pipeline::null(),
                layout: vk::PipelineLayout::null(),
                viewport: vk::Viewport::default(),
                scissor: vk::Rect2D::default(),
                push: [0; 96],
                count: 3,
                instances: 1,
                vertex_prepass: None,
                launch: None,
            },
            source: vk::Image::null(),
            image: vk::Image::null(),
            renderpass: vk::RenderPass::null(),
            framebuffer: vk::Framebuffer::null(),
            width: 1,
            height: 1,
            status: (vk::Buffer::null(), 0),
            depth_image: None,
        }
    }
    fn private_draw(reverse: bool, depth: bool) -> Command {
        let mut c = draw();
        if let Command::Draw {
            prepared,
            source,
            image,
            depth_image,
            ..
        } = &mut c
        {
            prepared.launch = Some(LaunchSnapshot {
                bytes: vec![0; 160],
                address: 1024,
                fixups: vec![],
            });
            *source = vk::Image::from_raw(if reverse { 2 } else { 1 });
            *image = vk::Image::from_raw(if reverse { 1 } else { 2 });
            *depth_image = depth.then(|| vk::Image::from_raw(3));
        }
        c
    }
    #[test]
    fn pass_groups_keep_heap_changes_depth_and_legacy_boundaries() {
        let commands = vec![
            clear(0, 16384),
            private_draw(false, false),
            clear(0, 16384),
            private_draw(true, false),
            // A subset upload of identical zero bytes is safe too.
            upload(64, 16, 0),
            private_draw(false, false),
            // A real guest/mirror change must finish the pass first.
            upload(64, 16, 7),
            private_draw(true, false),
            private_draw(false, true),
            private_draw(true, true),
            draw(),
            clear(0, 16384),
            private_draw(false, false),
        ];
        let redundant = redundant_writes(&commands);
        assert!(redundant[2] && redundant[4]);
        assert!(!redundant[6] && !redundant[11]);
        assert_eq!(
            render_groups(&commands, &redundant),
            vec![vec![1, 3, 5], vec![7], vec![8, 9], vec![10], vec![12]]
        );
        // Prefix recovery replans against its own final committed image. The
        // speculative group's choice of destination must not survive truncation.
        assert_eq!(
            render_groups(&commands[..4], &redundant[..4]),
            vec![vec![1, 3]]
        );
        assert_eq!(
            render_groups(&commands[..3], &redundant[..3]),
            vec![vec![1]]
        );
        let uncommitted = vec![private_draw(false, false), private_draw(false, false)];
        assert_eq!(
            render_groups(&uncommitted, &[false; 2]),
            vec![vec![0], vec![1]]
        );
    }
    #[test]
    fn redundant_uploads_require_exact_bytes_and_no_overlapping_write() {
        let commands = vec![
            upload(0, 32, 9),
            upload(8, 8, 9),
            upload(16, 8, 3),
            upload(8, 8, 9),
            clear(64, 32),
            upload(72, 8, 0),
            upload(72, 8, 1),
            clear(64, 32),
        ];
        assert_eq!(
            redundant_writes(&commands),
            vec![false, true, false, false, false, true, false, false]
        );
    }
    #[test]
    fn launch_relocation_only_changes_private_pointers() {
        let launch = LaunchSnapshot {
            bytes: vec![0; 160],
            address: 1024,
            fixups: vec![(144, 152)],
        };
        let mut push = [0; 96];
        for at in [8, 16, 24, 40, 48, 80, 88] {
            push[at..at + 8].copy_from_slice(&(1024u64 + at as u64).to_le_bytes());
        }
        for at in [0, 56, 64, 72] {
            push[at..at + 8].copy_from_slice(&777u64.to_le_bytes());
        }
        let relocated = launch.relocate(8192, &mut push).unwrap();
        for at in [8, 16, 24, 40, 48, 80, 88] {
            assert_eq!(
                u64::from_le_bytes(push[at..at + 8].try_into().unwrap()),
                8192 + at as u64
            );
        }
        for at in [0, 56, 64, 72] {
            assert_eq!(&push[at..at + 8], &777u64.to_le_bytes());
        }
        assert_eq!(&relocated[144..152], &8344u64.to_le_bytes());
        assert!(launch.bytes.iter().all(|v| *v == 0));
        push[8..16].copy_from_slice(&999u64.to_le_bytes());
        assert!(launch.relocate(8192, &mut push).is_err());
        let malformed = LaunchSnapshot {
            bytes: vec![0; 16],
            address: 1024,
            fixups: vec![(12, 0)],
        };
        assert!(malformed.relocate(8192, &mut push).is_err());
    }
    fn upload(offset: u64, len: usize, value: u8) -> Command {
        Command::Upload {
            buffer: vk::Buffer::from_raw(1),
            offset,
            bytes: vec![value; len],
        }
    }
    fn clear(offset: u64, len: usize) -> Command {
        Command::Clear {
            buffer: vk::Buffer::from_raw(1),
            offset,
            len,
        }
    }
    fn apply_writes(bytes: &mut [u8], commands: &[Command]) {
        for c in commands {
            match c {
                Command::Upload {
                    offset,
                    bytes: data,
                    ..
                } => bytes[*offset as usize..*offset as usize + data.len()].copy_from_slice(data),
                Command::Clear { offset, len, .. } => {
                    bytes[*offset as usize..*offset as usize + len].fill(0)
                }
                _ => {}
            }
        }
    }
    #[test]
    fn cancelled_and_undone_uploads_invalidate_only_their_ranges() {
        let commands = vec![
            upload(0, 1024, 1),
            draw(),
            upload(2048, 16, 2),
            draw(),
            upload(4096, 16, 3),
            draw(),
        ];
        // Prefix recovery for draw 1 executes its preceding upload, but undoes
        // later uploads. Do not force another full initial mirror upload.
        let end = commands
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c, Command::Draw { .. }))
            .nth(1)
            .unwrap()
            .0;
        assert_eq!(
            upload_ranges(&commands[end..]).collect::<Vec<_>>(),
            [(vk::Buffer::from_raw(1), 4096, 16)]
        );
        // Byte oracle: after recovery, the CPU has the final input image but
        // the GPU has only the recovered prefix (including pre-rejection
        // uploads). Applying precisely the invalid ranges must reconcile them.
        let apply = |bytes: &mut [u8], commands: &[Command]| {
            for c in commands {
                if let Command::Upload {
                    offset,
                    bytes: data,
                    ..
                } = c
                {
                    bytes[*offset as usize..*offset as usize + data.len()].copy_from_slice(data);
                }
            }
        };
        let mut canonical = vec![0; 5000];
        apply(&mut canonical, &commands);
        let mut recovered = vec![0; 5000];
        apply(&mut recovered, &commands[..end]);
        assert_ne!(recovered, canonical);
        for (_, off, len) in upload_ranges(&commands[end..]) {
            let off = off as usize;
            recovered[off..off + len].copy_from_slice(&canonical[off..off + len]);
        }
        assert_eq!(recovered, canonical);
        // Admission failure after preparation cancels only the unfinished tail.
        let tail = vec![upload(8192, 16, 4), upload(16384, 4, 0)];
        assert_eq!(
            upload_ranges(&tail).collect::<Vec<_>>(),
            [
                (vk::Buffer::from_raw(1), 8192, 16),
                (vk::Buffer::from_raw(1), 16384, 4)
            ]
        );
    }

    #[test]
    fn rollback_restores_original_inputs_even_when_later_draws_overwrite_shared_ranges() {
        let commands = vec![
            upload(0, 8, 1),
            draw(),
            upload(16, 0, 0), // Empty stage records never become zero-size GPU copies.
            upload(4, 8, 2),
            upload(20, 8, 3),
            draw(),
            upload(24, 8, 4),
            draw(),
        ];
        let ranges = backup_ranges(&commands);
        assert_eq!(
            ranges,
            [
                (vk::Buffer::from_raw(1), 8, 12),
                (vk::Buffer::from_raw(1), 20, 32)
            ]
        );
        let initial = vec![7; 64];
        let apply = |bytes: &mut Vec<u8>, limit: usize| {
            let mut n = 0;
            for c in &commands {
                match c {
                    Command::Draw { .. } => {
                        if n == limit {
                            break;
                        }
                        n += 1;
                    }
                    Command::Upload {
                        offset,
                        bytes: data,
                        ..
                    } => {
                        bytes[*offset as usize..*offset as usize + data.len()].copy_from_slice(data)
                    }
                    _ => (),
                }
            }
        };
        for prefix in 0..3 {
            let mut expected = initial.clone();
            apply(&mut expected, prefix);
            let mut actual = initial.clone();
            apply(&mut actual, usize::MAX);
            for &(_, lo, hi) in &ranges {
                actual[lo as usize..hi as usize]
                    .copy_from_slice(&initial[lo as usize..hi as usize]);
            }
            apply(&mut actual, prefix);
            assert_eq!(actual, expected, "prefix={prefix}");
        }
    }
    #[test]
    fn zero_fills_preserve_prefix_replay_and_cancelled_write_invalidation() {
        let commands = vec![
            clear(0, 8),
            upload(4, 4, 1),
            draw(),
            clear(4, 12),
            upload(20, 8, 2),
            draw(),
            upload(0, 4, 3),
            clear(24, 12),
            draw(),
        ];
        let ranges = backup_ranges(&commands);
        assert_eq!(
            ranges,
            [
                (vk::Buffer::from_raw(1), 8, 16),
                (vk::Buffer::from_raw(1), 20, 36)
            ]
        );
        let initial = vec![0xa5; 64];
        for prefix in 0..3 {
            let end = commands
                .iter()
                .enumerate()
                .filter(|(_, c)| matches!(c, Command::Draw { .. }))
                .nth(prefix)
                .unwrap()
                .0;
            let mut expected = initial.clone();
            apply_writes(&mut expected, &commands[..end]);
            let mut recovered = initial.clone();
            apply_writes(&mut recovered, &commands);
            for &(_, lo, hi) in &ranges {
                recovered[lo as usize..hi as usize]
                    .copy_from_slice(&initial[lo as usize..hi as usize]);
            }
            apply_writes(&mut recovered, &commands[..end]);
            assert_eq!(recovered, expected, "prefix={prefix}");
            // Reconcile the CPU's final canonical bytes after cancelling the
            // suffix. A cancelled fill invalidates residency just like a copy.
            let mut canonical = initial.clone();
            apply_writes(&mut canonical, &commands);
            for (_, offset, len) in upload_ranges(&commands[end..]) {
                let at = offset as usize;
                recovered[at..at + len].copy_from_slice(&canonical[at..at + len]);
            }
            assert_eq!(recovered, canonical, "invalidation prefix={prefix}");
        }
        let tail = [clear(4096, 16384), upload(32, 4, 7)];
        assert_eq!(
            upload_ranges(&tail).collect::<Vec<_>>(),
            [
                (vk::Buffer::from_raw(1), 4096, 16384),
                (vk::Buffer::from_raw(1), 32, 4)
            ]
        );
    }
}

// All versions use GENERAL. Native sources remain immutable through recovery.
unsafe fn copy_native_image(
    d: &ash::Device,
    cmd: vk::CommandBuffer,
    source: vk::Image,
    destination: vk::Image,
    aspects: vk::ImageAspectFlags,
    width: u32,
    height: u32,
    uninitialized: bool,
) {
    unsafe {
        image_barrier_aspect(
            d,
            cmd,
            source,
            aspects,
            vk::ImageLayout::GENERAL,
            vk::AccessFlags::MEMORY_WRITE,
            vk::AccessFlags::TRANSFER_READ,
        );
        image_barrier_aspect(
            d,
            cmd,
            destination,
            aspects,
            if uninitialized {
                vk::ImageLayout::UNDEFINED
            } else {
                vk::ImageLayout::GENERAL
            },
            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
            vk::AccessFlags::TRANSFER_WRITE,
        );
        let regions: Vec<_> = [
            vk::ImageAspectFlags::COLOR,
            vk::ImageAspectFlags::DEPTH,
            vk::ImageAspectFlags::STENCIL,
        ]
        .into_iter()
        .filter(|a| aspects.contains(*a))
        .map(|aspect| {
            let sub = vk::ImageSubresourceLayers::default()
                .aspect_mask(aspect)
                .layer_count(1);
            vk::ImageCopy::default()
                .src_subresource(sub)
                .dst_subresource(sub)
                .extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                })
        })
        .collect();
        d.cmd_copy_image(
            cmd,
            source,
            vk::ImageLayout::GENERAL,
            destination,
            vk::ImageLayout::GENERAL,
            &regions,
        );
        image_barrier_aspect(
            d,
            cmd,
            destination,
            aspects,
            vk::ImageLayout::GENERAL,
            vk::AccessFlags::TRANSFER_WRITE,
            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
        );
    }
}
