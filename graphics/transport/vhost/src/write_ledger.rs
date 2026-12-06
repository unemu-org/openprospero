// SPDX-License-Identifier: BSD-2-Clause
//! Physical versions and GPU ownership, coalesced into runs of equal state.
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    subscribed: bool,
    version: Option<u64>,
    pending: usize,
}

pub struct Ledger {
    pub(crate) clock: u64,
    runs: BTreeMap<u64, State>,
    pub(crate) unharvested: usize,
    new_range: Option<(u64, u64)>,
    pub(crate) changes: Vec<(u64, u64, u64)>,
    pub(crate) valid: bool,
    pub(crate) pending_granules: u64,
    pub(crate) subscribed_granules: u64,
}
impl Default for Ledger {
    fn default() -> Self {
        Self {
            clock: 0,
            runs: BTreeMap::from([(0, State::default())]),
            unharvested: 0,
            new_range: None,
            changes: Vec::new(),
            valid: false,
            pending_granules: 0,
            subscribed_granules: 0,
        }
    }
}
impl Ledger {
    fn split(&mut self, at: u64) {
        let state = *self.runs.range(..=at).next_back().unwrap().1;
        self.runs.entry(at).or_insert(state);
    }
    fn update(&mut self, first: u64, end: u64, mut change: impl FnMut(&mut State)) {
        assert!(first < end && end < u64::MAX);
        self.split(first);
        self.split(end);
        let keys: Vec<_> = self.runs.range(first..=end).map(|(&at, _)| at).collect();
        for pair in keys.windows(2) {
            let n = pair[1] - pair[0];
            let state = self.runs.get_mut(&pair[0]).unwrap();
            let old = *state;
            change(state);
            self.unharvested = self.unharvested
                - usize::from(old.subscribed && old.version.is_none()) * n as usize
                + usize::from(state.subscribed && state.version.is_none()) * n as usize;
            self.pending_granules = self.pending_granules - u64::from(old.pending != 0) * n
                + u64::from(state.pending != 0) * n;
            self.subscribed_granules = self.subscribed_granules - u64::from(old.subscribed) * n
                + u64::from(state.subscribed) * n;
        }
        // Include the end boundary: completed ownership never accumulates runs
        // for unsubscribed memory. Only changed runs and their neighbours move.
        for at in keys {
            if at == 0 {
                continue;
            }
            let state = self.runs[&at];
            if self
                .runs
                .range(..at)
                .next_back()
                .is_some_and(|(_, prev)| *prev == state)
            {
                self.runs.remove(&at);
            }
        }
    }
    fn record_change(&mut self, first: u64, end: u64) -> u64 {
        self.clock = self.clock.checked_add(1).expect("S34 version exhaustion");
        self.changes.push((self.clock, first, end));
        if self.changes.len() > 65536 {
            self.changes.drain(..32768);
        }
        self.clock
    }
    #[cfg(test)]
    pub fn subscribe(&mut self, page: u64) {
        self.subscribe_range(page, page + 1);
    }
    pub fn subscribe_range(&mut self, first: u64, end: u64) {
        // Repeated subscriptions do no splitting, allocation or page walk.
        if self.states(first, end).all(|s| s.subscribed) {
            return;
        }
        self.update(first, end, |s| s.subscribed = true);
        self.include_new(first, end);
    }
    fn include_new(&mut self, first: u64, end: u64) {
        self.new_range = Some(
            self.new_range
                .map_or((first, end), |(lo, hi)| (lo.min(first), hi.max(end))),
        );
    }
    pub fn certify_new(&mut self) {
        if let Some((first, end)) = self.new_range.take() {
            // Subscriptions admitted before the same CPU rendezvous share one
            // event. Page-at-a-time consumers must not fragment clean memory
            // into thousands of distinct version runs or history entries.
            let clock = self.record_change(first, end);
            self.update(first, end, |s| {
                if s.subscribed && s.version.is_none() {
                    s.version = Some(clock);
                }
            });
        }
        self.valid = true;
    }
    #[cfg(test)]
    pub fn harvest(&mut self, dirty: impl Fn(u64) -> bool) {
        self.certify_new();
        let runs: Vec<_> = self.runs.iter().map(|(&at, &s)| (at, s)).collect();
        for pair in runs.windows(2) {
            if pair[0].1.subscribed {
                for p in pair[0].0..pair[1].0 {
                    if dirty(p) {
                        self.host_write(p, p + 1);
                    }
                }
            }
        }
    }
    pub fn host_write(&mut self, first: u64, end: u64) {
        if !self.states(first, end).any(|s| s.subscribed) {
            return;
        }
        let clock = self.record_change(first, end);
        self.update(first, end, |s| {
            // Host/GPU writes cannot certify newly subscribed CPU coverage.
            if s.subscribed && s.version.is_some() {
                s.version = Some(clock);
            }
        });
    }
    pub fn begin_gpu_write(&mut self, first: u64, end: u64) {
        self.update(first, end, |s| {
            s.pending = s.pending.checked_add(1).expect("GPU lease count exhausted")
        });
    }
    pub fn complete_gpu_write(&mut self, first: u64, end: u64) {
        self.host_write(first, end);
        self.update(first, end, |s| {
            s.pending = s.pending.checked_sub(1).expect("S34 GPU write lease")
        });
    }
    pub fn invalidate(&mut self) {
        self.valid = false;
        self.new_range = None;
        let keys: Vec<_> = self
            .runs
            .iter()
            .map(|(&at, &s)| (at, s.subscribed))
            .collect();
        for pair in keys.windows(2) {
            if pair[0].1 {
                self.include_new(pair[0].0, pair[1].0);
                self.update(pair[0].0, pair[1].0, |s| s.version = None);
            }
        }
        self.changes.clear();
    }
    // Coverage only: pending GPU writers still make generation() unknown.
    pub(crate) fn input_covered(&self, first: u64, end: u64) -> bool {
        self.valid
            && self
                .states(first, end)
                .all(|s| s.subscribed && s.version.is_some())
    }
    fn states(&self, first: u64, end: u64) -> impl Iterator<Item = &State> {
        self.runs
            .range(..=first)
            .next_back()
            .map(|(_, s)| s)
            .into_iter()
            .chain(
                self.runs
                    .range((
                        std::ops::Bound::Excluded(first),
                        std::ops::Bound::Excluded(end),
                    ))
                    .map(|(_, s)| s),
            )
    }
    pub fn version(&self, first: u64, end: u64) -> Option<u64> {
        if !self.valid || first >= end {
            return None;
        }
        self.states(first, end).try_fold(0, |v, s| {
            if !s.subscribed || s.pending != 0 {
                None
            } else {
                Some(v.max(s.version?))
            }
        })
    }
    pub fn has_pending(&self, first: u64, end: u64) -> bool {
        self.states(first, end).any(|s| s.pending != 0)
    }
    pub fn is_subscribed(&self, first: u64, end: u64) -> bool {
        self.states(first, end).all(|s| s.subscribed)
    }
    pub fn subscribed_ranges(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.runs
            .iter()
            .zip(self.runs.keys().skip(1))
            .filter_map(|((&first, state), &end)| state.subscribed.then_some((first, end)))
    }
    pub fn run_count(&self) -> usize {
        self.runs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_gpu_writers_stay_unknown_until_ordered_completion() {
        let mut l = Ledger::default();
        l.begin_gpu_write(1, 3);
        l.subscribe(1);
        l.subscribe(2);
        l.subscribe(3);
        l.harvest(|_| false);
        let untouched = l.version(3, 4).unwrap();
        assert_eq!(l.version(1, 3), None);
        l.begin_gpu_write(2, 4);
        l.complete_gpu_write(1, 3);
        assert!(l.version(1, 2).is_some());
        assert_eq!(l.version(2, 4), None);
        l.harvest(|_| false); // cannot bless an in-flight GPU write
        assert_eq!(l.version(2, 3), None);
        l.complete_gpu_write(2, 4);
        assert!(l.version(2, 4).unwrap() > untouched);
        assert!(l.pending_granules == 0);
    }
    #[test]
    fn new_subscriptions_are_unknown_until_harvest_and_changes_accumulate() {
        let mut l = Ledger::default();
        l.subscribe(1);
        l.subscribe(2);
        assert_eq!(l.version(1, 3), None);
        l.harvest(|_| false);
        let v = l.version(1, 3).unwrap();
        l.harvest(|p| p == 1);
        l.harvest(|_| false);
        assert!(l.version(1, 3).unwrap() > v);
        l.subscribe(3);
        assert_eq!(l.version(1, 4), None);
        let before_write = l.clock;
        l.host_write(3, 4);
        assert_eq!(l.version(3, 4), None);
        assert!(
            l.clock > before_write,
            "unknown subscriptions still record host writes"
        );
        assert!(l.changes.contains(&(l.clock, 3, 4)));
        l.harvest(|_| false);
        assert!(l.version(3, 4).unwrap() > before_write);
    }
    #[test]
    fn backend_writes_share_versions_and_failure_revokes_every_proof() {
        let mut l = Ledger::default();
        l.subscribe(8);
        l.harvest(|_| false);
        let old = l.version(8, 9);
        l.host_write(8, 9);
        assert!(l.version(8, 9) > old);
        l.invalidate();
        assert_eq!(l.version(8, 9), None);
        l.harvest(|_| false);
        assert!(l.version(8, 9) > old);
    }
    #[test]
    fn history_is_bounded_without_reusing_versions() {
        let mut l = Ledger::default();
        l.subscribe(1);
        l.harvest(|_| false);
        for _ in 0..70000 {
            l.host_write(1, 2);
        }
        assert!(l.changes.len() <= 65536);
        assert_eq!(l.version(1, 2), Some(70001));
    }
}

#[cfg(test)]
#[test]
fn aggregate_gate_counts_only_unharvested_subscriptions_through_invalidation() {
    let mut l = Ledger::default();
    l.subscribe(2);
    l.subscribe(2);
    l.subscribe(9);
    assert_eq!(l.unharvested, 2);
    l.host_write(2, 10);
    assert_eq!(l.unharvested, 2);
    l.harvest(|_| false);
    assert_eq!(l.unharvested, 0);
    l.subscribe(4);
    assert_eq!(l.unharvested, 1);
    assert!(l.version(2, 3).is_some());
    l.invalidate();
    assert_eq!(l.unharvested, 3);
    l.host_write(2, 10);
    assert_eq!(l.unharvested, 3);
    l.harvest(|_| false);
    l.harvest(|_| true);
    assert_eq!(l.unharvested, 0);
    assert!(l.version(4, 5).is_some());
}

#[cfg(test)]
#[test]
fn changing_an_older_page_advances_the_maximum_range_token() {
    let mut l = Ledger::default();
    l.subscribe(2);
    l.harvest(|_| false);
    l.subscribe(9);
    l.harvest(|_| false);
    let old = l.version(2, 10); // fill intermediate pages as a real contiguous range
    assert_eq!(old, None);
    for p in 2..10 {
        l.subscribe(p);
    }
    l.harvest(|_| false);
    let old = l.version(2, 10).unwrap();
    l.host_write(2, 3);
    assert!(l.version(2, 10).unwrap() > old);
}

#[cfg(test)]
#[test]
fn range_ledger_matches_page_oracle_under_overlapping_writes() {
    const N: usize = 128;
    let mut l = Ledger::default();
    let mut model = [State::default(); N];
    let mut leases = Vec::new();
    let mut random = 0x4d595df4d0f33173u64;
    for _ in 0..10000 {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let first = (random as usize % N) as u64;
        let end = first + 1 + (random.rotate_left(11) % (N as u64 - first));
        let selected = &mut model[first as usize..end as usize];
        match (random >> 32) % 7 {
            0 => {
                l.subscribe_range(first, end);
                for s in selected {
                    s.subscribed = true;
                }
            }
            1 => {
                if l.new_range.is_some() {
                    for s in &mut model {
                        if s.subscribed && s.version.is_none() {
                            s.version = Some(l.clock + 1);
                        }
                    }
                }
                l.certify_new();
            }
            2 => {
                let clock = l.clock + 1;
                l.host_write(first, end);
                for s in selected {
                    if s.subscribed && s.version.is_some() {
                        s.version = Some(clock);
                    }
                }
            }
            3 => {
                l.begin_gpu_write(first, end);
                leases.push((first, end));
                for s in selected {
                    s.pending += 1;
                }
            }
            4 if !leases.is_empty() => {
                let i = random as usize % leases.len();
                let (lo, hi) = leases.swap_remove(i);
                let clock = l.clock + 1;
                l.complete_gpu_write(lo, hi);
                for s in &mut model[lo as usize..hi as usize] {
                    if s.subscribed && s.version.is_some() {
                        s.version = Some(clock);
                    }
                    s.pending -= 1;
                }
            }
            5 => {
                l.invalidate();
                for s in &mut model {
                    s.version = None;
                }
            }
            _ => {}
        }
        assert_eq!(
            l.unharvested,
            model
                .iter()
                .filter(|s| s.subscribed && s.version.is_none())
                .count()
        );
        assert_eq!(
            l.pending_granules,
            model.iter().filter(|s| s.pending != 0).count() as u64
        );
        assert_eq!(
            l.subscribed_granules,
            model.iter().filter(|s| s.subscribed).count() as u64
        );
        for (p, expected) in model.iter().enumerate() {
            assert_eq!(*l.states(p as u64, p as u64 + 1).next().unwrap(), *expected);
        }
        let expected = model[first as usize..end as usize]
            .iter()
            .try_fold(0, |v, s| {
                if !l.valid || !s.subscribed || s.pending != 0 {
                    None
                } else {
                    Some(v.max(s.version?))
                }
            });
        assert_eq!(l.version(first, end), expected);
        let states: Vec<_> = l.runs.values().collect();
        assert!(
            states.windows(2).all(|p| p[0] != p[1]),
            "adjacent equal runs must coalesce"
        );
    }
    for (first, end) in leases {
        l.complete_gpu_write(first, end);
    }
    assert_eq!(l.pending_granules, 0);
}

#[cfg(test)]
#[test]
fn completed_unsubscribed_ranges_are_pruned() {
    let mut l = Ledger::default();
    for i in 0..10000 {
        l.begin_gpu_write(i, i + 11040);
        l.complete_gpu_write(i, i + 11040);
        assert_eq!(l.run_count(), 1);
    }
    l.subscribe_range(0, 32768);
    l.certify_new();
    for _ in 0..10000 {
        l.begin_gpu_write(128, 11168);
        l.complete_gpu_write(128, 11168);
        assert_eq!(l.run_count(), 4);
        assert_eq!(l.pending_granules, 0);
    }
    assert!(l.changes.len() <= 65536);
}

#[cfg(test)]
#[test]
#[ignore = "CPU-only tracker frame benchmark; run optimized with --release --ignored --nocapture"]
fn tracker_frame_benchmark() {
    use std::{hint::black_box, time::Instant};
    let mut l = Ledger::default();
    l.subscribe_range(0, 32768);
    l.certify_new();
    let frames = 1000;
    let start = Instant::now();
    for frame in 0..frames {
        // Four clean CPU results per frame; production scans bitmap WORDS,
        // not these subscription runs. No new subscriptions to certify here.
        for _ in 0..4 {
            l.certify_new();
        }
        for draw in 0..128 {
            let first = (draw * 193) % (32768 - 1024);
            black_box(l.version(first, first + 1024)); // 4 MiB texture
            black_box(l.version(first, first + 1)); // index/metadata input
        }
        for batch in 0..6 {
            let first = (batch * 1024 + frame % 2) as u64;
            l.begin_gpu_write(first, first + 11040);
            l.complete_gpu_write(first, first + 11040);
        }
    }
    eprintln!("tracker_frame_benchmark frames={frames} us_per_frame={:.2} version_runs={} history_ranges={} pending_granules={}",
        start.elapsed().as_secs_f64() * 1e6 / frames as f64, l.run_count(), l.changes.len(), l.pending_granules);
}
