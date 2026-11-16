// SPDX-License-Identifier: BSD-2-Clause
//! Snapshots have process scope. Never sum their shared compile total across threads.

/// Completed acquisitions of one lock. Counters saturate, including buckets.
/// Serial holds contain module waits/holds: these entries are never addends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LockSample {
    pub acquisitions: u64,
    pub total_hold_ns: u64,
    pub max_hold_ns: u64,
    pub total_wait_ns: u64,
    pub max_wait_ns: u64,
    pub hold_histogram: [u64; 32],
    pub wait_histogram: [u64; 32],
}

/// C1_LOCK v1 payloads: header (tag 0, version, empty), then three groups
/// in serial/default-module/nondefault-module order. Each group's 35 tags
/// carry (acquisitions, reserved=0), totals, maxima and 32 hold/wait buckets.
/// A single coherent upstream snapshot supplies all entries; no drain implied.
pub fn lock_payloads(entries: &[LockSample; 3]) -> Vec<(u64, u64, u64)> {
    let empty = entries.iter().all(|entry| *entry == LockSample::default());
    let mut rows = vec![(0, 1, u64::from(empty))];
    for (index, entry) in entries.iter().enumerate() {
        let base = 1 + index as u64 * 35;
        rows.push((base, entry.acquisitions, 0));
        rows.push((base + 1, entry.total_hold_ns, entry.total_wait_ns));
        rows.push((base + 2, entry.max_hold_ns, entry.max_wait_ns));
        for bucket in 0..32 {
            rows.push((
                base + 3 + bucket as u64,
                entry.hold_histogram[bucket],
                entry.wait_histogram[bucket],
            ));
        }
    }
    rows
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub calls: u64,
    pub compile_ns: u64,
    pub blocks: u64,
    pub regions: u64,
    pub host_bytes: u64,
    /// Both interpreter and compiled-block entries; None when count is disabled.
    pub instructions: Option<u64>,
}

impl Snapshot {
    pub fn since(self, earlier: Self) -> Result<Self, &'static str> {
        let sub = |a: u64, b| a.checked_sub(b).ok_or("counter reversal");
        Ok(Self {
            calls: sub(self.calls, earlier.calls)?,
            compile_ns: sub(self.compile_ns, earlier.compile_ns)?,
            blocks: sub(self.blocks, earlier.blocks)?,
            regions: sub(self.regions, earlier.regions)?,
            host_bytes: sub(self.host_bytes, earlier.host_bytes)?,
            instructions: match (self.instructions, earlier.instructions) {
                (Some(a), Some(b)) => Some(sub(a, b)?),
                (None, None) => None,
                _ => return Err("count configuration changed"),
            },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boundary {
    pub ns: u64,
    pub totals: Snapshot,
}

#[derive(Debug, Default)]
pub struct Phases {
    pub boundaries: Vec<Boundary>,
}

impl Phases {
    /// Sequence 1=ready, 2=start, 3=end. Caller counts the incoming call first.
    pub fn mark(&mut self, sequence: u64, boundary: Boundary) -> Result<(), &'static str> {
        if sequence != self.boundaries.len() as u64 + 1 || sequence > 3 {
            return Err("missing, duplicate or reordered marker");
        }
        if let Some(previous) = self.boundaries.last() {
            boundary
                .ns
                .checked_sub(previous.ns)
                .ok_or("clock reversal")?;
            boundary.totals.since(previous.totals)?;
        }
        self.boundaries.push(boundary);
        Ok(())
    }
    pub fn timed(&self) -> Result<Boundary, &'static str> {
        if self.boundaries.len() != 3 {
            return Err("incomplete marker stream");
        }
        let start = self.boundaries[1];
        let end = self.boundaries[2];
        Ok(Boundary {
            ns: end.ns.checked_sub(start.ns).ok_or("clock reversal")?,
            totals: end.totals.since(start.totals)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_protocol_preserves_empty_saturated_and_nested_entries() {
        let mut entries = std::array::from_fn(|_| LockSample::default());
        let empty = lock_payloads(&entries);
        assert_eq!(empty.len(), 106);
        assert_eq!(empty[0], (0, 1, 1));
        for (index, row) in empty.iter().enumerate() {
            assert_eq!(row.0, index as u64);
        }
        entries[0].acquisitions = u64::MAX;
        entries[0].total_hold_ns = u64::MAX;
        entries[0].hold_histogram[31] = u64::MAX;
        entries[1].total_hold_ns = 7;
        let rows = lock_payloads(&entries);
        assert_eq!(rows[0], (0, 1, 0));
        assert_eq!(rows[1], (1, u64::MAX, 0));
        assert_eq!(rows[2], (2, u64::MAX, 0));
        assert_eq!(rows[35], (35, u64::MAX, 0));
        assert_eq!(rows[37], (37, 7, 0));
    }
    fn boundary(ns: u64, calls: u64, compile_ns: u64) -> Boundary {
        Boundary {
            ns,
            totals: Snapshot {
                calls,
                compile_ns,
                ..Snapshot::default()
            },
        }
    }
    #[test]
    fn phase_deltas_do_not_double_count_process_compile_totals() {
        let mut phases = Phases::default();
        phases.mark(1, boundary(100, 1, 40)).unwrap();
        phases.mark(2, boundary(200, 2, 70)).unwrap();
        phases.mark(3, boundary(800, 3, 90)).unwrap();
        assert_eq!(phases.timed().unwrap(), boundary(600, 1, 20));
        assert!(phases.mark(4, boundary(900, 4, 100)).is_err());
    }
    #[test]
    fn malformed_streams_and_counter_changes_fail() {
        let mut phases = Phases::default();
        assert!(phases.timed().is_err());
        assert!(phases.mark(2, boundary(20, 1, 0)).is_err());
        phases.mark(1, boundary(20, 1, 5)).unwrap();
        for (seq, point) in [
            (1, boundary(21, 2, 5)),
            (3, boundary(30, 3, 6)),
            (2, boundary(19, 2, 6)),
            (2, boundary(21, 2, 4)),
        ] {
            assert!(phases.mark(seq, point).is_err());
        }
        let counted = Snapshot {
            instructions: Some(1),
            ..Snapshot::default()
        };
        assert!(counted.since(Snapshot::default()).is_err());
    }
}
