// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Headless Vulkan draw device. Reuses the reviewed port-8d device setup.
use std::ffi::CStr;

use ash::vk;

pub struct Vk {
    _entry: ash::Entry,
    instance: ash::Instance,
    device: ash::Device,
    queue: vk::Queue,
    family: u32,
    memory: vk::PhysicalDeviceMemoryProperties,
    limits: vk::PhysicalDeviceLimits,
    submission: std::sync::Mutex<()>,
    heap_cache: std::sync::Mutex<Option<CachedBuffer>>,
    target_cache: std::sync::Mutex<Option<CachedTarget>>,
    bda: ash::khr::buffer_device_address::Device,
    pub name: String,
    pub fragment_quads: bool,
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

impl Vk {
    pub fn new() -> Result<Self, String> {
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
            let mut subgroups = vk::PhysicalDeviceSubgroupProperties::default();
            let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut subgroups);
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
                .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
                .ok_or("no graphics queue")? as u32;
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
            let subset = c"VK_KHR_portability_subset";
            let mut dext = if dexts.iter().any(|e| e == "VK_KHR_portability_subset") {
                vec![subset.as_ptr()]
            } else {
                vec![]
            };
            // Port 8d: guest memory through buffer device addresses (MAP table).
            if !dexts.iter().any(|e| e == "VK_KHR_buffer_device_address") {
                return Err(format!("{name}: no VK_KHR_buffer_device_address"));
            }
            dext.push(c"VK_KHR_buffer_device_address".as_ptr());
            let prio = [1.0f32];
            let qci = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&prio)];
            let enabled = vk::PhysicalDeviceFeatures::default()
                .shader_int64(true)
                .fragment_stores_and_atomics(true)
                .vertex_pipeline_stores_and_atomics(true);
            let mut bda_features = vk::PhysicalDeviceBufferDeviceAddressFeatures::default()
                .buffer_device_address(true);
            let dci = vk::DeviceCreateInfo::default()
                .queue_create_infos(&qci)
                .enabled_extension_names(&dext)
                .enabled_features(&enabled)
                .push_next(&mut bda_features);
            let device = instance
                .create_device(pd, &dci, None)
                .map_err(err("create device"))?;
            let queue = device.get_device_queue(family, 0);
            let memory = instance.get_physical_device_memory_properties(pd);
            let bda = ash::khr::buffer_device_address::Device::new(&instance, &device);
            instance_guard.0 = None;
            Ok(Vk {
                _entry: entry,
                instance,
                device,
                queue,
                family,
                memory,
                limits: props.limits,
                submission: std::sync::Mutex::new(()),
                heap_cache: Default::default(),
                target_cache: Default::default(),
                bda,
                name,
                fragment_quads,
            })
        }
    }

    /// A per-submit device-address heap; ownership keeps every address alive until
    /// the synchronous draw completes. The allocation's usable base is 16 KiB aligned.
    pub fn heap(&self, size: usize) -> Result<Buffer<'_>, String> {
        let cached = self
            .heap_cache
            .lock()
            .map_err(|_| "heap cache poisoned")?
            .take();
        if let Some(raw) = cached {
            if raw.size >= size + 16384 {
                return Ok(Buffer {
                    vk: self,
                    buffer: raw.buffer,
                    memory: raw.memory,
                    size: raw.size,
                    address: raw.address,
                    generation: raw.generation,
                    recycle: true,
                });
            }
            // SAFETY: a returned heap lease has no in-flight users.
            unsafe {
                raw.destroy(&self.device);
            }
        }
        let mut heap = Buffer::new(
            self,
            size + 16384,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        )?;
        heap.recycle = true;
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
    /// Render into the scratch image. The caller inspects its shader status
    /// before commit_target; refusals/faults leave the committed image intact.
    /// Returns linear D16 scratch bytes only when depth writes were enabled;
    /// the caller must discard them with the colour result on a shader refusal.
    pub fn draw_resident(&self, info: &Draw<'_>) -> Result<Option<Vec<u8>>, String> {
        let _queue_guard = self
            .submission
            .lock()
            .map_err(|_| "Vulkan queue mutex poisoned")?;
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
        let d = &self.device;
        if info.push.len() != 96 {
            return Err("draw ABI extent".into());
        }
        let target_guard = self
            .target_cache
            .lock()
            .map_err(|_| "target cache poisoned")?;
        let target = target_guard.as_ref().ok_or("no resident target")?;
        if (target.width, target.height) != (info.width, info.height) {
            return Err("resident target extent".into());
        }
        let mut objects = if info.depth_buffer.is_some() {
            self.image_objects(
                info.width,
                info.height,
                vk::Format::D16_UNORM,
                vk::ImageAspectFlags::DEPTH,
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
            )?
        } else {
            Objects::new(self)
        };
        let mut depth_transfer = if let Some(depth) = info.depth_buffer {
            if depth.compare > 7
                || depth.pixels.len() as u64 != u64::from(info.width) * u64::from(info.height) * 2
            {
                return Err("D16 attachment extent or comparison".into());
            }
            let mut transfer = Buffer::new(
                self,
                depth.pixels.len(),
                vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
            )?;
            transfer.write(0, depth.pixels)?;
            Some(transfer)
        } else {
            None
        };
        // SAFETY: all create infos refer to live local data; Objects owns handles in
        // reverse dependency order. Commands complete before any resource is retired.
        unsafe {
            let (renderpass, framebuffer) = if info.depth_buffer.is_some() {
                let att = [vk::Format::B8G8R8A8_UNORM, vk::Format::D16_UNORM].map(|format| {
                    vk::AttachmentDescription::default()
                        .format(format)
                        .samples(vk::SampleCountFlags::TYPE_1)
                        .load_op(vk::AttachmentLoadOp::LOAD)
                        .store_op(vk::AttachmentStoreOp::STORE)
                        .initial_layout(vk::ImageLayout::GENERAL)
                        .final_layout(vk::ImageLayout::GENERAL)
                });
                let color = [vk::AttachmentReference::default()
                    .attachment(0)
                    .layout(vk::ImageLayout::GENERAL)];
                let depth = vk::AttachmentReference::default()
                    .attachment(1)
                    .layout(vk::ImageLayout::GENERAL);
                let sub = [vk::SubpassDescription::default()
                    .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                    .color_attachments(&color)
                    .depth_stencil_attachment(&depth)];
                objects.renderpass = d
                    .create_render_pass(
                        &vk::RenderPassCreateInfo::default()
                            .attachments(&att)
                            .subpasses(&sub),
                        None,
                    )
                    .map_err(err("depth render pass"))?;
                let views = [target.scratch.view, objects.view];
                objects.framebuffer = d
                    .create_framebuffer(
                        &vk::FramebufferCreateInfo::default()
                            .render_pass(objects.renderpass)
                            .attachments(&views)
                            .width(info.width)
                            .height(info.height)
                            .layers(1),
                        None,
                    )
                    .map_err(err("depth framebuffer"))?;
                (objects.renderpass, objects.framebuffer)
            } else {
                (target.scratch.renderpass, target.scratch.framebuffer)
            };
            let push = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
                .size(96)];
            objects.layout = d
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&push),
                    None,
                )
                .map_err(err("pipeline layout"))?;
            for words in [info.vs, info.ps] {
                objects.shaders.push(
                    d.create_shader_module(
                        &vk::ShaderModuleCreateInfo::default().code(words),
                        None,
                    )
                    .map_err(err("shader module"))?,
                );
            }
            let stages = [
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::VERTEX)
                    .module(objects.shaders[0])
                    .name(c"main"),
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::FRAGMENT)
                    .module(objects.shaders[1])
                    .name(c"main"),
            ];
            let vertex = vk::PipelineVertexInputStateCreateInfo::default();
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
                .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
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
            let vp = vk::PipelineViewportStateCreateInfo::default()
                .viewports(&viewport)
                .scissors(&scissor);
            let raster = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(vk::PolygonMode::FILL)
                .cull_mode(vk::CullModeFlags::from_raw(info.cull))
                .front_face(if info.clockwise {
                    vk::FrontFace::CLOCKWISE
                } else {
                    vk::FrontFace::COUNTER_CLOCKWISE
                })
                .line_width(1.0);
            let ms = vk::PipelineMultisampleStateCreateInfo::default()
                .rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let blend = [vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(info.blend)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(if info.blend_alpha_src {
                    vk::BlendFactor::SRC_ALPHA
                } else {
                    vk::BlendFactor::ONE
                })
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .alpha_blend_op(vk::BlendOp::ADD)
                .color_write_mask(vk::ColorComponentFlags::from_raw(info.write_mask))];
            let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend);
            let depth = vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(info.depth_buffer.is_some())
                .depth_write_enable(info.depth_buffer.is_some_and(|depth| depth.write))
                .depth_compare_op(vk::CompareOp::from_raw(
                    info.depth_buffer.map_or(7, |depth| depth.compare) as i32,
                ));
            let pci = [vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vertex)
                .input_assembly_state(&assembly)
                .viewport_state(&vp)
                .rasterization_state(&raster)
                .multisample_state(&ms)
                .color_blend_state(&cb)
                .depth_stencil_state(&depth)
                .layout(objects.layout)
                .render_pass(renderpass)
                .subpass(0)];
            match d.create_graphics_pipelines(vk::PipelineCache::null(), &pci, None) {
                Ok(p) => objects.pipeline = p[0],
                Err((p, e)) => {
                    for p in p {
                        d.destroy_pipeline(p, None);
                    }
                    return Err(format!("graphics pipeline: {e:?}"));
                }
            }
            objects.pool = d
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(self.family),
                    None,
                )
                .map_err(err("command pool"))?;
            let cmd = d
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(objects.pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .map_err(err("command buffer"))?[0];
            d.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(err("begin draw"))?;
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
                    vk::ImageAspectFlags::DEPTH,
                    vk::ImageLayout::UNDEFINED,
                    vk::AccessFlags::empty(),
                    vk::AccessFlags::TRANSFER_WRITE,
                );
                let regions =
                    copy_region_aspect(info.width, info.height, vk::ImageAspectFlags::DEPTH);
                // HOST writes to the staging buffer were included in the host
                // barrier above; order them for the transfer stage as well.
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
                    transfer.buffer,
                    objects.image,
                    vk::ImageLayout::GENERAL,
                    &regions,
                );
                image_barrier_aspect(
                    d,
                    cmd,
                    objects.image,
                    vk::ImageAspectFlags::DEPTH,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ
                        | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                );
            }
            d.cmd_begin_render_pass(
                cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(renderpass)
                    .framebuffer(framebuffer)
                    .render_area(area),
                vk::SubpassContents::INLINE,
            );
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, objects.pipeline);
            d.cmd_push_constants(
                cmd,
                objects.layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                info.push,
            );
            d.cmd_draw(cmd, info.count, info.instances, 0, 0);
            d.cmd_end_render_pass(cmd);
            if info.depth_buffer.is_some_and(|depth| depth.write) {
                let transfer = depth_transfer.as_ref().unwrap();
                image_barrier_aspect(
                    d,
                    cmd,
                    objects.image,
                    vk::ImageAspectFlags::DEPTH,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                let regions =
                    copy_region_aspect(info.width, info.height, vk::ImageAspectFlags::DEPTH);
                d.cmd_copy_image_to_buffer(
                    cmd,
                    objects.image,
                    vk::ImageLayout::GENERAL,
                    transfer.buffer,
                    &regions,
                );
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
            objects.fence = d
                .create_fence(&vk::FenceCreateInfo::default(), None)
                .map_err(err("draw fence"))?;
            let cmds = [cmd];
            let submit = [vk::SubmitInfo::default().command_buffers(&cmds)];
            // Device loss at queue_submit can also leave execution uncertain.
            // Treat submission and its completion as one ownership boundary.
            objects.in_flight = true;
            // Move every local submission owner into the completion boundary.
            // The caller retains the device-address heap throughout this call.
            let mut objects = finish_submission(objects, |objects| {
                d.queue_submit(self.queue, &submit, objects.fence)?;
                d.wait_for_fences(&[objects.fence], true, 5_000_000_000)
            });
            objects.in_flight = false;
        }
        if let Some(depth) = info.depth_buffer.filter(|depth| depth.write) {
            let mut pixels = vec![0; depth.pixels.len()];
            depth_transfer.as_mut().unwrap().read(0, &mut pixels)?;
            Ok(Some(pixels))
        } else {
            Ok(None)
        }
    }
    /// Synchronous target upload. Call only on first use or after a CPU-visible
    /// boundary; the committed image is otherwise retained between draws.
    pub fn load_target(&self, width: u32, height: u32, pixels: &[u8]) -> Result<(), String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        if width == 0
            || height == 0
            || width > self.limits.max_image_dimension2_d
            || height > self.limits.max_image_dimension2_d
            || pixels.len() as u64 != u64::from(width) * u64::from(height) * 4
        {
            return Err("target upload extent".into());
        }
        let mut cache = self
            .target_cache
            .lock()
            .map_err(|_| "target cache poisoned")?;
        if cache
            .as_ref()
            .is_some_and(|t| (t.width, t.height) != (width, height))
        {
            if let Some(old) = cache.take() {
                unsafe {
                    old.destroy(&self.device);
                }
            }
        }
        if cache.is_none() {
            let mut front = self.target_objects(width, height)?;
            let mut scratch = self.target_objects(width, height)?;
            *cache = Some(CachedTarget {
                front: CachedImage::take(&mut front),
                scratch: CachedImage::take(&mut scratch),
                width,
                height,
                initialized: false,
            });
        }
        let target = cache.as_mut().unwrap();
        let mut upload = Buffer::new(self, pixels.len(), vk::BufferUsageFlags::TRANSFER_SRC)?;
        upload.write(0, pixels)?;
        self.commands(|d, cmd| unsafe {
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
        })?;
        target.initialized = true;
        Ok(())
    }
    pub fn commit_target(&self) -> Result<(), String> {
        let mut guard = self
            .target_cache
            .lock()
            .map_err(|_| "target cache poisoned")?;
        let target = guard.as_mut().ok_or("no resident target")?;
        std::mem::swap(&mut target.front, &mut target.scratch);
        Ok(())
    }
    pub fn read_target(&self, pixels: &mut [u8]) -> Result<(), String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        let guard = self
            .target_cache
            .lock()
            .map_err(|_| "target cache poisoned")?;
        let target = guard.as_ref().ok_or("no resident target")?;
        if pixels.len() as u64 != u64::from(target.width) * u64::from(target.height) * 4 {
            return Err("target readback extent".into());
        }
        let mut readback = Buffer::new(self, pixels.len(), vk::BufferUsageFlags::TRANSFER_DST)?;
        self.commands(|d, cmd| unsafe {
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
                &copy_region(target.width, target.height),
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
        })?;
        readback.read(0, pixels)
    }
    fn commands(&self, record: impl FnOnce(&ash::Device, vk::CommandBuffer)) -> Result<(), String> {
        let d = &self.device;
        let mut objects = Objects::new(self);
        // SAFETY: every recorded resource is owned by a caller above this frame;
        // fatal completion exits without unwinding any of those owners.
        unsafe {
            objects.pool = d
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(self.family),
                    None,
                )
                .map_err(err("transfer pool"))?;
            let cmd = d
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(objects.pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .map_err(err("transfer command"))?[0];
            d.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default())
                .map_err(err("begin transfer"))?;
            record(d, cmd);
            d.end_command_buffer(cmd).map_err(err("end transfer"))?;
            objects.fence = d
                .create_fence(&vk::FenceCreateInfo::default(), None)
                .map_err(err("transfer fence"))?;
            let commands = [cmd];
            let submit = [vk::SubmitInfo::default().command_buffers(&commands)];
            objects.in_flight = true;
            let mut objects = finish_submission(objects, |objects| {
                d.queue_submit(self.queue, &submit, objects.fence)?;
                d.wait_for_fences(&[objects.fence], true, 5_000_000_000)
            });
            objects.in_flight = false;
        }
        Ok(())
    }
    fn image_objects(
        &self,
        width: u32,
        height: u32,
        format: vk::Format,
        aspect: vk::ImageAspectFlags,
        usage: vk::ImageUsageFlags,
    ) -> Result<Objects<'_>, String> {
        let d = &self.device;
        let mut objects = Objects::new(self);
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
        Ok(objects)
    }
    fn target_objects(&self, width: u32, height: u32) -> Result<Objects<'_>, String> {
        let d = &self.device;
        let mut objects = self.image_objects(
            width,
            height,
            vk::Format::B8G8R8A8_UNORM,
            vk::ImageAspectFlags::COLOR,
            vk::ImageUsageFlags::COLOR_ATTACHMENT,
        )?;
        // SAFETY: local attachment descriptions and owned image view.
        unsafe {
            let att = [vk::AttachmentDescription::default()
                .format(vk::Format::B8G8R8A8_UNORM)
                .samples(vk::SampleCountFlags::TYPE_1)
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
    /// Linear D16_UNORM, at the colour attachment extent. Guest tiling stays in runtime.
    pub pixels: &'a [u8],
    /// GFX7 CompareFrag and Vulkan CompareOp have the same 0..7 order.
    pub compare: u32,
    pub write: bool,
}

pub struct Draw<'a> {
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
    pub blend: bool,
    pub blend_alpha_src: bool,
    pub depth_buffer: Option<DepthBuffer<'a>>,
}

/// A coherent host-visible buffer. Only checked copies expose mapped memory.
pub struct Buffer<'a> {
    vk: &'a Vk,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    size: usize,
    address: u64,
    generation: u64,
    recycle: bool,
}
impl<'a> Buffer<'a> {
    fn new(gpu: &'a Vk, size: usize, usage: vk::BufferUsageFlags) -> Result<Self, String> {
        let d = &gpu.device;
        // SAFETY: owned handles and requirements obtained from this device.
        unsafe {
            let buffer = d
                .create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(size as u64)
                        .usage(usage)
                        .sharing_mode(vk::SharingMode::EXCLUSIVE),
                    None,
                )
                .map_err(err("buffer"))?;
            let req = d.get_buffer_memory_requirements(buffer);
            let Some(ty) = (0..gpu.memory.memory_type_count).find(|i| {
                req.memory_type_bits & (1 << i) != 0
                    && gpu.memory.memory_types[*i as usize]
                        .property_flags
                        .contains(
                            vk::MemoryPropertyFlags::HOST_VISIBLE
                                | vk::MemoryPropertyFlags::HOST_COHERENT,
                        )
            }) else {
                d.destroy_buffer(buffer, None);
                return Err("coherent buffer memory unavailable".into());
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
            let address = if usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS) {
                gpu.bda.get_buffer_device_address(
                    &vk::BufferDeviceAddressInfo::default().buffer(buffer),
                )
            } else {
                0
            };
            Ok(Self {
                vk: gpu,
                buffer,
                memory,
                size,
                address,
                generation: NEXT_BUFFER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                recycle: false,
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
    pub fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), String> {
        if offset
            .checked_add(bytes.len())
            .is_none_or(|end| end > self.size)
        {
            return Err("buffer write extent".into());
        }
        // SAFETY: mapped extent and source are checked, copy is synchronous, then unmapped.
        unsafe {
            let p = self
                .vk
                .device
                .map_memory(self.memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                .map_err(err("map write"))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>().add(offset), bytes.len());
            self.vk.device.unmap_memory(self.memory);
        }
        Ok(())
    }
    /// Compare exact page bytes, then map once and upload only changed pages.
    /// No hash collision or unreported guest write can make a page look clean.
    pub fn write_changes(
        &mut self,
        offset: usize,
        bytes: &[u8],
        previous: &[u8],
    ) -> Result<usize, String> {
        if offset
            .checked_add(bytes.len())
            .is_none_or(|end| end > self.size)
        {
            return Err("buffer diff extent".into());
        }
        let changed: Vec<_> = bytes
            .chunks(16384)
            .enumerate()
            .filter_map(|(i, new)| {
                (previous.get(i * 16384..i * 16384 + new.len()) != Some(new))
                    .then_some((i * 16384, new))
            })
            .collect();
        if changed.is_empty() {
            return Ok(0);
        }
        let copied = changed.iter().map(|(_, b)| b.len()).sum();
        // SAFETY: all ranges are bounded above and caller has completed GPU work.
        unsafe {
            let p = self
                .vk
                .device
                .map_memory(self.memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                .map_err(err("map diff"))?;
            for (at, data) in changed {
                std::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    p.cast::<u8>().add(offset + at),
                    data.len(),
                );
            }
            self.vk.device.unmap_memory(self.memory);
        }
        Ok(copied)
    }
    pub fn read(&mut self, offset: usize, bytes: &mut [u8]) -> Result<(), String> {
        if offset
            .checked_add(bytes.len())
            .is_none_or(|end| end > self.size)
        {
            return Err("buffer read extent".into());
        }
        // SAFETY: caller synchronizes GPU completion; mapped range is checked and copied.
        unsafe {
            let p = self
                .vk
                .device
                .map_memory(self.memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                .map_err(err("map read"))?;
            std::ptr::copy_nonoverlapping(
                p.cast::<u8>().add(offset),
                bytes.as_mut_ptr(),
                bytes.len(),
            );
            self.vk.device.unmap_memory(self.memory);
        }
        Ok(())
    }
}
impl Drop for Buffer<'_> {
    fn drop(&mut self) {
        if self.recycle {
            if let Ok(mut cache) = self.vk.heap_cache.lock() {
                let raw = CachedBuffer {
                    buffer: self.buffer,
                    memory: self.memory,
                    size: self.size,
                    address: self.address,
                    generation: self.generation,
                };
                if let Some(old) = cache.replace(raw) {
                    unsafe {
                        old.destroy(&self.vk.device);
                    }
                }
                return;
            }
        }
        unsafe {
            self.vk.device.destroy_buffer(self.buffer, None);
            self.vk.device.free_memory(self.memory, None);
        }
    }
}
impl Drop for Vk {
    fn drop(&mut self) {
        unsafe {
            // Every submitted draw completed synchronously, or the process
            // exited with retained ownership at the completion boundary.
            if let Some(heap) = self.heap_cache.get_mut().ok().and_then(Option::take) {
                heap.destroy(&self.device);
            }
            if let Some(target) = self.target_cache.get_mut().ok().and_then(Option::take) {
                target.destroy(&self.device);
            }
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}
struct Objects<'a> {
    gpu: &'a Vk,
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    renderpass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    shaders: Vec<vk::ShaderModule>,
    pool: vk::CommandPool,
    fence: vk::Fence,
    in_flight: bool,
}
impl<'a> Objects<'a> {
    fn new(gpu: &'a Vk) -> Self {
        Self {
            gpu,
            image: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            view: vk::ImageView::null(),
            renderpass: vk::RenderPass::null(),
            framebuffer: vk::Framebuffer::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            shaders: Vec::new(),
            pool: vk::CommandPool::null(),
            fence: vk::Fence::null(),
            in_flight: false,
        }
    }
}
impl Drop for Objects<'_> {
    fn drop(&mut self) {
        unsafe {
            let d = &self.gpu.device;
            if self.in_flight {
                // Also fail-stop if an unexpected unwind reaches this guard.
                fatal_in_flight(vk::Result::NOT_READY);
            }
            d.destroy_fence(self.fence, None);
            d.destroy_command_pool(self.pool, None);
            d.destroy_pipeline(self.pipeline, None);
            for s in &self.shaders {
                d.destroy_shader_module(*s, None);
            }
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_framebuffer(self.framebuffer, None);
            d.destroy_render_pass(self.renderpass, None);
            d.destroy_image_view(self.view, None);
            d.destroy_image(self.image, None);
            d.free_memory(self.memory, None);
        }
    }
}

static NEXT_BUFFER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
struct CachedBuffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    size: usize,
    address: u64,
    generation: u64,
}
impl CachedBuffer {
    unsafe fn destroy(self, d: &ash::Device) {
        unsafe {
            d.destroy_buffer(self.buffer, None);
            d.free_memory(self.memory, None);
        }
    }
}
struct CachedImage {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    renderpass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
}
impl CachedImage {
    fn take(o: &mut Objects<'_>) -> Self {
        Self {
            image: std::mem::replace(&mut o.image, vk::Image::null()),
            memory: std::mem::replace(&mut o.memory, vk::DeviceMemory::null()),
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
    width: u32,
    height: u32,
    initialized: bool,
}
impl CachedTarget {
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
mod tests {
    use super::*;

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
                buffer: vk::Buffer::null(),
                memory: vk::DeviceMemory::null(),
                size: 16384,
                address: 16384,
                generation: 0,
                recycle: false,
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
    fn teardown_test_device() -> Vk {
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
                _entry: entry,
                instance,
                device,
                queue: vk::Queue::null(),
                family: 0,
                memory: Default::default(),
                limits: Default::default(),
                submission: Default::default(),
                heap_cache: Default::default(),
                target_cache: Default::default(),
                bda,
                name: String::new(),
                fragment_quads: false,
            }
        }
    }
}
