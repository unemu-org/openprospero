// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Private colour work, recorded once per dependency interval. No guest stores
//! occur here. On a shader refusal/fault, replay only the completed prefix from
//! its retained LOAD/upload commands before exposing any attachment bytes.
use super::*;

#[derive(Clone, Copy, Default, Debug)]
pub struct PhaseStats {
    pub queued_draws: u64,
    pub batches: u64,
    pub command_buffers: u64,
    pub fence_waits: u64,
    pub recovery_waits: u64,
    pub staged_bytes: u64,
    pub staging_us: u64,
    pub record_us: u64,
    pub wait_us: u64,
    pub readback_us: u64,
}
#[derive(Default)]
pub(super) struct Batch {
    pub enabled: bool,
    pub heap: Option<(vk::Buffer, u64, usize)>,
    pub commands: Vec<Command>,
    pub depth: Option<Objects>,
    pub owners: Vec<Objects>,
    pub retired: Vec<CachedBuffer>,
    pub retired_targets: Vec<CachedTarget>,
    // Upload snapshots cancelled before execution or undone by prefix recovery.
    // The CPU mirror may already contain these bytes; force their next upload.
    invalid_uploads: Vec<(vk::Buffer, u64, usize)>,
    pub stats: PhaseStats,
}
pub struct BatchResult {
    pub flags: Vec<u32>,
    pub first_bad: Option<usize>,
    pub depth: Option<Vec<u8>>,
}
pub(super) struct Prepared {
    pub textures: Option<texture::Descriptors>,
    pub pipeline: vk::Pipeline,
    pub layout: vk::PipelineLayout,
    pub viewport: vk::Viewport,
    pub scissor: vk::Rect2D,
    pub push: [u8; 96],
    pub count: u32,
    pub instances: u32,
}
impl Prepared {
    pub unsafe fn record(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        unsafe {
            if let Some(textures) = &self.textures {
                textures.bind(d, cmd, self.layout);
            }
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
            d.cmd_set_viewport(cmd, 0, &[self.viewport]);
            d.cmd_set_scissor(cmd, 0, &[self.scissor]);
            d.cmd_set_blend_constants(cmd, &[0.0; 4]);
            d.cmd_set_stencil_reference(cmd, vk::StencilFaceFlags::FRONT_AND_BACK, 0);
            d.cmd_set_depth_bias(cmd, 0.0, 0.0, 0.0);
            d.cmd_push_constants(
                cmd,
                self.layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                &self.push,
            );
            d.cmd_draw(cmd, self.count, self.instances, 0, 0);
        }
    }
}
pub(super) enum Command {
    Upload {
        buffer: vk::Buffer,
        offset: u64,
        bytes: Vec<u8>,
    },
    Load {
        front: vk::Image,
        scratch: vk::Image,
        initialized: bool,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
    DepthLoad {
        image: vk::Image,
        pixels: Vec<u8>,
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
fn upload_ranges(commands: &[Command]) -> impl Iterator<Item = (vk::Buffer, u64, usize)> + '_ {
    commands.iter().filter_map(|c| match c {
        Command::Upload {
            buffer,
            offset,
            bytes,
        } => Some((*buffer, *offset, bytes.len())),
        _ => None,
    })
}

// Only bytes first overwritten after a draw need an initial-value snapshot.
// Prefix uploads themselves restore everything they initialized before draw 0.
fn backup_ranges(commands: &[Command]) -> Vec<(vk::Buffer, u64, u64)> {
    let mut initialized: Vec<(vk::Buffer, u64, u64)> = Vec::new();
    let mut ranges = Vec::new();
    let mut drawn = false;
    for c in commands {
        match c {
            Command::Draw { .. } => drawn = true,
            Command::Upload {
                buffer,
                offset,
                bytes,
            } => {
                if bytes.is_empty() {
                    continue;
                }
                let span = (*buffer, *offset, *offset + bytes.len() as u64);
                if !drawn {
                    initialized.push(span);
                    continue;
                }
                let mut uncovered = vec![(span.1, span.2)];
                for &(b, lo, hi) in &initialized {
                    if b != *buffer {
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
                ranges.extend(uncovered.into_iter().map(|(a, z)| (*buffer, a, z)));
            }
            _ => (),
        }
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
    pub(super) unsafe fn retire_heap(&self, heap: CachedBuffer) {
        let mut batch = self.batch.lock().expect("batch poisoned");
        if batch.commands.iter().any(|c| match c {
            Command::Upload { buffer, .. } => *buffer == heap.buffer,
            Command::Draw { status, .. } => status.0 == heap.buffer,
            _ => false,
        }) {
            batch.retired.push(heap);
        } else {
            unsafe {
                heap.destroy(&self.device);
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
                Command::Load { pixels, .. } | Command::DepthLoad { pixels, .. } => pixels.len(),
                Command::Draw { prepared, .. } => prepared
                    .textures
                    .as_ref()
                    .map_or(0, |d| d.pending_bytes(&mut textures)),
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
        self.batch
            .lock()
            .expect("batch poisoned")
            .invalid_uploads
            .drain(..)
            .filter(|(buffer, _, _)| *buffer == heap.buffer)
            .map(|(_, offset, len)| (offset as usize, len))
            .collect()
    }

    pub fn deferred(&self) -> bool {
        self.batch.lock().expect("batch poisoned").enabled
    }
    pub fn set_deferred(&self, enabled: bool) {
        self.batch.lock().expect("batch poisoned").enabled = enabled;
    }
    pub fn phase_stats(&self) -> PhaseStats {
        self.batch.lock().expect("batch poisoned").stats
    }
    pub fn discard_batch(&self) {
        let mut b = self.batch.lock().expect("batch poisoned");
        let invalid: Vec<_> = upload_ranges(&b.commands).collect();
        b.invalid_uploads.extend(invalid);
        b.commands.clear();
        b.owners.clear();
        b.depth = None;
        for target in b.retired_targets.drain(..) {
            unsafe {
                target.destroy(&self.device);
            }
        }
        for heap in b.retired.drain(..) {
            unsafe {
                heap.destroy(&self.device);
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
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        let (commands, enabled, _owners, _depth, retired, retired_targets) = {
            let mut batch = self.batch.lock().map_err(|_| "batch poisoned")?;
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
                });
            }
            if !commands.iter().any(|c| matches!(c, Command::Load { .. })) {
                return Err("batch missing retained target LOAD".into());
            }
            let ranges = backup_ranges(&commands);
            let size = ranges.iter().map(|(_, a, z)| z - a).sum::<u64>() as usize;
            let backup = Buffer::new(
                self,
                size.max(4),
                vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
            )?;
            let (mut flags, mut depth) =
                self.execute_batch(&commands, None, pixels, &backup, &ranges)?;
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
                depth = self
                    .execute_batch(&commands, Some(bad), pixels, &backup, &ranges)?
                    .1;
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
            Ok(BatchResult {
                flags: std::mem::take(&mut flags),
                first_bad,
                depth,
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
        drop(_owners);
        drop(_depth);
        for target in retired_targets {
            unsafe {
                target.destroy(&self.device);
            }
        }
        for heap in retired {
            unsafe {
                heap.destroy(&self.device);
            }
        }
        result
    }
    fn execute_batch(
        &self,
        commands: &[Command],
        prefix: Option<usize>,
        pixels: &mut [u8],
        backup: &Buffer<'_>,
        ranges: &[(vk::Buffer, u64, u64)],
    ) -> Result<(Vec<u32>, Option<Vec<u8>>), String> {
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
        let mut size = 0usize;
        for c in commands {
            match c {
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
        let mut staging = Buffer::new(self, size.max(4), vk::BufferUsageFlags::TRANSFER_SRC)?;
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
        staging.write_ranges(&uploads)?;
        self.batch.lock().unwrap().stats.staged_bytes += size as u64;
        let mut status = Buffer::new(self, (count * 4).max(4), vk::BufferUsageFlags::TRANSFER_DST)?;
        let mut readback = Buffer::new(self, pixels.len(), vk::BufferUsageFlags::TRANSFER_DST)?;
        let depth = commands.iter().find_map(|c| {
            if let Command::DepthLoad {
                image,
                width,
                height,
                ..
            } = c
            {
                Some((*image, *width, *height))
            } else {
                None
            }
        });
        let mut depth_readback = depth
            .map(|(_, w, h)| {
                Buffer::new(
                    self,
                    w as usize * h as usize * 2,
                    vk::BufferUsageFlags::TRANSFER_DST,
                )
            })
            .transpose()?;
        self.batch.lock().unwrap().stats.staging_us += stage_started.elapsed().as_micros() as u64;
        self.commands(|d, cmd| unsafe {
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::TRANSFER_READ
                        | vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::SHADER_WRITE,
                )];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::HOST,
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
                match c {
                    Command::Upload {
                        buffer,
                        offset,
                        bytes,
                    } => {
                        if bytes.is_empty() {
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
                        d.cmd_copy_buffer(
                            cmd,
                            staging.buffer,
                            *buffer,
                            &[vk::BufferCopy {
                                src_offset: offsets[i] as u64,
                                dst_offset: *offset,
                                size: bytes.len() as u64,
                            }],
                        );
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
                        let mut region = copy_region(*width, *height);
                        region[0].buffer_offset = offsets[i] as u64;
                        d.cmd_copy_buffer_to_image(
                            cmd,
                            staging.buffer,
                            *front,
                            vk::ImageLayout::GENERAL,
                            &region,
                        );
                        final_image = *front;
                        extent = (*width, *height);
                    }
                    Command::DepthLoad {
                        image,
                        pixels: _,
                        width,
                        height,
                    } => {
                        image_barrier_aspect(
                            d,
                            cmd,
                            *image,
                            vk::ImageAspectFlags::DEPTH,
                            vk::ImageLayout::UNDEFINED,
                            vk::AccessFlags::empty(),
                            vk::AccessFlags::TRANSFER_WRITE,
                        );
                        let mut regions =
                            copy_region_aspect(*width, *height, vk::ImageAspectFlags::DEPTH);
                        regions[0].buffer_offset = offsets[i] as u64;
                        d.cmd_copy_buffer_to_image(
                            cmd,
                            staging.buffer,
                            *image,
                            vk::ImageLayout::GENERAL,
                            &regions,
                        );
                    }
                    Command::Draw {
                        prepared,
                        source,
                        image,
                        renderpass,
                        framebuffer,
                        width,
                        height,
                        status: (heap, offset),
                        depth_image,
                    } => {
                        if prefix == Some(draw) {
                            break;
                        }
                        if let Some(textures) = &prepared.textures {
                            textures.uploads(d, cmd, &mut seen_textures);
                        }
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
                        image_barrier(
                            d,
                            cmd,
                            *image,
                            vk::ImageLayout::GENERAL,
                            vk::AccessFlags::TRANSFER_WRITE,
                            vk::AccessFlags::COLOR_ATTACHMENT_READ
                                | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                        );
                        if let Some(depth) = depth_image {
                            image_barrier_aspect(
                                d,
                                cmd,
                                *depth,
                                vk::ImageAspectFlags::DEPTH,
                                vk::ImageLayout::GENERAL,
                                vk::AccessFlags::MEMORY_WRITE,
                                vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ
                                    | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                            );
                        }
                        let area = vk::Rect2D {
                            offset: vk::Offset2D::default(),
                            extent: vk::Extent2D {
                                width: *width,
                                height: *height,
                            },
                        };
                        d.cmd_begin_render_pass(
                            cmd,
                            &vk::RenderPassBeginInfo::default()
                                .render_pass(*renderpass)
                                .framebuffer(*framebuffer)
                                .render_area(area),
                            vk::SubpassContents::INLINE,
                        );
                        prepared.record(d, cmd);
                        d.cmd_end_render_pass(cmd);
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
                        d.cmd_copy_buffer(
                            cmd,
                            *heap,
                            status.buffer,
                            &[vk::BufferCopy {
                                src_offset: *offset,
                                dst_offset: (draw * 4) as u64,
                                size: 4,
                            }],
                        );
                        draw += 1;
                        final_image = *image;
                        extent = (*width, *height);
                    }
                }
            }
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
                readback.buffer,
                &copy_region(extent.0, extent.1),
            );
            if let (Some((image, w, h)), Some(readback)) = (depth, depth_readback.as_ref()) {
                image_barrier_aspect(
                    d,
                    cmd,
                    image,
                    vk::ImageAspectFlags::DEPTH,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                d.cmd_copy_image_to_buffer(
                    cmd,
                    image,
                    vk::ImageLayout::GENERAL,
                    readback.buffer,
                    &copy_region_aspect(w, h, vk::ImageAspectFlags::DEPTH),
                );
            }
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
        })?;
        for c in commands {
            if let Command::Draw { prepared, .. } = c {
                if let Some(textures) = &prepared.textures {
                    textures.completed();
                }
            }
        }
        let read_started = std::time::Instant::now();
        readback.read(0, pixels)?;
        let mut bytes = vec![0; count * 4];
        status.read(0, &mut bytes)?;
        let depth_pixels = if let Some((_, w, h)) = depth {
            let mut p = vec![0; w as usize * h as usize * 2];
            depth_readback.as_mut().unwrap().read(0, &mut p)?;
            Some(p)
        } else {
            None
        };
        self.batch.lock().unwrap().stats.readback_us += read_started.elapsed().as_micros() as u64;
        Ok((
            bytes
                .chunks_exact(4)
                .map(|v| u32::from_le_bytes(v.try_into().unwrap()))
                .collect(),
            depth_pixels,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;
    fn draw() -> Command {
        Command::Draw {
            prepared: Prepared {
                textures: None,
                pipeline: vk::Pipeline::null(),
                layout: vk::PipelineLayout::null(),
                viewport: vk::Viewport::default(),
                scissor: vk::Rect2D::default(),
                push: [0; 96],
                count: 3,
                instances: 1,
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
    fn upload(offset: u64, len: usize, value: u8) -> Command {
        Command::Upload {
            buffer: vk::Buffer::from_raw(1),
            offset,
            bytes: vec![value; len],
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
}
