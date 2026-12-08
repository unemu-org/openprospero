// SPDX-License-Identifier: BSD-2-Clause
//! Draw preparation's physical read barrier. A blocked read unwinds preparation;
//! its owner publishes and retries before any draw can be recorded.
use crate::{Backing, Fault, Mappings};
use std::cell::Cell;

pub(super) struct DrawBacking<'a, B> {
    pub inner: &'a mut B,
    pub pending: Vec<(u32, u64, u64)>,
    in_flight: Vec<(u32, u64, u64)>,
    blocked: Cell<bool>,
    baseline_blocked: Cell<bool>,
}

impl<'a, B: Backing> DrawBacking<'a, B> {
    pub fn new(
        inner: &'a mut B,
        pending: Vec<(u32, u64, u64)>,
        in_flight: Vec<(u32, u64, u64)>,
    ) -> Self {
        Self {
            inner,
            pending,
            in_flight,
            blocked: Cell::new(false),
            baseline_blocked: Cell::new(false),
        }
    }
    pub fn overlaps(&self, id: u32, off: u64, len: usize) -> bool {
        self.pending
            .iter()
            .any(|&(p, lo, hi)| p == id && off < hi && lo < off.saturating_add(len as u64))
    }
    pub fn guard(&self, id: u32, off: u64, len: usize) -> Result<(), String> {
        if self.overlaps(id, off, len) {
            self.blocked.set(true);
            return Err("draw host read requires pending GPU publication".into());
        }
        Ok(())
    }
    pub fn blocked(&self) -> bool {
        self.blocked.get()
    }
    pub fn blocked_consumer(&self) -> &'static str {
        if self.baseline_blocked.get() {
            "baseline_in_flight"
        } else {
            "cpu_preparation_read"
        }
    }
    pub fn reset(&mut self, pending: Vec<(u32, u64, u64)>, in_flight: Vec<(u32, u64, u64)>) {
        self.pending = pending;
        self.in_flight = in_flight;
        self.blocked.set(false);
        self.baseline_blocked.set(false);
    }
    pub fn aliases(&self, maps: &Mappings, ctx: u32) -> Result<Vec<(u64, u64)>, Fault> {
        maps.physical_aliases(ctx, &self.pending)
    }

    pub fn ensure_current(&self) -> Result<(), Fault> {
        if self.blocked() {
            Err(Fault::packet(
                0,
                "draw host read requires pending GPU publication",
            ))
        } else {
            Ok(())
        }
    }
    pub fn mirror(&self) -> MirrorBacking<'_, 'a, B> {
        MirrorBacking(self)
    }

    /// Detect CPU changes to a retained attachment, without supplying draw input.
    /// Unsubmitted owners leave the LOAD baseline in RAM. Submitted owners may
    /// already be publishing; unwind and join before comparing any of their bytes.
    /// Equality permits reuse of that owner; inequality requires publication and
    /// a new LOAD. Returning only a boolean prevents the unpublished RAM snapshot
    /// from becoming pixels, descriptors, or any other prepared draw input.
    pub fn baseline_unchanged(
        &self,
        maps: &Mappings,
        ctx: u32,
        va: u64,
        baseline: &[u8],
    ) -> Result<bool, Fault> {
        // Preflight every physical fragment before reading even a disjoint prefix.
        if !self.in_flight.is_empty() {
            for (id, off, len) in maps.read_segments(ctx, va, baseline.len())? {
                if self
                    .in_flight
                    .iter()
                    .any(|&(p, lo, hi)| p == id && off < hi && lo < off.saturating_add(len as u64))
                {
                    self.blocked.set(true);
                    self.baseline_blocked.set(true);
                    return Err(Fault::packet(
                        va,
                        "draw host read requires pending GPU publication",
                    ));
                }
            }
        }
        let mut current = vec![0; baseline.len()];
        maps.read(self.inner, ctx, va, &mut current)?;
        Ok(current == baseline)
    }
}

impl<B: Backing> Backing for DrawBacking<'_, B> {
    fn cpu_memory_wait(&self) {
        self.inner.cpu_memory_wait();
    }

    fn begin_gpu_write(
        &self,
        spans: &[(u32, u64, usize)],
    ) -> Option<opgpu_vhost::write_tracking::GpuWriteGuard> {
        self.inner.begin_gpu_write(spans)
    }

    fn guard_read(&self, id: u32, off: u64, len: usize) -> Result<(), String> {
        self.guard(id, off, len)
    }
    fn gpu_publication(&self) -> bool {
        self.inner.gpu_publication()
    }
    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        self.inner.shared_regions()
    }
    fn shared_region(&self, id: u32, off: u64, len: usize) -> Option<opgpu_vulkan::SharedRegion> {
        self.inner.shared_region(id, off, len)
    }
    fn shared_write_region(
        &self,
        id: u32,
        off: u64,
        len: usize,
    ) -> Result<opgpu_vulkan::SharedRegion, &'static str> {
        self.inner.shared_write_region(id, off, len)
    }
    fn gpu_input_epoch(&self, spans: &[(u32, u64, usize)]) -> Option<(u64, u64)> {
        self.inner.gpu_input_epoch(spans)
    }
    fn gpu_input_unchanged(&self, epoch: (u64, u64), spans: &[(u32, u64, usize)]) -> Option<bool> {
        self.inner.gpu_input_unchanged(epoch, spans)
    }
    fn revision(&self) -> Option<u64> {
        self.inner.revision()
    }
    fn changes_since(&self, revision: u64) -> Option<Vec<(u32, u64, u64)>> {
        self.inner.changes_since(revision)
    }
    fn generation(&self, id: u32, off: u64, len: usize) -> Result<Option<u64>, String> {
        if self.overlaps(id, off, len) {
            Ok(None)
        } else {
            self.inner.generation(id, off, len)
        }
    }
    fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
        self.inner.check(id, off, len, write)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.guard(id, off, out.len())?;
        self.inner.read(id, off, out)
    }
    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        self.guard(id, off, out.len())?;
        self.inner.read_changed(id, off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.inner.write(id, off, bytes)
    }
    fn read_acquire(&self, spans: &[(u32, u64, usize)], out: &mut [u8]) -> Result<(), String> {
        for &(id, off, n) in spans {
            self.guard(id, off, n)?;
        }
        self.inner.read_acquire(spans, out)
    }
    fn write_release(&mut self, spans: &[(u32, u64, usize)], bytes: &[u8]) -> Result<(), String> {
        self.inner.write_release(spans, bytes)
    }
    fn publish(&mut self) -> Result<(), String> {
        self.inner.publish()
    }
}

/// Mirror payload is only used by GPU memory instructions, which test the
/// feedback table *before* fetching it. Leave pending bytes untouched, copying
/// only disjoint physical spans. Never mark a partly skipped piece current:
/// after publication its next refresh must fill the omitted bytes.
pub(super) struct MirrorBacking<'a, 'b, B>(&'a DrawBacking<'b, B>);
impl<B: Backing> Backing for MirrorBacking<'_, '_, B> {
    fn cpu_memory_wait(&self) {
        self.0.cpu_memory_wait();
    }

    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        self.0.shared_regions()
    }
    fn shared_region(&self, id: u32, off: u64, len: usize) -> Option<opgpu_vulkan::SharedRegion> {
        self.0.shared_region(id, off, len)
    }
    fn revision(&self) -> Option<u64> {
        if self.0.pending.is_empty() {
            self.0.revision()
        } else {
            None
        }
    }
    fn changes_since(&self, revision: u64) -> Option<Vec<(u32, u64, u64)>> {
        if self.0.pending.is_empty() {
            self.0.changes_since(revision)
        } else {
            None
        }
    }
    fn generation(&self, id: u32, off: u64, len: usize) -> Result<Option<u64>, String> {
        if self.0.overlaps(id, off, len) {
            Ok(None)
        } else {
            self.0.generation(id, off, len)
        }
    }
    fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
        self.0.check(id, off, len, write)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.read_changed(id, off, out).map(|_| ())
    }
    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        self.check(id, off, out.len(), false)?;
        let end = off + out.len() as u64;
        let mut excluded: Vec<_> = self
            .0
            .pending
            .iter()
            .filter(|&&(p, lo, hi)| p == id && off < hi && lo < end)
            .map(|&(_, lo, hi)| (lo.max(off), hi.min(end)))
            .collect();
        excluded.sort_unstable();
        let mut at = off;
        let mut changed = false;
        for (lo, hi) in excluded.into_iter().chain(std::iter::once((end, end))) {
            if at < lo {
                changed |= self.0.read_changed(
                    id,
                    at,
                    &mut out[(at - off) as usize..(lo - off) as usize],
                )?;
            }
            at = at.max(hi);
        }
        Ok(changed)
    }
    fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
        Err("read-only mirror backing".into())
    }
}

/// Completion invalidates every prepared attachment, even without a blocked read.
#[derive(Default)]
pub(super) struct PreparationEpoch {
    epoch: Cell<u64>,
    attempts: std::cell::RefCell<Vec<Option<Fault>>>,
}
impl PreparationEpoch {
    pub fn joined(&self, before: opgpu_vulkan::PhaseStats, after: opgpu_vulkan::PhaseStats) {
        if after.fence_waits != before.fence_waits
            || after.resolved_intervals != before.resolved_intervals
        {
            self.completed();
        }
    }
    pub fn begin(&self) -> u64 {
        self.attempts.borrow_mut().push(None);
        self.epoch.get()
    }
    pub fn invalidated(&self, epoch: u64) -> bool {
        self.epoch.get() != epoch
    }
    pub fn completed(&self) {
        self.epoch.set(self.epoch.get() + 1);
    }
    pub fn failed(&self, fault: &Fault) {
        // Replay can nest preparation inside completion. Preserve the first
        // failure for every active owner, but never retain terminal submit errors.
        for first in self.attempts.borrow_mut().iter_mut() {
            if first.is_none() {
                *first = Some(fault.clone());
            }
        }
    }
    pub fn take_fault(&self) -> Option<Fault> {
        self.attempts.borrow_mut().pop().flatten()
    }
    pub fn clear(&self) {
        self.attempts.borrow_mut().clear();
    }
}
