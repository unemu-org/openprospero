// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Immutable sampled-image versions. Prepared draws retain images, samplers,
//! descriptor pools and upload buffers through the confirmed submission fence.
use super::*;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Clone, Debug)]
/// An immutable image version. IDs must be unique across versions and devices;
/// neither its metadata nor pixels may change while an ID is reused.
pub struct TextureData {
    pub id: u64,
    /// Stable logical surface identity, shared by immutable content versions.
    pub allocation: u64,
    /// All converted components are zero or have magnitude in [2^-30, 2^30].
    pub bounded: bool,
    pub width: u32,
    pub height: u32,
    pub format: i32,
    pub pixels: Arc<[u8]>,
    pub tiled: Option<TiledData>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureSampler {
    /// Zero disables anisotropy; otherwise the exact GFX7 1/2/4/8/16 ratio.
    pub max_anisotropy: u32,
    /// Minification filter; false selects nearest.
    pub linear: bool,
    /// Magnification filter, independent of minification.
    pub mag_linear: bool,
    pub address: [u32; 2],
    pub border: u32,
    pub integer: bool,
}
#[derive(Clone, Debug)]
pub struct TextureBinding {
    pub data: Arc<TextureData>,
    pub sampler: TextureSampler,
}
impl TextureBinding {
    fn validate(&self) -> Result<(), String> {
        let d = &self.data;
        let mut layout = None;
        for bits in [8, 16, 32] {
            for components in [1, 2, 4] {
                for number in [0, 1, 4, 5, 7] {
                    if texture_format(bits, components, number) == Some(d.format) {
                        layout = Some((bits / 8 * components, matches!(number, 4 | 5)));
                    }
                }
            }
        }
        let Some((element, integer)) = layout else {
            return Err("unsupported native texture format".into());
        };
        if let Some(t) = &d.tiled {
            if t.imported
                .is_some_and(|r| !r.is_word_aligned() || !r.len().is_multiple_of(4))
            {
                return Err("native import alignment".into());
            }
            t.plan
                .key(if t.plan.conversion.is_some() { 2 } else { 0 })?;
        }
        let size = (d.width as usize)
            .checked_mul(d.height as usize)
            .and_then(|n| n.checked_mul(element as usize));
        if d.width == 0
            || d.height == 0
            || size
                != Some(
                    d.tiled
                        .as_ref()
                        .map_or(d.pixels.len(), |t| t.plan.output_bytes()),
                )
        {
            return Err("native texture pixel extent mismatch".into());
        }
        if let Some(t) = &d.tiled {
            t.plan
                .key(if t.plan.conversion.is_some() { 2 } else { 0 })?;
            if t.imported.map_or(t.bytes.len(), |r| r.len()) != t.plan.tiled_bytes()
                || t.plan.width != d.width
                || t.plan.height != d.height
                || t.plan.slices != 1
                || !Arc::ptr_eq(&t.bytes, &d.pixels)
            {
                return Err("native tiled source extent".into());
            }
            if (t.plan.conversion.is_none() && !t.lookup.is_empty())
                || t.plan
                    .conversion
                    .is_some_and(|c| c.lookup && t.lookup.len() != 1usize << c.bits)
            {
                return Err("native tiled conversion lookup".into());
            }
        }
        if integer != self.sampler.integer
            || (integer
                && (self.sampler.linear
                    || self.sampler.mag_linear
                    || self.sampler.max_anisotropy != 0))
            || !matches!(self.sampler.max_anisotropy, 0 | 1 | 2 | 4 | 8 | 16)
            || self.sampler.border > 2
            || self
                .sampler
                .address
                .iter()
                .any(|m| !matches!(m, 0 | 1 | 2 | 6))
        {
            return Err("unsupported native texture sampler".into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct TextureStats {
    pub images_created: u64,
    pub images_updated: u64,
    pub image_evictions: u64,
    pub image_hits: u64,
    pub descriptor_sets: u64,
    pub descriptor_updates: u64,
    pub uploaded_bytes: u64,
}

pub fn texture_format(bits: u32, components: u32, number: u32) -> Option<i32> {
    use vk::Format as F;
    let f = match (bits, number) {
        (8, 0) => [F::R8_UNORM, F::R8G8_UNORM, F::R8G8B8A8_UNORM],
        (8, 1) => [F::R8_SNORM, F::R8G8_SNORM, F::R8G8B8A8_SNORM],
        (8, 4) => [F::R8_UINT, F::R8G8_UINT, F::R8G8B8A8_UINT],
        (8, 5) => [F::R8_SINT, F::R8G8_SINT, F::R8G8B8A8_SINT],
        (16, 0) => [F::R16_UNORM, F::R16G16_UNORM, F::R16G16B16A16_UNORM],
        (16, 1) => [F::R16_SNORM, F::R16G16_SNORM, F::R16G16B16A16_SNORM],
        (16, 4) => [F::R16_UINT, F::R16G16_UINT, F::R16G16B16A16_UINT],
        (16, 5) => [F::R16_SINT, F::R16G16_SINT, F::R16G16B16A16_SINT],
        (16, 7) => [F::R16_SFLOAT, F::R16G16_SFLOAT, F::R16G16B16A16_SFLOAT],
        (32, 4) => [F::R32_UINT, F::R32G32_UINT, F::R32G32B32A32_UINT],
        (32, 5) => [F::R32_SINT, F::R32G32_SINT, F::R32G32B32A32_SINT],
        (32, 7) => [F::R32_SFLOAT, F::R32G32_SFLOAT, F::R32G32B32A32_SFLOAT],
        _ => return None,
    };
    Some(
        f[match components {
            1 => 0,
            2 => 1,
            4 => 2,
            _ => return None,
        }]
        .as_raw(),
    )
}
pub(super) fn formats() -> Vec<i32> {
    let mut v = Vec::new();
    for b in [8, 16, 32] {
        for c in [1, 2, 4] {
            for n in [0, 1, 4, 5, 7] {
                if let Some(f) = texture_format(b, c, n) {
                    v.push(f);
                }
            }
        }
    }
    v
}
#[derive(Default)]
pub(super) struct Textures {
    images: HashMap<u64, Arc<Image>>,
    used: HashMap<u64, u64>,
    clock: u64,
    samplers: HashMap<TextureSampler, Arc<Sampler>>,
    pub stats: TextureStats,
}
struct Image {
    objects: Objects,
    staging: CachedBuffer,
    gpu: Option<GpuImage>,
    uploaded_raw: usize,
    width: u32,
    height: u32,
    format: i32,
    allocation: u64,
    pixels: Arc<[u8]>,
    regions: Vec<vk::BufferImageCopy>,
    initialized: bool,
    ready: AtomicBool,
    id: u64,
    bytes: usize,
}
struct GpuImage {
    device: ash::Device,
    linear: CachedBuffer,
    lookup: CachedBuffer,
    dispatch: super::tiling::SurfaceDispatch,
}
impl Drop for GpuImage {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_buffer(self.linear.buffer, None);
            self.device.free_memory(self.linear.memory, None);
            self.device.destroy_buffer(self.lookup.buffer, None);
            self.device.free_memory(self.lookup.memory, None);
        }
    }
}
impl Image {
    fn uploaded_bytes(&self) -> usize {
        if self.gpu.is_some() {
            return self.uploaded_raw;
        }
        let row = self.bytes / self.height as usize;
        self.regions
            .iter()
            .map(|r| r.image_extent.height as usize * row)
            .sum()
    }
}
fn changed_rows(data: &TextureData, previous: Option<&[u8]>) -> Vec<vk::BufferImageCopy> {
    let row = data.pixels.len() / data.height as usize;
    let mut regions: Vec<vk::BufferImageCopy> = Vec::new();
    for y in 0..data.height as usize {
        if previous
            .is_some_and(|p| p[y * row..(y + 1) * row] == data.pixels[y * row..(y + 1) * row])
        {
            continue;
        }
        if let Some(last) = regions
            .last_mut()
            .filter(|r| r.image_offset.y + r.image_extent.height as i32 == y as i32)
        {
            last.image_extent.height += 1;
        } else {
            let mut r = copy_region(data.width, 1)[0];
            r.buffer_offset = (y * row) as u64;
            r.image_offset.y = y as i32;
            regions.push(r);
        }
    }
    regions
}
impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            self.objects
                .device
                .destroy_buffer(self.staging.buffer, None);
            self.objects.device.free_memory(self.staging.memory, None);
        }
    }
}
struct Sampler {
    device: ash::Device,
    handle: vk::Sampler,
}
impl Drop for Sampler {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_sampler(self.handle, None);
        }
    }
}
pub(super) struct Descriptors {
    device: ash::Device,
    pool: vk::DescriptorPool,
    sets: [vk::DescriptorSet; 2],
    images: Vec<Arc<Image>>,
    _samplers: Vec<Arc<Sampler>>,
}
impl Drop for Descriptors {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_descriptor_pool(self.pool, None);
        }
    }
}
impl Descriptors {
    pub fn pending_bytes(&self, seen: &mut HashSet<u64>) -> usize {
        self.images
            .iter()
            .filter(|i| !i.ready.load(Ordering::Acquire) && seen.insert(i.id))
            .map(|i| i.uploaded_bytes())
            .sum()
    }
    pub unsafe fn bind(&self, d: &ash::Device, cmd: vk::CommandBuffer, layout: vk::PipelineLayout) {
        unsafe {
            d.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                0,
                &self.sets,
                &[],
            );
        }
    }
    pub unsafe fn uploads(&self, d: &ash::Device, cmd: vk::CommandBuffer, seen: &mut HashSet<u64>) {
        unsafe { self.uploads_timed(d, cmd, seen, None) }
    }
    pub unsafe fn uploads_timed(
        &self,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        seen: &mut HashSet<u64>,
        mut timer: Option<&mut super::tiling::SurfaceTimer>,
    ) {
        for image in &self.images {
            if image.ready.load(Ordering::Acquire) || !seen.insert(image.id) {
                continue;
            }
            unsafe {
                let host = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::HOST_WRITE)
                    .dst_access_mask(
                        vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::SHADER_READ,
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
                image_barrier(
                    d,
                    cmd,
                    image.objects.image,
                    if image.initialized {
                        vk::ImageLayout::GENERAL
                    } else {
                        vk::ImageLayout::UNDEFINED
                    },
                    if image.initialized {
                        vk::AccessFlags::SHADER_READ
                    } else {
                        vk::AccessFlags::empty()
                    },
                    vk::AccessFlags::TRANSFER_WRITE,
                );
                let source = if let Some(gpu) = &image.gpu {
                    gpu.dispatch.record_timed(d, cmd, timer.as_deref_mut());
                    gpu.linear.buffer
                } else {
                    image.staging.buffer
                };
                d.cmd_copy_buffer_to_image(
                    cmd,
                    source,
                    image.objects.image,
                    vk::ImageLayout::GENERAL,
                    &image.regions,
                );
                image_barrier(
                    d,
                    cmd,
                    image.objects.image,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::SHADER_READ,
                );
            }
        }
    }
    pub fn completed(&self) {
        for i in &self.images {
            i.ready.store(true, Ordering::Release);
        }
    }
}
impl Vk {
    pub fn texture_stats(&self) -> TextureStats {
        self.textures.lock().unwrap().stats
    }
    pub fn supports_texture(&self, format: i32, linear: bool, width: u32, height: u32) -> bool {
        width > 0
            && height > 0
            && width <= self.limits.max_image_dimension2_d
            && height <= self.limits.max_image_dimension2_d
            && self.sampled_formats.get(&format).is_some_and(|f| {
                f.contains(
                    vk::FormatFeatureFlags::SAMPLED_IMAGE
                        | vk::FormatFeatureFlags::TRANSFER_SRC
                        | vk::FormatFeatureFlags::TRANSFER_DST,
                ) && (!linear
                    || (self.limits.sub_texel_precision_bits >= 8
                        && f.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)))
            })
    }
    pub(super) fn texture_descriptors(
        &self,
        bindings: [&[TextureBinding]; 2],
        layouts: [vk::DescriptorSetLayout; 2],
    ) -> Result<Option<Descriptors>, String> {
        let count = bindings.iter().map(|b| b.len()).sum::<usize>();
        if count == 0 {
            return Ok(None);
        }
        for binding in bindings.into_iter().flatten() {
            binding.validate()?;
            if !self.supports_anisotropy(binding.sampler.max_anisotropy) {
                return Err("native sampler anisotropy device capability mismatch".into());
            }
        }
        let mut cache = self.textures.lock().map_err(|_| "texture cache poisoned")?;
        let mut images = Vec::new();
        let mut samplers = Vec::new();
        for binding in bindings.into_iter().flatten() {
            cache.clock += 1;
            let used = cache.clock;
            cache.used.insert(binding.data.id, used);
            let data = &binding.data;
            let image = if let Some(image) = cache.images.get(&data.id).cloned() {
                cache.stats.image_hits += 1;
                image
            } else {
                if !self.supports_texture(
                    data.format,
                    binding.sampler.linear || binding.sampler.mag_linear,
                    data.width,
                    data.height,
                ) {
                    return Err("native texture device capability mismatch".into());
                }
                // A completed image can be updated only when the cache owns
                // its sole reference. Queued, cancelled-but-retained and prefix
                // recovery draws keep their immutable versions alive via Arc.
                let reusable = cache
                    .images
                    .iter()
                    .find(|(_, i)| {
                        i.allocation == data.allocation
                            && i.width == data.width
                            && i.height == data.height
                            && i.format == data.format
                            && i.gpu.is_some() == data.tiled.is_some()
                            && i.staging.size >= data.pixels.len()
                            && Arc::strong_count(i) == 1
                            && i.ready.load(Ordering::Acquire)
                    })
                    .map(|(&id, _)| id);
                let mut image = if let Some(id) = reusable {
                    cache.stats.images_updated += 1;
                    cache.used.remove(&id);
                    cache.images.remove(&id).unwrap()
                } else {
                    let objects = self.image_objects(
                        data.width,
                        data.height,
                        vk::Format::from_raw(data.format),
                        vk::ImageAspectFlags::COLOR,
                        vk::ImageUsageFlags::SAMPLED,
                    )?;
                    let mut upload = Buffer::new(
                        self,
                        data.pixels.len().max(4).next_multiple_of(4),
                        vk::BufferUsageFlags::TRANSFER_SRC
                            | vk::BufferUsageFlags::STORAGE_BUFFER
                            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                    )?;
                    let staging = CachedBuffer {
                        buffer: std::mem::replace(&mut upload.buffer, vk::Buffer::null()),
                        memory: std::mem::replace(&mut upload.memory, vk::DeviceMemory::null()),
                        size: upload.size,
                        address: upload.address,
                        generation: 0,
                    };
                    cache.stats.images_created += 1;
                    Arc::new(Image {
                        objects,
                        staging,
                        gpu: None,
                        uploaded_raw: 0,
                        width: data.width,
                        height: data.height,
                        format: data.format,
                        allocation: data.allocation,
                        pixels: Arc::from([]),
                        regions: Vec::new(),
                        initialized: false,
                        ready: AtomicBool::new(false),
                        id: data.id,
                        bytes: data
                            .tiled
                            .as_ref()
                            .map_or(data.pixels.len(), |t| t.plan.output_bytes()),
                    })
                };
                let unique = Arc::get_mut(&mut image).expect("cache owns idle image exclusively");
                if reusable.is_some() {
                    unique.initialized = true;
                }
                if let Some(tiled) = &data.tiled {
                    if unique.gpu.is_none() {
                        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
                            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
                        let mut linear = Buffer::new(
                            self,
                            tiled.plan.output_bytes().next_multiple_of(4),
                            usage | vk::BufferUsageFlags::TRANSFER_SRC,
                        )?;
                        let mut lookup = Buffer::new(
                            self,
                            (tiled.lookup.len() * 4).max(4),
                            usage | vk::BufferUsageFlags::TRANSFER_DST,
                        )?;
                        if !tiled.lookup.is_empty() {
                            lookup.write(
                                0,
                                &tiled
                                    .lookup
                                    .iter()
                                    .copied()
                                    .flat_map(u32::to_le_bytes)
                                    .collect::<Vec<_>>(),
                            )?;
                        }
                        let dispatch = self.surface_dispatch(
                            &tiled.plan,
                            if tiled.plan.conversion.is_some() {
                                2
                            } else {
                                0
                            },
                            tiled
                                .imported
                                .map_or(unique.staging.address, |r| r.address()),
                            linear.address(),
                            lookup.address(),
                        )?;
                        let take = |b: &mut Buffer<'_>| CachedBuffer {
                            buffer: std::mem::replace(&mut b.buffer, vk::Buffer::null()),
                            memory: std::mem::replace(&mut b.memory, vk::DeviceMemory::null()),
                            size: b.size,
                            address: b.address,
                            generation: 0,
                        };
                        unique.gpu = Some(GpuImage {
                            device: self.device.clone(),
                            linear: take(&mut linear),
                            lookup: take(&mut lookup),
                            dispatch,
                        });
                    }
                    if let Some(import) = tiled.imported {
                        self.validate_import(&import)?;
                        self.imports.lock().unwrap().stats.texture_bytes += import.len() as u64;
                        let g = unique.gpu.as_mut().unwrap();
                        g.dispatch = self.surface_dispatch(
                            &tiled.plan,
                            if tiled.plan.conversion.is_some() {
                                2
                            } else {
                                0
                            },
                            import.address(),
                            g.linear.address,
                            g.lookup.address,
                        )?;
                    }
                    unique.regions = copy_region(data.width, data.height).to_vec();
                    unique.uploaded_raw = 0;
                    if tiled.imported.is_none() {
                        unsafe {
                            let ptr = self
                                .device
                                .map_memory(
                                    unique.staging.memory,
                                    0,
                                    vk::WHOLE_SIZE,
                                    vk::MemoryMapFlags::empty(),
                                )
                                .map_err(err("tiled texture staging map"))?;
                            for (block, bytes) in data.pixels.chunks(256).enumerate() {
                                let at = block * 256;
                                if unique.initialized
                                    && unique.pixels.get(at..at + bytes.len()) == Some(bytes)
                                {
                                    continue;
                                }
                                std::ptr::copy_nonoverlapping(
                                    bytes.as_ptr(),
                                    ptr.cast::<u8>().add(at),
                                    bytes.len(),
                                );
                                unique.uploaded_raw += bytes.len();
                            }
                            self.device.unmap_memory(unique.staging.memory);
                        }
                    }
                    unique.ready.store(false, Ordering::Release);
                } else {
                    unique.regions =
                        changed_rows(data, unique.initialized.then_some(unique.pixels.as_ref()));
                    unique.id = data.id;
                    unique
                        .ready
                        .store(unique.regions.is_empty(), Ordering::Release);
                    // Reused staging is also unreferenced. Preserve whole-row
                    // offsets so Vulkan can copy just the changed row intervals.
                    if !unique.regions.is_empty() {
                        unsafe {
                            let ptr = self
                                .device
                                .map_memory(
                                    unique.staging.memory,
                                    0,
                                    vk::WHOLE_SIZE,
                                    vk::MemoryMapFlags::empty(),
                                )
                                .map_err(err("texture staging map"))?;
                            let row = data.pixels.len() / data.height as usize;
                            for region in &unique.regions {
                                let at = region.buffer_offset as usize;
                                let n = region.image_extent.height as usize * row;
                                std::ptr::copy_nonoverlapping(
                                    data.pixels.as_ptr().add(at),
                                    ptr.cast::<u8>().add(at),
                                    n,
                                );
                            }
                            self.device.unmap_memory(unique.staging.memory);
                        }
                    }
                }
                unique.pixels = data.pixels.clone();
                cache.stats.uploaded_bytes += unique.uploaded_bytes() as u64;
                cache.images.insert(data.id, image.clone());
                image
            };
            let sampler = if let Some(s) = cache.samplers.get(&binding.sampler) {
                s.clone()
            } else {
                let config = binding.sampler;
                let mode = |m| match m {
                    0 => vk::SamplerAddressMode::REPEAT,
                    1 => vk::SamplerAddressMode::MIRRORED_REPEAT,
                    2 => vk::SamplerAddressMode::CLAMP_TO_EDGE,
                    6 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
                    _ => unreachable!("admitted address mode"),
                };
                let filter = |linear| {
                    if linear {
                        vk::Filter::LINEAR
                    } else {
                        vk::Filter::NEAREST
                    }
                };
                let border = match (config.integer, config.border) {
                    (false, 0) => vk::BorderColor::FLOAT_TRANSPARENT_BLACK,
                    (false, 1) => vk::BorderColor::FLOAT_OPAQUE_BLACK,
                    (false, 2) => vk::BorderColor::FLOAT_OPAQUE_WHITE,
                    (true, 0) => vk::BorderColor::INT_TRANSPARENT_BLACK,
                    (true, 1) => vk::BorderColor::INT_OPAQUE_BLACK,
                    (true, 2) => vk::BorderColor::INT_OPAQUE_WHITE,
                    _ => unreachable!("admitted border"),
                };
                let handle = unsafe {
                    self.device.create_sampler(
                        &vk::SamplerCreateInfo::default()
                            .anisotropy_enable(config.max_anisotropy != 0)
                            .max_anisotropy(config.max_anisotropy.max(1) as f32)
                            .min_filter(filter(config.linear))
                            .mag_filter(filter(config.mag_linear))
                            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                            .address_mode_u(mode(config.address[0]))
                            .address_mode_v(mode(config.address[1]))
                            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                            .min_lod(0.0)
                            .max_lod(0.0)
                            .border_color(border),
                        None,
                    )
                }
                .map_err(err("texture sampler"))?;
                let s = Arc::new(Sampler {
                    device: self.device.clone(),
                    handle,
                });
                cache.samplers.insert(config, s.clone());
                s
            };
            images.push(image);
            samplers.push(sampler);
        }
        // Evict oldest idle images individually; clearing all idle objects
        // at the budget boundary caused later recreations of unchanged IDs.
        let mut bytes = cache.images.values().map(|i| i.bytes).sum::<usize>();
        while bytes > 128 * 1024 * 1024 {
            let idle = cache
                .images
                .iter()
                .filter(|(_, i)| Arc::strong_count(i) == 1)
                .min_by_key(|(id, _)| cache.used.get(id).copied().unwrap_or(0))
                .map(|(&id, _)| id);
            let Some(id) = idle else {
                break;
            };
            bytes -= cache.images.remove(&id).unwrap().bytes;
            cache.used.remove(&id);
            cache.stats.image_evictions += 1;
        }
        let sizes = [vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(count as u32)];
        let pool = unsafe {
            self.device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(2)
                    .pool_sizes(&sizes),
                None,
            )
        }
        .map_err(err("texture descriptor pool"))?;
        let mut owned = Descriptors {
            device: self.device.clone(),
            pool,
            sets: [vk::DescriptorSet::null(); 2],
            images,
            _samplers: samplers,
        };
        let sets = unsafe {
            self.device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(&layouts),
            )
        }
        .map_err(err("texture descriptor sets"))?;
        owned.sets.copy_from_slice(&sets);
        let mut at = 0;
        for (stage, b) in bindings.into_iter().enumerate() {
            for slot in 0..b.len() {
                let infos = [vk::DescriptorImageInfo::default()
                    .sampler(owned._samplers[at].handle)
                    .image_view(owned.images[at].objects.view)
                    .image_layout(vk::ImageLayout::GENERAL)];
                let writes = [vk::WriteDescriptorSet::default()
                    .dst_set(sets[stage])
                    .dst_binding(slot as u32)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .image_info(&infos)];
                unsafe {
                    self.device.update_descriptor_sets(&writes, &[]);
                }
                cache.stats.descriptor_updates += 1;
                at += 1;
            }
        }
        cache.stats.descriptor_sets += 2;
        Ok(Some(owned))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_raw_tiled_images_validate_without_component_expansion() {
        use opgpu_tiling::{Layout, RowSize, Surface, Tables};
        let tables = Tables::liverpool(RowSize::Kib2);
        for bits in [8, 16, 32] {
            for components in [1, 2, 4] {
                let layout = Layout::new(
                    &tables,
                    Surface {
                        tile_index: 8,
                        element_bytes: bits / 8 * components,
                        pitch: 64,
                        height: 64,
                    },
                )
                .unwrap();
                let plan = TransferPlan::new(layout, 64, 64, 1).unwrap();
                assert!(plan.conversion.is_none());
                assert_eq!(
                    plan.output_bytes(),
                    64 * 64 * bits as usize / 8 * components as usize
                );
                let pixels: Arc<[u8]> = vec![0; plan.tiled_bytes()].into();
                let mut b = TextureBinding {
                    data: Arc::new(TextureData {
                        id: 1,
                        allocation: 1,
                        bounded: true,
                        width: 64,
                        height: 64,
                        format: texture_format(bits, components, 4).unwrap(),
                        pixels: pixels.clone(),
                        tiled: Some(TiledData {
                            plan,
                            bytes: pixels,
                            imported: None,
                            lookup: Arc::from([]),
                        }),
                    }),
                    sampler: TextureSampler {
                        max_anisotropy: 0,
                        linear: false,
                        mag_linear: false,
                        address: [2, 2],
                        border: 1,
                        integer: true,
                    },
                };
                b.validate().unwrap();
                Arc::make_mut(&mut b.data).tiled.as_mut().unwrap().lookup = Arc::from([0]);
                assert!(b.validate().unwrap_err().contains("lookup"));
            }
        }
    }
    #[test]
    fn sparse_uploads_coalesce_changed_rows_and_preserve_staging_offsets() {
        let mut data = TextureData {
            tiled: None,
            id: 1,
            allocation: 1,
            bounded: true,
            width: 3,
            height: 5,
            format: texture_format(8, 4, 4).unwrap(),
            pixels: vec![0; 60].into(),
        };
        let old = data.pixels.clone();
        let pixels = Arc::make_mut(&mut data.pixels);
        pixels[12] = 1;
        pixels[24] = 2;
        pixels[48] = 3;
        let regions = changed_rows(&data, Some(&old));
        assert_eq!(regions.len(), 2);
        assert_eq!(
            (
                regions[0].buffer_offset,
                regions[0].image_offset.y,
                regions[0].image_extent.height
            ),
            (12, 1, 2)
        );
        assert_eq!(
            (
                regions[1].buffer_offset,
                regions[1].image_offset.y,
                regions[1].image_extent.height
            ),
            (48, 4, 1)
        );
        assert!(changed_rows(&data, Some(&data.pixels)).is_empty());
        let full = changed_rows(&data, None);
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].image_extent.height, 5);
    }
    #[test]
    fn malformed_texture_extent_and_typed_sampler_are_rejected_before_upload() {
        let mut b = TextureBinding {
            data: Arc::new(TextureData {
                tiled: None,
                id: 1,
                allocation: 1,
                bounded: true,
                width: 3,
                height: 1,
                format: texture_format(8, 4, 0).unwrap(),
                pixels: vec![0; 12].into(),
            }),
            sampler: TextureSampler {
                max_anisotropy: 0,
                linear: true,
                mag_linear: true,
                address: [0, 6],
                border: 2,
                integer: false,
            },
        };
        b.validate().unwrap();
        for ratio in [0, 1, 2, 4, 8, 16] {
            b.sampler.max_anisotropy = ratio;
            b.validate().unwrap();
        }
        for ratio in [3, 5, 32] {
            b.sampler.max_anisotropy = ratio;
            assert!(b.validate().is_err());
        }
        b.sampler.max_anisotropy = 0;
        Arc::make_mut(&mut b.data).pixels = vec![0; 11].into();
        assert!(b.validate().unwrap_err().contains("extent"));
        Arc::make_mut(&mut b.data).pixels = vec![0; 12].into();
        Arc::make_mut(&mut b.data).format = texture_format(8, 4, 4).unwrap();
        assert!(b.validate().unwrap_err().contains("sampler"));
        b.sampler.integer = true;
        assert!(
            b.validate().is_err(),
            "integer linear sampling is not Vulkan-valid"
        );
        b.sampler.linear = false;
        assert!(
            b.validate().is_err(),
            "integer magnification filtering is invalid"
        );
        b.sampler.mag_linear = false;
        b.validate().unwrap();
        b.sampler.max_anisotropy = 1;
        assert!(
            b.validate().is_err(),
            "integer anisotropic filtering is invalid"
        );
        b.sampler.max_anisotropy = 0;
        b.sampler.address[1] = 3;
        assert!(b.validate().is_err());
    }
}
