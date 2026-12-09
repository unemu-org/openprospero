// SPDX-License-Identifier: BSD-2-Clause
//! S35 multiple render targets: one synchronous draw into up to eight colour
//! attachments, each at its CB slot (fragment output location), with an
//! optional depth/stencil attachment.
//!
//! The draw is immediate. Every attachment is uploaded from the caller's
//! bytes (linear texels, or guest tiled bytes detiled on the GPU through a
//! `TransferPlan`), rendered in one render pass, and read back in the same
//! command buffer; the caller publishes the results. Nothing stays resident
//! between draws: the target cache, the command batch and the native surface
//! store are not touched. Attachment images come from the shared colour image
//! pool, keyed by extent and format.
//!
//! Sources: Vulkan "Render Pass" (VK_ATTACHMENT_UNUSED colour references for
//! unbound locations; every attachment at least the framebuffer extent),
//! "Fragment Output Interface" (output location N writes colour attachment
//! N, outputs without an attachment are discarded) and "Blending"
//! (`independentBlend` for per-attachment blend states and write masks).
use super::*;
use std::sync::Arc;

/// CB slots `CB_COLOR0..7`.
pub const MAX_COLOUR_TARGETS: usize = 8;

/// One colour attachment of an MRT draw.
pub struct MrtAttachment<'a> {
    /// CB slot, fragment output location and subpass colour attachment index.
    pub slot: u8,
    pub format: ColourFormat,
    /// Image extent: the target's padded pitch and height. At least the
    /// draw's framebuffer extent.
    pub width: u32,
    pub height: u32,
    /// Linear texels (`width * height * format.bytes()`), or the guest's
    /// tiled bytes when `tiling` is set.
    pub pixels: &'a [u8],
    pub tiling: Option<&'a TransferPlan>,
    pub blend: BlendState,
    /// R, G, B, A write enables in bits 0..3.
    pub write_mask: u32,
}

/// Bytes read back after an MRT draw, in the form they were supplied:
/// linear texels, or tiled bytes for a tiled attachment.
pub struct MrtOutput {
    pub colour: Vec<Vec<u8>>,
    /// Depth/stencil transfer bytes when the draw writes depth or stencil.
    pub depth: Option<Vec<u8>>,
}

struct Staged<'a> {
    objects: Objects,
    transfer: Buffer<'a>,
    linear: Option<Buffer<'a>>,
    detile: Option<tiling::SurfaceDispatch>,
    tile: Option<tiling::SurfaceDispatch>,
}

fn transfer_usage() -> vk::BufferUsageFlags {
    vk::BufferUsageFlags::TRANSFER_SRC
        | vk::BufferUsageFlags::TRANSFER_DST
        | vk::BufferUsageFlags::STORAGE_BUFFER
        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
}

/// Per-location formats (UNDEFINED = unused) and blend states (empty write
/// mask for unused locations) of an attachment list in slot order.
pub(super) fn layout(attachments: &[MrtAttachment<'_>]) -> pipeline::MrtLayout {
    let count = attachments.last().map_or(0, |a| usize::from(a.slot) + 1);
    let mut formats = vec![vk::Format::UNDEFINED; count];
    for a in attachments {
        formats[usize::from(a.slot)] = a.format.vk();
    }
    let blend = blend_states(attachments.iter().map(|a| (a.slot, a.blend, a.write_mask)));
    pipeline::MrtLayout { formats, blend }
}

/// Per-location blend states of `(slot, blend, write mask)` in slot order.
fn blend_states(
    slots: impl Iterator<Item = (u8, BlendState, u32)>,
) -> Vec<vk::PipelineColorBlendAttachmentState> {
    let mut states = Vec::new();
    for (slot, blend, mask) in slots {
        states.resize(usize::from(slot) + 1, Default::default());
        states[usize::from(slot)] = blend
            .0
            .color_write_mask(vk::ColorComponentFlags::from_raw(mask & 15));
    }
    states
}

/// Whether attachments at `(slot, blend, write mask)` (slot order) need
/// `independentBlend`: any two locations, unused ones included, differ.
pub fn mrt_needs_independent_blend(slots: impl Iterator<Item = (u8, BlendState, u32)>) -> bool {
    !uniform_blend(&blend_states(slots))
}

/// Without `independentBlend` every attachment state, unused locations
/// included, must be identical (Vulkan "Blending").
pub(super) fn uniform_blend(states: &[vk::PipelineColorBlendAttachmentState]) -> bool {
    let key = |b: &vk::PipelineColorBlendAttachmentState| {
        (
            b.blend_enable,
            b.src_color_blend_factor,
            b.dst_color_blend_factor,
            b.color_blend_op,
            b.src_alpha_blend_factor,
            b.dst_alpha_blend_factor,
            b.alpha_blend_op,
            b.color_write_mask,
        )
    };
    states.windows(2).all(|w| key(&w[0]) == key(&w[1]))
}

impl Vk {
    /// Whether MRT attachments may differ in blend state and write mask.
    pub fn supports_independent_blend(&self) -> bool {
        self.independent_blend
    }
    /// `maxColorAttachments`: the highest admitted CB slot plus one.
    pub fn max_colour_attachments(&self) -> u32 {
        self.limits.max_color_attachments
    }

    /// Render pass with one colour attachment per used location (LOAD/STORE,
    /// GENERAL) and an optional depth/stencil attachment last.
    pub(super) fn mrt_renderpass(
        &self,
        formats: &[vk::Format],
        depth: Option<vk::Format>,
    ) -> Result<Arc<preparation::RenderPass>, String> {
        let key = (formats.to_vec(), depth.unwrap_or(vk::Format::UNDEFINED));
        let mut cache = self
            .mrt_renderpasses
            .lock()
            .map_err(|_| "MRT renderpass cache poisoned")?;
        if let Some(pass) = cache.get(&key) {
            return Ok(pass);
        }
        let used: Vec<_> = formats
            .iter()
            .copied()
            .filter(|f| *f != vk::Format::UNDEFINED)
            .chain(depth)
            .collect();
        let att: Vec<_> = used
            .iter()
            .map(|&format| {
                vk::AttachmentDescription::default()
                    .format(format)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .load_op(vk::AttachmentLoadOp::LOAD)
                    .store_op(vk::AttachmentStoreOp::STORE)
                    .stencil_load_op(vk::AttachmentLoadOp::LOAD)
                    .stencil_store_op(vk::AttachmentStoreOp::STORE)
                    .initial_layout(vk::ImageLayout::GENERAL)
                    .final_layout(vk::ImageLayout::GENERAL)
            })
            .collect();
        let mut next = 0;
        let colour: Vec<_> = formats
            .iter()
            .map(|f| {
                let attachment = if *f == vk::Format::UNDEFINED {
                    vk::ATTACHMENT_UNUSED
                } else {
                    next += 1;
                    next - 1
                };
                vk::AttachmentReference::default()
                    .attachment(attachment)
                    .layout(vk::ImageLayout::GENERAL)
            })
            .collect();
        let depth_reference = vk::AttachmentReference::default()
            .attachment(next)
            .layout(vk::ImageLayout::GENERAL);
        let mut sub = vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&colour);
        if depth.is_some() {
            sub = sub.depth_stencil_attachment(&depth_reference);
        }
        let subs = [sub];
        // SAFETY: local descriptions outlive the call.
        let handle = unsafe {
            self.device.create_render_pass(
                &vk::RenderPassCreateInfo::default()
                    .attachments(&att)
                    .subpasses(&subs),
                None,
            )
        }
        .map_err(err("MRT render pass"))?;
        let pass = Arc::new(preparation::RenderPass::new(self.device.clone(), handle));
        cache.insert(key, pass.clone());
        Ok(pass)
    }

    /// Validate every attachment before any device work.
    fn validate_mrt_attachments(
        &self,
        info: &Draw<'_>,
        attachments: &[MrtAttachment<'_>],
    ) -> Result<Arc<pipeline::MrtLayout>, String> {
        if info.push.len() != 96 {
            return Err("draw ABI extent".into());
        }
        let limit = (self.limits.max_color_attachments as usize).min(MAX_COLOUR_TARGETS);
        if attachments.is_empty()
            || attachments.windows(2).any(|w| w[0].slot >= w[1].slot)
            || attachments.iter().any(|a| usize::from(a.slot) >= limit)
        {
            return Err("MRT attachment slots".into());
        }
        let mrt_layout = Arc::new(layout(attachments));
        if !self.independent_blend && !uniform_blend(&mrt_layout.blend) {
            return Err("MRT attachments need independentBlend".into());
        }
        for a in attachments {
            if !self.supports_colour(a.format, a.blend.0.blend_enable == vk::TRUE) {
                return Err("unsupported Vulkan colour attachment format".into());
            }
            if a.width < info.width
                || a.height < info.height
                || a.width > self.limits.max_image_dimension2_d
                || a.height > self.limits.max_image_dimension2_d
            {
                return Err("MRT attachment extent".into());
            }
            let expected = match a.tiling {
                Some(p) => {
                    p.key(0)?;
                    p.key(1)?;
                    if (p.width, p.height, p.slices) != (a.width, a.height, 1)
                        || p.colour != a.format
                        || p.layout.surface().element_bytes as usize != a.format.bytes()
                        || p.conversion.is_some()
                        || p.stencil_layout.is_some()
                        || p.depth_clear.is_some()
                        || p.htile_bytes != 0
                        || p.source.is_some()
                        || p.attachment.is_some()
                        || !p.plane_sources.is_empty()
                    {
                        return Err("MRT attachment transfer plan".into());
                    }
                    p.tiled_bytes()
                }
                None => a.width as usize * a.height as usize * a.format.bytes(),
            };
            if a.pixels.len() != expected {
                return Err("MRT attachment upload extent".into());
            }
        }
        if let Some(depth) = info.depth_buffer {
            if let Some(p) = depth.tiling {
                p.validate_depth(depth.format, info.width, info.height)?;
                self.validate_native_plan(p, Some(depth.format))?;
            }
            if depth.compare > 7
                || depth.pixels.len()
                    != depth.tiling.map_or(
                        info.width as usize * info.height as usize * depth.format.bytes(),
                        |p| p.tiled_bytes(),
                    )
            {
                return Err("depth attachment extent or comparison".into());
            }
        }
        Ok(mrt_layout)
    }

    /// Immediate draw into several colour attachments. `info.width/height`
    /// is the framebuffer extent; `info.write_mask/blend` are ignored (each
    /// attachment carries its own). Attachments are in strictly increasing
    /// slot order. Returns every attachment's bytes after the draw; on a
    /// shader refusal the caller discards them like any immediate result.
    pub fn draw_mrt(
        &self,
        info: &Draw<'_>,
        attachments: &[MrtAttachment<'_>],
        prepass: Option<(&[u32], usize)>,
        shader_owners: Option<&[std::sync::Arc<[u32]>]>,
    ) -> Result<MrtOutput, String> {
        if self.deferred() {
            return Err("MRT draws are immediate".into());
        }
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
        let mrt_layout = self.validate_mrt_attachments(info, attachments)?;
        let d = &self.device;

        let mut staged = Vec::with_capacity(attachments.len());
        for a in attachments {
            let objects = self.image_objects(
                a.width,
                a.height,
                a.format.vk(),
                vk::ImageAspectFlags::COLOR,
                vk::ImageUsageFlags::COLOR_ATTACHMENT,
            )?;
            let mut transfer =
                Buffer::scratch(self, a.pixels.len().next_multiple_of(4), transfer_usage())?;
            transfer.write(0, a.pixels)?;
            let (linear, detile, tile) = if let Some(p) = a.tiling {
                let linear =
                    Buffer::scratch(self, p.linear_bytes().next_multiple_of(4), transfer_usage())?;
                let detile =
                    self.surface_dispatch(p, 0, transfer.address(), linear.address(), 0)?;
                let tile = self.surface_dispatch(p, 1, linear.address(), transfer.address(), 0)?;
                (Some(linear), Some(detile), Some(tile))
            } else {
                (None, None, None)
            };
            staged.push(Staged {
                objects,
                transfer,
                linear,
                detile,
                tile,
            });
        }

        // Depth/stencil: the same private transfer as the single-target
        // immediate path (linear planes, or tiled planes with a GPU plan).
        let depth = info.depth_buffer;
        let depth_objects = depth
            .map(|depth| {
                self.image_objects(
                    info.width,
                    info.height,
                    depth.format.vk(),
                    depth.format.aspect(),
                    vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                )
            })
            .transpose()?;
        let mut depth_transfer = depth
            .map(|depth| -> Result<_, String> {
                let mut transfer = Buffer::scratch(
                    self,
                    depth.pixels.len().next_multiple_of(4),
                    transfer_usage(),
                )?;
                transfer.write(0, depth.pixels)?;
                Ok(transfer)
            })
            .transpose()?;
        let depth_plan = depth.and_then(|d| d.tiling);
        let depth_linear = depth_plan
            .map(|p| Buffer::scratch(self, p.linear_bytes().next_multiple_of(4), transfer_usage()))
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

        let pass = self.mrt_renderpass(&mrt_layout.formats, depth.map(|d| d.format.vk()))?;
        let mut owner = Objects::new(self);
        owner.shared_renderpass = Some(pass.clone());
        let views: Vec<_> = staged
            .iter()
            .map(|s| s.objects.view)
            .chain(depth_objects.as_ref().map(|o| o.view))
            .collect();
        // SAFETY: local create info; `owner` destroys the framebuffer.
        owner.framebuffer = unsafe {
            d.create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(pass.handle)
                    .attachments(&views)
                    .width(info.width)
                    .height(info.height)
                    .layers(1),
                None,
            )
        }
        .map_err(err("MRT framebuffer"))?;
        let prepared = self.prepare(
            info,
            pass.handle,
            mrt_layout.formats[0],
            shader_owners,
            prepass,
            false,
            Some(&mrt_layout),
        )?;
        let writes_depth = depth.is_some_and(|depth| depth.write || depth.stencil.enabled);

        // SAFETY: every recorded handle is owned by `staged`, `depth_objects`,
        // `owner` or `prepared`, all of which outlive the completed submission.
        unsafe {
            self.lane.batch.lock().unwrap().stats.command_buffers += 1;
            let cmd = owner.begin_commands(
                self,
                vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT,
                "command pool",
                "command buffer",
                "begin MRT draw",
            )?;
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::SHADER_WRITE
                        | vk::AccessFlags::TRANSFER_READ
                        | vk::AccessFlags::TRANSFER_WRITE,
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
            if let Some(clear) = depth_plan.and_then(|p| p.depth_clear) {
                d.cmd_fill_buffer(
                    cmd,
                    depth_transfer.as_ref().unwrap().buffer,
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
            let mut detiled = false;
            for dispatch in staged
                .iter()
                .filter_map(|s| s.detile.as_ref())
                .chain(depth_detile.as_ref())
            {
                dispatch.record(d, cmd);
                detiled = true;
            }
            if detiled {
                let barrier = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &barrier,
                    &[],
                    &[],
                );
            }
            for (a, s) in attachments.iter().zip(&staged) {
                image_barrier(
                    d,
                    cmd,
                    s.objects.image,
                    vk::ImageLayout::UNDEFINED,
                    vk::AccessFlags::empty(),
                    vk::AccessFlags::TRANSFER_WRITE,
                );
                d.cmd_copy_buffer_to_image(
                    cmd,
                    s.linear.as_ref().unwrap_or(&s.transfer).buffer,
                    s.objects.image,
                    vk::ImageLayout::GENERAL,
                    &copy_region(a.width, a.height),
                );
                image_barrier(
                    d,
                    cmd,
                    s.objects.image,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::COLOR_ATTACHMENT_READ
                        | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                );
            }
            if let (Some(depth), Some(objects)) = (depth, &depth_objects) {
                image_barrier_aspect(
                    d,
                    cmd,
                    objects.image,
                    depth.format.aspect(),
                    vk::ImageLayout::UNDEFINED,
                    vk::AccessFlags::empty(),
                    vk::AccessFlags::TRANSFER_WRITE,
                );
                d.cmd_copy_buffer_to_image(
                    cmd,
                    depth_linear
                        .as_ref()
                        .or(depth_transfer.as_ref())
                        .unwrap()
                        .buffer,
                    objects.image,
                    vk::ImageLayout::GENERAL,
                    &depth.format.regions(info.width, info.height, 0),
                );
                image_barrier_aspect(
                    d,
                    cmd,
                    objects.image,
                    depth.format.aspect(),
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
                    .render_pass(pass.handle)
                    .framebuffer(owner.framebuffer)
                    .render_area(vk::Rect2D {
                        offset: vk::Offset2D::default(),
                        extent: vk::Extent2D {
                            width: info.width,
                            height: info.height,
                        },
                    }),
                vk::SubpassContents::INLINE,
            );
            prepared.record(d, self.dynamic_blend.as_ref(), cmd);
            d.cmd_end_render_pass(cmd);
            for (a, s) in attachments.iter().zip(&staged) {
                image_barrier(
                    d,
                    cmd,
                    s.objects.image,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                d.cmd_copy_image_to_buffer(
                    cmd,
                    s.objects.image,
                    vk::ImageLayout::GENERAL,
                    s.linear.as_ref().unwrap_or(&s.transfer).buffer,
                    &copy_region(a.width, a.height),
                );
            }
            if let (true, Some(depth), Some(objects)) = (writes_depth, depth, &depth_objects) {
                image_barrier_aspect(
                    d,
                    cmd,
                    objects.image,
                    depth.format.aspect(),
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                d.cmd_copy_image_to_buffer(
                    cmd,
                    objects.image,
                    vk::ImageLayout::GENERAL,
                    depth_linear
                        .as_ref()
                        .or(depth_transfer.as_ref())
                        .unwrap()
                        .buffer,
                    &depth.format.regions(info.width, info.height, 0),
                );
            }
            let tiles: Vec<_> = staged
                .iter()
                .filter_map(|s| s.tile.as_ref())
                .chain(depth_tile.as_ref().filter(|_| writes_depth))
                .collect();
            if !tiles.is_empty() {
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
                for dispatch in tiles {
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
            d.end_command_buffer(cmd).map_err(err("end MRT draw"))?;
            owner.acquire_fence(self, "MRT draw fence")?;
            let cmds = [cmd];
            let submit = [vk::SubmitInfo::default().command_buffers(&cmds)];
            // Submission and completion are one ownership boundary, as for
            // the single-target immediate draw.
            owner.in_flight = true;
            let mut owner = finish_submission(owner, |owner| {
                self.submit_and_wait_at(
                    &submit,
                    owner.fence,
                    wait_attribution::Site::new(file!(), line!()),
                )
            });
            owner.completed();
            if let Some(textures) = &prepared.textures {
                textures.completed();
            }
            drop((owner, prepared));
        }
        let mut colour = Vec::with_capacity(staged.len());
        for (a, s) in attachments.iter().zip(&mut staged) {
            let mut bytes = vec![0; a.pixels.len()];
            s.transfer.read(0, &mut bytes)?;
            colour.push(bytes);
        }
        let depth = match (writes_depth, depth, depth_transfer.as_mut()) {
            (true, Some(depth), Some(transfer)) => {
                let mut bytes = vec![0; depth.pixels.len()];
                transfer.read(0, &mut bytes)?;
                Some(bytes)
            }
            _ => None,
        };
        drop((staged, depth_objects, depth_linear));
        Ok(MrtOutput { colour, depth })
    }
}
