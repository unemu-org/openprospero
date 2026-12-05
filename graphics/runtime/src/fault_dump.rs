// SPDX-License-Identifier: BSD-2-Clause
//! Independent opt-in diagnostics. Never flush, retry, change mode, or supply
//! execution bytes. CPU reads and IB loads are observed at their use points;
//! imported resources are explicitly labelled as fault-boundary observations.
use crate::{
    dump::{self, Record},
    executor::State,
    Backing, Fault, Ib, Mappings, Submit,
};
use std::{
    cell::RefCell,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};

const MIB: usize = 1024 * 1024;
const TRACE_BYTES: usize = 16 * MIB;
const TRACE_RECORDS: usize = 16384;
const MAX_FAULTS: usize = 8;
// One admission budget bounds candidate storage, auxiliary indices and MAP
// expansion work before any resource is expanded. Reports for written ranges
// are charged at write time, never reserved for the candidate population.
const PLAN_ENTRY_BYTES: usize = 4096;
const PLAN_MAX_ENTRIES: usize = 4096;
const RANGE_REPORT_BYTES: usize = 768;
const MAP_REPORT_BYTES: usize = 512;

#[derive(Default)]
pub(crate) struct FaultDump {
    initialized: bool,
    directory: Option<PathBuf>,
    remaining: usize,
    faults: usize,
    spare: Option<Trace>,
}
impl FaultDump {
    pub(crate) fn begin(&mut self) -> Option<RefCell<Trace>> {
        if !self.initialized {
            self.initialized = true;
            self.directory = std::env::var_os("OPGPU_FAULT_DUMP")
                .filter(|s| !s.is_empty())
                .map(Into::into);
            self.remaining = std::env::var("OPGPU_FAULT_DUMP_BYTES")
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(512 * MIB)
                .min(512 * MIB);
        }
        if self.directory.is_some() && self.remaining >= 64 * 1024 && self.faults < MAX_FAULTS {
            Some(RefCell::new(self.spare.take().unwrap_or_default()))
        } else {
            None
        }
    }

    pub(crate) fn recycle(&mut self, mut trace: Trace) {
        trace.reset();
        self.spare = Some(trace);
    }

    pub(crate) fn finish(
        &mut self,
        trace: Trace,
        submit: &Submit,
        state: Option<&State>,
        maps: &Mappings,
        backing: &impl Backing,
        fault: &Fault,
        interval: &str,
    ) {
        let Some(root) = &self.directory else { return };
        let index = self.faults;
        self.faults += 1;
        let directory = root.join(format!(
            "fault-{}-{index:02}-ctx{}-submit{}",
            std::process::id(),
            submit.ctx,
            submit.submit_id
        ));
        let mut budget = Budget {
            remaining: self.remaining.min(256 * MIB),
            written: 0,
        };
        let result = (|| -> io::Result<()> {
            std::fs::create_dir_all(root)?;
            std::fs::create_dir(&directory)?;
            let mut manifest = private_file(directory.join("evidence.txt"))?;
            budget.text(&mut manifest, &format!("ctx={} submit={} fault={fault:?}\n{submit:?}\ntrace_dropped={}\nfault_draw_serial={} packet_va={:#x}\ninterval_state_before_resolution_serial_pending_intervals={:?}\ninterval_state={interval}\n", submit.ctx, submit.submit_id, trace.dropped, trace.serial, trace.packet_va, trace.interval_state))?;
            // Register seed is the restored faulting draw state for shader
            // faults, or the ordered decoder state for other packet faults.
            let mut regs = private_file(directory.join("registers.txt"))?;
            if let Some(state) = state {
                budget.text(&mut regs, &format!("context_control={:?} index_type={:?} index_base={:?} index_buffer_size={:?} instances={:?} bases={:?} predication={:?} pipeline_stats_enabled={:?} ce_credits={} ce_compare_count={} de_count={}\n",
                    state.context_control, state.index_type, state.index_base, state.index_buffer_size, state.instances, state.bases,
                    state.predication, state.pipeline_stats_enabled, state.ce.credits, state.ce.compare_count, state.ce.de_count))?;
                for window in opgpu_pm4::Window::ALL {
                    for (register, value) in state.regs.iter(window) {
                        budget.text(
                            &mut regs,
                            &format!("{window:?} {register:#06x}={value:#010x}\n"),
                        )?;
                    }
                }
            }
            let entries = maps.entries(submit.ctx).unwrap_or_default();
            let mut plan = RangePlan::new(submit.ctx, &entries, budget.remaining);
            // The command chain is evidence as read, with the executed extent.
            let execution_ibs = trace.execution_ibs();
            let fault_chain = trace.fault_chain();
            for (n, ib) in execution_ibs.iter().enumerate() {
                if fault_chain[n] {
                    plan.va(ib.ib.va, ib.used as u64, "ib");
                }
            }
            let observed = ObservedBacking {
                inner: backing,
                trace: &trace,
                reads: RefCell::new(RangePlan::new(submit.ctx, &[], budget.remaining)),
            };
            let mut catalogue = private_file(directory.join("descriptors.txt"))?;
            describe_draw(
                &trace,
                state,
                maps,
                &observed,
                &mut catalogue,
                &mut budget,
                &mut plan,
            )?;
            let mut image = private_file(directory.join("resources.opgpdump"))?;
            budget.write(&mut image, b"OPGPDUMP\x01\0\0\0\0\0\0\0")?;
            budget.record(
                &mut image,
                Record::Message(dump::create_message(submit.ctx, 0, 1)),
            )?;
            let mut truncated = entries.len() > 65536;
            // Keep exact per-execution IB copies separately: a VA can be
            // executed more than once with different lengths or CP edits.
            // Write the failing chain first; historical sidecars wait until
            // resources and the exact CPU transcript have been retained.
            let sidecar_reports = trace.ibs.len() * 256 + 512;
            for (n, ib) in trace.ibs.iter().enumerate() {
                budget.text(&mut manifest, &format!("ib={n} parent={:?} selected={} root_index={} depth={} va={:#x} dwords={} used_bytes={} captured_bytes={} error={:?}\n", ib.parent, n < execution_ibs.len(), ib.root_index, ib.depth, ib.ib.va, ib.ib.dwords, ib.used, ib.bytes.len(), ib.error))?;
                if fault_chain[n] {
                    truncated |= !write_ib_sidecar(
                        &directory,
                        n,
                        &trace.storage[ib.bytes.clone()],
                        &mut manifest,
                        &mut budget,
                        sidecar_reports,
                    )?;
                }
            }
            for access in &trace.accesses {
                budget.text(&mut manifest, &format!("access serial={} packet_order={} packet_ib={:?} packet_offset={:?} kind={} backing={} offset={:#x} len={} captured_bytes={} error={:?}\n", access.serial, access.packet_order, access.packet_ib, access.packet_offset, access.kind, access.id, access.offset, access.len, access.bytes.len(), access.error))?;
                if access.offset.checked_add(access.len as u64).is_none() {
                    plan.skip(
                        access.offset,
                        access.len as u64,
                        "access",
                        "access_range_overflow",
                    );
                }
            }
            let observed = observed.reads.into_inner();
            for (id, lo, hi, priority) in observed.ranges {
                plan.physical(id, lo, hi - lo, priority);
            }
            for (priority, (requests, intersections)) in observed.omitted {
                plan.omit(priority, requests, intersections);
            }
            // Prefer the restored failing draw's observed reads/imports too.
            // Discovery above precedes potentially broad mirror/import ranges.
            for access in trace
                .accesses_before_packet()
                .filter(|a| a.serial == trace.serial)
            {
                plan.physical(access.id, access.offset, access.len as u64, "access");
            }
            // Lower tiers cannot consume planning slots ahead of the failing
            // chain or draw, even when the trace has many historical IBs.
            for (n, ib) in execution_ibs.iter().enumerate() {
                if !fault_chain[n] {
                    plan.va(ib.ib.va, ib.used as u64, "executed_ib");
                }
            }
            plan.resolve_fallbacks();
            // Fill only the remaining budget with general MAP overcapture.
            // Subtraction across both tiers gives the fixture loader one
            // non-overlapping physical image, including MAP aliases.
            for m in entries.iter().take(65536) {
                plan.physical(m.backing, m.backing_offset, m.size, "map");
            }
            plan.finalize();
            truncated |= !plan.skipped.is_empty() || !plan.omitted.is_empty();
            for (priority, (requests, intersections)) in &plan.omitted {
                budget.text(&mut manifest, &format!("skipped_budget priority={priority} requests={requests} map_intersections={intersections} planning_entry_cap={} planning_work_cap={} unplanned=true (requests_may_overlap_captured)\n", plan.entry_limit, plan.entry_limit * 16))?;
            }
            for skipped in &plan.skipped {
                budget.text(&mut manifest, skipped)?;
            }
            // The fixed reserve covers the CPU transcript, state seed and
            // bounded omission summaries. Each range pays its own report cost
            // only when it is selected for writing, in capture priority order.
            let reserved = trace.bytes - trace.ib_bytes + 4 * MIB + sidecar_reports;
            let mut written_maps = std::collections::BTreeSet::new();
            let mut other_maps_written = false;
            let mut exhausted = false;
            loop {
                // General MAP metadata must follow every executed IB and
                // higher-priority range, just like lower-priority MAP bytes.
                if !other_maps_written
                    && (exhausted
                        || plan
                            .ranges
                            .get(plan.cursor)
                            .is_none_or(|r| range_priority(r.3) > 4))
                    && plan.pending.is_empty()
                {
                    let mut omitted = 0;
                    for (n, m) in entries.iter().take(65536).enumerate() {
                        if written_maps.contains(&n) {
                            continue;
                        }
                        if budget.remaining < reserved + MAP_REPORT_BYTES {
                            omitted += 1;
                            continue;
                        }
                        write_map_metadata(m, submit.ctx, &mut manifest, &mut image, &mut budget)?;
                    }
                    if omitted != 0 {
                        truncated = true;
                        budget.text(
                            &mut manifest,
                            &format!("skipped_budget priority=map_metadata requests={omitted}\n"),
                        )?;
                    }
                    other_maps_written = true;
                }
                if exhausted || budget.remaining < reserved + RANGE_REPORT_BYTES + 25 {
                    for (id, lo, hi, priority) in plan.unplanned() {
                        truncated = true;
                        budget.text(&mut manifest, &format!("skipped_budget priority={priority} backing={id} offset={lo:#x} extent={} unplanned=true (request_may_overlap_captured)\n", hi-lo))?;
                    }
                    break;
                }
                let Some((id, lo, hi, priority)) = plan.next_range() else {
                    // Subtraction may have consumed only covered candidates.
                    // Let the metadata phase run even if that drained the plan.
                    if !other_maps_written {
                        continue;
                    }
                    break;
                };
                let original = &plan.ranges[plan.cursor - 1];
                let mut map = plan
                    .candidate_maps
                    .get(&(original.0, original.1, original.2))
                    .copied()
                    .filter(|n| !other_maps_written && !written_maps.contains(n));
                let mut at = lo;
                while at < hi {
                    let n = (hi - at).min(16384) as usize;
                    let map_report = if map.is_some() { MAP_REPORT_BYTES } else { 0 };
                    if budget.remaining < reserved + RANGE_REPORT_BYTES + map_report + n + 24 {
                        truncated = true;
                        exhausted = true;
                        budget.text(&mut manifest, &format!("skipped_budget priority={priority} backing={id} offset={at:#x} extent={}\n", hi-at))?;
                        break;
                    }
                    // Charge authority/report metadata only for the current
                    // admitted write. Aliases share one representative MAP;
                    // the remaining authority is emitted after draw evidence.
                    if let Some(index) = map.take() {
                        write_map_metadata(
                            &entries[index],
                            submit.ctx,
                            &mut manifest,
                            &mut image,
                            &mut budget,
                        )?;
                        written_maps.insert(index);
                    }
                    let mut bytes = vec![0; n];
                    match backing
                        .check(id, at, n, false)
                        .and_then(|()| backing.read(id, at, &mut bytes))
                    {
                        Ok(()) => {
                            // One non-overlapping physical image is required by
                            // the existing fixture loader. Exact ordered reads
                            // remain available in their separate transcript.
                            for access in trace.accesses_before_packet() {
                                if access.id == id {
                                    if let Err(reason) = overlay(
                                        at,
                                        &mut bytes,
                                        access.offset,
                                        &trace.storage[access.bytes.clone()],
                                    ) {
                                        truncated = true;
                                        budget.text(&mut manifest, &format!("skipped_range priority=cpu_overlay backing={id} address={:#x} extent={} reason={reason}\n", access.offset, access.bytes.len()))?;
                                    }
                                }
                            }
                            for ib in execution_ibs {
                                if let Ok(spans) =
                                    maps.read_segments(submit.ctx, ib.ib.va, ib.bytes.len())
                                {
                                    let mut used = 0;
                                    for (bid, offset, len) in spans {
                                        if bid == id {
                                            let source = trace.storage[ib.bytes.clone()]
                                                .get(used..)
                                                .and_then(|rest| rest.get(..len))
                                                .ok_or_else(|| {
                                                    io::Error::other("IB overlay extent")
                                                })?;
                                            if let Err(reason) =
                                                overlay(at, &mut bytes, offset, source)
                                            {
                                                truncated = true;
                                                budget.text(&mut manifest, &format!("skipped_range priority=ib_overlay backing={id} address={offset:#x} extent={len} reason={reason}\n"))?;
                                            }
                                        }
                                        used = used.checked_add(len).ok_or_else(|| {
                                            io::Error::other("IB overlay size overflow")
                                        })?;
                                    }
                                }
                            }
                            budget.record(
                                &mut image,
                                Record::Page {
                                    id,
                                    offset: at,
                                    bytes,
                                },
                            )?;
                        }
                        Err(error) => {
                            truncated = true;
                            budget.text(&mut manifest, &format!("snapshot_error backing={id} offset={at:#x} len={n} error={error:?}\n"))?;
                            break;
                        }
                    }
                    at = at
                        .checked_add(n as u64)
                        .ok_or_else(|| io::Error::other("snapshot address overflow"))?;
                }
                budget.text(&mut manifest, &format!("fault_boundary_range priority={priority} backing={id} offset={lo:#x} extent={} captured_prefix={}\n", hi-lo, at-lo))?;
            }
            if !other_maps_written {
                let retained = written_maps.range(..65536).count();
                let omitted = entries.len().min(65536) - retained;
                if omitted != 0 {
                    truncated = true;
                    budget.text(
                        &mut manifest,
                        &format!("skipped_budget priority=map_metadata requests={omitted}\n"),
                    )?;
                }
            }
            // Retain exact ordered CPU reads separately too: repeated reads of
            // the same physical bytes can differ, unlike a single replay image.
            let mut reads = private_file(directory.join("cpu-reads.opgpdump"))?;
            budget.write(&mut reads, b"OPGPDUMP\x01\0\0\0\0\0\0\0")?;
            for access in &trace.accesses {
                if !access.bytes.is_empty()
                    && access
                        .offset
                        .checked_add(access.bytes.len() as u64)
                        .is_some()
                {
                    let record = Record::Page {
                        id: access.id,
                        offset: access.offset,
                        bytes: trace.storage[access.bytes.clone()].to_vec(),
                    };
                    budget.record(&mut reads, record)?;
                }
            }
            if let Some(initial) = &trace.initial {
                crate::capture::snapshot_seed_state(initial, submit, &entries, &mut |record| {
                    budget
                        .record(&mut image, record)
                        .map_err(|_| "fault_dump_budget_or_io")
                })
                .map_err(io::Error::other)?;
            }
            for (n, ib) in trace.ibs.iter().enumerate() {
                if !fault_chain[n] {
                    truncated |= !write_ib_sidecar(
                        &directory,
                        n,
                        &trace.storage[ib.bytes.clone()],
                        &mut manifest,
                        &mut budget,
                        sidecar_reports,
                    )?;
                }
            }
            budget.text(&mut manifest, &format!("fault_boundary_snapshot_truncated={truncated}\nresource_bytes=fault_boundary_plus_ordered_cpu_read_and_ib_overlays\n"))?;
            Ok(())
        })();
        self.remaining = self.remaining.saturating_sub(budget.written);
        match result {
            Ok(()) => eprintln!(
                "opgpu: fault dump {} ({} bytes)",
                directory.display(),
                budget.written
            ),
            Err(error) => eprintln!(
                "opgpu: fault dump {} incomplete: {error}",
                directory.display()
            ),
        }
    }
}

pub(crate) struct Trace {
    pub(crate) initial: Option<State>,
    pub(crate) serial: u64,
    pub(crate) root_index: usize,
    pub(crate) packet_va: u64,
    pub(crate) packet_ib: Option<usize>,
    pub(crate) packet_ib_count: usize,
    pub(crate) packet_order: u64,
    pub(crate) interval_state: Option<(u64, usize, usize)>,
    storage: Vec<u8>,
    ibs: Vec<IbRead>,
    accesses: Vec<Access>,
    bytes: usize,
    ib_bytes: usize,
    dropped: usize,
}
struct IbRead {
    parent: Option<usize>,
    ib: Ib,
    depth: u8,
    root_index: usize,
    used: usize,
    bytes: std::ops::Range<usize>,
    error: Option<String>,
}
struct Access {
    serial: u64,
    packet_order: u64,
    packet_ib: Option<usize>,
    packet_offset: Option<u64>,
    kind: &'static str,
    id: u32,
    offset: u64,
    len: usize,
    bytes: std::ops::Range<usize>,
    error: Option<&'static str>,
}
impl Default for Trace {
    // Allocate once at submit setup. Observation on the draw path only copies
    // into this bounded arena and pushes into already reserved record slots.
    fn default() -> Self {
        Self {
            initial: None,
            serial: 0,
            root_index: 0,
            packet_va: 0,
            packet_ib: None,
            packet_ib_count: 0,
            packet_order: 0,
            interval_state: None,
            storage: Vec::with_capacity(2 * TRACE_BYTES),
            ibs: Vec::with_capacity(TRACE_RECORDS),
            accesses: Vec::with_capacity(TRACE_RECORDS),
            bytes: 0,
            ib_bytes: 0,
            dropped: 0,
        }
    }
}
impl Trace {
    fn reset(&mut self) {
        self.initial = None;
        self.serial = 0;
        self.root_index = 0;
        self.packet_va = 0;
        self.packet_ib = None;
        self.packet_ib_count = 0;
        self.packet_order = 0;
        self.interval_state = None;
        self.storage.clear();
        self.ibs.clear();
        self.accesses.clear();
        self.bytes = 0;
        self.ib_bytes = 0;
        self.dropped = 0;
    }
    fn copy(&mut self, bytes: &[u8]) -> std::ops::Range<usize> {
        let start = self.storage.len();
        self.storage.extend_from_slice(bytes);
        start..self.storage.len()
    }

    pub(crate) fn ib(
        &mut self,
        ib: Ib,
        depth: u8,
        bytes: Result<&[u8], &Fault>,
        parent: Option<usize>,
    ) -> Option<usize> {
        if self.ibs.len() >= TRACE_RECORDS {
            self.dropped += 1;
            return None;
        }
        let (used, captured, error) = match bytes {
            Ok(bytes) => {
                let n = bytes.len().min(TRACE_BYTES.saturating_sub(self.ib_bytes));
                (bytes.len(), self.copy(&bytes[..n]), None)
            }
            Err(error) => (0, self.copy(&[]), Some(error.to_string())),
        };
        self.bytes += captured.len();
        self.ib_bytes += captured.len();
        let index = self.ibs.len();
        self.ibs.push(IbRead {
            parent,
            ib,
            depth,
            root_index: self.root_index,
            used,
            bytes: captured,
            error,
        });
        Some(index)
    }
    pub(crate) fn packet(&mut self, ib: Option<usize>, va: u64) {
        self.packet_order += 1;
        self.packet_ib = ib;
        self.packet_va = va;
        self.packet_ib_count = self.ibs.len();
    }
    // Packet order includes resumed parents and repeated loads of the same VA.
    // Draw serial alone does not advance for later non-draw packet reads.
    fn accesses_before_packet(&self) -> impl Iterator<Item = &Access> {
        self.accesses.iter().filter(|a| {
            a.serial <= self.serial
                && a.packet_order <= self.packet_order
                && a.offset.checked_add(a.len as u64).is_some()
        })
    }
    // All loads before this packet can affect its state, including children
    // that returned and earlier roots. Deferred restoration keeps this exact
    // prefix rather than including speculative loads after the failing draw.
    fn execution_ibs(&self) -> &[IbRead] {
        &self.ibs[..self.packet_ib_count.min(self.ibs.len())]
    }
    // Follow the actual load ancestry, including chained and resumed IBs.
    // VA/depth/root alone cannot identify repeated executions of the same IB.
    fn fault_chain(&self) -> Vec<bool> {
        let mut selected = vec![false; self.ibs.len()];
        let mut index = self.packet_ib;
        while let Some(n) = index.filter(|&n| n < self.ibs.len()) {
            selected[n] = true;
            index = self.ibs[n].parent;
        }
        selected
    }
    pub(crate) fn access(
        &mut self,
        kind: &'static str,
        id: u32,
        offset: u64,
        len: usize,
        bytes: Option<&[u8]>,
        error: Option<&'static str>,
    ) {
        if self.accesses.len() >= TRACE_RECORDS {
            self.dropped += 1;
            return;
        }
        let captured = bytes.unwrap_or_default();
        let n = captured
            .len()
            .min(TRACE_BYTES.saturating_sub(self.bytes - self.ib_bytes));
        let bytes = self.copy(&captured[..n]);
        self.bytes += bytes.len();
        self.accesses.push(Access {
            serial: self.serial,
            packet_order: self.packet_order,
            packet_ib: self.packet_ib,
            packet_offset: self
                .packet_ib
                .and_then(|n| self.ibs.get(n))
                .and_then(|ib| self.packet_va.checked_sub(ib.ib.va)),
            kind,
            id,
            offset,
            len,
            bytes,
            error,
        });
    }
}
fn overlay(offset: u64, out: &mut [u8], source: u64, bytes: &[u8]) -> Result<(), &'static str> {
    let end = offset
        .checked_add(out.len() as u64)
        .ok_or("overlay_destination_overflow")?;
    let source_end = source
        .checked_add(bytes.len() as u64)
        .ok_or("overlay_source_overflow")?;
    let lo = offset.max(source);
    let hi = end.min(source_end);
    if lo < hi {
        out[(lo - offset) as usize..(hi - offset) as usize]
            .copy_from_slice(&bytes[(lo - source) as usize..(hi - source) as usize]);
    }
    Ok(())
}

// Only used after a fault. Derive descriptor references from the bytes observed
// at execution, where available, rather than a subsequently edited descriptor.
struct ObservedBacking<'a, B> {
    inner: &'a B,
    trace: &'a Trace,
    reads: RefCell<RangePlan<'a>>,
}
impl<B: Backing> Backing for ObservedBacking<'_, B> {
    fn cpu_memory_wait(&self) {
        self.inner.cpu_memory_wait();
    }

    fn guard_read(&self, id: u32, offset: u64, len: usize) -> Result<(), String> {
        self.inner.guard_read(id, offset, len)
    }
    fn check(&self, id: u32, offset: u64, len: usize, write: bool) -> Result<(), String> {
        self.inner.check(id, offset, len, write)
    }
    fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String> {
        offset
            .checked_add(out.len() as u64)
            .ok_or("diagnostic_read_overflow")?;
        self.inner.read(id, offset, out)?;
        for access in self.trace.accesses_before_packet() {
            if access.id == id {
                overlay(
                    offset,
                    out,
                    access.offset,
                    &self.trace.storage[access.bytes.clone()],
                )
                .map_err(str::to_owned)?;
            }
        }
        self.reads
            .borrow_mut()
            .physical(id, offset, out.len() as u64, "descriptor_read");
        Ok(())
    }
    fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
        Err("diagnostic backing is read only".into())
    }
}

// Ordered capture plan. Authority remains in MAP records; this only chooses
// which physical evidence to spend the bounded diagnostic budget on first.
struct RangePlan<'a> {
    ctx: u32,
    entries: &'a [crate::Map],
    ranges: Vec<(u32, u64, u64, &'static str)>,
    covered: std::collections::BTreeMap<(u32, u64), u64>,
    cursor: usize,
    pending: std::collections::VecDeque<(u32, u64, u64, &'static str)>,
    fallbacks: Vec<(u64, &'static str)>,
    skipped: Vec<String>,
    unique: std::collections::BTreeMap<(u32, u64, u64), usize>,
    candidate_maps: std::collections::BTreeMap<(u32, u64, u64), usize>,
    entry_limit: usize,
    work_remaining: usize,
    // Counts describe candidate requests/intersections, not unique uncaptured
    // bytes: aliases and overlapping resources may already be represented.
    omitted: std::collections::BTreeMap<&'static str, (usize, usize)>,
}
impl<'a> RangePlan<'a> {
    fn new(ctx: u32, entries: &'a [crate::Map], budget: usize) -> Self {
        let entry_limit = (budget / PLAN_ENTRY_BYTES).min(PLAN_MAX_ENTRIES);
        Self {
            ctx,
            entries,
            ranges: Vec::new(),
            covered: Default::default(),
            cursor: 0,
            pending: Default::default(),
            fallbacks: Vec::new(),
            skipped: Vec::new(),
            unique: Default::default(),
            candidate_maps: Default::default(),
            entry_limit,
            work_remaining: entry_limit * 16,
            omitted: Default::default(),
        }
    }
    fn full(&self) -> bool {
        self.ranges.len() + self.fallbacks.len() + self.skipped.len() >= self.entry_limit
            || self.work_remaining == 0
    }
    fn omit(&mut self, priority: &'static str, requests: usize, intersections: usize) {
        let count = self.omitted.entry(priority).or_default();
        count.0 = count.0.saturating_add(requests);
        count.1 = count.1.saturating_add(intersections);
    }
    fn va(&mut self, va: u64, len: u64, priority: &'static str) {
        let Some(end) = va.checked_add(len) else {
            self.skip(va, len, priority, "virtual_range_overflow");
            return;
        };
        // MAPs are sorted and disjoint in VA order, with validated extents.
        let first = self
            .entries
            .partition_point(|m| m.va.checked_add(m.size).is_some_and(|end| end <= va));
        let last = self.entries.partition_point(|m| m.va < end);
        for n in first..last {
            if self.full() {
                self.omit(priority, 1, last - n);
                return;
            }
            self.work_remaining -= 1;
            #[cfg(test)]
            tests::map_visit();
            let m = &self.entries[n];
            let lo = va.max(m.va);
            let Some(map_end) = m.va.checked_add(m.size) else {
                self.skip(m.va, m.size, priority, "map_address_overflow");
                continue;
            };
            let hi = end.min(map_end);
            if lo < hi {
                match m.backing_offset.checked_add(lo - m.va) {
                    Some(offset) => {
                        let id = m.backing;
                        self.physical(id, offset, hi - lo, priority);
                        // Keep one MAP representative per admitted physical
                        // span, rather than expanding metadata across aliases.
                        if let Some(end) = offset.checked_add(hi - lo) {
                            let key = (id, offset, end);
                            if self.unique.contains_key(&key) {
                                self.candidate_maps.entry(key).or_insert(n);
                            }
                        }
                    }
                    None => self.skip(
                        m.backing_offset,
                        hi - lo,
                        priority,
                        "backing_offset_overflow",
                    ),
                }
            }
        }
    }
    fn containing(&mut self, va: u64, priority: &'static str) {
        if self.full() {
            self.omit(priority, 1, 0);
            return;
        }
        self.fallbacks.push((va, priority));
    }
    fn resolve_fallbacks(&mut self) {
        for (va, priority) in std::mem::take(&mut self.fallbacks) {
            let end = self.entries.partition_point(|m| m.va <= va);
            if let Some(m) = end.checked_sub(1).map(|n| &self.entries[n]) {
                match m.va.checked_add(m.size) {
                    Some(end) if va < end => {
                        self.physical(m.backing, m.backing_offset, m.size, priority)
                    }
                    None => self.skip(m.va, m.size, priority, "map_address_overflow"),
                    _ => (),
                }
            }
        }
    }
    fn skip(&mut self, address: u64, len: u64, priority: &'static str, reason: &'static str) {
        if self.ranges.len() + self.fallbacks.len() + self.skipped.len() >= self.entry_limit {
            self.omit(priority, 1, 0);
            return;
        }
        self.skipped.push(format!(
            "skipped_range priority={priority} address={address:#x} extent={len} reason={reason}\n"
        ));
    }
    fn physical(&mut self, id: u32, lo: u64, len: u64, priority: &'static str) {
        let Some(hi) = lo.checked_add(len) else {
            if self.ranges.len() + self.fallbacks.len() + self.skipped.len() < self.entry_limit {
                self.skipped.push(format!("skipped_range priority={priority} backing={id} address={lo:#x} extent={len} reason=physical_range_overflow\n"));
            } else {
                self.omit(priority, 1, 0);
            }
            return;
        };
        if lo == hi {
            return;
        }
        if let Some(&n) = self.unique.get(&(id, lo, hi)) {
            if range_priority(priority) < range_priority(self.ranges[n].3) {
                self.ranges[n].3 = priority;
            }
            return;
        }
        if self.ranges.len() + self.fallbacks.len() + self.skipped.len() >= self.entry_limit {
            self.omit(priority, 1, 0);
            return;
        }
        self.unique.insert((id, lo, hi), self.ranges.len());
        self.ranges.push((id, lo, hi, priority));
    }
    fn finalize(&mut self) {
        self.unique.clear();
        self.ranges.sort_by_key(|r| range_priority(r.3));
    }
    fn next_range(&mut self) -> Option<(u32, u64, u64, &'static str)> {
        loop {
            if let Some(range) = self.pending.pop_front() {
                return Some(range);
            }
            let &(id, lo, hi, priority) = self.ranges.get(self.cursor)?;
            self.cursor += 1;
            let mut start = lo;
            if let Some((&(bid, before), &end)) = self.covered.range(..=(id, lo)).next_back() {
                if bid == id && end >= lo {
                    start = before;
                }
            }
            let mut merged_hi = hi;
            let mut at = lo;
            // Each intersecting interval is removed once. Unrelated spans are
            // found by logarithmic lookup, never scanned or sorted again.
            while let Some((&(_, begin), &end)) =
                self.covered.range((id, start)..=(id, merged_hi)).next()
            {
                #[cfg(test)]
                tests::interval_visit();
                if at < begin.min(hi) {
                    self.pending.push_back((id, at, begin.min(hi), priority));
                }
                at = at.max(end);
                merged_hi = merged_hi.max(end);
                self.covered.remove(&(id, begin));
            }
            if at < hi {
                self.pending.push_back((id, at, hi, priority));
            }
            self.covered.insert((id, start), merged_hi);
        }
    }
    // After exhaustion, report remaining requests without doing interval
    // planning. These labelled candidates may overlap already captured bytes.
    fn unplanned(&mut self) -> impl Iterator<Item = (u32, u64, u64, &'static str)> + '_ {
        self.pending
            .drain(..)
            .chain(self.ranges[self.cursor..].iter().copied())
    }
}

fn range_priority(priority: &str) -> u8 {
    match priority {
        "ib" => 0,
        "descriptor_read" => 1,
        "indices" | "target" | "depth_stencil" | "image" | "shader_resource" => 2,
        "access" => 3,
        "executed_ib" => 4,
        "map" => 6,
        _ => 5,
    }
}

fn write_map_metadata(
    map: &crate::Map,
    ctx: u32,
    manifest: &mut File,
    image: &mut File,
    budget: &mut Budget,
) -> io::Result<()> {
    budget.text(manifest, &format!("map={map:?}\n"))?;
    budget.record(image, Record::Message(dump::map_message(ctx, map, 1)))
}

struct Budget {
    remaining: usize,
    written: usize,
}
impl Budget {
    fn write(&mut self, file: &mut File, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > self.remaining {
            return Err(io::Error::other("fault dump byte budget"));
        }
        // Charge before I/O, including partial writes on error.
        self.remaining -= bytes.len();
        self.written += bytes.len();
        file.write_all(bytes)
    }
    fn text(&mut self, file: &mut File, text: &str) -> io::Result<()> {
        self.write(file, text.as_bytes())
    }
    fn record(&mut self, file: &mut File, record: Record) -> io::Result<()> {
        self.write(
            file,
            &dump::Dump {
                records: vec![record],
            }
            .encode()[16..],
        )
    }
}
fn private_file(path: PathBuf) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

// Sidecars are atomic evidence items: an omitted copy always has a manifest
// entry, and cannot terminate capture of the remaining higher-priority items.
fn write_ib_sidecar(
    directory: &std::path::Path,
    index: usize,
    bytes: &[u8],
    manifest: &mut File,
    budget: &mut Budget,
    report_reserve: usize,
) -> io::Result<bool> {
    if bytes.len().saturating_add(report_reserve) > budget.remaining {
        budget.text(
            manifest,
            &format!(
                "skipped_budget item=ib-{index:05}.bin extent={}\n",
                bytes.len()
            ),
        )?;
        return Ok(false);
    }
    let mut file = private_file(directory.join(format!("ib-{index:05}.bin")))?;
    budget.write(&mut file, bytes)?;
    Ok(true)
}

// Reuse the same derivation and descriptor discovery as draw admission. Unknown
// descriptors stay unknown; all confirmed MAPs are the conservative read set.
// This runs only after failure and is labelled separately from observed reads.
fn describe_draw(
    trace: &Trace,
    state: Option<&State>,
    maps: &Mappings,
    backing: &impl Backing,
    file: &mut File,
    budget: &mut Budget,
    plan: &mut RangePlan<'_>,
) -> io::Result<()> {
    use opgpu_drawstate::state::{self, DrawPacket, PacketState};
    use opgpu_pm4::{Item, Walker};
    let ctx = plan.ctx;
    let Some(state) = state else { return Ok(()) };
    let packet = trace
        .packet_ib
        .and_then(|index| trace.ibs.get(index))
        .and_then(|ib| {
            let offset = usize::try_from(trace.packet_va.checked_sub(ib.ib.va)?).ok()?;
            let bytes = trace.storage.get(ib.bytes.clone())?.get(offset..)?;
            match Walker::new(bytes, trace.packet_va).next()? {
                Item::Type3 { header, op, .. } => DrawPacket::from_op(header, &op),
                _ => None,
            }
        });
    let Some(packet) = packet else {
        return budget.text(
            file,
            "no faulting draw packet (decoder or submit admission fault)\n",
        );
    };
    let packets = PacketState {
        index_type: state.index_type,
        index_base: state.index_base,
        index_buffer_size: state.index_buffer_size,
        num_instances: state.instances,
        indirect_base: state.bases.get(&1).copied(),
    };
    let draw = state::derive(&state.regs, &packets, packet);
    budget.text(
        file,
        &format!(
            "draw_serial={} packet_va={:#x}\n{draw:#?}\nresource_catalogue_time=fault_boundary_with_consumed_cpu_read_overlays\n",
            trace.serial, trace.packet_va
        ),
    )?;
    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
    // Admission may have rejected this packet before validating its addresses.
    // Do not call Draw::first_index_addr(), whose caller must ensure that sum
    // is representable. Diagnostics must remain safe for rejected guest input.
    use opgpu_drawstate::state::DrawKind;
    let index_bytes = u64::from(draw.draw.index_bytes());
    let indices = match draw.draw.kind {
        DrawKind::Index2 { index_addr, .. } => Some((index_addr, Some(index_addr))),
        DrawKind::IndexOffset2 { offset, .. } => Some((
            draw.draw.index_base,
            u64::from(offset)
                .checked_mul(index_bytes)
                .and_then(|offset| draw.draw.index_base.checked_add(offset)),
        )),
        _ => None,
    };
    if let Some((base, address)) = indices {
        match u64::from(draw.draw.count).checked_mul(index_bytes) {
            Some(len) => match address {
                Some(va) => plan.va(va, len, "indices"),
                None => plan.skip(base, len, "indices", "index_address_overflow"),
            },
            None => plan.skip(
                base,
                u64::from(draw.draw.count),
                "indices",
                "index_size_overflow",
            ),
        }
    }
    for target in &draw.targets {
        match opgpu_surface::resolve::color_target(&tables, target) {
            Ok(surface) => plan.va(surface.base, surface.bytes, "target"),
            Err(_) => plan.containing(target.addr(), "target_unresolved"),
        }
    }
    if let Some(target) = &draw.depth.target {
        for (surface, bases) in [
            (
                opgpu_surface::resolve::depth_plane(&tables, target),
                [target.z_read_base, target.z_write_base],
            ),
            (
                opgpu_surface::resolve::stencil_plane(&tables, target),
                [target.stencil_read_base, target.stencil_write_base],
            ),
        ] {
            for base in bases.into_iter().filter(|&b| b != 0) {
                let va = u64::from(base) << 8;
                match &surface {
                    Ok(surface) => plan.va(va, surface.bytes, "depth_stencil"),
                    Err(_) => plan.containing(va, "depth_stencil_unresolved"),
                }
            }
        }
        if target.htile() {
            plan.containing(u64::from(target.htile_base) << 8, "htile");
        }
    }
    for shader in &draw.shaders {
        match crate::draw::read_program(maps, backing, ctx, shader.addr) {
            Ok(program) => {
                budget.text(
                    file,
                    &format!(
                        "shader={:?} va={:#x} code_dwords={}\n",
                        shader.stage,
                        shader.addr,
                        program.extent()
                    ),
                )?;
                // Match draw admission's user-pointer fetch-subroutine walk.
                let mut subs = std::collections::BTreeMap::new();
                for block in &program.blocks {
                    if let opgpu_gcn::cfg::Terminator::Call { target, .. } = block.term {
                        if let Some(va) = shader.user_pointer(target as usize) {
                            match crate::draw::read_subroutine(maps, backing, ctx, va) {
                                Ok(sub) => {
                                    subs.insert(va, sub);
                                }
                                Err(error) => budget.text(
                                    file,
                                    &format!("subroutine va={va:#x} error={error:?}\n"),
                                )?,
                            }
                        }
                    }
                }
                let discovery =
                    crate::buffer_ranges::analyze(maps, backing, ctx, shader, &program, &subs, &[]);
                for &(lo, hi) in &discovery.reads.ranges {
                    match hi.checked_sub(lo) {
                        Some(len) => plan.va(lo, len, "shader_resource"),
                        None => plan.skip(lo, hi, "shader_resource", "inverted_resource_range"),
                    }
                }
                // An unresolved access still supplies a confirmed buffer base.
                // Preserve its containing MAP rather than inventing an extent.
                for base in discovery.bases.iter().flatten() {
                    plan.containing(*base, "buffer_extent_unknown");
                }
                budget.text(file, &format!("buffer_bases={:?} read_ranges={:?} wide_reasons={:?} (unknown references require MAP overcapture)\n", discovery.bases, discovery.reads.ranges, discovery.reads.wide_reasons))?;
                let (resources, result) =
                    crate::textures::inspect_resources(maps, backing, ctx, shader, &program);
                for resource in &resources {
                    match opgpu_surface::resolve::image(&tables, resource) {
                        Ok(surface) => plan.va(surface.base, surface.bytes, "image"),
                        Err(_) => plan.containing(resource.base(), "image_unresolved"),
                    }
                }
                budget.text(
                    file,
                    &format!("image_descriptors={resources:#?} discovery={result:?}\n"),
                )?;
            }
            Err(error) => budget.text(
                file,
                &format!(
                    "shader={:?} va={:#x} error={error:?}\n",
                    shader.stage, shader.addr
                ),
            )?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Log, PageImages, Runtime, Sink};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    #[derive(Default)]
    struct Output {
        events: Vec<Event>,
        logs: Vec<Log>,
    }
    impl Sink for Output {
        fn event(&mut self, event: Event) {
            self.events.push(event);
        }
        fn log(&mut self, log: Log) {
            self.logs.push(log);
        }
    }
    fn directory() -> PathBuf {
        std::env::temp_dir().join(format!(
            "opgpu-fault-dump-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }
    #[test]
    fn synthetic_fault_dump_is_loadable_exact_bounded_and_observational() {
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        let directory = directory();
        let mut runtime = Runtime::default();
        runtime.fault_dump = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 512 * MIB,
            faults: 0,
            spare: None,
        };
        let mut dump = crate::fixture::synthetic();
        // A nested IB ends at the header: memory contains the purported
        // payload after the extent, which the executor must never acquire.
        let root = 0x20000;
        let child = 0x30000;
        dump.records
            .retain(|r| !matches!(r, Record::Message(m) if m[6..8] == 0x30u16.to_le_bytes()));
        for (id, va, bytes) in [
            (
                41,
                root,
                to_bytes(&[pkt3(opcode::INDIRECT_BUFFER, 2, false), child as u32, 0, 1]),
            ),
            (
                42,
                child,
                to_bytes(&[pkt3(opcode::EVENT_WRITE_EOP, 4, false), 0, 0, 0, 0, 0]),
            ),
        ] {
            dump.records.push(Record::Message(dump::map_message(
                1,
                &crate::Map {
                    va,
                    size: bytes.len() as u64,
                    attr: crate::GPU_READ,
                    backing: id,
                    backing_offset: 0,
                },
                1,
            )));
            dump.records.push(Record::Page {
                id,
                offset: 0,
                bytes,
            });
        }
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 19,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: root,
                dwords: 4,
                kind: 0,
            }],
        };
        dump.records
            .push(Record::Message(dump::submit_message(&submit, 2)));
        let mut pages = PageImages::default();
        let mut out = Output::default();
        let fault = dump
            .replay(
                &mut runtime,
                &mut pages,
                &mut crate::clock::HostClock::default(),
                &mut out,
            )
            .unwrap_err();
        assert!(matches!(&fault, Fault::BadPacket { reason, .. } if reason.contains("Truncated")));
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            std::fs::read(path.join("ib-00001.bin")).unwrap(),
            pkt3(opcode::EVENT_WRITE_EOP, 4, false).to_le_bytes()
        );
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        assert!(evidence.contains("ctx=1 submit=19"));
        assert!(evidence.contains("depth=1 va=0x30000 dwords=1 used_bytes=4 captured_bytes=4"));
        assert!(evidence.contains("fault_boundary_snapshot_truncated=false"));
        let loaded =
            dump::Dump::decode(&std::fs::read(path.join("resources.opgpdump")).unwrap()).unwrap();
        let mut replay_out = Output::default();
        let replay_fault = loaded
            .replay(
                &mut Runtime::default(),
                &mut PageImages::default(),
                &mut crate::clock::HostClock::default(),
                &mut replay_out,
            )
            .unwrap_err();
        assert_eq!(replay_fault, fault);
        // Diagnostic configuration does not change events, logs, or errors.
        let mut plain_out = Output::default();
        let plain_fault = dump
            .replay(
                &mut Runtime::default(),
                &mut PageImages::default(),
                &mut crate::clock::HostClock::default(),
                &mut plain_out,
            )
            .unwrap_err();
        assert_eq!(plain_fault, fault);
        assert_eq!(plain_out.events, out.events);
        assert_eq!(plain_out.logs, out.logs);
        // Count every file, including text and exact IB sidecars.
        let size: u64 = std::fs::read_dir(&path)
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum();
        assert_eq!(runtime.fault_dump.remaining, 512 * MIB - size as usize);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path.join("resources.opgpdump"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert!(runtime.fault_dump.begin().is_some());
        for id in 20..28 {
            let submit = Submit {
                submit_id: id,
                ..submit.clone()
            };
            assert_eq!(
                runtime
                    .submit(
                        &submit,
                        &mut pages,
                        &mut crate::clock::HostClock::default(),
                        &mut Output::default()
                    )
                    .unwrap_err(),
                fault
            );
        }
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 8);
        assert!(runtime.fault_dump.begin().is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn diagnostic_range_arithmetic_preserves_valid_high_offsets_and_reports_overflow() {
        let entries = [crate::Map {
            va: 0x4000,
            size: 32,
            backing: 1,
            backing_offset: u64::MAX - 64,
            attr: crate::GPU_READ,
        }];
        let mut plan = RangePlan::new(1, &entries, 56 * MIB);
        // Adding backing_offset + VA before subtracting the MAP's base used
        // to overflow even though the final physical range is representable.
        plan.va(0x4004, 8, "indices");
        assert_eq!(plan.ranges, [(1, u64::MAX - 60, u64::MAX - 52, "indices")]);
        plan.va(u64::MAX - 1, 4, "indices");
        plan.physical(1, u64::MAX - 1, 4, "access");
        assert_eq!(plan.ranges.len(), 1);
        assert!(plan.skipped[0].contains("reason=virtual_range_overflow"));
        assert!(plan.skipped[1].contains("reason=physical_range_overflow"));
        let invalid = [crate::Map {
            va: u64::MAX - 8,
            size: 16,
            ..entries[0]
        }];
        let mut plan = RangePlan::new(1, &invalid, 56 * MIB);
        plan.va(u64::MAX - 4, 2, "target");
        plan.containing(u64::MAX - 4, "image_unresolved");
        plan.resolve_fallbacks();
        assert!(plan.ranges.is_empty());
        assert_eq!(plan.skipped.len(), 2);
        assert!(plan
            .skipped
            .iter()
            .all(|line| line.contains("reason=map_address_overflow")));
        let mut out = [0; 4];
        assert_eq!(
            overlay(u64::MAX - 1, &mut out, 0, &[1]),
            Err("overlay_destination_overflow")
        );
        assert_eq!(
            overlay(0, &mut out, u64::MAX - 1, &[1; 4]),
            Err("overlay_source_overflow")
        );
        assert_eq!(out, [0; 4]);
        overlay(u64::MAX - 8, &mut out, u64::MAX - 7, &[9; 2]).unwrap();
        assert_eq!(out, [0, 9, 9, 0]);
    }

    #[test]
    fn rejected_predicated_index_draw_skips_unrepresentable_diagnostic_range() {
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        let commands = to_bytes(&[
            pkt3(opcode::INDEX_BASE, 1, false),
            0xffff_fffe,
            0xffff_ffff,
            pkt3(opcode::INDEX_TYPE, 0, false),
            1, // 32-bit indices.
            pkt3(opcode::DRAW_INDEX_OFFSET_2, 3, true),
            3,
            1, // INDEX_BASE + 4 is not representable.
            3,
            0,
        ]);
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: 0x4000,
                dwords: (commands.len() / 4) as u32,
                kind: 0,
            }],
        };
        let dump = dump::Dump {
            records: vec![
                Record::Message(dump::create_message(1, 0, 1)),
                Record::Message(dump::map_message(
                    1,
                    &crate::Map {
                        va: 0x4000,
                        size: commands.len() as u64,
                        backing: 1,
                        backing_offset: 0,
                        attr: crate::GPU_READ,
                    },
                    1,
                )),
                Record::Page {
                    id: 1,
                    offset: 0,
                    bytes: commands,
                },
                Record::Message(dump::submit_message(&submit, 2)),
            ],
        };
        let run = |runtime: &mut Runtime| {
            let mut out = Output::default();
            let fault = dump
                .replay(
                    runtime,
                    &mut PageImages::default(),
                    &mut crate::clock::HostClock::default(),
                    &mut out,
                )
                .unwrap_err();
            (fault, out)
        };
        let (plain_fault, plain_out) = run(&mut Runtime::default());
        assert!(matches!(&plain_fault, Fault::BadPacket { reason, .. }
            if reason == "predicated/reserved packet header"));
        let directory = directory();
        let mut runtime = Runtime::default();
        runtime.fault_dump = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 8 * MIB,
            ..Default::default()
        };
        let (fault, out) = run(&mut runtime);
        assert_eq!(fault, plain_fault);
        assert_eq!(out.events, plain_out.events);
        assert_eq!(out.logs, plain_out.logs);
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        assert!(
            evidence.contains("skipped_range priority=indices"),
            "{evidence}"
        );
        assert!(
            evidence.contains("reason=index_address_overflow"),
            "{evidence}"
        );
        dump::Dump::decode(&std::fs::read(path.join("resources.opgpdump")).unwrap()).unwrap();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn failing_draw_resources_precede_a_budget_exhausting_unrelated_mapping() {
        descriptor_observations_precede_unrelated_mapping(false);
    }

    #[test]
    fn later_nested_nop_descriptor_read_with_same_serial_cannot_replace_consumed_bytes() {
        descriptor_observations_precede_unrelated_mapping(true);
    }

    fn descriptor_observations_precede_unrelated_mapping(later_nested_nop: bool) {
        use crate::{Map, GPU_READ, GPU_WRITE};
        use opgpu_drawstate::regs::reg;
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        const ROOT: u64 = 0x2000_0000;
        const CHILD: u64 = ROOT + 0x4000;
        const SHADER: u64 = 0x3000_0000;
        const DESCRIPTOR: u64 = 0x4000_0000;
        const TEXTURE: u64 = 0x5000_0000;
        const TARGET: u64 = 0x6000_0000;
        const ALIAS: u64 = 0x7000_0000;
        // A sparse backing avoids allocating the unrelated 256 MiB on the host.
        struct Sparse(PageImages);
        impl Backing for Sparse {
            fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
                if id == 0 && off + len as u64 <= (256 * MIB) as u64 && !write {
                    Ok(())
                } else {
                    self.0.check(id, off, len, write)
                }
            }
            fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
                if id == 0 {
                    self.check(id, off, out.len(), false)?;
                    out.fill(0xa5);
                    Ok(())
                } else {
                    self.0.read(id, off, out)
                }
            }
            fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
                self.0.write(id, off, data)
            }
        }
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        for (va, size, backing, backing_offset) in [
            (0x4000, (256 * MIB) as u64, 0, 0),
            (ROOT, 16, 8, 0),
            (CHILD, 12, 8, 64),
            (SHADER, 256, 11, 4096),
            (DESCRIPTOR, 32, 10, 0),
            (TEXTURE, 65536, 9, 16384),
            (ALIAS, 65536, 9, 16384),
            (TARGET, 16384, 12, 8192),
        ] {
            maps.map(
                1,
                Map {
                    va,
                    size,
                    attr: GPU_READ | GPU_WRITE,
                    backing,
                    backing_offset,
                },
            )
            .unwrap();
        }
        // SMRD consumes a memory-built T#, then MIMG imports/samples the image.
        // No CPU read/import transcript supplies the texture bytes themselves.
        let code = to_bytes(&[0xc0c0_0100, 0xf000_0f00, 0, 0xbf81_0000]);
        let descriptor = to_bytes(&[
            (ALIAS >> 8) as u32,
            10 << 20,
            127 | 127 << 14,
            0xfac | 8 << 20 | 9 << 28,
            127 << 13,
            0,
            0,
            0,
        ]);
        let root = to_bytes(&[pkt3(opcode::INDIRECT_BUFFER, 2, false), CHILD as u32, 0, 3]);
        let child = to_bytes(&[pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
        let mut pages = PageImages::default();
        for (id, off, bytes) in [
            (8, 0, root.clone()),
            (8, 64, child.clone()),
            (11, 4096, {
                let mut b = vec![0; 256];
                b[..code.len()].copy_from_slice(&code);
                b
            }),
            (10, 0, descriptor.clone()),
            (9, 16384, vec![0x39; 65536]),
            (12, 8192, vec![0x72; 16384]),
        ] {
            pages.insert(id, off, bytes).unwrap();
        }
        let mut state = State::default();
        for (r, v) in [
            (reg::VGT_SHADER_STAGES_EN, 0),
            (reg::SPI_SHADER_PGM_LO_VS, (SHADER >> 8) as u32),
            (reg::SPI_SHADER_PGM_RSRC2_VS, 2 << 1),
            (reg::SPI_SHADER_USER_DATA_VS_0, DESCRIPTOR as u32),
            (reg::SPI_SHADER_USER_DATA_VS_0 + 1, 0),
            (reg::CB_COLOR_CONTROL, 0xcc0010),
            (reg::CB_TARGET_MASK, 15),
            (reg::CB_COLOR0_BASE, (TARGET >> 8) as u32),
            (reg::CB_COLOR0_PITCH, 7),
            (reg::CB_COLOR0_SLICE, 63),
            (reg::CB_COLOR0_INFO, 0x8828),
            (reg::CB_COLOR0_ATTRIB, 8),
        ] {
            state.regs.write(r, [v]).unwrap();
        }
        let ib = Ib {
            va: ROOT,
            dwords: 4,
            kind: 0,
        };
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 2,
            flip_token: 0,
            flags: 0,
            ibs: vec![ib],
        };
        let mut trace = Trace {
            initial: Some(state.clone()),
            serial: 7,
            packet_va: CHILD,
            ..Default::default()
        };
        trace.ib(ib, 0, Ok(&root), None);
        trace.ib(
            Ib {
                va: CHILD,
                dwords: 3,
                kind: 0,
            },
            1,
            Ok(&child),
            Some(0),
        );
        trace.packet(Some(1), CHILD);
        let failing_order = trace.packet_order;
        trace.access("read", 10, 0, 32, Some(&descriptor), None);
        // Later speculative work edits the descriptor/IB before deferred status
        // identifies draw 7. Discovery must use draw 7's consumed descriptor.
        let mut later = descriptor.clone();
        later[..4].copy_from_slice(&0u32.to_le_bytes());
        pages.write(10, 0, &later).unwrap();
        pages
            .write(
                8,
                64,
                &pkt3(opcode::EVENT_WRITE_EOP, 4, false).to_le_bytes(),
            )
            .unwrap();
        if later_nested_nop {
            // The later IB's NOP payload aliases the edited descriptor. Its
            // load/read occurs before deferred draw status resolves, so the
            // draw serial has not advanced. It must not affect discovery or
            // replay overlays for the earlier failing packet.
            let mut nop = to_bytes(&[pkt3(opcode::NOP, 7, false)]);
            nop.extend_from_slice(&later);
            trace.packet(Some(0), ROOT + 16);
            trace.ib(
                Ib {
                    va: DESCRIPTOR - 4,
                    dwords: 9,
                    kind: 0,
                },
                1,
                Ok(&nop),
                Some(0),
            );
            trace.access("read", 10, 0, 32, Some(&later), None);
            trace.packet(Some(2), DESCRIPTOR - 4);
            trace.access("read", 10, 0, 32, Some(&later), None);
            // Also exclude a subsequent packet in the *same* failing IB.
            trace.packet(Some(1), CHILD + 12);
            trace.access("read", 10, 0, 32, Some(&later), None);
        } else {
            trace.serial = 8;
            trace.access("read", 10, 0, 32, Some(&later), None);
        }
        trace.serial = 7;
        trace.packet_ib = Some(1);
        trace.packet_va = CHILD;
        trace.packet_ib_count = 2;
        trace.packet_order = failing_order;
        let directory = directory();
        let mut diagnostics = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 512 * MIB,
            faults: 0,
            spare: None,
        };
        diagnostics.finish(
            trace,
            &submit,
            Some(&state),
            &maps,
            &Sparse(pages),
            &Fault::packet(CHILD, "synthetic shader memory fault"),
            "test",
        );
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        assert!(
            evidence.contains("skipped_budget priority=map backing=0 offset="),
            "{evidence}"
        );
        assert!(evidence.contains("fault_boundary_snapshot_truncated=true"));
        assert!(!evidence.contains("skipped_budget priority=ib"));
        assert!(!evidence.contains("skipped_budget priority=descriptor_read"));
        assert_eq!(std::fs::read(path.join("ib-00001.bin")).unwrap(), child);
        let mut reader = dump::RecordReader::new(
            std::io::BufReader::new(File::open(path.join("resources.opgpdump")).unwrap()),
            (256 * MIB) as u64,
        )
        .unwrap();
        let mut loaded = dump::Dump {
            records: Vec::new(),
        };
        let mut captured = PageImages::default();
        let mut saw_general = false;
        let mut seen =
            std::collections::BTreeMap::<u32, std::collections::BTreeMap<u64, u64>>::new();
        while let Some(record) = reader.next_record().unwrap() {
            match record {
                dump::WindowRecord::Page { id, offset, bytes } => {
                    let end = offset + bytes.len() as u64;
                    let spans = seen.entry(id).or_default();
                    assert!(spans
                        .range(..=offset)
                        .next_back()
                        .is_none_or(|(_, &hi)| hi <= offset));
                    assert!(spans
                        .range(offset..)
                        .next()
                        .is_none_or(|(&lo, _)| end <= lo));
                    spans.insert(offset, end);
                    if id == 0 {
                        if !saw_general {
                            for (id, off, len) in [
                                (8, 0, 16),
                                (8, 64, 12),
                                (10, 0, 32),
                                (11, 4096, 16),
                                (9, 16384, 65536),
                                (12, 8192, 16384),
                            ] {
                                captured.check(id, off, len, false).unwrap_or_else(|e| panic!("draw resource {id} missing before unrelated overcapture: {e}"));
                            }
                        }
                        saw_general = true;
                        continue;
                    }
                    captured.insert(id, offset, bytes.clone()).unwrap();
                    loaded.records.push(Record::Page { id, offset, bytes });
                }
                dump::WindowRecord::Message(m) => loaded.records.push(Record::Message(m)),
                _ => panic!("unexpected evidence record"),
            }
        }
        assert!(saw_general);
        for (id, offset, expected) in [
            (8, 0, root),
            (8, 64, child),
            (10, 0, descriptor),
            (11, 4096, code),
            (9, 16384, vec![0x39; 65536]),
            (12, 8192, vec![0x72; 16384]),
        ] {
            let mut bytes = vec![0; expected.len()];
            captured.read(id, offset, &mut bytes).unwrap();
            assert_eq!(bytes, expected, "backing {id}");
        }
        // The sparse replay image is loadable with preserved MAP authority and
        // the as-read nested IB, even though the live IB was edited afterward.
        loaded
            .replay(
                &mut Runtime::default(),
                &mut PageImages::default(),
                &mut crate::clock::HostClock::default(),
                &mut Output::default(),
            )
            .unwrap();
        let total: usize = std::fs::read_dir(&path)
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len() as usize)
            .sum();
        assert!(total <= 256 * MIB);
        assert_eq!(diagnostics.remaining, 512 * MIB - total);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn returned_child_ib_precedes_unrelated_map_and_replays_as_read() {
        returned_child_ib_capture(3);
    }

    #[test]
    fn returned_child_ib_precedes_general_map_metadata_under_budget_pressure() {
        returned_child_ib_capture(65_536);
    }

    fn returned_child_ib_capture(mapping_count: usize) {
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        const ROOT: u64 = 0x2000_0000;
        const CHILD: u64 = ROOT + 0x4000;
        let child = to_bytes(&[
            pkt3(opcode::SET_SH_REG, 1, false),
            0x48, // SPI_SHADER_PGM_LO_VS
            0,
        ]);
        let root = to_bytes(&[
            pkt3(opcode::INDIRECT_BUFFER, 2, false),
            CHILD as u32,
            0,
            3,
            pkt3(opcode::DRAW_INDEX_AUTO, 1, false),
            3,
            2,
        ]);
        let ib = Ib {
            va: ROOT,
            dwords: 7,
            kind: 0,
        };
        let mut trace = Trace::default();
        trace.ib(ib, 0, Ok(&root), None);
        trace.ib(
            Ib {
                va: CHILD,
                dwords: 3,
                kind: 0,
            },
            1,
            Ok(&child),
            Some(0),
        );
        // The child returned before draw 7. Its access/load serial therefore
        // predates the draw; ancestry alone contains only the root.
        trace.access("read", 2, 0, child.len(), Some(&child), None);
        trace.serial = 7;
        trace.packet_ib = Some(0);
        trace.packet_va = ROOT + 16;
        trace.packet_ib_count = 2;
        // A later reload must remain outside the restored packet's prefix.
        trace.serial = 8;
        trace.ib(
            Ib {
                va: CHILD,
                dwords: 3,
                kind: 0,
            },
            1,
            Ok(&[0xff; 12]),
            Some(0),
        );
        trace.serial = 7;
        trace.initial = Some(State::default());
        struct Sparse(PageImages);
        impl Backing for Sparse {
            fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
                if id == 0 && off + len as u64 <= (16 * MIB) as u64 && !write {
                    Ok(())
                } else {
                    self.0.check(id, off, len, write)
                }
            }
            fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
                if id == 0 {
                    self.check(id, off, out.len(), false)?;
                    out.fill(0);
                    Ok(())
                } else {
                    self.0.read(id, off, out)
                }
            }
            fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
                self.0.write(id, off, bytes)
            }
        }
        let mut pages = PageImages::default();
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        for (id, va, size, bytes) in [
            (0, 0x4000, 16 * MIB, None),
            (1, ROOT, root.len(), Some(root.clone())),
            (2, CHILD, child.len(), Some(vec![0xff; child.len()])),
        ] {
            maps.map(
                1,
                crate::Map {
                    va,
                    size: size as u64,
                    backing: id,
                    backing_offset: 0,
                    attr: crate::GPU_READ,
                },
            )
            .unwrap();
            if let Some(bytes) = bytes {
                pages.insert(id, 0, bytes).unwrap();
            }
        }
        // Extra aliases add unrelated authority metadata without requiring
        // additional backing storage. Together with root/child there are
        // exactly mapping_count MAPs competing for the 8 MiB budget.
        for n in 3..mapping_count {
            maps.map(
                1,
                crate::Map {
                    va: 0x0100_4000 + (n - 3) as u64 * 4096,
                    size: 4096,
                    backing: 0,
                    backing_offset: 0,
                    attr: crate::GPU_READ,
                },
            )
            .unwrap();
        }
        assert_eq!(maps.entries(1).unwrap().len(), mapping_count);
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 7,
            flip_token: 0,
            flags: 0,
            ibs: vec![ib],
        };
        let directory = directory();
        let mut diagnostics = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 8 * MIB,
            ..Default::default()
        };
        diagnostics.finish(
            trace,
            &submit,
            Some(&State::default()),
            &maps,
            &Sparse(pages),
            &Fault::packet(ROOT + 16, "synthetic draw fault"),
            "test",
        );
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let loaded =
            dump::Dump::decode(&std::fs::read(path.join("resources.opgpdump")).unwrap()).unwrap();
        let mut captured = PageImages::default();
        let mut saw_child = false;
        for record in &loaded.records {
            if let Record::Page { id, offset, bytes } = record {
                if *id == 0 {
                    assert!(
                        saw_child,
                        "returned child missing before unrelated overcapture"
                    );
                }
                if *id == 2 {
                    saw_child = true;
                }
                captured.insert(*id, *offset, bytes.clone()).unwrap();
            }
        }
        let mut bytes = vec![0; child.len()];
        captured
            .read(2, 0, &mut bytes)
            .expect("general MAP metadata starved returned child's replay bytes");
        assert_eq!(
            bytes, child,
            "returned child's consumed bytes must survive later edits/reloads"
        );
        let mut out = Output::default();
        loaded
            .replay(
                &mut Runtime::default(),
                &mut PageImages::default(),
                &mut crate::clock::HostClock::default(),
                &mut out,
            )
            .unwrap();
        assert!(out
            .logs
            .iter()
            .any(|log| log.packet_va == ROOT + 16 && log.action == "skipped_no_draw"));
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        assert!(evidence.contains("ib=1 parent=Some(0) selected=true"));
        assert!(evidence.contains("ib=2 parent=Some(0) selected=false"));
        if mapping_count == 65_536 {
            assert!(
                evidence.contains("skipped_budget priority=map_metadata requests="),
                "unrelated MAP metadata must yield to executed IBs: {evidence}"
            );
            assert!(!evidence.contains("skipped_budget priority=executed_ib"));
            let total: usize = std::fs::read_dir(&path)
                .unwrap()
                .map(|entry| entry.unwrap().metadata().unwrap().len() as usize)
                .sum();
            assert!(total <= 8 * MIB);
            assert_eq!(diagnostics.remaining, 8 * MIB - total);
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn historical_ib_sidecars_cannot_starve_failing_chain_or_resources() {
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        const ROOT: u64 = 0x4000;
        const CHILD: u64 = 0x8000;
        const INDEX: u64 = 0xc000;
        let root = to_bytes(&[pkt3(opcode::INDIRECT_BUFFER, 2, false), CHILD as u32, 0, 6]);
        let child = to_bytes(&[
            pkt3(opcode::DRAW_INDEX_2, 4, false),
            3,
            INDEX as u32,
            0,
            3,
            0,
        ]);
        let root_ib = Ib {
            va: ROOT,
            dwords: 4,
            kind: 0,
        };
        let mut trace = Trace::default();
        // Two earlier 4 MiB NOP IBs consume the old sidecar-first budget.
        let mut old = vec![0; 4 * MIB - 4];
        for packet in old.chunks_mut(65536) {
            let count = (packet.len() / 4 - 2) as u16;
            packet[..4].copy_from_slice(&pkt3(opcode::NOP, count, false).to_le_bytes());
        }
        for n in 0..2 {
            trace.ib(
                Ib {
                    va: 0x1000_0000 + n * 0x0100_0000,
                    dwords: (old.len() / 4) as u32,
                    kind: 0,
                },
                0,
                Ok(&old),
                None,
            );
        }
        trace.serial = 7;
        trace.ib(root_ib, 0, Ok(&root), None);
        trace.ib(
            Ib {
                va: CHILD,
                dwords: 6,
                kind: 0,
            },
            1,
            Ok(&child),
            Some(2),
        );
        trace.packet_ib = Some(3);
        trace.packet_va = CHILD;
        trace.packet_ib_count = 4;
        let mut pages = PageImages::default();
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        for (id, va, bytes) in [
            (1, ROOT, root.clone()),
            (2, CHILD, child.clone()),
            (3, INDEX, vec![0x17; 6]),
            (4, 0x1000_0000, old.clone()),
            (5, 0x1100_0000, old.clone()),
        ] {
            maps.map(
                1,
                crate::Map {
                    va,
                    size: bytes.len() as u64,
                    backing: id,
                    backing_offset: 0,
                    attr: crate::GPU_READ,
                },
            )
            .unwrap();
            pages.insert(id, 0, bytes).unwrap();
        }
        let state = State {
            index_type: Some(0),
            ..Default::default()
        };
        trace.initial = Some(state.clone());
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 7,
            flip_token: 0,
            flags: 0,
            ibs: vec![root_ib],
        };
        let directory = directory();
        let mut diagnostics = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 8 * MIB,
            ..Default::default()
        };
        diagnostics.finish(
            trace,
            &submit,
            Some(&state),
            &maps,
            &pages,
            &Fault::packet(CHILD, "synthetic draw fault"),
            "test",
        );
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            std::fs::read(path.join("ib-00002.bin")).unwrap_or_default(),
            root,
            "historical sidecars starved failing root"
        );
        assert_eq!(
            std::fs::read(path.join("ib-00003.bin")).unwrap_or_default(),
            child,
            "historical sidecars starved failing child"
        );
        let loaded =
            dump::Dump::decode(&std::fs::read(path.join("resources.opgpdump")).unwrap()).unwrap();
        let mut captured = PageImages::default();
        let mut saw_indices = false;
        for record in loaded.records {
            if let Record::Page { id, offset, bytes } = record {
                if id >= 4 {
                    assert!(
                        saw_indices,
                        "historical IB image preceded failing resources"
                    );
                }
                if id == 3 {
                    saw_indices = true;
                }
                captured.insert(id, offset, bytes).unwrap();
            }
        }
        let mut bytes = [0; 6];
        captured
            .read(3, 0, &mut bytes)
            .expect("historical sidecars starved indices");
        assert_eq!(bytes, [0x17; 6]);
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        let mut omitted = 0;
        for n in 0..2 {
            if !path.join(format!("ib-{n:05}.bin")).exists() {
                omitted += 1;
                assert!(
                    evidence.contains(&format!(
                        "skipped_budget item=ib-{n:05}.bin extent={}",
                        old.len()
                    )),
                    "{evidence}"
                );
            }
        }
        assert!(
            omitted > 0,
            "historical sidecars should exceed remaining budget"
        );
        assert!(
            evidence.contains("skipped_budget priority=executed_ib"),
            "{evidence}"
        );
        assert!(evidence.contains("fault_boundary_snapshot_truncated=true"));
        let total: usize = std::fs::read_dir(&path)
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len() as usize)
            .sum();
        assert!(total <= 8 * MIB);
        assert_eq!(diagnostics.remaining, 8 * MIB - total);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn overlapping_image_alias_planning_has_a_fixed_memory_and_work_bound() {
        use opgpu_drawstate::descriptor::ImageRsrc;
        const N: usize = 65_536;
        const BASE: u64 = 0x1000_0000;
        let entries: Vec<_> = (0..N)
            .map(|n| crate::Map {
                va: BASE + n as u64 * 4096,
                size: 4096,
                backing: 1,
                backing_offset: 0,
                attr: crate::GPU_READ,
            })
            .collect();
        let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
        MAP_VISITS.with(|v| v.set(0));
        MAP_LIMIT.with(|v| v.set(N));
        let mut plan = RangePlan::new(1, &entries, 56 * MIB);
        for n in 0..900 {
            // Distinct, overlapping 8192 x 8192 RGBA8 descriptors. Every VA
            // page aliases the same 4 KiB physical span, not 59 million spans.
            let resource = ImageRsrc([
                ((BASE + n * 4096) >> 8) as u32,
                10 << 20,
                8191 | 8191 << 14,
                0xfac | 8 << 20 | 9 << 28,
                8191 << 13,
                0,
                0,
                0,
            ]);
            let surface = opgpu_surface::resolve::image(&tables, &resource).unwrap();
            assert_eq!(surface.bytes, (256 * MIB) as u64);
            plan.va(surface.base, surface.bytes, "image");
            // Check incrementally so the unfixed regression fails safely,
            // before attempting to allocate all 59 million candidate entries.
            assert!(plan.ranges.len() <= 4096, "unbounded alias candidates");
        }
        MAP_VISITS.with(|v| assert_eq!(v.get(), N));
        MAP_LIMIT.with(|v| v.set(usize::MAX));
        assert_eq!(plan.work_remaining, 0);
        assert_eq!(plan.omitted["image"].0, 899);
        assert_eq!(
            plan.omitted["image"].1,
            (1..900).map(|n| N - n).sum::<usize>()
        );
        let planner_bytes = plan.ranges.capacity() * std::mem::size_of::<(u32, u64, u64, &str)>()
            + (plan.unique.len() + plan.candidate_maps.len()) * 1024;
        assert!(
            planner_bytes < MIB,
            "alias planning exceeded 1 MiB: {planner_bytes}"
        );
        // A separate small-budget population proves that admission stops at
        // the derived cap and reports all remaining requests by count.
        let mut limited = RangePlan::new(1, &[], 64 * 1024);
        for n in 0..N {
            limited.physical(2, n as u64 * 8192, 4096, "map");
        }
        assert_eq!(limited.entry_limit, 16);
        assert_eq!(limited.ranges.len(), 16);
        assert_eq!(limited.omitted["map"], (N - 16, 0));
        assert_eq!(plan.candidate_maps.len(), 1);
        assert_eq!(plan.ranges, [(1, 0, 4096, "image")]);
        plan.finalize();
        assert_eq!(plan.next_range(), Some((1, 0, 4096, "image")));
        assert_eq!(plan.next_range(), None);
    }

    #[test]
    fn unrelated_map_reports_cannot_starve_tiny_failing_ib_and_indices() {
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        const ROOT: u64 = 0x4000_0000;
        const INDEX: u64 = ROOT + 4096;
        let bytes = to_bytes(&[
            pkt3(opcode::DRAW_INDEX_2, 4, true),
            3,
            INDEX as u32,
            0,
            3,
            0,
        ]);
        let ib = Ib {
            va: ROOT,
            dwords: 6,
            kind: 0,
        };
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        for n in 0..65_534 {
            maps.map(
                1,
                crate::Map {
                    va: 0x1000_0000 + n * 4096,
                    size: 4096,
                    backing: 0,
                    backing_offset: n * 8192,
                    attr: crate::GPU_READ,
                },
            )
            .unwrap();
        }
        struct Sparse(PageImages);
        impl Backing for Sparse {
            fn check(&self, id: u32, offset: u64, len: usize, write: bool) -> Result<(), String> {
                if id == 0 && !write && offset + len as u64 <= 65_536 * 8192 {
                    Ok(())
                } else {
                    self.0.check(id, offset, len, write)
                }
            }
            fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String> {
                if id == 0 {
                    self.check(id, offset, out.len(), false)?;
                    out.fill(0xa5);
                    Ok(())
                } else {
                    self.0.read(id, offset, out)
                }
            }
            fn write(&mut self, id: u32, offset: u64, bytes: &[u8]) -> Result<(), String> {
                self.0.write(id, offset, bytes)
            }
        }
        let mut pages = Sparse(PageImages::default());
        for (id, va, data) in [(1, ROOT, bytes.clone()), (2, INDEX, vec![0x17; 6])] {
            maps.map(
                1,
                crate::Map {
                    va,
                    size: data.len() as u64,
                    backing: id,
                    backing_offset: 0,
                    attr: crate::GPU_READ,
                },
            )
            .unwrap();
            pages.0.insert(id, 0, data).unwrap();
        }
        assert_eq!(maps.entries(1).unwrap().len(), 65_536);
        let state = State {
            index_type: Some(0),
            ..Default::default()
        };
        let mut trace = Trace {
            initial: Some(state.clone()),
            serial: 7,
            ..Default::default()
        };
        trace.ib(ib, 0, Ok(&bytes), None);
        trace.packet(Some(0), ROOT);
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 7,
            flip_token: 0,
            flags: 0,
            ibs: vec![ib],
        };
        let directory = directory();
        let mut diagnostics = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 56 * MIB,
            ..Default::default()
        };
        diagnostics.finish(
            trace,
            &submit,
            Some(&state),
            &maps,
            &pages,
            &Fault::packet(ROOT, "predicated/reserved packet header"),
            "test",
        );
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(std::fs::read(path.join("ib-00000.bin")).unwrap(), bytes);
        let loaded =
            dump::Dump::decode(&std::fs::read(path.join("resources.opgpdump")).unwrap()).unwrap();
        let mut captured = PageImages::default();
        let mut ids = Vec::new();
        for record in loaded.records {
            if let Record::Page { id, offset, bytes } = record {
                ids.push(id);
                captured.insert(id, offset, bytes).unwrap();
            }
        }
        let mut command = [0; 24];
        captured
            .read(1, 0, &mut command)
            .expect("MAP reports starved failing IB");
        assert_eq!(command.as_slice(), bytes);
        let mut indices = [0; 6];
        captured
            .read(2, 0, &mut indices)
            .expect("MAP reports starved failing indices");
        assert_eq!(indices, [0x17; 6]);
        assert_eq!(&ids[..3], &[1, 2, 0], "capture priority changed");
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        assert!(evidence.contains("skipped_budget priority=map requests=61440 map_intersections=0 planning_entry_cap=4096"), "{evidence}");
        assert!(evidence.contains("fault_boundary_snapshot_truncated=true"));
        let total: usize = std::fs::read_dir(&path)
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len() as usize)
            .sum();
        assert!(total <= 56 * MIB);
        assert_eq!(diagnostics.remaining, 56 * MIB - total);
        std::fs::remove_dir_all(directory).unwrap();
    }

    // Count interval visits rather than timing a machine-dependent wall clock.
    thread_local! {
        static MAP_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static MAP_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
        static PLAN_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static PLAN_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    }
    pub(super) fn map_visit() {
        MAP_VISITS.with(|visits| {
            let n = visits.get() + 1;
            visits.set(n);
            MAP_LIMIT.with(|limit| assert!(n <= limit.get(), "unbounded MAP expansion"));
        });
    }
    pub(super) fn interval_visit() {
        PLAN_VISITS.with(|visits| {
            let n = visits.get() + 1;
            visits.set(n);
            PLAN_LIMIT.with(|limit| assert!(n <= limit.get(), "quadratic interval planning"));
        });
    }

    #[test]
    fn observed_import_precedes_a_budget_exhausting_containing_map() {
        let entries = [crate::Map {
            va: 0x4000,
            size: (256 * MIB) as u64,
            backing: 1,
            backing_offset: 0,
            attr: crate::GPU_READ,
        }];
        let mut plan = RangePlan::new(1, &entries, 56 * MIB);
        plan.physical(1, 0, 32, "descriptor_read");
        plan.containing(0x4000, "buffer_extent_unknown");
        plan.resolve_fallbacks();
        // A real import can be observed even when static analysis cannot
        // recover its reference from the consumed descriptor.
        plan.physical(2, 128, 4096, "access");
        plan.finalize();
        let mut remaining = 252 * MIB;
        let mut imported = false;
        while let Some((id, lo, hi, _)) = plan.next_range() {
            let n = (hi - lo) as usize;
            if n > remaining {
                break;
            }
            remaining -= n;
            imported |= id == 2 && lo == 128 && hi == 4224;
        }
        assert!(
            imported,
            "whole-MAP fallback starved the observed 4 KiB import"
        );
    }

    #[test]
    fn fragmented_backing_planning_is_linearithmic_and_stops_at_budget() {
        const N: usize = PLAN_MAX_ENTRIES - 2;
        PLAN_VISITS.with(|v| v.set(0));
        PLAN_LIMIT.with(|v| v.set(64 * N));
        let mut plan = RangePlan::new(1, &[], 56 * MIB);
        for n in 0..N {
            plan.physical(1, n as u64 * 8192, 4096, "map");
        }
        plan.finalize();
        // A 4 KiB snapshot budget admits the first request, then the writer
        // drains unplanned candidates directly without more interval work.
        assert_eq!(plan.next_range(), Some((1, 0, 4096, "map")));
        assert_eq!(plan.cursor, 1);
        assert_eq!(plan.covered.len(), 1);
        assert_eq!(plan.unplanned().count(), N - 1);
        assert_eq!(plan.cursor, 1);
        PLAN_VISITS.with(|v| assert_eq!(v.get(), 0));
        // Independently exercise disjoint spans up to the cap plus overlapping
        // aliases, proving amortized linear interval visits over full capture.
        let mut plan = RangePlan::new(1, &[], 56 * MIB);
        for n in 0..N {
            plan.physical(1, n as u64 * 8192, 4096, "access");
        }
        plan.physical(1, 0, N as u64 * 8192, "map");
        plan.physical(1, 0, N as u64 * 8192, "map");
        plan.finalize();
        let mut ranges = 0;
        while plan.next_range().is_some() {
            ranges += 1;
        }
        assert_eq!(ranges, 2 * N);
        PLAN_VISITS.with(|v| assert!(v.get() <= 2 * N));
        PLAN_LIMIT.with(|v| v.set(usize::MAX));
    }

    #[test]
    fn interval_subtraction_preserves_first_priority_across_aliases_and_gaps() {
        let mut plan = RangePlan::new(1, &[], 56 * MIB);
        let mut seed = 19u64;
        for n in 0..1024 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let id = (seed >> 32) as u32 % 3;
            let lo = seed % 256;
            let len = (seed >> 16) % 32 + 1;
            plan.physical(id, lo, len, ["map", "access", "target"][n % 3]);
        }
        plan.finalize();
        let mut expected = std::collections::BTreeMap::new();
        for &(id, lo, hi, priority) in &plan.ranges {
            for offset in lo..hi {
                expected.entry((id, offset)).or_insert(priority);
            }
        }
        let mut actual = std::collections::BTreeMap::new();
        while let Some((id, lo, hi, priority)) = plan.next_range() {
            assert!(lo < hi);
            for offset in lo..hi {
                assert!(
                    actual.insert((id, offset), priority).is_none(),
                    "overlapping capture"
                );
            }
        }
        assert_eq!(actual, expected);
    }

    #[test]
    fn restored_draw_uses_its_ib_execution_for_discovery_and_overlay() {
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        const ROOT: u64 = 0x4000;
        const CHILD: u64 = 0x8000;
        const FIRST_INDEX: u64 = 0xc000;
        const LATER_INDEX: u64 = 0x10000;
        let root = to_bytes(&[
            pkt3(opcode::NOP, 2, false),
            1,
            2,
            3,
            pkt3(opcode::INDIRECT_BUFFER, 2, false),
            CHILD as u32,
            0,
            6,
        ]);
        let indexed =
            |va: u64| to_bytes(&[pkt3(opcode::DRAW_INDEX_2, 4, false), 3, va as u32, 0, 3, 0]);
        let first = indexed(FIRST_INDEX);
        let later = indexed(LATER_INDEX);
        let later_root = to_bytes(&[
            pkt3(opcode::NOP, 2, false),
            4,
            5,
            6,
            pkt3(opcode::INDIRECT_BUFFER, 2, false),
            CHILD as u32,
            0,
            6,
        ]);
        let root_ib = Ib {
            va: ROOT,
            dwords: 8,
            kind: 0,
        };
        let child_ib = Ib {
            va: CHILD,
            dwords: 6,
            kind: 0,
        };
        let mut trace = Trace {
            serial: 7,
            packet_va: CHILD,
            ..Default::default()
        };
        trace.ib(root_ib, 0, Ok(&root), None);
        trace.ib(child_ib, 1, Ok(&first), Some(0));
        trace.serial = 8;
        trace.ib(root_ib, 0, Ok(&later_root), None);
        trace.ib(child_ib, 1, Ok(&later), Some(2));
        // The deferred result restores serial 7 after serial 8 has reloaded
        // exactly the same VAs, lengths, root index and nesting depths.
        trace.serial = 7;
        trace.packet_ib = Some(1);
        trace.packet_ib_count = 2;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        let mut pages = PageImages::default();
        for (id, va, bytes) in [
            (1, ROOT, later_root),
            (2, CHILD, later.clone()),
            (3, FIRST_INDEX, vec![0x17; 6]),
            (4, LATER_INDEX, vec![0x28; 6]),
        ] {
            maps.map(
                1,
                crate::Map {
                    va,
                    size: bytes.len() as u64,
                    backing: id,
                    backing_offset: 0,
                    attr: crate::GPU_READ,
                },
            )
            .unwrap();
            pages.insert(id, 0, bytes).unwrap();
        }
        let state = State {
            index_type: Some(0),
            ..Default::default()
        };
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 7,
            flip_token: 0,
            flags: 0,
            ibs: vec![root_ib],
        };
        let directory = directory();
        let mut diagnostics = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 8 * MIB,
            ..Default::default()
        };
        diagnostics.finish(
            trace,
            &submit,
            Some(&state),
            &maps,
            &pages,
            &Fault::packet(CHILD, "synthetic deferred draw fault"),
            "test",
        );
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        assert!(
            evidence.contains("priority=indices backing=3"),
            "{evidence}"
        );
        assert!(
            !evidence.contains("priority=indices backing=4"),
            "{evidence}"
        );
        let image =
            dump::Dump::decode(&std::fs::read(path.join("resources.opgpdump")).unwrap()).unwrap();
        let mut captured = PageImages::default();
        for record in image.records {
            if let Record::Page { id, offset, bytes } = record {
                captured.insert(id, offset, bytes).unwrap();
            }
        }
        let mut bytes = vec![0; first.len()];
        captured.read(2, 0, &mut bytes).unwrap();
        assert_eq!(
            bytes, first,
            "later IB execution overwrote the restored draw"
        );
        assert_eq!(std::fs::read(path.join("ib-00003.bin")).unwrap(), later);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn exhausted_snapshot_budget_names_each_skipped_physical_extent() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        for (va, backing, backing_offset, size) in [(0x4000, 17, 64, 4096), (0x8000, 18, 128, 8192)]
        {
            maps.map(
                1,
                crate::Map {
                    va,
                    backing,
                    backing_offset,
                    size,
                    attr: crate::GPU_READ,
                },
            )
            .unwrap();
        }
        let directory = directory();
        let mut diagnostics = FaultDump {
            initialized: true,
            directory: Some(directory.clone()),
            remaining: 64 * 1024,
            faults: 0,
            spare: None,
        };
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flags: 0,
            flip_token: 0,
            ibs: vec![],
        };
        diagnostics.finish(
            Trace::default(),
            &submit,
            None,
            &maps,
            &PageImages::default(),
            &Fault::packet(0, "test"),
            "test",
        );
        let path = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let evidence = std::fs::read_to_string(path.join("evidence.txt")).unwrap();
        assert!(evidence.contains("skipped_budget priority=map backing=17 offset=0x40 extent=4096"));
        assert!(evidence.contains("skipped_budget priority=map backing=18 offset=0x80 extent=8192"));
        assert!(evidence.contains("fault_boundary_snapshot_truncated=true"));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn armed_draw_observation_keeps_its_submit_reserved_storage() {
        let mut trace = Trace::default();
        let engine = crate::draw::DrawEngine::default();
        let pointers = (
            trace.storage.as_ptr(),
            trace.accesses.as_ptr(),
            trace.ibs.as_ptr(),
        );
        let capacities = (
            trace.storage.capacity(),
            trace.accesses.capacity(),
            trace.ibs.capacity(),
        );
        let bytes = [0xa5; 4096];
        for serial in 0..TRACE_RECORDS + 1 {
            trace.serial = serial as u64;
            trace.interval_state = Some(engine.fault_dump_snapshot());
            trace.access("read", 1, 0, bytes.len(), Some(&bytes), None);
            trace.access("import_unavailable", 1, 0, bytes.len(), None, None);
            trace.ib(
                Ib {
                    va: 0x4000,
                    dwords: 1024,
                    kind: 0,
                },
                0,
                Ok(&bytes),
                None,
            );
        }
        assert_eq!(
            pointers,
            (
                trace.storage.as_ptr(),
                trace.accesses.as_ptr(),
                trace.ibs.as_ptr()
            )
        );
        assert_eq!(
            capacities,
            (
                trace.storage.capacity(),
                trace.accesses.capacity(),
                trace.ibs.capacity()
            )
        );
        assert_eq!(trace.storage.len(), 2 * TRACE_BYTES);
        assert!(trace.dropped > 0);
        let mut diagnostics = FaultDump {
            initialized: true,
            directory: Some(directory()),
            remaining: 512 * MIB,
            ..Default::default()
        };
        diagnostics.recycle(trace);
        let trace = diagnostics.begin().unwrap().into_inner();
        assert_eq!(
            pointers,
            (
                trace.storage.as_ptr(),
                trace.accesses.as_ptr(),
                trace.ibs.as_ptr()
            )
        );
        assert!(trace.storage.is_empty() && trace.accesses.is_empty() && trace.ibs.is_empty());
        assert_eq!(trace.bytes, 0);
        assert_eq!(trace.serial, 0);
        assert_eq!(trace.dropped, 0);
    }

    #[test]
    fn trace_and_file_budgets_refuse_unbounded_evidence() {
        let mut trace = Trace::default();
        let bytes = vec![0xa5; TRACE_BYTES + 1024];
        for _ in 0..TRACE_RECORDS + 1 {
            trace.access("read", 0, 0, bytes.len(), Some(&bytes), None);
        }
        assert_eq!(trace.bytes, TRACE_BYTES);
        assert_eq!(trace.accesses.len(), TRACE_RECORDS);
        assert_eq!(trace.dropped, 1);
        let directory = directory();
        std::fs::create_dir(&directory).unwrap();
        let mut file = private_file(directory.join("bounded")).unwrap();
        let mut budget = Budget {
            remaining: 4,
            written: 0,
        };
        budget.write(&mut file, b"1234").unwrap();
        assert!(budget.write(&mut file, b"5").is_err());
        assert_eq!(
            std::fs::metadata(directory.join("bounded")).unwrap().len(),
            4
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}
