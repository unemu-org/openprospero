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
const MAX_IDLE: Duration = Duration::from_secs(2);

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
