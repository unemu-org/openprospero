// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Idle attachment image allocations; command, framebuffer and recovery owners
//! must all release the image before it enters this pool. No content is cached.
use super::{reuse, vk};
use std::sync::{Arc, Mutex, Weak};

// Each pool has its own bound: depth and retained colour never evict each other.
pub(super) const MAX_IDLE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_IDLE_IMAGES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Key {
    pub width: u32,
    pub height: u32,
    pub format: vk::Format,
    pub aspect: vk::ImageAspectFlags,
    pub usage: vk::ImageUsageFlags,
}

pub(super) struct Image {
    pub image: vk::Image,
    pub memory: vk::DeviceMemory,
    pub bytes: u64,
    pub view: vk::ImageView,
}
impl Image {
    pub unsafe fn destroy(self, device: &ash::Device) {
        unsafe {
            device.destroy_image_view(self.view, None);
            device.destroy_image(self.image, None);
            device.free_memory(self.memory, None);
        }
    }
}

pub(super) type Pool = reuse::Pool<Key, Image>;

pub(super) fn new() -> Arc<Mutex<Pool>> {
    Arc::new(Mutex::new(Pool::new(MAX_IDLE_BYTES, MAX_IDLE_IMAGES)))
}

pub(super) struct Allocation {
    pub key: Key,
    // Idle entries must not keep their own pool or the Vulkan device alive.
    pub pool: Weak<Mutex<Pool>>,
}
impl Allocation {
    /// Called by Objects only after its existing completion/lifetime guard.
    pub unsafe fn release(self, image: Image, device: &ash::Device) {
        if let Some(pool) = self.pool.upgrade() {
            let bytes = image.bytes;
            let removed = pool.lock().unwrap().put(self.key, image, bytes);
            for image in removed {
                unsafe { image.destroy(device) };
            }
        } else {
            unsafe { image.destroy(device) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{image_barrier_aspect, Buffer, DepthFormat, Vk};

    #[test]
    #[ignore = "requires Vulkan; reused D16/D32/D32S8 images load new planes identically to fresh allocations"]
    fn reused_depth_images_replace_all_planes_like_fresh_allocations() {
        let gpu = Vk::new().unwrap();
        for format in [DepthFormat::D16, DepthFormat::D32, DepthFormat::D32S8] {
            if !gpu.supports_depth(format) {
                continue;
            }
            for pooled in [false, true] {
                *gpu.depth_image_pool.lock().unwrap() =
                    Pool::new(if pooled { MAX_IDLE_BYTES } else { 0 }, MAX_IDLE_IMAGES);
                let mut previous = None;
                for pass in 0..3 {
                    let mut expected = if format == DepthFormat::D16 {
                        (1000u16 + pass * 100).to_le_bytes().repeat(16)
                    } else {
                        (0.25f32 * (pass + 1) as f32).to_le_bytes().repeat(16)
                    };
                    if format == DepthFormat::D32S8 {
                        expected.extend(vec![0x31 + pass as u8; 16]);
                    }
                    let mut upload =
                        Buffer::scratch(&gpu, expected.len(), vk::BufferUsageFlags::TRANSFER_SRC)
                            .unwrap();
                    upload.write(0, &expected).unwrap();
                    let mut readback =
                        Buffer::scratch(&gpu, expected.len(), vk::BufferUsageFlags::TRANSFER_DST)
                            .unwrap();
                    let image = gpu
                        .image_objects(
                            4,
                            4,
                            format.vk(),
                            format.aspect(),
                            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
                        )
                        .unwrap();
                    if pooled {
                        if let Some(previous) = previous {
                            assert_eq!(image.image, previous);
                        }
                    }
                    previous = Some(image.image);
                    // Same discard/LOAD/transfer sequence as the production
                    // DepthLoad. Distinct depth AND stencil expose stale data.
                    gpu.commands(|d, cmd| unsafe {
                        image_barrier_aspect(
                            d,
                            cmd,
                            image.image,
                            format.aspect(),
                            vk::ImageLayout::UNDEFINED,
                            vk::AccessFlags::empty(),
                            vk::AccessFlags::TRANSFER_WRITE,
                        );
                        d.cmd_copy_buffer_to_image(
                            cmd,
                            upload.buffer,
                            image.image,
                            vk::ImageLayout::GENERAL,
                            &format.regions(4, 4, 0),
                        );
                        image_barrier_aspect(
                            d,
                            cmd,
                            image.image,
                            format.aspect(),
                            vk::ImageLayout::GENERAL,
                            vk::AccessFlags::TRANSFER_WRITE,
                            vk::AccessFlags::TRANSFER_READ,
                        );
                        d.cmd_copy_image_to_buffer(
                            cmd,
                            image.image,
                            vk::ImageLayout::GENERAL,
                            readback.buffer,
                            &format.regions(4, 4, 0),
                        );
                        d.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::PipelineStageFlags::HOST,
                            vk::DependencyFlags::empty(),
                            &[vk::MemoryBarrier::default()
                                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                .dst_access_mask(vk::AccessFlags::HOST_READ)],
                            &[],
                            &[],
                        );
                    })
                    .unwrap();
                    let mut actual = vec![0; expected.len()];
                    readback.read(0, &mut actual).unwrap();
                    assert_eq!(actual, expected);
                    drop(image);
                }
                assert_eq!(
                    gpu.depth_image_pool.lock().unwrap().stats.hits,
                    if pooled { 2 } else { 0 }
                );
                // Drain before replacing the pool for another format/arm.
                let images: Vec<_> = gpu.depth_image_pool.lock().unwrap().drain().collect();
                for image in images {
                    unsafe { image.destroy(&gpu.device) };
                }
            }
        }
    }
}
