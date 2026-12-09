// SPDX-License-Identifier: BSD-2-Clause
//! Lane-local colour storage. Pending/recovery owners never enter the idle LRU.
use super::*;
use std::collections::VecDeque;

// Seven idle pairs plus the active resident. Retired pairs remain batch-owned
// outside these bounds until all speculative and recovery obligations are over.
const MAX_IDLE: usize = 7;
/// Byte bound on idle (reusable, unreferenced) pairs, counted as the driver's
/// allocation sizes including padding, so large extents cannot keep GiB of
/// UMA memory outside the recording and resident budgets. Celeste's recurring
/// working set is a few 1920x1088 and smaller BGRA pairs (about 17 MB per
/// 1920x1088 pair), so it fits several times over. A pair larger than this is
/// never retained idle. The active resident is not counted: it is in use.
pub(super) const MAX_IDLE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub width: u32,
    pub height: u32,
    pub format: vk::Format,
    pub usage: vk::ImageUsageFlags,
    pub samples: vk::SampleCountFlags,
}
impl Key {
    pub fn colour(width: u32, height: u32, format: ColourFormat) -> Self {
        Self {
            width,
            height,
            format: format.vk(),
            usage: vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
            samples: vk::SampleCountFlags::TYPE_1,
        }
    }
}

pub(super) struct TargetCache {
    pub active: Option<CachedTarget>,
    /// Least recently returned first.
    idle: VecDeque<CachedTarget>,
    /// Sum of `retained_bytes` over `idle`.
    idle_bytes: u64,
    byte_limit: u64,
}
impl Default for TargetCache {
    fn default() -> Self {
        Self {
            active: None,
            idle: VecDeque::new(),
            idle_bytes: 0,
            byte_limit: MAX_IDLE_BYTES,
        }
    }
}
impl TargetCache {
    pub fn take(&mut self, key: Key) -> Option<CachedTarget> {
        let index = self.idle.iter().position(|t| t.key == key)?;
        let target = self.idle.remove(index)?;
        self.idle_bytes -= target.retained_bytes();
        Some(target)
    }
    /// Returns the pairs to destroy: LRU idle evictions until both the entry
    /// and the byte bound hold with `target` added, or `target` itself when it
    /// alone exceeds the byte bound.
    // Call only after GPU observation AND release of every command, framebuffer
    // and prefix-recovery owner. A signalled speculative fence alone is too early.
    pub fn put(&mut self, mut target: CachedTarget) -> Vec<CachedTarget> {
        // Storage only: the next LOAD/clear discards all previous contents and
        // layout, including layouts from cancelled or partially recorded LOADs.
        target.initialized = false;
        let bytes = target.retained_bytes();
        if bytes > self.byte_limit {
            return vec![target];
        }
        let mut evicted = Vec::new();
        while self.idle.len() >= MAX_IDLE || self.idle_bytes > self.byte_limit - bytes {
            let old = self
                .idle
                .pop_front()
                .expect("idle bytes without idle pairs");
            self.idle_bytes -= old.retained_bytes();
            evicted.push(old);
        }
        self.idle_bytes += bytes;
        self.idle.push_back(target);
        evicted
    }
    /// Live budget (memory_budget.rs): returns the LRU pairs to destroy so
    /// the idle bytes fit the new bound. Active and batch-retired pairs are
    /// not in the idle list and are never affected.
    /// Never above `MAX_IDLE_BYTES`.
    pub fn set_byte_limit(&mut self, limit: u64) -> Vec<CachedTarget> {
        self.byte_limit = limit.min(MAX_IDLE_BYTES);
        let mut evicted = Vec::new();
        while self.idle_bytes > self.byte_limit {
            let old = self
                .idle
                .pop_front()
                .expect("idle bytes without idle pairs");
            self.idle_bytes -= old.retained_bytes();
            evicted.push(old);
        }
        evicted
    }
    pub fn idle_bytes(&self) -> u64 {
        self.idle_bytes
    }
    pub fn byte_limit(&self) -> u64 {
        self.byte_limit
    }
    pub fn drain(&mut self) -> impl Iterator<Item = CachedTarget> + '_ {
        self.idle_bytes = 0;
        self.active.take().into_iter().chain(self.idle.drain(..))
    }
    fn drain_idle(&mut self) -> std::collections::vec_deque::Drain<'_, CachedTarget> {
        self.idle_bytes = 0;
        self.idle.drain(..)
    }
}

impl Vk {
    pub(super) fn recycle_target(&self, cache: &mut TargetCache, target: CachedTarget) {
        self.evict_cached_targets(cache.put(target));
    }
    /// Releases every idle pair; returns whether any storage was released.
    /// Active and batch-retired pairs (pending commands, recovery) are never
    /// in the idle list, so they are untouched.
    pub(super) fn limit_idle_targets(&self, cache: &mut TargetCache, limit: u64) -> usize {
        let evicted = cache.set_byte_limit(limit);
        let count = evicted.len();
        self.evict_cached_targets(evicted);
        count
    }
    pub(super) fn trim_idle_targets(&self, cache: &mut TargetCache) -> bool {
        let reclaimed = !cache.idle.is_empty();
        self.evict_cached_targets(cache.drain_idle());
        reclaimed
    }
    fn evict_cached_targets(&self, targets: impl IntoIterator<Item = CachedTarget>) {
        for old in targets {
            let profile = &self.lane.preparation_profile;
            profile.count(PrepCounter::TargetCacheEvictions, 1);
            profile.count(PrepCounter::TargetCacheEvictedBytes, old.retained_bytes());
            // SAFETY: only completed, unreferenced storage enters the idle LRU
            // or is returned by `put`.
            unsafe { old.destroy(&self.device) };
        }
    }
    pub(super) fn profile_target_cache_storage(&self) {
        let cache = self.lane.target_cache.lock().unwrap();
        let active_bytes = cache
            .active
            .as_ref()
            .map_or(0, CachedTarget::retained_bytes);
        // Gauges for cached storage. Batch-retired pairs are not included: they
        // stay owned by pending commands/recovery until those release them.
        crate::profile_eprintln!("opgpu: phase=target_cache_storage target_retained_bytes={} target_active_bytes={active_bytes} target_idle_bytes={} target_idle_count={} target_idle_byte_limit={} target_idle_count_limit={MAX_IDLE}",
            active_bytes.saturating_add(cache.idle_bytes), cache.idle_bytes, cache.idle.len(), cache.byte_limit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifetime_tests::{
        self, allocated_bytes, complete_oldest_fence, defer_commands, events, failures,
        gpu_with_native_images, track_fences, Event,
    };
    use ash::vk::Handle;
    use std::mem::ManuallyDrop;

    #[test]
    fn colour_keys_distinguish_storage_formats() {
        let keys: std::collections::BTreeSet<_> = crate::ColourFormat::ALL
            .into_iter()
            .map(|f| format!("{:?}", Key::colour(8, 8, f)))
            .collect();
        assert_eq!(keys.len(), crate::ColourFormat::ALL.len());
    }

    fn handles(gpu: &Vk) -> [[u64; 5]; 2] {
        let cache = gpu.lane.target_cache.lock().unwrap();
        let t = cache.active.as_ref().unwrap();
        [&t.front, &t.scratch].map(|i| {
            [
                i.image.as_raw(),
                i.memory.as_raw(),
                i.view.as_raw(),
                i.renderpass.as_raw(),
                i.framebuffer.as_raw(),
            ]
        })
    }
    fn allocations() -> usize {
        events()
            .iter()
            .filter(|e| matches!(e, Event::Object("image_allocation_attempt", _)))
            .count()
    }
    fn load(gpu: &Vk, width: u32, height: u32, value: u8) {
        let pixels = vec![value; width as usize * height as usize * 4];
        gpu.load_target(width, height, &pixels).unwrap();
        let batch = gpu.lane.batch.lock().unwrap();
        let Command::Load {
            pixels: snapshot,
            initialized,
            ..
        } = batch.commands.last().unwrap()
        else {
            panic!("a cache hit must still record its LOAD")
        };
        assert_eq!(*snapshot, pixels);
        assert!(!initialized, "a different resident inherits storage only");
    }
    fn field(gpu: &Vk, name: &str) -> u64 {
        gpu.preparation_profile()
            .stats()
            .fields_since(PrepStats::default(), 0)
            .split_whitespace()
            .find_map(|f| f.strip_prefix(name))
            .unwrap()
            .parse()
            .unwrap()
    }

    #[test]
    fn alternating_extents_hit_after_warmup_and_still_load_new_contents() {
        let mut gpu = gpu_with_native_images();
        gpu.preparation_profile().set_enabled(true);
        gpu.set_deferred(true);
        let extents = [(1920, 1088), (1024, 576)];
        let mut original = [[[0; 5]; 2]; 2];
        for frame in 0..3 {
            for (i, (width, height)) in extents.into_iter().enumerate() {
                load(&gpu, width, height, (frame * 2 + i) as u8);
                let pair = handles(&gpu);
                if frame == 0 {
                    original[i] = pair;
                } else {
                    assert_eq!(pair, original[i]);
                }
                gpu.finish_batch(&mut vec![0; width as usize * height as usize * 4])
                    .unwrap();
            }
        }
        assert_eq!(allocations(), 4, "only the two cold image pairs allocate");
        assert_eq!(field(&gpu, "prep_target_cache_hits="), 4);
        assert_eq!(field(&gpu, "prep_target_cache_misses="), 2);
        assert_eq!(field(&gpu, "prep_target_cache_evictions="), 0);
        assert_eq!(field(&gpu, "prep_target_cache_evicted_bytes="), 0);
        assert!(field(&gpu, "prep_target_create_ns=") > 0);
        {
            // The mock charges 8 bytes/pixel, twice BGRA, and still fits.
            let cache = gpu.lane.target_cache.lock().unwrap();
            assert_eq!(cache.idle.len(), 1);
            assert_eq!(cache.idle_bytes, 2 * 1920 * 1088 * 8);
            assert!(cache.idle_bytes <= MAX_IDLE_BYTES);
        }
        unsafe { ManuallyDrop::drop(&mut gpu) };
        assert_eq!(allocated_bytes(), 0);
    }

    fn synthetic(width: u32, bytes: u64) -> CachedTarget {
        let image = || CachedImage {
            image: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            memory_bytes: (bytes / 2) as usize,
            view: vk::ImageView::null(),
            renderpass: vk::RenderPass::null(),
            framebuffer: vk::Framebuffer::null(),
        };
        CachedTarget {
            front: image(),
            scratch: image(),
            key: Key::colour(width, 1, ColourFormat::Bgra8),
            initialized: true,
        }
    }
    fn widths(targets: &[CachedTarget]) -> Vec<u32> {
        targets.iter().map(|t| t.key.width).collect()
    }
    fn idle_widths(cache: &TargetCache) -> Vec<u32> {
        cache.idle.iter().map(|t| t.key.width).collect()
    }

    #[test]
    fn celeste_working_set_fits_the_byte_bound() {
        // Real BGRA pairs, plus generous driver padding, for every idle slot.
        let pair = 2 * 1920 * 1088 * 4;
        assert!(MAX_IDLE as u64 * pair * 3 / 2 <= MAX_IDLE_BYTES);
    }

    #[test]
    fn lowered_byte_limit_evicts_lru_idle_pairs_but_never_the_active_pair() {
        const MIB: u64 = 1024 * 1024;
        let mut cache = TargetCache::default();
        cache.active = Some(synthetic(99, 100 * MIB));
        for width in 1..=3 {
            assert!(cache.put(synthetic(width, 64 * MIB)).is_empty());
        }
        assert_eq!(widths(&cache.set_byte_limit(100 * MIB)), [1, 2]);
        assert_eq!(idle_widths(&cache), [3]);
        assert_eq!(
            (cache.idle_bytes(), cache.byte_limit()),
            (64 * MIB, 100 * MIB)
        );
        assert_eq!(cache.active.as_ref().unwrap().key.width, 99);
        // Later returns respect the lowered bound until it is raised again.
        assert_eq!(widths(&cache.put(synthetic(4, 101 * MIB))), [4]);
        assert_eq!(widths(&cache.put(synthetic(5, 64 * MIB))), [3]);
        assert!(cache.set_byte_limit(u64::MAX).is_empty());
        assert_eq!(cache.byte_limit(), MAX_IDLE_BYTES);
        assert!(cache.put(synthetic(6, 101 * MIB)).is_empty());
        assert_eq!(cache.drain().count(), 3);
    }

    #[test]
    fn put_evicts_lru_until_entry_and_byte_bounds_hold() {
        const MIB: u64 = 1024 * 1024;
        let mut cache = TargetCache::default();
        assert!(cache.put(synthetic(1, 100 * MIB)).is_empty());
        assert!(cache.put(synthetic(2, 100 * MIB)).is_empty());
        assert_eq!(cache.idle_bytes, 200 * MIB);
        // Only two entries, but a third 100 MiB pair would exceed 256 MiB.
        assert_eq!(widths(&cache.put(synthetic(3, 100 * MIB))), [1]);
        assert_eq!(idle_widths(&cache), [2, 3]);
        // A hit refreshes recency and releases its bytes from the idle total.
        let hit = cache.take(Key::colour(2, 1, ColourFormat::Bgra8)).unwrap();
        assert_eq!(cache.idle_bytes, 100 * MIB);
        assert!(cache.put(hit).is_empty());
        assert_eq!(idle_widths(&cache), [3, 2]);
        // One large return may need several LRU evictions, oldest first.
        assert_eq!(widths(&cache.put(synthetic(4, 200 * MIB))), [3, 2]);
        assert_eq!(cache.idle_bytes, 200 * MIB);
        // The entry bound still applies to small pairs, in LRU order.
        for width in 5..=10 {
            assert!(cache.put(synthetic(width, 2)).is_empty());
        }
        assert_eq!(cache.idle.len(), MAX_IDLE);
        assert_eq!(widths(&cache.put(synthetic(11, 2))), [4]);
        assert_eq!(idle_widths(&cache), (5..=11).collect::<Vec<_>>());
        assert_eq!(cache.idle_bytes, 14);
        assert!(cache.put(synthetic(12, 2)).len() == 1);
        assert_eq!(
            cache.idle_bytes,
            cache
                .idle
                .iter()
                .map(CachedTarget::retained_bytes)
                .sum::<u64>()
        );
        assert_eq!(cache.drain().count(), MAX_IDLE);
        assert_eq!(cache.idle_bytes, 0);
    }

    #[test]
    fn oversize_pair_is_never_retained() {
        let mut cache = TargetCache::default();
        assert!(cache.put(synthetic(1, 2)).is_empty());
        let rejected = cache.put(synthetic(2, MAX_IDLE_BYTES + 2));
        assert_eq!(widths(&rejected), [2]);
        assert_eq!(idle_widths(&cache), [1], "rejection evicts nothing else");
        assert_eq!(cache.idle_bytes, 2);
        // Exactly the bound is allowed, after evicting everything older.
        assert_eq!(widths(&cache.put(synthetic(3, MAX_IDLE_BYTES))), [1]);
        assert_eq!(cache.idle_bytes, MAX_IDLE_BYTES);

        // Through the LOAD path: an oversize former resident is destroyed on
        // the extent switch instead of entering the idle list.
        let mut gpu = gpu_with_native_images();
        gpu.preparation_profile().set_enabled(true);
        gpu.set_deferred(true);
        load(&gpu, 4, 1, 1);
        let big = handles(&gpu);
        let big_bytes = {
            let mut cache = gpu.lane.target_cache.lock().unwrap();
            let bytes = cache.active.as_ref().unwrap().retained_bytes();
            cache.byte_limit = bytes - 1;
            bytes
        };
        gpu.discard_batch();
        load(&gpu, 2, 1, 2);
        assert!(gpu.lane.target_cache.lock().unwrap().idle.is_empty());
        assert!(events().contains(&Event::Free(big[0][1])));
        assert!(events().contains(&Event::Free(big[1][1])));
        assert_eq!(field(&gpu, "prep_target_cache_evictions="), 1);
        assert_eq!(field(&gpu, "prep_target_cache_evicted_bytes="), big_bytes);
        gpu.discard_batch();
        // The small pair fits and is retained; the big extent misses again.
        let before = allocations();
        load(&gpu, 4, 1, 3);
        assert_eq!(allocations(), before + 2);
        assert_eq!(idle_widths(&gpu.lane.target_cache.lock().unwrap()), [2]);
        gpu.discard_batch();
        unsafe { ManuallyDrop::drop(&mut gpu) };
        assert_eq!(allocated_bytes(), 0);
    }

    #[test]
    fn idle_lru_and_active_resident_respect_the_eight_pair_bound() {
        let mut gpu = gpu_with_native_images();
        gpu.preparation_profile().set_enabled(true);
        gpu.set_deferred(true);
        let mut originals = Vec::new();
        for width in 1..=8 {
            load(&gpu, width, 1, width as u8);
            originals.push(handles(&gpu));
            gpu.discard_batch();
        }
        load(&gpu, 1, 1, 90); // The oldest idle entry must hit even at the bound.
        assert_eq!(handles(&gpu), originals[0]);
        gpu.discard_batch();
        load(&gpu, 9, 1, 91);
        gpu.discard_batch();
        {
            let cache = gpu.lane.target_cache.lock().unwrap();
            assert_eq!(cache.idle.len(), MAX_IDLE);
            assert!(cache.active.is_some());
            assert!(!cache.idle.iter().any(|t| t.key.width == 2));
            assert!(cache.idle.iter().any(|t| t.key.width == 1));
        }
        assert_eq!(field(&gpu, "prep_target_cache_evictions="), 1);
        assert_eq!(allocations(), 18);
        // Eviction releases each pair's framebuffer before its view/image/memory.
        let evicted = originals[1];
        unsafe { ManuallyDrop::drop(&mut gpu) };
        let events = events();
        let position = |e| events.iter().position(|v| *v == e).unwrap();
        for [image, memory, view, pass, fb] in evicted {
            assert!(
                position(Event::Object("framebuffer", fb))
                    < position(Event::Object("renderpass", pass))
            );
            assert!(
                position(Event::Object("renderpass", pass)) < position(Event::Object("view", view))
            );
            assert!(
                position(Event::Object("view", view)) < position(Event::Object("image", image))
            );
            assert!(position(Event::Object("image", image)) < position(Event::Free(memory)));
            assert!(position(Event::Free(memory)) < position(Event::Object("device", 1)));
        }
        assert_eq!(allocated_bytes(), 0);
    }

    #[test]
    fn every_storage_compatibility_input_is_in_the_key() {
        let mut gpu = gpu_with_native_images();
        gpu.set_deferred(true);
        load(&gpu, 2, 1, 1);
        gpu.discard_batch();
        load(&gpu, 3, 1, 2);
        gpu.discard_batch();
        let key = Key::colour(2, 1, ColourFormat::Bgra8);
        {
            let mut cache = gpu.lane.target_cache.lock().unwrap();
            for changed in [
                Key { width: 4, ..key },
                Key { height: 2, ..key },
                Key {
                    format: vk::Format::R8G8B8A8_UNORM,
                    ..key
                },
                Key {
                    usage: key.usage | vk::ImageUsageFlags::SAMPLED,
                    ..key
                },
                Key {
                    samples: vk::SampleCountFlags::TYPE_4,
                    ..key
                },
            ] {
                assert!(cache.take(changed).is_none());
            }
            let target = cache.take(key).unwrap();
            assert!(cache.put(target).is_empty());
        }
        unsafe { ManuallyDrop::drop(&mut gpu) };
        assert_eq!(allocated_bytes(), 0);
    }

    fn draw(gpu: &Vk, heap: &Buffer<'_>, width: u32, slot: u64) {
        let mut push = [0; 96];
        push[8..16].copy_from_slice(&(heap.address() + slot * 4).to_le_bytes());
        gpu.draw_resident(&Draw {
            profile_key: 0,
            guest_key: 0,
            raster_discard: false,
            pipeline_fallback: None,
            vs: &[],
            ps: &[],
            push: &push,
            width,
            height: 1,
            viewport: [0., 0., width as f32, 1.],
            depth: [0., 1.],
            scissor: [0, 0, width, 1],
            cull: 0,
            clockwise: false,
            write_mask: 15,
            count: 3,
            instances: 1,
            blend: BlendState::decode(0x40000108, false).unwrap(),
            blend_constants: [0.; 4],
            depth_buffer: None,
            textures: [&[], &[]],
        })
        .unwrap();
        gpu.commit_target().unwrap();
    }

    #[test]
    fn no_idle_reuse_while_submitted_or_signalled_with_prefix_recovery_pending() {
        for recover in [false, true] {
            let mut gpu = gpu_with_native_images();
            track_fences();
            defer_commands();
            let mut heap = gpu.heap(16).unwrap();
            let mut status = [0; 16];
            status[..4].copy_from_slice(&u32::from(recover).to_le_bytes());
            heap.write(0, &status).unwrap();
            gpu.set_deferred(true);
            load(&gpu, 2, 1, 10);
            let first = handles(&gpu);
            draw(&gpu, &heap, 2, 0);
            gpu.compile_batch_pipelines(gpu.lane.batch.lock().unwrap().recorded_commands())
                .unwrap();
            gpu.seal_interval(8, [None, None], None, false).unwrap();
            assert_eq!(gpu.submit_sealed(EagerSubmit::All), 1);
            load(&gpu, 3, 1, 20);
            let second = handles(&gpu);
            draw(&gpu, &heap, 3, 1);
            gpu.seal_interval(12, [None, None], None, false).unwrap();
            assert_eq!(gpu.submit_sealed(EagerSubmit::All), 2);
            // A signalled fence is insufficient: the first LOAD and draw can
            // still be replayed, and later speculative intervals can be undone.
            if recover {
                complete_oldest_fence();
            }
            load(&gpu, 2, 1, 30);
            assert_ne!(handles(&gpu), first);
            assert!(gpu.lane.target_cache.lock().unwrap().idle.is_empty());
            draw(&gpu, &heap, 2, 2);
            gpu.seal_interval(8, [None, None], None, false).unwrap();
            assert_eq!(gpu.submit_sealed(EagerSubmit::All), 3);
            assert_eq!(gpu.lane.batch.lock().unwrap().retired_targets.len(), 2);
            let completed = gpu.complete_for_host_consumer().unwrap();
            assert_eq!(completed[0].result.first_bad.is_some(), recover);
            assert_eq!(gpu.phase_stats().recovery_waits, u64::from(recover));
            assert!(gpu.lane.batch.lock().unwrap().retired_targets.is_empty());
            let before = allocations();
            load(&gpu, 3, 1, 40);
            assert_eq!(
                handles(&gpu),
                second,
                "storage becomes reusable after the full join"
            );
            assert_eq!(allocations(), before);
            // The original pair is retained through recovery and teardown.
            assert!(!events().contains(&Event::Free(first[0][1])));
            gpu.discard_batch();
            drop(heap);
            unsafe { ManuallyDrop::drop(&mut gpu) };
            assert_eq!(allocated_bytes(), 0);
        }
    }

    #[test]
    fn memory_pressure_trims_idle_pairs_but_never_in_flight_storage() {
        let mut gpu = gpu_with_native_images();
        gpu.preparation_profile().set_enabled(true);
        track_fences();
        defer_commands();
        let mut heap = gpu.heap(16).unwrap();
        heap.write(0, &[0; 16]).unwrap();
        gpu.set_deferred(true);
        load(&gpu, 64, 1, 1);
        let idle = handles(&gpu);
        gpu.discard_batch();
        load(&gpu, 2, 1, 2); // the completed 64x1 pair becomes idle
        assert_eq!(idle_widths(&gpu.lane.target_cache.lock().unwrap()), [64]);
        let first = handles(&gpu);
        draw(&gpu, &heap, 2, 0);
        gpu.compile_batch_pipelines(gpu.lane.batch.lock().unwrap().recorded_commands())
            .unwrap();
        gpu.seal_interval(8, [None, None], None, false).unwrap();
        assert_eq!(gpu.submit_sealed(EagerSubmit::All), 1);
        // No headroom: the new pair fits only once idle storage is released.
        lifetime_tests::memory_limit(allocated_bytes() + 1);
        load(&gpu, 3, 1, 3);
        let second = handles(&gpu);
        assert!(events().contains(&Event::Free(idle[0][1])));
        assert!(events().contains(&Event::Free(idle[1][1])));
        assert!(gpu.lane.target_cache.lock().unwrap().idle.is_empty());
        assert_eq!(gpu.lane.batch.lock().unwrap().retired_targets.len(), 1);
        assert_eq!(field(&gpu, "prep_target_cache_evictions="), 1);
        // Nothing idle is left: a LOAD fails rather than touching the pending
        // first pair or the second pair referenced by the recorded LOAD.
        lifetime_tests::memory_limit(allocated_bytes());
        assert!(gpu.load_target(4, 1, &[0; 16]).is_err());
        assert_eq!(gpu.lane.batch.lock().unwrap().retired_targets.len(), 2);
        for [_, memory, ..] in first.into_iter().chain(second) {
            assert!(!events().contains(&Event::Free(memory)));
        }
        assert_eq!(field(&gpu, "prep_target_cache_evictions="), 1);
        lifetime_tests::memory_limit(usize::MAX);
        gpu.discard_batch();
        drop(heap);
        unsafe { ManuallyDrop::drop(&mut gpu) };
        assert_eq!(allocated_bytes(), 0);
    }

    #[test]
    fn partial_pair_creation_releases_front_and_never_caches_scratch() {
        for stage in ["memory", "image_bind", "view"] {
            let mut gpu = gpu_with_native_images();
            gpu.set_deferred(true);
            failures(&[(stage, 1)]); // fail the second image of the pair
            assert!(gpu.load_target(2, 1, &[0; 8]).is_err());
            assert!(gpu.lane.target_cache.lock().unwrap().active.is_none());
            assert!(gpu.lane.target_cache.lock().unwrap().idle.is_empty());
            assert_eq!(allocated_bytes(), 0);
            load(&gpu, 2, 1, 1);
            gpu.discard_batch();
            unsafe { ManuallyDrop::drop(&mut gpu) };
            assert_eq!(allocated_bytes(), 0);
        }
    }

    #[test]
    #[ignore = "requires Vulkan; reused colour pairs must replace all old pixels"]
    fn reused_colour_storage_loads_and_clears_like_fresh_allocations() {
        let gpu = Vk::new().unwrap();
        for deferred in [false, true] {
            gpu.set_deferred(deferred);
            let mut original = [[[0; 5]; 2]; 2];
            for pass in 0..3 {
                for (i, (width, height)) in [(16, 8), (8, 8)].into_iter().enumerate() {
                    let expected: Vec<_> = (0..width * height * 4)
                        .map(|n: u32| (n.wrapping_mul(37) + pass * 51) as u8)
                        .collect();
                    gpu.load_target(width, height, &expected).unwrap();
                    let pair = handles(&gpu);
                    if pass == 0 {
                        original[i] = pair;
                    } else {
                        assert_eq!(pair, original[i]);
                    }
                    let mut pixels = vec![0; expected.len()];
                    if deferred {
                        gpu.finish_batch(&mut pixels).unwrap();
                    } else {
                        gpu.read_target(&mut pixels).unwrap();
                    }
                    assert_eq!(pixels, expected);
                }
            }
        }
        // Private depth-only scratch also uses the cache. Alternate it with a
        // second extent so a warm checkout must still clear all previous bytes.
        gpu.set_deferred(true);
        for width in [16, 8, 16, 8] {
            gpu.clear_private_target(width, 8).unwrap();
            let mut pixels = vec![255; width as usize * 8 * 4];
            gpu.finish_batch(&mut pixels).unwrap();
            assert!(pixels.iter().all(|&b| b == 0));
        }
    }
}
