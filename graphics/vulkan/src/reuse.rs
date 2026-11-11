// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Bounded storage for idle resources only. Owners keep resources outside this
//! pool until queued work, synchronous completion, recovery and readback end.

use std::time::{Duration, Instant};

pub(super) const MAX_BUFFER_BYTES: u64 = 64 * 1024 * 1024;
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

#[derive(Clone, Copy, Default)]
pub(super) struct Stats {
    pub hits: u64,
    pub misses: u64,
    pub bytes: u64,
    pub trims: u64,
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
            removed.push(value);
            return removed;
        }
        while self.idle.len() >= self.max_count || self.stats.bytes > self.max_bytes - bytes {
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
            removed.push(self.remove_oldest());
        }
        removed
    }

    pub fn drain(&mut self) -> impl Iterator<Item = T> + '_ {
        self.stats.bytes = 0;
        self.idle.drain(..).map(|entry| entry.value)
    }

    #[cfg(test)]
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
        assert_eq!(pool.put((), 3, 4), vec![1]); // count
        assert_eq!(pool.put((), 4, 8), vec![2, 3]); // actual allocation bytes
        assert_eq!(pool.put((), 5, 11), vec![5]); // oversize
        assert_eq!(pool.put((), 8, 8), vec![4]);
        assert_eq!(pool.drain().collect::<Vec<_>>(), vec![8]);
        assert_eq!((pool.len(), pool.stats.bytes, pool.stats.trims), (0, 0, 5));
        pool.put((), 6, 4);
        pool.put((), 7, 4);
        assert_eq!(pool.drain().collect::<Vec<_>>(), vec![6, 7]);
        assert_eq!((pool.len(), pool.stats.bytes), (0, 0));
    }
}
