// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Bounded storage for idle resources only. Owners keep resources outside this
//! pool until queued work, synchronous completion, recovery and readback end.

use std::time::{Duration, Instant};

// Actual allocation bytes (including driver alignment) bound idle retention.
// A ~432 MB stream of misses alone exceeds the old 128 MiB budget. One GiB
// leaves room for power-of-two classes and interleaved context scratch, while
// adding at most 896 MiB over the old idle limit on a unified-memory Mac.
pub(super) const MAX_IDLE_BUFFER_BYTES: u64 = 1024 * 1024 * 1024;
pub(super) const MAX_IDLE_BUFFERS: usize = 256;
pub(super) const MAX_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
// Persistent launch/upload staging has a separate budget, including checked-out,
// submitted, observed/recovery and idle allocations on every device lane.
// Oversized intervals use unpooled copy staging, unmapped before submission.
pub(super) const MAX_STAGING_BYTES: u64 = 256 * 1024 * 1024;
pub(super) const MAX_STAGING_BUFFERS: usize = 128;
pub(super) const MAX_IDLE_STAGING_BYTES: u64 = 32 * 1024 * 1024;
pub(super) const MAX_IDLE_STAGING_BUFFERS: usize = 16;
const MAX_IDLE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct BufferStorage {
    pub mapped_bytes: u64,
    pub mapped_bos: usize,
    pub staging_bytes: u64,
    pub staging_bos: usize,
    pub replay_bytes: u64,
    pub replay_bos: usize,
}
impl BufferStorage {
    fn admits_staging(&self, bytes: u64) -> bool {
        self.staging_bytes
            .saturating_add(self.replay_bytes)
            .saturating_add(bytes)
            <= MAX_STAGING_BYTES
            && self.staging_bos + self.replay_bos < MAX_STAGING_BUFFERS
    }
}

// Admission holds actual driver bytes and one BO for a second staging buffer.
// No Vulkan allocation/map occurs until replay; other lanes and idle storage
// cannot spend this headroom. Reuse the original capacity/usage on replay so
// its memory requirements are identical, even for a shorter valid prefix.
pub(super) struct ReplayReservation {
    storage: std::sync::Arc<std::sync::Mutex<BufferStorage>>,
    bytes: u64,
    pub capacity: usize,
}
impl ReplayReservation {
    pub fn reserve(
        storage: &std::sync::Arc<std::sync::Mutex<BufferStorage>>,
        bytes: u64,
        capacity: usize,
    ) -> Result<Self, String> {
        let mut live = storage.lock().unwrap();
        if !live.admits_staging(bytes) {
            return Err("staging budget requires completion: replay headroom".into());
        }
        live.replay_bytes += bytes;
        live.replay_bos += 1;
        Ok(Self {
            storage: storage.clone(),
            bytes,
            capacity,
        })
    }

    pub fn consume(&mut self, bytes: u64) -> Result<std::sync::Arc<BufferCharge>, String> {
        if bytes > self.bytes || self.bytes == 0 {
            return Err("replay staging exceeds admission reservation".into());
        }
        let mut live = self.storage.lock().unwrap();
        // Transfer under one lock: admission on another lane cannot steal the
        // reservation between its release and the actual allocation charge.
        live.replay_bytes -= self.bytes;
        live.replay_bos -= 1;
        self.bytes = 0;
        live.staging_bytes += bytes;
        live.staging_bos += 1;
        live.mapped_bytes += bytes;
        live.mapped_bos += 1;
        Ok(std::sync::Arc::new(BufferCharge {
            storage: self.storage.clone(),
            bytes,
            staging: true,
        }))
    }
}
impl Drop for ReplayReservation {
    fn drop(&mut self) {
        if self.bytes != 0 {
            let mut live = self.storage.lock().unwrap();
            live.replay_bytes -= self.bytes;
            live.replay_bos -= 1;
        }
    }
}

// One charge per owned Vulkan allocation. Views clone the Arc, never the
// charge. Failure paths drop the reservation before returning to the caller.
pub(super) struct BufferCharge {
    storage: std::sync::Arc<std::sync::Mutex<BufferStorage>>,
    bytes: u64,
    staging: bool,
}
impl BufferCharge {
    pub fn reserve(
        storage: &std::sync::Arc<std::sync::Mutex<BufferStorage>>,
        bytes: u64,
        staging: bool,
    ) -> Result<std::sync::Arc<Self>, String> {
        let mut live = storage.lock().unwrap();
        if staging && !live.admits_staging(bytes) {
            return Err(format!(
                "staging budget requires completion: request_bytes={bytes} live_staging_bytes={} staging_bo_count={}",
                live.staging_bytes, live.staging_bos
            ));
        }
        live.mapped_bytes += bytes;
        live.mapped_bos += 1;
        if staging {
            live.staging_bytes += bytes;
            live.staging_bos += 1;
        }
        Ok(std::sync::Arc::new(Self {
            storage: storage.clone(),
            bytes,
            staging,
        }))
    }
}
impl Drop for BufferCharge {
    fn drop(&mut self) {
        let mut live = self.storage.lock().unwrap();
        live.mapped_bytes -= self.bytes;
        live.mapped_bos -= 1;
        if self.staging {
            live.staging_bytes -= self.bytes;
            live.staging_bos -= 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BufferKey {
    pub usage: u32,
    pub memory_type: u32,
    pub capacity: usize,
}

pub(super) fn capacity(size: usize) -> Option<usize> {
    size.max(4).checked_next_power_of_two()
}

pub(super) fn buffer_capacity(size: usize) -> Option<usize> {
    capacity(size).filter(|&bytes| bytes as u64 <= MAX_BUFFER_BYTES)
}

// Attachment scratch repeats at stable surface extents. Exact keys preserve
// reuse without nearly doubling each 1080p LOAD/conversion/readback buffer.
pub(super) fn scratch_capacity(size: usize) -> Option<usize> {
    Some(size.max(4)).filter(|&bytes| bytes as u64 <= MAX_BUFFER_BYTES)
}

#[derive(Clone, Copy, Default)]
pub(super) struct Stats {
    pub hits: u64,
    pub misses: u64,
    pub bytes: u64,
    pub trims: u64,
    pub trim_bytes: u64,
    pub trim_count: u64,
    pub trim_age: u64,
    pub reject_bytes: u64,
    pub reject_count: u64,
}

struct Entry<K, T> {
    key: K,
    value: T,
    bytes: u64,
    idle_since: Instant,
}

pub(super) struct Pool<K, T> {
    idle: std::collections::VecDeque<Entry<K, T>>,
    /// The configured cap; a live budget may lower `max_bytes` below it.
    ceiling: u64,
    max_bytes: u64,
    max_count: usize,
    clock: Box<dyn Fn() -> Instant + Send>,
    pub stats: Stats,
}

impl<K: PartialEq, T> Pool<K, T> {
    pub fn new(max_bytes: u64, max_count: usize) -> Self {
        Self::with_clock(max_bytes, max_count, Instant::now)
    }

    pub fn with_clock(
        max_bytes: u64,
        max_count: usize,
        clock: impl Fn() -> Instant + Send + 'static,
    ) -> Self {
        Self {
            idle: Default::default(),
            ceiling: max_bytes,
            max_bytes,
            max_count,
            clock: Box::new(clock),
            stats: Stats::default(),
        }
    }

    pub fn take(&mut self, key: K) -> Option<T> {
        self.take_matching(|candidate| *candidate == key)
    }

    pub fn take_matching(&mut self, matches: impl Fn(&K) -> bool) -> Option<T> {
        let found = self.idle.iter().rposition(|entry| matches(&entry.key));
        if let Some(i) = found {
            let entry = self.idle.remove(i).unwrap();
            self.stats.bytes -= entry.bytes;
            self.stats.hits += 1;
            Some(entry.value)
        } else {
            self.stats.misses += 1;
            None
        }
    }

    /// The caller must have released *all* users, including unsubmitted commands
    /// and retained publication sources. Pending resources never enter idle.
    /// Return rejected/evicted values to the device owner for destruction.
    pub fn put(&mut self, key: K, value: T, bytes: u64) -> Vec<T> {
        let mut removed = Vec::new();
        if bytes > self.max_bytes || self.max_count == 0 {
            self.stats.trims += 1;
            if bytes > self.max_bytes {
                self.stats.reject_bytes += 1;
            } else {
                self.stats.reject_count += 1;
            }
            removed.push(value);
            return removed;
        }
        while self.idle.len() >= self.max_count || self.stats.bytes > self.max_bytes - bytes {
            // Count one primary cause per eviction, even if both caps apply.
            if self.stats.bytes > self.max_bytes - bytes {
                self.stats.trim_bytes += 1;
            } else {
                self.stats.trim_count += 1;
            }
            removed.push(self.remove_oldest());
        }
        self.stats.bytes += bytes;
        self.idle.push_back(Entry {
            key,
            value,
            bytes,
            idle_since: (self.clock)(),
        });
        removed
    }

    fn remove_oldest(&mut self) -> T {
        let entry = self.idle.pop_front().unwrap();
        self.stats.bytes -= entry.bytes;
        self.stats.trims += 1;
        entry.value
    }

    /// End of submit: bound idle wall time independently of compositor/title
    /// submission frequency. The byte/count caps still apply immediately.
    pub fn end_submit(&mut self) -> Vec<T> {
        let now = (self.clock)();
        let mut removed = Vec::new();
        while self
            .idle
            .front()
            .is_some_and(|entry| now.saturating_duration_since(entry.idle_since) > MAX_IDLE)
        {
            self.stats.trim_age += 1;
            removed.push(self.remove_oldest());
        }
        removed
    }

    /// Live budget (memory_budget.rs): a lower cap evicts the oldest idle
    /// entries at once; they are returned for destruction like `put`'s.
    /// Never above the configured ceiling.
    pub fn set_max_bytes(&mut self, max_bytes: u64) -> Vec<T> {
        self.max_bytes = max_bytes.min(self.ceiling);
        let mut removed = Vec::new();
        while self.stats.bytes > self.max_bytes {
            self.stats.trim_bytes += 1;
            removed.push(self.remove_oldest());
        }
        removed
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn ceiling(&self) -> u64 {
        self.ceiling
    }

    pub fn drain(&mut self) -> impl Iterator<Item = T> + '_ {
        self.stats.bytes = 0;
        self.idle.drain(..).map(|entry| entry.value)
    }

    pub fn len(&self) -> usize {
        self.idle.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_reservation_protects_actual_bytes_and_transfers_without_extra_headroom() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(BufferStorage::default()));
        let original = BufferCharge::reserve(&storage, MAX_STAGING_BYTES / 2, true).unwrap();
        let mut replay = ReplayReservation::reserve(
            &storage,
            MAX_STAGING_BYTES / 2,
            (MAX_STAGING_BYTES / 2) as usize,
        )
        .unwrap();
        // A competing lane cannot spend even one byte of reserved headroom.
        assert!(BufferCharge::reserve(&storage, 1, true).is_err());
        assert!(replay.consume(MAX_STAGING_BYTES / 2 + 1).is_err());
        assert_eq!(storage.lock().unwrap().replay_bytes, MAX_STAGING_BYTES / 2);
        let recovered = replay.consume(MAX_STAGING_BYTES / 2).unwrap();
        assert_eq!(storage.lock().unwrap().staging_bytes, MAX_STAGING_BYTES);
        assert_eq!(storage.lock().unwrap().replay_bytes, 0);
        assert_eq!(storage.lock().unwrap().replay_bos, 0);
        drop((replay, recovered, original));
        assert_eq!(storage.lock().unwrap().mapped_bos, 0);
    }

    #[test]
    fn replay_reservation_protects_bo_slots_and_unused_reservations_release() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(BufferStorage::default()));
        let mut originals = Vec::new();
        let mut reservations = Vec::new();
        for _ in 0..MAX_STAGING_BUFFERS / 2 {
            originals.push(BufferCharge::reserve(&storage, 8, true).unwrap());
            reservations.push(ReplayReservation::reserve(&storage, 8, 8).unwrap());
        }
        assert!(BufferCharge::reserve(&storage, 8, true).is_err());
        assert!(ReplayReservation::reserve(&storage, 8, 8).is_err());
        let replay = reservations.last_mut().unwrap().consume(8).unwrap();
        assert!(BufferCharge::reserve(&storage, 8, true).is_err());
        assert_eq!(
            storage.lock().unwrap().staging_bos,
            MAX_STAGING_BUFFERS / 2 + 1
        );
        drop((originals, reservations, replay));
        let live = storage.lock().unwrap();
        assert_eq!(live.staging_bos, 0);
        assert_eq!(live.replay_bytes, 0);
        assert_eq!(live.replay_bos, 0);
    }

    #[test]
    fn staging_charges_bound_actual_allocation_bytes_even_with_cloned_views() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(BufferStorage::default()));
        let charge = BufferCharge::reserve(&storage, MAX_STAGING_BYTES - 4096, true).unwrap();
        let view = charge.clone();
        // Include driver alignment rather than just the logical request/class.
        assert!(BufferCharge::reserve(&storage, 4097, true).is_err());
        let tail = BufferCharge::reserve(&storage, 4096, true).unwrap();
        assert_eq!(storage.lock().unwrap().staging_bytes, MAX_STAGING_BYTES);
        drop(charge);
        assert_eq!(storage.lock().unwrap().staging_bos, 2);
        drop((view, tail));
        assert_eq!(storage.lock().unwrap().mapped_bos, 0);
        assert_eq!(storage.lock().unwrap().staging_bytes, 0);
    }

    #[test]
    fn lowered_byte_cap_evicts_oldest_and_bounds_later_puts() {
        let mut pool = Pool::new(64, 8);
        for id in 0..4 {
            assert!(pool.put((), id, 16).is_empty());
        }
        assert_eq!(pool.set_max_bytes(40), vec![0, 1]);
        assert_eq!(
            (pool.stats.bytes, pool.len(), pool.max_bytes()),
            (32, 2, 40)
        );
        assert_eq!(pool.stats.trim_bytes, 2);
        // A put above the new cap is rejected; one within it evicts the oldest.
        assert_eq!(pool.put((), 9, 41), vec![9]);
        assert_eq!(pool.put((), 5, 16), vec![2]);
        assert_eq!(pool.stats.bytes, 32);
        // Raising the cap evicts nothing, admits again, and stops at the ceiling.
        assert!(pool.set_max_bytes(1 << 40).is_empty());
        assert_eq!((pool.max_bytes(), pool.ceiling()), (64, 64));
        assert!(pool.put((), 6, 32).is_empty());
        assert_eq!(pool.stats.bytes, 64);
    }

    #[test]
    fn classes_and_compatibility() {
        assert_eq!(capacity(0), Some(4));
        assert_eq!(capacity(4), Some(4));
        assert_eq!(capacity(5), Some(8));
        assert_eq!(capacity(usize::MAX), None);
        assert_eq!(buffer_capacity(0), Some(4));
        assert_eq!(
            buffer_capacity(64 * 1024 * 1024 + 1),
            Some(128 * 1024 * 1024)
        );
        assert_eq!(
            buffer_capacity(MAX_BUFFER_BYTES as usize),
            Some(MAX_BUFFER_BYTES as usize)
        );
        assert_eq!(buffer_capacity(MAX_BUFFER_BYTES as usize + 1), None);
        assert_eq!(buffer_capacity(usize::MAX), None);
        let key = BufferKey {
            usage: 3,
            memory_type: 2,
            capacity: 8,
        };
        let mut pool = Pool::new(64, 8);
        assert!(pool.put(key, 42, 16).is_empty());
        assert_eq!(pool.take(BufferKey { usage: 1, ..key }), None);
        assert_eq!(
            pool.take(BufferKey {
                memory_type: 1,
                ..key
            }),
            None
        );
        assert_eq!(pool.take(BufferKey { capacity: 4, ..key }), None);
        assert_eq!(pool.take(key), Some(42));
        assert_eq!(
            (pool.stats.hits, pool.stats.misses, pool.stats.bytes),
            (1, 3, 0)
        );
    }

    #[test]
    fn wall_clock_age_survives_many_submits_and_refreshes_on_return() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(Instant::now()));
        let clock = now.clone();
        let mut pool = Pool::with_clock(10, 2, move || *clock.lock().unwrap());
        pool.put((), 1, 4);
        for _ in 0..34 {
            assert!(pool.end_submit().is_empty());
        }
        *now.lock().unwrap() += MAX_IDLE;
        assert!(pool.end_submit().is_empty()); // boundary is inclusive
        assert_eq!(pool.take(()), Some(1));
        pool.put((), 1, 4); // return starts a new idle interval
        *now.lock().unwrap() += Duration::from_secs(1);
        pool.put((), 2, 4);
        *now.lock().unwrap() += Duration::from_secs(1) + Duration::from_nanos(1);
        assert_eq!(pool.end_submit(), vec![1]);
        assert_eq!((pool.len(), pool.stats.bytes, pool.stats.trims), (1, 4, 1));
        *now.lock().unwrap() += Duration::from_secs(1);
        assert_eq!(pool.end_submit(), vec![2]);
    }

    #[test]
    fn caps_trim_and_teardown() {
        let mut pool = Pool::new(10, 2);
        assert!(pool.put((), 1, 4).is_empty());
        assert!(pool.put((), 2, 4).is_empty());
        assert_eq!(pool.put((), 3, 4), vec![1]); // both caps; bytes is primary
        assert_eq!(pool.put((), 4, 8), vec![2, 3]); // actual allocation bytes
        assert_eq!(pool.put((), 5, 11), vec![5]); // oversize
        assert_eq!(pool.put((), 8, 8), vec![4]);
        assert_eq!(pool.drain().collect::<Vec<_>>(), vec![8]);
        assert_eq!((pool.len(), pool.stats.bytes, pool.stats.trims), (0, 0, 5));
        pool.put((), 6, 4);
        pool.put((), 7, 4);
        assert_eq!(pool.drain().collect::<Vec<_>>(), vec![6, 7]);
        assert_eq!((pool.len(), pool.stats.bytes), (0, 0));
        assert_eq!(
            (
                pool.stats.trim_bytes,
                pool.stats.trim_count,
                pool.stats.reject_bytes
            ),
            (4, 0, 1)
        );
    }

    #[test]
    fn rounded_working_set_survives_interleaved_batches() {
        // Synthetic coverage, not a reconstructed title trace: >512 MiB,
        // >128 simultaneous checkouts, a class above the former 64 MiB cap,
        // several usages/types and repeated instances of the same key.
        let mib = 1024 * 1024;
        let requests: Vec<_> = [
            (128 * mib, 1),
            (64 * mib, 4),
            (32 * mib, 2),
            (8 * mib, 8),
            (4096, 144),
        ]
        .into_iter()
        .flat_map(|(capacity, count)| {
            (0..count).map(move |i| BufferKey {
                usage: 1 + i % 3,
                memory_type: i % 2,
                capacity,
            })
        })
        .collect();
        assert_eq!(requests.len(), 159);
        let now = Instant::now();
        let mut pool = Pool::with_clock(MAX_IDLE_BUFFER_BYTES, MAX_IDLE_BUFFERS, move || now);
        let mut checked_out: Vec<_> = requests
            .iter()
            .enumerate()
            .map(|(i, &key)| {
                assert_eq!(pool.take(key), None);
                (key, i)
            })
            .collect();
        for &(key, id) in &checked_out {
            assert!(pool.put(key, id, key.capacity as u64).is_empty());
        }
        let other = BufferKey {
            usage: 7,
            memory_type: 1,
            capacity: 64 * mib,
        };
        assert!(pool.put(other, 999, other.capacity as u64).is_empty());
        let warm_misses = pool.stats.misses;
        for _ in 0..8 {
            checked_out.clear();
            for &key in &requests {
                checked_out.push((key, pool.take(key).expect("warm working set must hit")));
            }
            assert_eq!(pool.take(other), Some(999));
            assert!(pool.put(other, 999, other.capacity as u64).is_empty());
            for &(key, id) in &checked_out {
                assert!(pool.put(key, id, key.capacity as u64).is_empty());
            }
            assert!(pool.end_submit().is_empty());
            assert!(pool.stats.bytes <= MAX_IDLE_BUFFER_BYTES);
            assert!(pool.len() <= MAX_IDLE_BUFFERS);
        }
        assert_eq!(pool.stats.misses, warm_misses);
        assert_eq!(pool.stats.trims, 0);
    }

    #[test]
    fn production_bounds_use_allocation_bytes_and_trim_large_classes_by_age() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(Instant::now()));
        let clock = now.clone();
        let mut pool = Pool::with_clock(MAX_IDLE_BUFFER_BYTES, MAX_IDLE_BUFFERS, move || {
            *clock.lock().unwrap()
        });
        for id in 0..4 {
            assert!(pool.put((), id, MAX_BUFFER_BYTES).is_empty());
        }
        assert_eq!(pool.stats.bytes, MAX_IDLE_BUFFER_BYTES);
        // Driver alignment bytes count even when the logical class fits.
        assert_eq!(pool.put((), 4, MAX_BUFFER_BYTES + 4096), vec![0, 1]);
        assert_eq!(pool.stats.trim_bytes, 2);
        *now.lock().unwrap() += MAX_IDLE + Duration::from_nanos(1);
        assert_eq!(pool.end_submit(), vec![2, 3, 4]);
        assert_eq!(pool.stats.trim_age, 3);
        assert_eq!(pool.stats.bytes, 0);
        for id in 0..MAX_IDLE_BUFFERS {
            assert!(pool.put((), id, 4).is_empty());
        }
        assert_eq!(pool.put((), MAX_IDLE_BUFFERS, 4), vec![0]);
        assert_eq!(pool.stats.trim_count, 1);
        assert_eq!(pool.len(), MAX_IDLE_BUFFERS);
        assert_eq!(pool.stats.bytes, MAX_IDLE_BUFFERS as u64 * 4);
    }

    #[test]
    fn disabled_pool_and_simultaneous_caps_have_unambiguous_primary_causes() {
        let mut disabled = Pool::new(0, 0);
        assert_eq!(disabled.put((), 1, 4), vec![1]);
        assert_eq!(disabled.stats.reject_bytes, 1);
        assert_eq!(disabled.put((), 2, 0), vec![2]);
        assert_eq!(disabled.stats.reject_count, 1);
        let mut pool = Pool::new(4, 1);
        pool.put((), 1, 4);
        assert_eq!(pool.put((), 2, 4), vec![1]);
        assert_eq!((pool.stats.trim_bytes, pool.stats.trim_count), (1, 0));
    }
}
