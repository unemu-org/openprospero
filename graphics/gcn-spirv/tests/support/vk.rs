// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! A headless Vulkan compute runner for the differential test: one module, storage
//! buffers in, one workgroup dispatched, the last buffer read back. No window, no surface.
//! On macOS it runs on MoltenVK (portability enumeration); elsewhere on any Vulkan 1.1
//! driver with `shaderInt64`.

use std::ffi::CStr;

use ash::vk;

/// Guest memory for [`Vk::run_mem`]: the buffer's words and the patch to apply with its
/// device address.
pub type Guest<'a> = (&'a mut Vec<u32>, &'a dyn Fn(u64, &mut [u32]));

pub struct Vk {
    _entry: ash::Entry,
    instance: ash::Instance,
    device: ash::Device,
    queue: vk::Queue,
    family: u32,
    memory: vk::PhysicalDeviceMemoryProperties,
    bda: ash::khr::buffer_device_address::Device,
    pub name: String,
}

fn err(what: &str) -> impl Fn(vk::Result) -> String + '_ {
    move |e| format!("{what}: {e:?}")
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
            let pd = *instance
                .enumerate_physical_devices()
                .map_err(err("physical devices"))?
                .first()
                .ok_or("no Vulkan device")?;
            let props = instance.get_physical_device_properties(pd);
            let name = CStr::from_ptr(props.device_name.as_ptr())
                .to_string_lossy()
                .into_owned();
            let feats = instance.get_physical_device_features(pd);
            if feats.shader_int64 == 0 {
                return Err(format!("{name}: no shaderInt64"));
            }
            let family = instance
                .get_physical_device_queue_family_properties(pd)
                .iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::COMPUTE))
                .ok_or("no compute queue")? as u32;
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
            let enabled = vk::PhysicalDeviceFeatures::default().shader_int64(true);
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
            Ok(Vk {
                _entry: entry,
                instance,
                device,
                queue,
                family,
                memory,
                bda,
                name,
            })
        }
    }

    /// Run `spirv` as one 64-invocation workgroup with `inputs` bound at 0.. and an
    /// output buffer of `out_words` zeroed words bound after them; return the output.
    pub fn run(
        &self,
        spirv: &[u32],
        inputs: &[&[u32]],
        out_words: usize,
    ) -> Result<Vec<u32>, String> {
        self.run_mem(spirv, inputs, out_words, None)
    }

    /// [`Vk::run`] with guest memory (port 8d): `mem` is uploaded to a buffer with a device
    /// address, bound after the output; `fix` is called with that address to patch `mem`
    /// before the upload (absolute addresses in the page table), and `mem` holds the
    /// buffer's contents after the dispatch.
    pub fn run_mem(
        &self,
        spirv: &[u32],
        inputs: &[&[u32]],
        out_words: usize,
        mut mem: Option<Guest<'_>>,
    ) -> Result<Vec<u32>, String> {
        let d = &self.device;
        // SAFETY: as in `new`; all objects are created and destroyed here, and the queue
        // is idle before anything is freed.
        unsafe {
            let mut bufs = Vec::new();
            let mut sizes: Vec<usize> = inputs.iter().map(|i| i.len().max(1)).collect();
            sizes.push(out_words.max(1));
            let mem_at = sizes.len();
            if let Some((m, _)) = &mem {
                sizes.push(m.len().max(1));
            }
            for (k, &n) in sizes.iter().enumerate() {
                let bytes = (n * 4) as u64;
                let is_mem = k == mem_at;
                let usage = if is_mem {
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                } else {
                    vk::BufferUsageFlags::STORAGE_BUFFER
                };
                let b = d
                    .create_buffer(
                        &vk::BufferCreateInfo::default().size(bytes).usage(usage),
                        None,
                    )
                    .map_err(err("buffer"))?;
                let req = d.get_buffer_memory_requirements(b);
                let want =
                    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
                let ty = (0..self.memory.memory_type_count)
                    .find(|&t| {
                        req.memory_type_bits & (1 << t) != 0
                            && self.memory.memory_types[t as usize]
                                .property_flags
                                .contains(want)
                    })
                    .ok_or("no host-visible memory")?;
                let mut flags = vk::MemoryAllocateFlagsInfo::default()
                    .flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
                let mut mai = vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(ty);
                if is_mem {
                    mai = mai.push_next(&mut flags);
                }
                let m = d.allocate_memory(&mai, None).map_err(err("memory"))?;
                d.bind_buffer_memory(b, m, 0).map_err(err("bind"))?;
                let p = d
                    .map_memory(m, 0, bytes, vk::MemoryMapFlags::empty())
                    .map_err(err("map"))? as *mut u32;
                let words = std::slice::from_raw_parts_mut(p, n);
                words.fill(0);
                if let Some(src) = inputs.get(k) {
                    words[..src.len()].copy_from_slice(src);
                }
                if is_mem {
                    if let Some((src, fix)) = &mut mem {
                        let base = self.bda.get_buffer_device_address(
                            &vk::BufferDeviceAddressInfo::default().buffer(b),
                        );
                        fix(base, src);
                        words[..src.len()].copy_from_slice(src);
                    }
                }
                bufs.push((b, m, p, n));
            }
            let binds: Vec<vk::DescriptorSetLayoutBinding> = (0..bufs.len() as u32)
                .map(|i| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(i)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .descriptor_count(1)
                        .stage_flags(vk::ShaderStageFlags::COMPUTE)
                })
                .collect();
            let dsl = d
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&binds),
                    None,
                )
                .map_err(err("set layout"))?;
            let layouts = [dsl];
            let pl = d
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default().set_layouts(&layouts),
                    None,
                )
                .map_err(err("pipeline layout"))?;
            let sm = d
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(spirv), None)
                .map_err(err("shader module"))?;
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(sm)
                .name(c"main");
            let pipe = d
                .create_compute_pipelines(
                    vk::PipelineCache::null(),
                    &[vk::ComputePipelineCreateInfo::default()
                        .stage(stage)
                        .layout(pl)],
                    None,
                )
                .map_err(|(_, e)| format!("pipeline: {e:?}"))?[0];
            let pool_sizes = [vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(bufs.len() as u32)];
            let dp = d
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(1)
                        .pool_sizes(&pool_sizes),
                    None,
                )
                .map_err(err("descriptor pool"))?;
            let set = d
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(dp)
                        .set_layouts(&layouts),
                )
                .map_err(err("descriptor set"))?[0];
            let infos: Vec<[vk::DescriptorBufferInfo; 1]> = bufs
                .iter()
                .map(|(b, ..)| {
                    [vk::DescriptorBufferInfo::default()
                        .buffer(*b)
                        .range(vk::WHOLE_SIZE)]
                })
                .collect();
            let writes: Vec<vk::WriteDescriptorSet> = infos
                .iter()
                .enumerate()
                .map(|(i, info)| {
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(i as u32)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .buffer_info(info)
                })
                .collect();
            d.update_descriptor_sets(&writes, &[]);
            let cp = d
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(self.family),
                    None,
                )
                .map_err(err("command pool"))?;
            let cb = d
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(cp)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .map_err(err("command buffer"))?[0];
            d.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default())
                .map_err(err("begin"))?;
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, pipe);
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::COMPUTE, pl, 0, &[set], &[]);
            d.cmd_dispatch(cb, 1, 1, 1);
            let barrier = vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ);
            d.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &[barrier],
                &[],
                &[],
            );
            d.end_command_buffer(cb).map_err(err("end"))?;
            let cbs = [cb];
            let fence = d
                .create_fence(&vk::FenceCreateInfo::default(), None)
                .map_err(err("fence"))?;
            d.queue_submit(
                self.queue,
                &[vk::SubmitInfo::default().command_buffers(&cbs)],
                fence,
            )
            .map_err(err("submit"))?;
            // The fence first: the output is read and the objects are freed only after
            // the GPU is done with them. If it is not, they are left alone (leaked) rather
            // than freed under a running dispatch.
            d.wait_for_fences(&[fence], true, 10_000_000_000)
                .map_err(err("wait for the dispatch"))?;
            d.device_wait_idle().map_err(err("device idle"))?;
            let out = {
                let (_, _, p, n) = bufs[mem_at - 1];
                std::slice::from_raw_parts(p, n).to_vec()
            };
            if let Some((dst, _)) = &mut mem {
                let (_, _, p, n) = bufs[mem_at];
                let got = std::slice::from_raw_parts(p, n);
                let k = dst.len();
                dst.copy_from_slice(&got[..k]);
            }
            d.destroy_fence(fence, None);
            d.destroy_command_pool(cp, None);
            d.destroy_descriptor_pool(dp, None);
            d.destroy_pipeline(pipe, None);
            d.destroy_shader_module(sm, None);
            d.destroy_pipeline_layout(pl, None);
            d.destroy_descriptor_set_layout(dsl, None);
            for (b, m, ..) in bufs {
                d.unmap_memory(m);
                d.destroy_buffer(b, None);
                d.free_memory(m, None);
            }
            Ok(out)
        }
    }
}

impl Drop for Vk {
    fn drop(&mut self) {
        // SAFETY: the device is idle after every `run`; nothing else uses these handles.
        unsafe {
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}
