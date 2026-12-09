// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Live device-memory budget for the idle pools (S35 LN20).
//!
//! Guest-memory import windows stay pinned for the life of the device and the
//! driver charges them to the same memory as our own allocations (on RADV:
//! the kernel makes an imported foreign dma-buf a GTT BO and RADV adds it to
//! its GTT usage; see docs/research/s35-gpu-memory-budget.md). Pool caps that
//! were fixed at device creation therefore outgrew the real headroom once the
//! guest touched more memory. This module turns one budget sample into caps:
//! idle pools may only hold what is left after the live usage (imports
//! included) and a reserve for the next recording interval. Only idle pools
//! are scaled; recording admission and the texture device bound keep their
//! creation-time values, and textures keep their working set.
//!
//! Pure arithmetic only; the device samples and applies the plan outside any
//! per-draw path (end of submit, rate-limited, and on an import change using
//! the cached sample).
use ash::vk;

/// Idle pools whose byte caps follow the plan, in report order.
pub(super) const POOLS: [&str; POOL_COUNT] =
    ["buffer", "staging", "depth", "colour", "target", "texture"];
pub(super) const POOL_COUNT: usize = 6;
pub(super) const TEXTURE: usize = 5;
/// Driver-internal allocations (command buffers, descriptor pools, shader
/// BOs, the MAP heap growth of one interval) not tracked by the pools.
pub(super) const MARGIN_BYTES: u64 = 128 * 1024 * 1024;
/// Under pressure caps fall to this fraction of their ceilings and no lower:
/// a warm cache of one or two 1080p surfaces per pool keeps progress possible.
pub(super) const MIN_SCALE_PPM: u64 = 1_000_000 / 8;
pub(super) const FULL_SCALE_PPM: u64 = 1_000_000;
/// Budget samples cost a few ioctls on RADV; at most four per second.
pub(super) const REFRESH: std::time::Duration = std::time::Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heap {
    pub size: u64,
    pub budget: u64,
    pub usage: u64,
    pub device_local: bool,
}

/// One `vkGetPhysicalDeviceMemoryProperties2` result. `live` means the
/// budget/usage values come from VK_EXT_memory_budget; otherwise only sizes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub heaps: [Heap; vk::MAX_MEMORY_HEAPS],
    pub count: usize,
    pub live: bool,
    /// Imports already present when these heaps were sampled. Later growth
    /// must be charged until the next driver query includes it in usage.
    pub imported: u64,
}
impl Sample {
    pub fn heaps(&self) -> &[Heap] {
        &self.heaps[..self.count.min(vk::MAX_MEMORY_HEAPS)]
    }

    pub(super) fn from_properties(
        memory: &vk::PhysicalDeviceMemoryProperties,
        budget: Option<&vk::PhysicalDeviceMemoryBudgetPropertiesEXT<'_>>,
    ) -> Self {
        let count = (memory.memory_heap_count as usize).min(vk::MAX_MEMORY_HEAPS);
        let mut sample = Self {
            count,
            live: budget.is_some(),
            ..Default::default()
        };
        for (i, heap) in memory.memory_heaps[..count].iter().enumerate() {
            sample.heaps[i] = Heap {
                size: heap.size,
                budget: budget.map_or(0, |b| b.heap_budget[i]),
                usage: budget.map_or(0, |b| b.heap_usage[i]),
                device_local: heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL),
            };
        }
        sample
    }
}

/// How the budget of a device is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pub physical: vk::PhysicalDevice,
    pub live: bool,
    /// All heaps share one physical memory (integrated GPU or a single heap):
    /// sum them. RADV splits an APU's memory into fake 2/3 + 1/3 heaps whose
    /// budgets are redistributed from one total free space.
    pub unified: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Budget of the heaps that hold our allocations (live, or heap size).
    /// Reported only: on a RADV APU it is not a usable total (below).
    pub budget: u64,
    /// Our current usage of those heaps (live, or imports + idle estimate).
    pub usage: u64,
    pub imported: u64,
    /// Free bytes: the sum over heaps of `budget - usage`, each heap at
    /// least 0 (see `plan`).
    pub free: u64,
    /// Idle bytes the caps can evict.
    pub idle: u64,
    /// Idle bytes no cap evicts: the texture working set the trim keeps even
    /// at the floor scale (`texture_idle_limit_for`). Usage, not room.
    pub protected: u64,
    /// The static recording admission limit plus `MARGIN_BYTES`.
    pub reserve: u64,
    /// Bytes all idle pools may hold together: free + idle - reserve.
    pub room: u64,
    pub scale_ppm: u64,
    pub ceilings: [u64; POOL_COUNT],
    pub caps: [u64; POOL_COUNT],
}

/// `ceilings` are the static caps of the idle pools (the texture entry is
/// today's texture idle bound); `recording_limit` is today's static recording
/// admission limit. The plan never changes either of those two limits: only
/// idle pool caps are scaled. Returns `None` when no heap is usable.
/// `idle` is evictable idle bytes; `protected` idle bytes count as usage.
///
/// Free space is the sum over heaps of `max(budget - usage, 0)`, never the
/// total budget minus the total usage. The BC-250's RADV clamps each
/// `heapBudget` to its heap size, while the fake 1/3 GTT heap's `heapUsage`
/// includes the imported udmabuf windows and exceeds that size (Celeste:
/// GTT heap 2.64 GiB, usage 6.2 GiB, and it plays fine). The total budget is
/// then not a limit at all, and `budget - usage` hides the free space of the
/// other heap. Per heap and clamped at 0, an over-committed heap contributes
/// nothing and the device-local heap still shows its share of RADV's total
/// free space (2/3 of it on an APU): a conservative estimate, never zero
/// while the driver itself reports headroom. Import growth since the sample
/// increases usage and reduces this aggregate free space. Releases never
/// credit a cached sample: only a new driver query can confirm that headroom.
pub(super) fn plan(
    sample: &Sample,
    unified: bool,
    imported: u64,
    idle: u64,
    protected: u64,
    ceilings: [u64; POOL_COUNT],
    recording_limit: u64,
) -> Option<Plan> {
    let heaps = sample.heaps();
    let sum =
        |f: &dyn Fn(&Heap) -> u64, h: &[Heap]| h.iter().map(f).fold(0u64, u64::saturating_add);
    let chosen: &[Heap] = if unified {
        heaps
    } else {
        // Discrete: our pools live in device-local memory; keep the largest
        // device-local heap, as the creation-time budget always did.
        match heaps
            .iter()
            .enumerate()
            .filter(|(_, h)| h.device_local)
            .max_by_key(|(_, h)| heap_budget(sample.live, h))
        {
            Some((i, _)) => &heaps[i..=i],
            None => &[],
        }
    };
    let budget = sum(&|h| heap_budget(sample.live, h), chosen);
    if budget == 0 {
        return None;
    }
    let (usage, free) = if sample.live {
        let growth = imported.saturating_sub(sample.imported);
        (
            sum(&|h| h.usage, chosen).saturating_add(growth),
            sum(&|h| heap_budget(true, h).saturating_sub(h.usage), chosen).saturating_sub(growth),
        )
    } else {
        // Without live usage, assume the imports and the idle pools are all of it.
        let usage = imported.saturating_add(idle).saturating_add(protected);
        (usage, budget.saturating_sub(usage))
    };
    let reserve = recording_limit.saturating_add(MARGIN_BYTES);
    let room = free.saturating_add(idle).saturating_sub(reserve);
    let total = ceilings.iter().copied().fold(0u64, u64::saturating_add);
    let scale_ppm = if room >= total {
        FULL_SCALE_PPM
    } else {
        ((room as u128 * FULL_SCALE_PPM as u128 / total.max(1) as u128) as u64).max(MIN_SCALE_PPM)
    };
    Some(Plan {
        budget,
        usage,
        imported,
        free,
        idle,
        protected,
        reserve,
        room,
        scale_ppm,
        ceilings,
        caps: ceilings.map(|c| scaled(c, scale_ppm)),
    })
}

fn heap_budget(live: bool, heap: &Heap) -> u64 {
    if live && heap.budget != 0 {
        heap.budget.min(heap.size)
    } else {
        heap.size
    }
}

/// `ceiling` itself at full scale, so an unconstrained host keeps the exact
/// static caps.
pub(super) fn scaled(ceiling: u64, scale_ppm: u64) -> u64 {
    if scale_ppm >= FULL_SCALE_PPM {
        ceiling
    } else {
        (ceiling as u128 * scale_ppm as u128 / FULL_SCALE_PPM as u128) as u64
    }
}

/// One bounded summary line: imports, the cached heap sample, the applied plan
/// and every pool's current/cap bytes. Heaps are at most VK_MAX_MEMORY_HEAPS.
#[derive(Clone, Debug, Default)]
pub struct MemoryReport {
    /// `ext` (VK_EXT_memory_budget), `heap_size` (no extension) or `none`.
    pub source: &'static str,
    pub unified: bool,
    pub import_windows: u64,
    pub import_bytes: u64,
    pub import_failed_windows: u64,
    pub heaps: Sample,
    pub plan: Option<Plan>,
    pub plan_age_ms: u64,
    pub refreshes: u64,
    /// (current idle bytes, cap) in `POOLS` order.
    pub pools: [(u64, u64); POOL_COUNT],
    /// Recorded (in-flight) bytes and the recording admission limit.
    pub recording: (u64, u64),
    /// Native residency charge and its limit.
    pub residency: (u64, u64),
    /// Live persistent staging (all lanes) and its limit.
    pub staging_live: (u64, u64),
}
impl std::fmt::Display for MemoryReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "source={} unified={} import_windows={} import_bytes={} import_failed_windows={} heaps=",
            self.source,
            self.unified,
            self.import_windows,
            self.import_bytes,
            self.import_failed_windows
        )?;
        for (i, h) in self.heaps.heaps().iter().enumerate() {
            let kind = if h.device_local { "local" } else { "host" };
            let sep = if i == 0 { "" } else { "," };
            write!(f, "{sep}{i}:{kind}:{}/{}/{}", h.size, h.budget, h.usage)?;
        }
        match &self.plan {
            Some(p) => write!(
                f,
                " budget={} usage={} free={} idle={} protected={} reserve={} room={} scale_ppm={}",
                p.budget, p.usage, p.free, p.idle, p.protected, p.reserve, p.room, p.scale_ppm
            )?,
            None => write!(f, " plan=none")?,
        }
        write!(
            f,
            " plan_age_ms={} refreshes={} recording={}/{} residency={}/{} staging_live={}/{}",
            self.plan_age_ms,
            self.refreshes,
            self.recording.0,
            self.recording.1,
            self.residency.0,
            self.residency.1,
            self.staging_live.0,
            self.staging_live.1
        )?;
        for (name, (bytes, cap)) in POOLS.iter().zip(self.pools) {
            write!(f, " {name}={bytes}/{cap}")?;
        }
        Ok(())
    }
}

/// Device-side state: the source, the last sample and the applied plan.
#[derive(Default)]
pub(super) struct State {
    pub source: Option<Source>,
    pub sampled_at: Option<std::time::Instant>,
    pub sample: Sample,
    pub plan: Option<Plan>,
    pub refreshes: u64,
}
impl State {
    /// Replan on import changes or force, independently of driver sampling.
    pub fn due(&self, imported: u64, now: std::time::Instant, force: bool) -> bool {
        self.source.is_some()
            && (force
                || self.plan.is_none_or(|p| p.imported != imported)
                || self
                    .sampled_at
                    .is_none_or(|t| now.saturating_duration_since(t) >= REFRESH))
    }

    /// All driver sampling uses this cache while holding the state lock.
    /// Even a forced replan or an unusable sample cannot bypass `REFRESH`.
    fn sample(
        &mut self,
        now: std::time::Instant,
        imported: u64,
        query: impl FnOnce(Source) -> Sample,
    ) -> Option<(Source, Sample)> {
        let source = self.source?;
        if self
            .sampled_at
            .is_none_or(|t| now.saturating_duration_since(t) >= REFRESH)
        {
            self.sample = query(source);
            self.sample.imported = imported;
            self.sampled_at = Some(now);
            self.refreshes += 1;
        }
        Some((source, self.sample))
    }
}

impl crate::Vk {
    /// One budget sample. `vkGetPhysicalDeviceMemoryProperties2` is core in
    /// the Vulkan 1.1 instance; the budget struct is chained only when the
    /// extension was enabled.
    fn memory_sample(&self, source: Source) -> Sample {
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let memory = {
            let mut properties = vk::PhysicalDeviceMemoryProperties2::default();
            if source.live {
                properties = properties.push_next(&mut budget);
            }
            // SAFETY: the physical device outlives the instance owned by Device.
            unsafe {
                self.instance
                    .get_physical_device_memory_properties2(source.physical, &mut properties)
            };
            properties.memory_properties
        };
        Sample::from_properties(&memory, source.live.then_some(&budget))
    }

    /// Current idle bytes and configured ceilings, in `POOLS` order. Each
    /// lock is taken alone; the texture value is the last submit's trim.
    fn idle_pools(&self) -> [(u64, u64); POOL_COUNT] {
        let pool = |p: &std::sync::Mutex<crate::depth_image_pool::Pool>| {
            let p = p.lock().unwrap();
            (p.stats.bytes, p.ceiling())
        };
        let buffers = {
            let p = self.buffer_pool.lock().unwrap();
            (p.stats.bytes, p.ceiling())
        };
        let staging = {
            let p = self.staging_pool.lock().unwrap();
            (p.stats.bytes, p.ceiling())
        };
        let target = (
            self.lane.target_cache.lock().unwrap().idle_bytes(),
            crate::target_cache::MAX_IDLE_BYTES,
        );
        let texture = self
            .textures
            .lock()
            .expect("texture cache poisoned")
            .stats
            .image_idle_retained_bytes;
        [
            buffers,
            staging,
            pool(&self.depth_image_pool),
            pool(&self.native_colour_image_pool),
            target,
            (
                texture,
                crate::texture::texture_idle_base(*self.recording_heap_bytes.lock().unwrap())
                    as u64,
            ),
        ]
    }

    /// Idle texture bytes no plan can evict: the trim keeps the working set
    /// (plus one maximum-size image) even at the floor scale, because those
    /// images return next submit. Counting them as idle room inflated the
    /// plan (ln22: idle 1.15 GiB, caps at the floor, evicted=0).
    fn protected_texture_idle(&self) -> u64 {
        let textures = self.textures.lock().expect("texture cache poisoned");
        let limit = self.texture_idle_limit_at(textures.working_set_bytes(), MIN_SCALE_PPM);
        textures.kept_idle_bytes(limit) as u64
    }

    /// Re-derive the idle pool caps from the live budget. Called at device
    /// creation and at the end of a submit (rate-limited, or at once after
    /// an import window changed the pinned bytes using the cached sample);
    /// driver sampling always honours `REFRESH`, even when forced. Never per
    /// draw. Lowered caps evict idle entries immediately; only completed,
    /// unreferenced storage is ever idle, so destruction here is the same as a trim.
    pub(super) fn refresh_memory_budget(&self, force: bool) {
        let (imported, windows) = {
            let imports = self.imports.lock().unwrap();
            (imports.stats.imported_bytes, imports.stats.regions)
        };
        let now = std::time::Instant::now();
        let (source, sample) = {
            let mut state = self.memory_budget.lock().unwrap();
            if !state.due(imported, now, force) {
                return;
            }
            state
                .sample(now, imported, |source| self.memory_sample(source))
                .expect("due requires a source")
        };
        let pools = self.idle_pools();
        let total_idle = pools.iter().map(|p| p.0).fold(0u64, u64::saturating_add);
        let protected = self.protected_texture_idle().min(pools[TEXTURE].0);
        let plan = plan(
            &sample,
            source.unified,
            imported,
            total_idle - protected,
            protected,
            pools.map(|p| p.1),
            self.recording_budget_bytes() as u64,
        );
        let previous = {
            let mut state = self.memory_budget.lock().unwrap();
            let previous = state.plan;
            if plan.is_some() {
                state.plan = plan;
            }
            previous
        };
        let Some(plan) = plan else { return };
        let evicted = self.apply_memory_plan(&plan);
        // Bounded: only when the scale moves by 1/16 or more, or imports change.
        let moved = previous.is_none_or(|p| {
            p.imported != plan.imported
                || p.scale_ppm.abs_diff(plan.scale_ppm) >= FULL_SCALE_PPM / 16
        });
        if moved {
            crate::profile_eprintln!("opgpu: phase=memory_budget import_windows={windows} import_bytes={imported} budget={} usage={} free={} idle={} protected={} reserve={} room={} scale_ppm={} caps={:?} evicted={evicted}",
                plan.budget, plan.usage, plan.free, plan.idle, plan.protected, plan.reserve, plan.room, plan.scale_ppm, plan.caps);
        }
    }

    /// Install a plan: the idle texture scale and every idle pool cap.
    /// Recording admission and the texture device bound are not touched.
    /// Returns the number of idle buffers, images and target pairs destroyed.
    /// Idle textures are trimmed right after, in `end_submit`, with the new
    /// scale; they are not counted here.
    pub(super) fn apply_memory_plan(&self, plan: &Plan) -> usize {
        self.memory_scale_ppm
            .store(plan.scale_ppm, std::sync::atomic::Ordering::Relaxed);
        let buffers = self.buffer_pool.lock().unwrap().set_max_bytes(plan.caps[0]);
        let staging = self
            .staging_pool
            .lock()
            .unwrap()
            .set_max_bytes(plan.caps[1]);
        let mut images = self
            .depth_image_pool
            .lock()
            .unwrap()
            .set_max_bytes(plan.caps[2]);
        images.extend(
            self.native_colour_image_pool
                .lock()
                .unwrap()
                .set_max_bytes(plan.caps[3]),
        );
        let targets = {
            let mut cache = self.lane.target_cache.lock().unwrap();
            self.limit_idle_targets(&mut cache, plan.caps[4])
        };
        let evicted = buffers.len() + staging.len() + images.len() + targets;
        // SAFETY: idle pool entries have no command, framebuffer or recovery
        // owner left (reuse.rs); they are destroyed exactly as by a trim.
        unsafe {
            for buffer in buffers.into_iter().chain(staging) {
                buffer.trace_pool(&self.lane.preparation_profile, "budget");
                buffer.destroy(&self.device);
            }
            for image in images {
                image.destroy(&self.device);
            }
        }
        evicted
    }

    /// The periodic summary's memory line. Reuses the last sampled heaps and
    /// applied caps without querying the driver or changing the sampling clock.
    pub fn memory_report(&self) -> MemoryReport {
        let stats = self.host_import_stats();
        let (source, heaps, refreshes, plan, age) = {
            let state = self.memory_budget.lock().unwrap();
            (
                state.source,
                state.sample,
                state.refreshes,
                state.plan,
                state
                    .sampled_at
                    .map_or(0, |t| t.elapsed().as_millis() as u64),
            )
        };
        let idle = self.idle_pools();
        let mut pools = [(0, 0); POOL_COUNT];
        pools[0] = (idle[0].0, self.buffer_pool.lock().unwrap().max_bytes());
        pools[1] = (idle[1].0, self.staging_pool.lock().unwrap().max_bytes());
        pools[2] = (idle[2].0, self.depth_image_pool.lock().unwrap().max_bytes());
        pools[3] = (
            idle[3].0,
            self.native_colour_image_pool.lock().unwrap().max_bytes(),
        );
        pools[4] = (
            idle[4].0,
            self.lane.target_cache.lock().unwrap().byte_limit(),
        );
        // The budget the last trim applied (working-set floor included).
        pools[TEXTURE] = (
            idle[TEXTURE].0,
            self.textures
                .lock()
                .expect("texture cache poisoned")
                .stats
                .image_idle_budget_bytes,
        );
        let staging = self.buffer_storage.lock().unwrap();
        MemoryReport {
            source: match source {
                Some(s) if s.live => "ext",
                Some(_) => "heap_size",
                None => "none",
            },
            unified: source.is_some_and(|s| s.unified),
            import_windows: stats.regions,
            import_bytes: stats.imported_bytes,
            import_failed_windows: stats.fallback_regions,
            heaps,
            plan,
            plan_age_ms: age,
            refreshes,
            pools,
            recording: (
                self.recorded_bytes() as u64,
                self.recording_budget_bytes() as u64,
            ),
            residency: (
                self.native_residency.lock().unwrap().bytes(),
                crate::NATIVE_RESIDENCY_LIMIT,
            ),
            staging_live: (staging.staging_bytes, crate::reuse::MAX_STAGING_BYTES),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;
    // The static caps today (reuse.rs, depth_image_pool.rs, target_cache.rs,
    // and the texture bound for a creation-time heap of 4 GiB or more).
    const FIXED: [u64; POOL_COUNT] = [
        1024 * MIB,
        32 * MIB,
        64 * MIB,
        64 * MIB,
        256 * MIB,
        1024 * MIB,
    ];
    const RECORDING: u64 = 1024 * MIB;
    // BC-250 RADV heaps as reported (cel-mem and ln21 logs).
    const GTT_HEAP: u64 = 2_835_132_416;
    const VIS_HEAP: u64 = 5_670_273_024;

    fn sample(live: bool, imported: u64, heaps: &[(u64, u64, u64, bool)]) -> Sample {
        let mut s = Sample {
            live,
            imported,
            count: heaps.len(),
            ..Default::default()
        };
        for (i, &(size, budget, usage, device_local)) in heaps.iter().enumerate() {
            s.heaps[i] = Heap {
                size,
                budget,
                usage,
                device_local,
            };
        }
        s
    }
    fn run(s: &Sample, unified: bool, imported: u64, idle: u64) -> Plan {
        plan(s, unified, imported, idle, 0, FIXED, RECORDING).unwrap()
    }

    /// RADV on the BC-250 as it reports: one total free space split 2/3 to
    /// the device-local heap and 1/3 to the GTT heap, each budget clamped to
    /// its heap size; imports and most of our buffers are GTT usage.
    fn bc250(own_gtt: u64, own_vis: u64, imported: u64, others: u64) -> Sample {
        let usage = own_gtt + own_vis + imported;
        let free = (GTT_HEAP + VIS_HEAP).saturating_sub(usage + others);
        let vis_free = free * 2 / 3;
        let gtt_usage = own_gtt + imported;
        sample(
            true,
            imported,
            &[
                (
                    GTT_HEAP,
                    (free - vis_free + gtt_usage).min(GTT_HEAP),
                    gtt_usage,
                    false,
                ),
                (VIS_HEAP, vis_free + own_vis, own_vis, true),
            ],
        )
    }

    #[test]
    fn unconstrained_mac_keeps_every_static_cap() {
        // MoltenVK, 64 GiB Apple Silicon: one device-local heap, budget =
        // recommendedMaxWorkingSetSize (55.7 GiB measured), usage =
        // currentAllocatedSize. A 16 GiB guest imported whole, counted or
        // not, plus 3 GiB of our own allocations: nothing may shrink.
        for counted in [false, true] {
            let imported = 16 * GIB;
            let usage = 3 * GIB + if counted { imported } else { 0 };
            let s = sample(true, imported, &[(64 * GIB, 55_662_788_608, usage, true)]);
            let p = run(&s, true, imported, 2 * GIB);
            assert_eq!(p.scale_ppm, FULL_SCALE_PPM);
            assert_eq!(p.caps, FIXED);
        }
    }

    #[test]
    fn bc250_before_imports_keeps_every_static_cap() {
        let p = run(&bc250(512 * MIB, 64 * MIB, 0, 250 * MIB), true, 0, 0);
        assert_eq!(p.scale_ppm, FULL_SCALE_PPM);
        assert_eq!(p.caps, FIXED);
    }

    /// Celeste on the BC-250 at 36 fps before this change (cel-mem log, 18
    /// windows): the GTT heap's usage exceeds its clamped budget, so the
    /// total budget (4380192768) is below the total usage (6742900736).
    fn celeste() -> (Sample, u64, u64) {
        let s = sample(
            true,
            4_831_838_208,
            &[
                (GTT_HEAP, GTT_HEAP, 6_742_900_736 - 84_307_968, false),
                (VIS_HEAP, 4_380_192_768 - GTT_HEAP, 84_307_968, true),
            ],
        );
        (s, 4_831_838_208, 252_813_568)
    }

    #[test]
    fn celeste_over_committed_gtt_heap_still_shows_the_device_local_headroom() {
        let (s, imported, idle) = celeste();
        let p = run(&s, true, imported, idle);
        assert_eq!((p.budget, p.usage), (4_380_192_768, 6_742_900_736));
        // The device-local heap's share of RADV's free space, not 0.
        assert_eq!(p.free, 4_380_192_768 - GTT_HEAP - 84_307_968);
        assert!(p.room > 0 && p.scale_ppm > MIN_SCALE_PPM, "{p:?}");
        // Every idle pool keeps more than Celeste held idle in that log.
        let observed = [
            131_253_488,
            4_194_304,
            0,
            8_896_512,
            23_068_672,
            114_294_864,
        ];
        for (i, (&cap, &held)) in p.caps.iter().zip(&observed).enumerate() {
            assert!(cap >= held, "{} cap={cap} held={held}", POOLS[i]);
        }
    }

    #[test]
    fn ln21_imports_shrink_idle_pools() {
        // ln21 (Little Nightmares, 20 windows, 5.0 GiB): the last memory line.
        let s = sample(
            true,
            5_367_922_688,
            &[
                (GTT_HEAP, GTT_HEAP, 5_609_353_216, false),
                (VIS_HEAP, 1_735_761_920, 41_697_280, true),
            ],
        );
        let p = run(&s, true, 5_367_922_688, 137_169_568);
        assert_eq!(p.free, 1_735_761_920 - 41_697_280);
        assert!(p.scale_ppm < FULL_SCALE_PPM / 4, "{p:?}");
        let caps: u64 = p.caps.iter().sum();
        assert!(caps < GIB, "{caps}");
        assert!(caps <= p.room.max(1), "{p:?}");
    }

    #[test]
    fn ln20_headroom_drives_idle_pools_to_the_floor() {
        // ln20: 6 GiB imported, about 1 GiB of our own GTT buffers.
        let imported = 6 * GIB;
        let p = run(
            &bc250(GIB, 64 * MIB, imported, 250 * MIB),
            true,
            imported,
            300 * MIB,
        );
        assert_eq!(p.scale_ppm, MIN_SCALE_PPM, "{p:?}");
        let caps: u64 = p.caps.iter().sum();
        assert_eq!(caps, FIXED.iter().map(|&c| scaled(c, MIN_SCALE_PPM)).sum());
        assert!(caps < 512 * MIB);
    }

    #[test]
    fn exhausted_headroom_falls_to_the_floor_not_to_zero() {
        let imported = 7 * GIB;
        let p = run(&bc250(512 * MIB, 0, imported, 250 * MIB), true, imported, 0);
        assert_eq!(p.room, 0);
        assert_eq!(p.scale_ppm, MIN_SCALE_PPM);
        assert_eq!(p.caps[0], 128 * MIB);
        assert_eq!(p.caps[4], 32 * MIB);
        assert_eq!(p.caps[TEXTURE], 128 * MIB);
    }

    #[test]
    fn each_window_lowers_caps_monotonically() {
        let mut last = u64::MAX;
        for windows in 0..=28u64 {
            let imported = windows * 256 * MIB;
            let s = bc250(768 * MIB, 64 * MIB, imported, 250 * MIB);
            let p = run(&s, true, imported, 256 * MIB);
            let caps: u64 = p.caps.iter().sum();
            assert!(caps <= last, "windows={windows}");
            last = caps;
        }
    }

    #[test]
    fn idle_bytes_count_as_reclaimable_room() {
        // The same free space allows more caps when pools already hold the
        // difference: idle bytes are inside usage and can be evicted.
        let imported = 4 * GIB;
        let s = bc250(GIB, 64 * MIB, imported, 250 * MIB);
        let lean = run(&s, true, imported, 0);
        let warm = run(&s, true, imported, 512 * MIB);
        assert!(lean.room > 0, "{lean:?}");
        assert_eq!(warm.room, lean.room + 512 * MIB);
        assert!(warm.scale_ppm > lean.scale_ppm);
        assert!(warm.scale_ppm < FULL_SCALE_PPM);
    }

    #[test]
    fn without_the_extension_imports_are_subtracted_from_the_heap_size() {
        // No VK_EXT_memory_budget: the largest device-local heap size, as the
        // creation-time budget used, minus imports and idle pools.
        let s = sample(false, 0, &[(8 * GIB, 0, 0, true), (16 * GIB, 0, 0, false)]);
        let p = plan(&s, false, 0, 0, 0, FIXED, RECORDING).unwrap();
        assert_eq!((p.budget, p.free), (8 * GIB, 8 * GIB));
        assert_eq!(p.scale_ppm, FULL_SCALE_PPM);
        let p = plan(&s, false, 6 * GIB, 256 * MIB, 0, FIXED, RECORDING).unwrap();
        assert_eq!(p.usage, 6 * GIB + 256 * MIB);
        assert_eq!(p.free, 2 * GIB - 256 * MIB);
        assert!(p.scale_ppm < FULL_SCALE_PPM);
    }

    #[test]
    fn protected_texture_idle_is_usage_not_room() {
        // ln22 at t=147 s: 24 windows (6 GiB), 1.15 GiB idle with the caps
        // already at the floor and evicted=0. Most of that idle was the
        // texture working set the trim keeps at any scale.
        let s = bc250(500 * MIB, 40 * MIB, 6 * GIB, 250 * MIB);
        let idle = 1150 * MIB;
        let all_idle = plan(&s, true, 6 * GIB, idle, 0, FIXED, RECORDING).unwrap();
        let honest = plan(&s, true, 6 * GIB, 150 * MIB, 1000 * MIB, FIXED, RECORDING).unwrap();
        assert_eq!(all_idle.free, honest.free, "live usage already has both");
        assert_eq!(
            all_idle.room.saturating_sub(honest.room),
            (1000 * MIB).min(all_idle.room)
        );
        assert!(honest.scale_ppm <= all_idle.scale_ppm);
        assert_eq!(honest.protected, 1000 * MIB);
        // Without the extension the protected bytes are usage.
        let s = sample(false, 0, &[(8 * GIB, 0, 0, true)]);
        let p = plan(&s, false, GIB, 256 * MIB, 512 * MIB, FIXED, RECORDING).unwrap();
        assert_eq!(p.usage, GIB + 768 * MIB);
        assert_eq!(p.free, 8 * GIB - GIB - 768 * MIB);
        assert_eq!(p.room, p.free + 256 * MIB - p.reserve);
        assert!(format!(
            "{}",
            MemoryReport {
                plan: Some(p),
                ..Default::default()
            }
        )
        .contains(" protected=536870912 "));
    }

    #[test]
    fn discrete_uses_the_largest_device_local_heap_only() {
        let s = sample(
            true,
            0,
            &[
                (8 * GIB, 7 * GIB, GIB, true),
                (32 * GIB, 30 * GIB, 0, false),
            ],
        );
        let p = run(&s, false, 0, 0);
        assert_eq!((p.budget, p.usage, p.free), (7 * GIB, GIB, 6 * GIB));
        assert!(run(&s, true, 0, 0).budget > p.budget);
    }

    #[test]
    fn celeste_plan_never_lowers_recording_admission_or_the_texture_working_set() {
        let gpu = crate::lifetime_tests::gpu();
        // The BC-250's device-local heap budget at creation.
        *gpu.recording_heap_bytes.lock().unwrap() = 5_400_000_000;
        let recording = gpu.recording_budget_bytes();
        assert_eq!(recording as u64, 1024 * MIB);
        let ceilings = gpu.idle_pools().map(|p| p.1);
        assert_eq!(ceilings, FIXED);
        let (s, imported, idle) = celeste();
        let p = plan(&s, true, imported, idle, 0, ceilings, recording as u64).unwrap();
        gpu.apply_memory_plan(&p);
        assert_eq!(*gpu.recording_heap_bytes.lock().unwrap(), 5_400_000_000);
        assert_eq!(gpu.recording_budget_bytes(), recording);
        // Texture: the scaled idle cap, but never below the working set.
        let working_set = 400 * MIB as usize;
        assert!(gpu.texture_idle_limit() as u64 >= 114_294_864);
        assert_eq!(gpu.texture_idle_limit_for(working_set), working_set);
        // Even at the floor the working set stays and recording is unchanged.
        gpu.apply_memory_plan(&Plan {
            scale_ppm: MIN_SCALE_PPM,
            caps: ceilings.map(|c| scaled(c, MIN_SCALE_PPM)),
            ..p
        });
        assert_eq!(gpu.recording_budget_bytes(), recording);
        assert_eq!(gpu.texture_idle_limit_for(working_set), working_set);
        assert_eq!(gpu.texture_idle_limit() as u64, 128 * MIB);
    }

    #[test]
    fn applied_plan_evicts_idle_storage_and_full_scale_restores_static_caps() {
        let mut gpu = crate::lifetime_tests::gpu_with_native_images();
        gpu.set_deferred(true);
        // Two alternating extents leave one completed pair idle.
        for (width, height) in [(1920, 1088), (1024, 576)] {
            let mut pixels = vec![7; width as usize * height as usize * 4];
            gpu.load_target(width, height, &pixels).unwrap();
            gpu.finish_batch(&mut pixels).unwrap();
        }
        let idle = gpu.lane.target_cache.lock().unwrap().idle_bytes();
        assert!(idle > 0);
        *gpu.recording_heap_bytes.lock().unwrap() = 2 * GIB;
        let ceilings = gpu.idle_pools().map(|p| p.1);
        let mut squeezed = Plan {
            scale_ppm: MIN_SCALE_PPM,
            caps: ceilings.map(|c| scaled(c, MIN_SCALE_PPM)),
            ..Default::default()
        };
        squeezed.caps[4] = idle - 1;
        let scratch = gpu.buffer_pool.lock().unwrap().stats.bytes;
        assert!(scratch > 0, "LOAD scratch returned to the pool");
        squeezed.caps[0] = scratch - 1;
        assert!(gpu.apply_memory_plan(&squeezed) > 0);
        {
            let cache = gpu.lane.target_cache.lock().unwrap();
            assert_eq!((cache.idle_bytes(), cache.byte_limit()), (0, idle - 1));
            assert!(cache.active.is_some(), "the resident pair is in use");
        }
        assert_eq!(*gpu.recording_heap_bytes.lock().unwrap(), 2 * GIB);
        assert_eq!(gpu.recording_budget_bytes() as u64, 768 * MIB);
        // Texture device bound: heap / 4 (static), then the live scale.
        assert_eq!(gpu.texture_idle_limit() as u64, 512 * MIB / 8);
        {
            let pool = gpu.buffer_pool.lock().unwrap();
            assert!(pool.stats.bytes < scratch);
            assert_eq!(pool.max_bytes(), scratch - 1);
        }
        assert_eq!(gpu.depth_image_pool.lock().unwrap().max_bytes(), 8 * MIB);
        let report = gpu.memory_report();
        assert_eq!(report.source, "none");
        assert_eq!(report.pools[0].1, scratch - 1);
        assert!(report.pools[0].0 < scratch);
        assert_eq!(report.pools[4], (0, idle - 1));
        // Headroom back: exactly the static caps again.
        gpu.apply_memory_plan(&Plan {
            scale_ppm: FULL_SCALE_PPM,
            caps: ceilings,
            ..Default::default()
        });
        assert_eq!(gpu.buffer_pool.lock().unwrap().max_bytes(), 1024 * MIB);
        assert_eq!(gpu.staging_pool.lock().unwrap().max_bytes(), 32 * MIB);
        assert_eq!(
            gpu.lane.target_cache.lock().unwrap().byte_limit(),
            crate::target_cache::MAX_IDLE_BYTES
        );
        assert_eq!(gpu.texture_idle_limit() as u64, 512 * MIB);
        unsafe { std::mem::ManuallyDrop::drop(&mut gpu) };
        assert_eq!(crate::lifetime_tests::allocated_bytes(), 0);
    }

    #[test]
    fn report_line_is_bounded_and_names_every_pool() {
        let mut heaps = sample(true, 0, &[(GIB, GIB / 2, GIB / 4, false)]);
        heaps.count = 64; // clamped to VK_MAX_MEMORY_HEAPS
        let line = MemoryReport {
            source: "ext",
            heaps,
            pools: [(1, 2); POOL_COUNT],
            ..Default::default()
        }
        .to_string();
        assert!(line.starts_with("source=ext unified=false import_windows=0"));
        assert!(line.contains("heaps=0:host:1073741824/536870912/268435456,1:host:0/0/0"));
        assert_eq!(line.matches(':').count(), 2 * vk::MAX_MEMORY_HEAPS);
        for name in POOLS {
            assert!(line.contains(&format!(" {name}=1/2")), "{line}");
        }
        assert!(line.contains("plan=none"));
        assert!(line.len() < 2048);
    }

    #[test]
    #[ignore = "requires Vulkan; prints the live memory line of this host"]
    fn live_device_reports_its_budget_and_keeps_static_caps_when_unconstrained() {
        let gpu = crate::Vk::new().unwrap();
        let report = gpu.memory_report();
        eprintln!("opgpu: memory {report}");
        assert_ne!(report.source, "none");
        let plan = report.plan.expect("device creation plans once");
        assert!(plan.budget > 0 && plan.free > 0);
        if plan.scale_ppm == FULL_SCALE_PPM {
            assert_eq!(report.pools[0].1, crate::reuse::MAX_IDLE_BUFFER_BYTES);
            assert_eq!(report.pools[4].1, crate::target_cache::MAX_IDLE_BYTES);
        }
    }

    #[test]
    fn empty_heaps_change_nothing() {
        assert!(plan(&Sample::default(), true, 0, 0, 0, FIXED, RECORDING).is_none());
    }

    #[test]
    fn refresh_is_due_on_imports_force_or_age() {
        let now = std::time::Instant::now();
        let mut state = State::default();
        assert!(!state.due(0, now, true), "no source: never");
        state.source = Some(Source {
            physical: vk::PhysicalDevice::null(),
            live: true,
            unified: true,
        });
        assert!(state.due(0, now, false), "first sample");
        state.sampled_at = Some(now);
        state.plan = Some(Plan::default());
        assert!(!state.due(0, now, false));
        assert!(state.due(256 * MIB, now, false), "import changed");
        assert!(state.due(0, now, true));
        assert!(state.due(0, now + REFRESH, false));
    }

    #[test]
    fn driver_sampling_is_throttled_independently_of_replanning() {
        let now = std::time::Instant::now();
        let mut state = State::default();
        assert!(state.sample(now, 0, |_| panic!("no source")).is_none());
        state.source = Some(Source {
            physical: vk::PhysicalDevice::null(),
            live: true,
            unified: true,
        });
        let first = sample(true, 0, &[(8 * GIB, 7 * GIB, GIB, true)]);
        assert_eq!(state.sample(now, 0, |_| first).unwrap().1, first);
        assert_eq!(state.refreshes, 1);
        state.plan = Some(run(&first, true, 0, 0));

        for elapsed in [0, 1, 125, 249] {
            let at = now + std::time::Duration::from_millis(elapsed);
            for force in [false, true] {
                assert!(state.due(256 * MIB, at, force), "imports replan");
                let cached = state
                    .sample(at, 256 * MIB, |_| panic!("sampling too soon"))
                    .unwrap()
                    .1;
                assert_eq!(cached, first);
                assert_eq!(state.sampled_at, Some(now));
                assert_eq!(state.refreshes, 1);
                let adjusted = run(&cached, true, 256 * MIB, 0);
                assert_eq!(adjusted.imported, 256 * MIB);
            }
        }

        // A sample with no usable heaps still consumes the sampling interval:
        // the missing plan must not cause another driver call next submit.
        let at = now + REFRESH;
        assert_eq!(
            state.sample(at, 0, |_| Sample::default()).unwrap().1,
            Sample::default()
        );
        assert_eq!(state.sampled_at, Some(at));
        assert_eq!(state.refreshes, 2);
        state.plan = None;
        assert!(state.due(0, at, true));
        state.sample(at, 0, |_| panic!("empty samples are throttled too"));
        assert_eq!(state.refreshes, 2);
    }

    #[test]
    fn cached_live_import_growth_shrinks_idle_caps_without_another_query() {
        let now = std::time::Instant::now();
        let mut state = State {
            source: Some(Source {
                physical: vk::PhysicalDevice::null(),
                live: true,
                unified: true,
            }),
            ..Default::default()
        };
        let baseline = GIB;
        let idle = 512 * MIB;
        let first = state
            .sample(now, baseline, |_| {
                sample(true, 0, &[(4 * GIB, 4 * GIB, 2 * GIB, true)])
            })
            .unwrap()
            .1;
        assert_eq!(first.imported, baseline);
        state.plan = Some(run(&first, true, baseline, idle));
        assert!(state.plan.unwrap().caps[0] >= idle);

        // Several new windows inside the cache interval must be charged
        // against the original snapshot, even after intervening replans.
        for (elapsed, growth) in [(1, 256 * MIB), (125, GIB), (249, 1920 * MIB)] {
            let at = now + std::time::Duration::from_millis(elapsed);
            let imported = baseline + growth;
            assert!(state.due(imported, at, false));
            let cached = state
                .sample(at, imported, |_| panic!("sampling too soon"))
                .unwrap()
                .1;
            assert_eq!(cached, first);
            let adjusted = run(&cached, true, imported, idle);
            assert_eq!(adjusted.usage, 2 * GIB + growth);
            assert_eq!(adjusted.free, 2 * GIB - growth);
            assert!(adjusted.scale_ppm <= state.plan.unwrap().scale_ppm);
            state.plan = Some(adjusted);
        }
        let squeezed = state.plan.unwrap();
        assert_eq!(squeezed.free, 128 * MIB);
        assert_eq!(squeezed.caps[0], 128 * MIB);
        // The old plan kept 512 MiB idle with only 128 MiB free, so a new
        // incompatible 256 MiB buffer could fail. Lowering the cap reclaims
        // enough completed storage for that allocation.
        assert!(idle - squeezed.caps[0] + squeezed.free >= 256 * MIB);
        assert_eq!(state.sampled_at, Some(now));
        assert_eq!(state.refreshes, 1);

        // Force cannot double-charge growth or bypass the query throttle.
        let at = now + std::time::Duration::from_millis(249);
        assert!(state.due(squeezed.imported, at, true));
        let cached = state
            .sample(at, squeezed.imported, |_| panic!("forced query too soon"))
            .unwrap()
            .1;
        assert_eq!(run(&cached, true, squeezed.imported, idle), squeezed);

        // A fresh query includes the windows in its usage. Reset the import
        // baseline so the same bytes are not charged a second time.
        let fresh = state
            .sample(now + REFRESH, squeezed.imported, |_| {
                sample(true, 0, &[(4 * GIB, 4 * GIB, squeezed.usage, true)])
            })
            .unwrap()
            .1;
        assert_eq!(fresh.imported, squeezed.imported);
        assert_eq!(run(&fresh, true, squeezed.imported, idle), squeezed);
        assert_eq!(state.refreshes, 2);
        let next = run(&fresh, true, squeezed.imported + 256 * MIB, idle);
        assert_eq!(next.usage, squeezed.usage + 256 * MIB);
        assert_eq!(next.free, 0, "growth saturates free space at zero");
        let released = run(&fresh, true, 0, idle);
        assert_eq!(
            released.free, squeezed.free,
            "no speculative release credit"
        );
        assert_eq!(released.usage, squeezed.usage);
    }

    #[test]
    fn cached_import_growth_reduces_free_space_across_radv_heaps() {
        let (s, imported, idle) = celeste();
        let before = run(&s, true, imported, idle);
        let after = run(&s, true, imported + 256 * MIB, idle);
        // The GTT heap is already over budget, but additional imports also
        // consume physical memory backing the device-local heap's headroom.
        assert_eq!(after.usage, before.usage + 256 * MIB);
        assert_eq!(after.free, before.free - 256 * MIB);
        assert!(after.scale_ppm < before.scale_ppm);
        let saturated = run(&s, true, u64::MAX, idle);
        assert_eq!(saturated.usage, u64::MAX);
        assert_eq!(saturated.free, 0);
    }

    #[test]
    fn reports_and_import_changes_reuse_the_cached_snapshot() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static QUERIES: AtomicU64 = AtomicU64::new(0);
        unsafe extern "system" fn query(
            _: vk::PhysicalDevice,
            _: *mut vk::PhysicalDeviceMemoryProperties2<'_>,
        ) {
            QUERIES.fetch_add(1, Ordering::Relaxed);
        }

        let mut gpu = crate::lifetime_tests::gpu();
        // SAFETY: this test table only counts unexpected driver queries. No
        // real Vulkan handles are used, and the test device is ManuallyDrop.
        std::sync::Arc::get_mut(&mut gpu.shared).unwrap().instance = unsafe {
            ash::Instance::load_with(
                |name| {
                    if name == c"vkGetPhysicalDeviceMemoryProperties2" {
                        query as *const () as *const _
                    } else {
                        std::ptr::null()
                    }
                },
                vk::Instance::null(),
            )
        };

        for live in [false, true] {
            let cached = sample(live, 0, &[(8 * GIB, 7 * GIB, GIB, true)]);
            // Hold the clock beyond this test so scheduling cannot make it
            // flaky. Exact REFRESH boundaries are tested with synthetic time.
            let sampled_at = std::time::Instant::now() + std::time::Duration::from_secs(60);
            *gpu.memory_budget.lock().unwrap() = State {
                source: Some(Source {
                    physical: vk::PhysicalDevice::null(),
                    live,
                    unified: true,
                }),
                sampled_at: Some(sampled_at),
                sample: cached,
                refreshes: 1,
                ..Default::default()
            };
            gpu.refresh_memory_budget(true);
            for imported in [256 * MIB, 512 * MIB, 0] {
                gpu.imports.lock().unwrap().stats.imported_bytes = imported;
                gpu.refresh_memory_budget(false);
                for _ in 0..2 {
                    let report = gpu.memory_report();
                    assert_eq!(report.heaps, cached);
                    assert_eq!(report.source, if live { "ext" } else { "heap_size" });
                    assert_eq!(report.import_bytes, imported);
                    let plan = report.plan.unwrap();
                    assert_eq!(plan.imported, imported);
                    let usage = if live { GIB + imported } else { imported };
                    let budget = if live { 7 * GIB } else { 8 * GIB };
                    assert_eq!(plan.usage, usage);
                    assert_eq!(plan.free, budget - usage);
                    assert_eq!(report.refreshes, 1);
                }
                assert_eq!(
                    gpu.memory_budget.lock().unwrap().sampled_at,
                    Some(sampled_at)
                );
                assert_eq!(QUERIES.load(Ordering::Relaxed), 0);
            }
        }
    }
}
