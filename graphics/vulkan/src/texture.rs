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
    pub width: u32,
    pub height: u32,
    pub format: i32,
    pub pixels: Arc<[u8]>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureSampler {
    pub linear: bool,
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
        let size = (d.width as usize)
            .checked_mul(d.height as usize)
            .and_then(|n| n.checked_mul(element as usize));
        if d.width == 0 || d.height == 0 || size != Some(d.pixels.len()) {
            return Err("native texture pixel extent mismatch".into());
        }
        if integer != self.sampler.integer
            || (integer && self.sampler.linear)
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
    pub image_hits: u64,
    pub descriptor_sets: u64,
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
    samplers: HashMap<TextureSampler, Arc<Sampler>>,
    pub stats: TextureStats,
}
struct Image {
    objects: Objects,
    staging: CachedBuffer,
    width: u32,
    height: u32,
    ready: AtomicBool,
    id: u64,
    bytes: usize,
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
            .map(|i| i.bytes)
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
        for image in &self.images {
            if image.ready.load(Ordering::Acquire) || !seen.insert(image.id) {
                continue;
            }
            unsafe {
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
                image_barrier(
                    d,
                    cmd,
                    image.objects.image,
                    vk::ImageLayout::UNDEFINED,
                    vk::AccessFlags::empty(),
                    vk::AccessFlags::TRANSFER_WRITE,
                );
                d.cmd_copy_buffer_to_image(
                    cmd,
                    image.staging.buffer,
                    image.objects.image,
                    vk::ImageLayout::GENERAL,
                    &copy_region(image.width, image.height),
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
        }
        let mut cache = self.textures.lock().map_err(|_| "texture cache poisoned")?;
        // Eviction only removes the cache's reference. Prepared draws retain
        // immutable old versions, including ones not submitted to the GPU yet.
        if cache.images.values().map(|i| i.bytes).sum::<usize>() > 128 * 1024 * 1024 {
            cache.images.retain(|_, i| Arc::strong_count(i) > 1);
            cache.samplers.retain(|_, s| Arc::strong_count(s) > 1);
        }
        let mut images = Vec::new();
        let mut samplers = Vec::new();
        for binding in bindings.into_iter().flatten() {
            let data = &binding.data;
            let image = if let Some(image) = cache.images.get(&data.id).cloned() {
                cache.stats.image_hits += 1;
                image
            } else {
                if !self.supports_texture(
                    data.format,
                    binding.sampler.linear,
                    data.width,
                    data.height,
                ) {
                    return Err("native texture device capability mismatch".into());
                }
                let objects = self.image_objects(
                    data.width,
                    data.height,
                    vk::Format::from_raw(data.format),
                    vk::ImageAspectFlags::COLOR,
                    vk::ImageUsageFlags::SAMPLED,
                )?;
                let mut upload =
                    Buffer::new(self, data.pixels.len(), vk::BufferUsageFlags::TRANSFER_SRC)?;
                // This buffer is new and never referenced by a command. Fill
                // it directly, including NPOT byte extents, rather than enqueue
                // a mutable heap upload that cancellation could remove.
                unsafe {
                    let ptr = self
                        .device
                        .map_memory(
                            upload.memory,
                            0,
                            vk::WHOLE_SIZE,
                            vk::MemoryMapFlags::empty(),
                        )
                        .map_err(err("texture staging map"))?;
                    std::ptr::copy_nonoverlapping(
                        data.pixels.as_ptr(),
                        ptr.cast::<u8>(),
                        data.pixels.len(),
                    );
                    self.device.unmap_memory(upload.memory);
                }
                let staging = CachedBuffer {
                    buffer: std::mem::replace(&mut upload.buffer, vk::Buffer::null()),
                    memory: std::mem::replace(&mut upload.memory, vk::DeviceMemory::null()),
                    size: upload.size,
                    address: 0,
                    generation: 0,
                };
                let image = Arc::new(Image {
                    objects,
                    staging,
                    width: data.width,
                    height: data.height,
                    ready: AtomicBool::new(false),
                    id: data.id,
                    bytes: data.pixels.len(),
                });
                cache.images.insert(data.id, image.clone());
                cache.stats.images_created += 1;
                cache.stats.uploaded_bytes += data.pixels.len() as u64;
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
                let filter = if config.linear {
                    vk::Filter::LINEAR
                } else {
                    vk::Filter::NEAREST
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
                            .min_filter(filter)
                            .mag_filter(filter)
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
    fn malformed_texture_extent_and_typed_sampler_are_rejected_before_upload() {
        let mut b = TextureBinding {
            data: Arc::new(TextureData {
                id: 1,
                width: 3,
                height: 1,
                format: texture_format(8, 4, 0).unwrap(),
                pixels: vec![0; 12].into(),
            }),
            sampler: TextureSampler {
                linear: true,
                address: [0, 6],
                border: 2,
                integer: false,
            },
        };
        b.validate().unwrap();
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
        b.validate().unwrap();
        b.sampler.address[1] = 3;
        assert!(b.validate().is_err());
    }
}
