// SPDX-License-Identifier: BSD-2-Clause
//! Bounded CPU preparation lookups. Owners keep handles/immutable inputs alive.
use super::*;
use std::{collections::VecDeque, sync::Arc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreparationCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}
impl PreparationCacheStats {
    pub fn delta(self, old: Self) -> Self {
        Self {
            hits: self.hits - old.hits,
            misses: self.misses - old.misses,
            evictions: self.evictions - old.evictions,
        }
    }
}

pub(super) struct Cache<K, V, const N: usize> {
    entries: VecDeque<(K, V)>,
    pub stats: PreparationCacheStats,
}
impl<K, V, const N: usize> Default for Cache<K, V, N> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            stats: PreparationCacheStats::default(),
        }
    }
}
impl<K: PartialEq, V: Clone, const N: usize> Cache<K, V, N> {
    pub fn clear(&mut self) {
        self.stats.evictions += self.entries.len() as u64;
        self.entries.clear();
    }
    pub fn get(&mut self, key: &K) -> Option<V> {
        if let Some((_, value)) = self.entries.iter().find(|(k, _)| k == key) {
            self.stats.hits += 1;
            Some(value.clone())
        } else {
            self.stats.misses += 1;
            None
        }
    }
    pub fn insert(&mut self, key: K, value: V) {
        assert!(N > 0);
        if self.entries.len() == N {
            self.entries.pop_front();
            self.stats.evictions += 1;
        }
        self.entries.push_back((key, value));
    }
}

// Pointer equality is exact only while this cache retains the immutable Arc.
// A new allocation (even of equal words) falls back to the full-content cache.
#[derive(Clone)]
pub(super) struct ShaderIdentity(pub Arc<[u32]>);
impl PartialEq for ShaderIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FramebufferKey {
    pub color: vk::ImageView,
    pub depth: vk::ImageView,
    /// Colour attachment format; selects the render pass with `format`.
    pub colour_format: vk::Format,
    pub format: vk::Format,
    pub width: u32,
    pub height: u32,
}

pub(super) struct RenderPass {
    device: ash::Device,
    pub handle: vk::RenderPass,
}
impl RenderPass {
    /// Takes ownership of `handle`, destroyed with the last reference.
    pub(super) fn new(device: ash::Device, handle: vk::RenderPass) -> Self {
        Self { device, handle }
    }
}
impl Drop for RenderPass {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_render_pass(self.handle, None);
        }
    }
}
impl Vk {
    #[cfg(test)]
    pub(super) fn depth_renderpass(&self, format: vk::Format) -> Result<Arc<RenderPass>, String> {
        self.depth_renderpass_for(ColourFormat::Bgra8.vk(), format)
    }
    pub(super) fn depth_renderpass_for(
        &self,
        colour: vk::Format,
        format: vk::Format,
    ) -> Result<Arc<RenderPass>, String> {
        let mut cache = self
            .depth_renderpasses
            .lock()
            .map_err(|_| "renderpass cache poisoned")?;
        if let Some(pass) = cache.get(&(colour, format)) {
            return Ok(pass);
        }
        // READ: graphics/vulkan/src/pipeline.rs PipelineKey::new keys the
        // colour and depth attachment formats. This constructor fixes all
        // remaining recipe inputs:
        // LOAD/STORE including stencil, GENERAL, one sample/subpass/layer,
        // no dependencies, extensions, resolves or input attachments.
        let att = [colour, format].map(|format| {
            vk::AttachmentDescription::default()
                .format(format)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::LOAD)
                .stencil_store_op(vk::AttachmentStoreOp::STORE)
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
        let handle = unsafe {
            self.device.create_render_pass(
                &vk::RenderPassCreateInfo::default()
                    .attachments(&att)
                    .subpasses(&sub),
                None,
            )
        }
        .map_err(err("depth render pass"))?;
        let pass = Arc::new(RenderPass {
            device: self.device.clone(),
            handle,
        });
        cache.insert((colour, format), pass.clone());
        Ok(pass)
    }
    pub(super) fn depth_framebuffer(
        &self,
        batch: &mut Batch,
        key: FramebufferKey,
    ) -> Result<(Arc<RenderPass>, vk::Framebuffer), String> {
        if let Some(found) = batch.framebuffers.get(&key) {
            return Ok(found);
        }
        let pass = self.depth_renderpass_for(key.colour_format, key.format)?;
        let mut attachment = Objects::new(self);
        attachment.shared_renderpass = Some(pass.clone());
        attachment.framebuffer = unsafe {
            self.device.create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(pass.handle)
                    .attachments(&[key.color, key.depth])
                    .width(key.width)
                    .height(key.height)
                    .layers(1),
                None,
            )
        }
        .map_err(err("batch depth framebuffer"))?;
        let framebuffer = attachment.framebuffer;
        // Owners outlive lookups, including eviction, failed preparation,
        // cancellation of an unfinished tail and valid-prefix recovery.
        batch.owners.push(attachment);
        batch.framebuffers.insert(key, (pass.clone(), framebuffer));
        Ok((pass, framebuffer))
    }
    /// Shader identity, depth render pass, then batch framebuffer counters.
    pub fn preparation_stats(&self) -> [PreparationCacheStats; 3] {
        // Release each guard before acquiring another: draw preparation can
        // acquire the render-pass cache while it owns the batch mutex.
        let shaders = self
            .pipelines
            .lock()
            .expect("pipeline cache poisoned")
            .shader_identities
            .stats;
        let passes = self
            .depth_renderpasses
            .lock()
            .expect("renderpass cache poisoned")
            .stats;
        let framebuffers = self
            .lane
            .batch
            .lock()
            .expect("batch poisoned")
            .framebuffers
            .stats;
        [shaders, passes, framebuffers]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identities_retain_allocations_and_changed_words_miss() {
        let words: Arc<[u32]> = vec![1, 2, 3].into();
        let weak = Arc::downgrade(&words);
        let mut cache = Cache::<_, _, 2>::default();
        cache.insert(ShaderIdentity(words.clone()), 7);
        assert_eq!(cache.get(&ShaderIdentity(words.clone())), Some(7));
        assert_eq!(cache.get(&ShaderIdentity(vec![1, 2, 4].into())), None);
        assert_eq!(cache.get(&ShaderIdentity(vec![1, 2, 3].into())), None);
        drop(words);
        assert!(weak.upgrade().is_some());
        cache.insert(ShaderIdentity(vec![4].into()), 8);
        cache.insert(ShaderIdentity(vec![5].into()), 9);
        assert!(weak.upgrade().is_none());
        assert_eq!(
            cache.stats,
            PreparationCacheStats {
                hits: 1,
                misses: 2,
                evictions: 1
            }
        );
    }
    #[test]
    fn depth_formats_and_every_framebuffer_input_miss_independently() {
        use ash::vk::Handle;
        let mut passes = Cache::<_, _, 2>::default();
        passes.insert(vk::Format::D16_UNORM, 1);
        assert_eq!(passes.get(&vk::Format::D16_UNORM), Some(1));
        assert_eq!(passes.get(&vk::Format::D32_SFLOAT), None);
        assert_eq!(passes.get(&vk::Format::D32_SFLOAT_S8_UINT), None);
        let key = FramebufferKey {
            color: vk::ImageView::from_raw(1),
            depth: vk::ImageView::from_raw(2),
            colour_format: vk::Format::B8G8R8A8_UNORM,
            format: vk::Format::D16_UNORM,
            width: 32,
            height: 16,
        };
        let mut cache = Cache::<_, _, 1>::default();
        cache.insert(key, 3);
        assert_eq!(cache.get(&key), Some(3));
        for changed in [
            FramebufferKey {
                color: vk::ImageView::from_raw(3),
                ..key
            },
            FramebufferKey {
                depth: vk::ImageView::from_raw(3),
                ..key
            },
            FramebufferKey {
                format: vk::Format::D32_SFLOAT,
                ..key
            },
            FramebufferKey {
                colour_format: vk::Format::R16G16B16A16_SFLOAT,
                ..key
            },
            FramebufferKey { width: 64, ..key },
            FramebufferKey { height: 32, ..key },
        ] {
            assert_eq!(cache.get(&changed), None);
        }
        cache.insert(FramebufferKey { width: 64, ..key }, 4);
        assert_eq!(cache.get(&key), None);
        assert_eq!(cache.stats.evictions, 1);
        let live = FramebufferKey { width: 64, ..key };
        assert_eq!(cache.get(&live), Some(4));
        cache.clear();
        assert_eq!(
            cache.get(&live),
            None,
            "retired image views must miss even if handles are recycled"
        );
        assert_eq!(cache.stats.evictions, 2);
    }
}
