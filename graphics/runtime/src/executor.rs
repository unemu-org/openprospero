// SPDX-License-Identifier: BSD-2-Clause
//! Fallible, ordered PM4 execution using the shared PM4 decoder and shadow.
use crate::{
    clock::{self, Clock},
    memory::{Backing, Mappings},
    Fault,
};
use opgpu_pm4::{
    opcode,
    packet::{EndOfPipe, Engine, Jump, Op},
    Applied, Item, ShadowRegs, Walker,
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{fence, AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ib {
    pub va: u64,
    pub dwords: u32,
    pub kind: u32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submit {
    pub ctx: u32,
    pub queue: u32,
    pub submit_id: u64,
    pub flip_token: u64,
    pub flags: u32,
    pub ibs: Vec<Ib>,
}
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_depth: u8,
    /// Total dwords acquired across root and nested IB executions.
    pub max_dwords: u64,
    /// LABEL events per submit; completion or Error needs one additional slot.
    pub max_labels: u64,
    pub wait_polls: u32,
    /// Service rounds without producer progress a graphics WAIT_REG_MEM may
    /// spend on its context's compute queues before it is unsatisfiable. Only
    /// used when that context has a mapped compute queue (S35 batch 11).
    pub queue_wait_rounds: u32,
    /// Sleep between such rounds, so a guest thread can satisfy a queued wait.
    pub queue_wait_sleep_us: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_depth: 1,
            max_dwords: 1 << 22,
            max_labels: 1 << 22,
            wait_polls: 1024,
            // ASSUMED: about one second without any producer progress.
            queue_wait_rounds: 20_000,
            queue_wait_sleep_us: 50,
        }
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub packets: u64,
    pub state: u64,
    pub barriers: u64,
    pub labels: u64,
    pub dma_read_tags: u64,
    pub dma_memory: u64,
    pub dma_fill: u64,
    pub dma_zero: u64,
    pub executed_draws: u64,
    pub executed_dispatches: u64,
    pub skipped_draws: u64,
    pub skipped_dispatches: u64,
    pub nops: u64,
    pub faults: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Label {
        ctx: u32,
        va: u64,
        value: u64,
        width: u32,
        int_sel: u32,
    },
    SubmitComplete {
        ctx: u32,
        submit_id: u64,
    },
    FlipDone {
        ctx: u32,
        videoout: u32,
        buffer_index: u32,
        flip_arg: u64,
    },
    Error {
        ctx: u32,
        submit_id: u64,
        fault: Fault,
    },
}
/// One structured packet record. LABEL and ERROR carry the write/fault details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Log {
    pub ctx: u32,
    pub submit_id: u64,
    pub ib_index: usize,
    pub kind: u32,
    pub depth: u8,
    pub packet_va: u64,
    pub opcode: Option<u8>,
    pub action: &'static str,
    pub selectors: Option<(u8, u8)>,
}
/// Completion delivery is synchronous and follows backing publication and a release
/// fence. A future transport sink must reserve capacity before executing work.
pub trait Sink {
    fn event(&mut self, event: Event);
    fn log(&mut self, record: Log);
    /// Opt-in diagnostics only: never retry or replace malformed command bytes.
    fn observe_ib_faults(&self) -> bool {
        false
    }
    fn ib_fault(&mut self, _fault: IbFault) {}
    fn label_write(&mut self, _write: LabelWrite) {}
    /// A packet executed, but one named part of it is not modelled. Not a
    /// refusal or a skip: everything else the packet does was performed.
    fn gap(&mut self, _gap: Gap) {}
    /// Opt-in diagnostics (with `observe_ib_faults`): the bytes of a compute
    /// ring acquisition or of an indirect buffer the ring called, exactly as
    /// the executor consumed them. Never used for execution.
    fn ring_ib(&mut self, _ib: RingIb<'_>) {}
    /// Emitted only by the discovery specialization, at the ordered skip. The
    /// site borrows the actual ordered state; a recorder builds (or counts) its
    /// signature before the next packet changes that state or memory.
    fn discovery_skip<B: Backing>(&mut self, _site: SkipSite<'_>, _backing: &B) {}
}

/// One discovery skip: the packet, its engine and the live state at the skip.
#[derive(Clone, Copy)]
pub struct SkipSite<'a> {
    pub maps: &'a Mappings,
    pub ctx: u32,
    pub state: &'a State,
    pub item: &'a Item<'a>,
    pub engine: u32,
    pub reason: &'a str,
}

/// A packet part the executor does not model, named for the inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    pub ctx: u32,
    /// Compute queue id; 0 for graphics.
    pub queue: u32,
    pub packet_va: u64,
    pub name: &'static str,
    pub reason: &'static str,
    /// The packet's own selectors (for RELEASE_MEM: DATA_SEL, INT_SEL).
    pub selectors: (u8, u8),
}

/// The compute-ring RELEASE_MEM interrupt gap (SPEC "Fences").
pub const RING_INTERRUPT_GAP: &str = "compute_release_mem_interrupt";
const RING_INTERRUPT_REASON: &str =
    "label written; interrupt not delivered: a v1 LABEL has no compute-pipe event identity";

/// Bytes a compute ring executed: an acquired ring snapshot (depth 0, `va`
/// unwrapped past the ring end when it crosses the seam) or a called IB.
/// Borrows the execution snapshot so the observer can select and reserve its
/// bounded capture before copying any bytes.
#[derive(Debug, Clone, Copy)]
pub struct RingIb<'a> {
    pub ctx: u32,
    pub queue: u32,
    pub depth: u8,
    pub va: u64,
    pub bytes: &'a [u8],
}

/// Opt-in write provenance, including physical aliases. Never used for execution.
#[derive(Debug)]
pub struct LabelWrite {
    pub ctx: u32,
    pub submit_id: u64,
    pub packet_va: u64,
    pub va: u64,
    pub value: u64,
    pub width: u32,
    pub segments: Vec<(u32, u64, usize)>,
}

/// Exact bytes the walker consumed, and a second read at the fault boundary.
/// Unlike a dependency capture, this includes the faulting nested IB and its
/// actual descriptor size. The second read is evidence, never execution input.
#[derive(Debug)]
pub struct IbFault {
    pub ctx: u32,
    pub submit_id: u64,
    pub root_index: usize,
    pub depth: u8,
    pub ib: Ib,
    pub packet_offset: u64,
    pub consumed: Vec<u8>,
    pub reread: Result<Vec<u8>, Fault>,
    pub segments: Vec<(u32, u64, usize)>,
}

/// Register and packet state shared by draw and synchronization execution.
#[derive(Debug, Default, Clone)]
pub struct State {
    pub regs: ShadowRegs,
    pub context_control: Option<(u32, u32)>,
    pub index_type: Option<u32>,
    pub index_base: Option<u64>,
    pub index_buffer_size: Option<u32>,
    pub instances: Option<u32>,
    pub bases: BTreeMap<u32, u64>,
    pub ce: ConstantEngine,
    pub predication: Option<bool>,
    pub pipeline_stats_enabled: Option<bool>,
}

/// Liverpool exposes 48 KiB of CE RAM. Generic PC CIK's 32 KiB limit does
/// not describe this device. See docs/research/t5-ce-packets.md for provenance.
pub const CE_RAM_BYTES: usize = 48 * 1024;

/// Unwritten RAM has no defined value, so it cannot be dumped as invented zeroes.
#[derive(Debug, Clone)]
pub struct ConstantEngine {
    ram: Arc<Vec<u8>>,
    valid: Arc<Vec<bool>>,
    pub credits: u64,
    pub compare_count: u64,
    pub de_count: u64,
}
impl Default for ConstantEngine {
    fn default() -> Self {
        Self {
            ram: Arc::new(vec![0; CE_RAM_BYTES]),
            valid: Arc::new(vec![false; CE_RAM_BYTES / 4]),
            credits: 0,
            compare_count: 0,
            de_count: 0,
        }
    }
}
impl ConstantEngine {
    fn range(at: u64, offset: u32, dwords: u32) -> Result<std::ops::Range<usize>, Fault> {
        let end = u64::from(offset) + u64::from(dwords) * 4;
        if offset & 3 != 0 || dwords == 0 || dwords > 0x7fff || end > CE_RAM_BYTES as u64 {
            return Err(Fault::packet(at, "invalid CE RAM offset/count"));
        }
        Ok(offset as usize..end as usize)
    }
}

/// Connection-wide MAP authority, shared by future lanes. Mappings locks table
/// metadata internally; immutable table owners survive lookup without a lock.
#[derive(Default)]
pub struct Device {
    pub mappings: Mappings,
}

/// CP images, draw execution and rollback belong to one execution lane. S4a
/// retains one lane on the existing worker and drains it at every SUBMIT boundary.
/// A future lane may share Device MAPs and Vulkan Device caches, never this state.
///
/// S4b prerequisites (review findings 4 and 5): join physical root-range producers
/// BEFORE CommandBacking::new snapshots command roots, and register admitted roots
/// against other lanes' publications. Before WAIT_REG_MEM polling, drain our own
/// output and wait for all older ingress requests, including a producer delayed
/// by compilation or a fence. A bounded poll alone cannot synchronize lanes.
/// No cross-lane wait may hold unpublished output or a device/cache lock.
#[derive(Default)]
pub struct Lane {
    states: BTreeMap<u32, State>,
    /// None is synchronization-only mode; Some enables faithful draw admission.
    pub draws: Option<crate::draw::DrawEngine>,
    checkpoints: VecDeque<DrawCheckpoint>,
    /// Compute rings run on this lane, serially with its graphics submits.
    pub queues: crate::compute_queue::Queues,
}

#[derive(Default)]
pub struct Runtime {
    pub device: Device,
    pub lane: Lane,
    pub(crate) display: crate::display::Display,
    last_ns: Option<u128>,
    pub limits: Limits,
    pub last_summary: Summary,
    pub(crate) fault_dump: crate::fault_dump::FaultDump,
    // Live transport yields memory waits; replay keeps its synchronous API.
    pub(crate) defer_waits: bool,
    pending: BTreeMap<u32, GraphicsResume>,
    pub inventory: Option<crate::inventory::Inventory>,
}

struct GraphicsResume {
    submit: Submit,
    roots: Vec<RootCommands>,
    stacks: Vec<Vec<Frame>>,
    done: Vec<bool>,
    sum: Summary,
    budget: u64,
    trace: Option<std::cell::RefCell<crate::fault_dump::Trace>>,
}

impl Runtime {
    pub(crate) fn submit_pending(&self, ctx: u32) -> bool {
        self.pending.contains_key(&ctx)
    }

    fn resumes(&self, submit: &Submit) -> bool {
        self.pending
            .get(&submit.ctx)
            .is_some_and(|p| p.submit == *submit)
    }

    pub fn create(&mut self, ctx: u32) -> Result<(), Fault> {
        self.device.mappings.create(ctx)?;
        self.lane.states.insert(
            ctx,
            State {
                // READ (amdgpu CI) / ASSUMED (PS4), plus the MEASURED PS4
                // PA_CL_NANINF_CNTL override: owner decision 2026-10-26.
                // Apply only when PM4 executes CLEAR_STATE, not at context creation.
                regs: ShadowRegs::with_ps4_clear_state(),
                ..State::default()
            },
        );
        Ok(())
    }
    pub fn destroy(&mut self, ctx: u32) -> Result<(), Fault> {
        self.device.mappings.destroy(ctx)?;
        if let Some(engine) = &mut self.lane.draws {
            engine.forget_context(ctx);
        }
        self.lane.states.remove(&ctx);
        self.pending.remove(&ctx);
        self.lane.queues.destroy(ctx);
        self.display.destroy(ctx);
        Ok(())
    }
    /// QUEUE_MAP: record a compute ring. Nothing is read until a service point.
    pub fn queue_map(
        &mut self,
        ctx: u32,
        map: crate::compute_queue::QueueMap,
    ) -> Result<(), Fault> {
        if !self.lane.states.contains_key(&ctx) {
            return Err(Fault::NoContext(ctx));
        }
        self.lane.queues.map(ctx, map)
    }
    /// QUEUE_UNMAP: stop watching the ring and abandon its unexecuted work.
    pub fn queue_unmap(&mut self, ctx: u32, queue: u32) -> Result<(), Fault> {
        if !self.lane.states.contains_key(&ctx) {
            return Err(Fault::NoContext(ctx));
        }
        self.lane.queues.unmap(ctx, queue)
    }
    pub fn queue_status(&self, ctx: u32, queue: u32) -> Option<crate::compute_queue::QueueStatus> {
        self.lane.queues.status(ctx, queue)
    }
    /// Announce the write pointer acquired before this kick's MAP snapshot.
    pub fn queue_doorbell(&mut self, ctx: u32, queue: u32, wptr: u32) -> Result<(), Fault> {
        if !self.lane.states.contains_key(&ctx) {
            return Err(Fault::NoContext(ctx));
        }
        self.lane.queues.doorbell(ctx, queue, wptr)
    }
    /// Install a caller-supplied CP image; never synthesize firmware defaults.
    pub fn install_clear_state(&mut self, ctx: u32, image: &[(u32, u32)]) -> Result<(), Fault> {
        self.lane
            .states
            .get_mut(&ctx)
            .ok_or(Fault::NoContext(ctx))?
            .regs
            .set_clear_state(image)
            .map_err(|e| Fault::BadMessage(e.to_string()))
    }
    pub fn state(&self, ctx: u32) -> Option<&State> {
        self.lane.states.get(&ctx)
    }

    pub(crate) fn inventory_seed(&mut self, ctx: u32, state: State) {
        self.lane.states.insert(ctx, state);
    }

    /// Synchronous borrowing serializes submits, mapping mutations and revocation.
    /// No successful completion is emitted on any decode/execution/memory fault.
    pub fn submit(
        &mut self,
        submit: &Submit,
        backing: &mut impl Backing,
        clock: &mut impl Clock,
        sink: &mut impl Sink,
    ) -> Result<Summary, Fault> {
        backing.submit_ingress()?;
        // Disabled mode does no diagnostic reads, allocations, formatting or clocks.
        if self.inventory.is_some() {
            return self.submit_inventory(submit, backing, clock, sink);
        }
        self.submit_inner(submit, backing, clock, sink)
    }

    #[cold]
    fn submit_inventory(
        &mut self,
        submit: &Submit,
        backing: &mut impl Backing,
        clock: &mut impl Clock,
        sink: &mut impl Sink,
    ) -> Result<Summary, Fault> {
        // Admission: own every root command stream once, before the census.
        // The census and the walker consume these bytes, so a guest rewrite
        // during the scan cannot give them different streams (S35 ln18: the
        // walker read a shorter, later frame with the admitted length). A
        // resumed or refused submit acquires nothing new. Without the census
        // submit_execute acquires at the same point, with no scan before it.
        let admitted = (!self.pending.contains_key(&submit.ctx)
            && self.lane.states.contains_key(&submit.ctx)
            && submit_envelope(submit).is_ok())
        .then(|| acquire_roots(&self.device.mappings, backing, submit, self.limits));
        let mut inventory = self.inventory.take().expect("inventory enabled");
        // A resumed (previously yielded) submit was scanned when it arrived.
        if !self.resumes(submit) {
            let roots: Vec<Option<&[u8]>> = admitted.as_ref().map_or_else(Vec::new, |roots| {
                roots
                    .iter()
                    .map(|r| match &r.bytes {
                        Some(Ok(bytes)) => Some(bytes.as_slice()),
                        _ => None,
                    })
                    .collect()
            });
            inventory.scan_admitted(self, backing, submit, admitted.as_ref().map(|_| &roots[..]));
        }
        let discovery = inventory.discovery_enabled();
        let mut observed = crate::inventory::Observed {
            inventory: &mut inventory,
            sink,
        };
        let result = if discovery {
            self.submit_execute::<true>(submit, admitted, backing, clock, &mut observed)
        } else {
            self.submit_execute::<false>(submit, admitted, backing, clock, &mut observed)
        };
        // A yielded submit completes later; its summary accumulates until then.
        if !(result.is_ok() && self.resumes(submit)) {
            inventory.execution(&self.last_summary, result.is_ok());
        }
        inventory.periodic();
        self.inventory = Some(inventory);
        result
    }

    #[inline]
    fn submit_inner(
        &mut self,
        submit: &Submit,
        backing: &mut impl Backing,
        clock: &mut impl Clock,
        sink: &mut impl Sink,
    ) -> Result<Summary, Fault> {
        self.submit_execute::<false>(submit, None, backing, clock, sink)
    }

    fn submit_execute<const DISCOVERY: bool>(
        &mut self,
        submit: &Submit,
        admitted: Option<Vec<RootCommands>>,
        backing: &mut impl Backing,
        clock: &mut impl Clock,
        sink: &mut impl Sink,
    ) -> Result<Summary, Fault> {
        let mut saved = self.pending.remove(&submit.ctx);
        if saved.as_ref().is_some_and(|p| p.submit != *submit) {
            self.pending.insert(submit.ctx, saved.take().unwrap());
            return Err(Fault::BadMessage(
                "context has a blocked graphics submit".into(),
            ));
        }
        let resuming = saved.is_some();
        self.lane.checkpoints.clear();
        let trace = if let Some(p) = saved.as_mut() {
            p.trace.take()
        } else {
            self.fault_dump.begin()
        };
        if let Some(trace) = trace.as_ref().filter(|_| !resuming) {
            trace.borrow_mut().initial = self.lane.states.get(&submit.ctx).cloned();
        }
        self.display.failed_or_started(submit.ctx);
        // Each resumed segment starts with fresh preparation caches: compute
        // producers may have changed graphics resources while this lane yielded.
        if let Some(draws) = &mut self.lane.draws {
            draws.begin_submit();
        }
        let mut sum = saved.as_ref().map_or_else(Summary::default, |p| p.sum);
        let mut continuation = None;
        let result = (|| {
            let state = self
                .lane
                .states
                .get_mut(&submit.ctx)
                .ok_or(Fault::NoContext(submit.ctx))?;
            submit_envelope(submit)?;
            // Acquire the submitted command streams before the first observable
            // EOP/WRITE_DATA can release their producer's command-ring storage.
            // With the census they were acquired before its scan (`admitted`).
            // Shader/resource memory and nested IBs are still read at their
            // ordered use point.
            // S4b: the cross-lane producer join must precede this acquisition,
            // not merely Run::flush_command_dependency below (finding 4).
            let mut commands = if let Some(p) = saved.as_mut() {
                CommandBacking {
                    inner: backing,
                    roots: std::mem::take(&mut p.roots),
                    trace: None,
                }
            } else {
                let roots = admitted.unwrap_or_else(|| {
                    acquire_roots(&self.device.mappings, backing, submit, self.limits)
                });
                CommandBacking {
                    inner: backing,
                    roots,
                    trace: None,
                }
            };
            commands.trace = trace.as_ref();
            let mut run = Run::<_, _, _, DISCOVERY> {
                maps: &self.device.mappings,
                state,
                backing: &mut commands,
                clock,
                sink,
                submit,
                sum: &mut sum,
                limits: self.limits,
                budget: saved.as_ref().map_or(0, |p| p.budget),
                last_ns: &mut self.last_ns,
                draw_base: self.lane.draws.as_ref().map_or(0, |d| d.executed),
                refusal_base: self
                    .lane
                    .draws
                    .as_ref()
                    .map_or(0, |d| d.refusals.values().sum::<u64>()),
                checkpoints: &mut self.lane.checkpoints,
                reported_shader_fault: None,
                trace: trace.as_ref(),
                other_skipped_draws: 0,
                draws: &mut self.lane.draws,
                ring: None,
                queues: Some(&mut self.lane.queues),
                yielded: false,
                defer_wait: self.defer_waits,
                memory_blocked: false,
            };
            // Compute work announced before this submit may run first: a legal
            // interleaving of independent queues. Queue faults stay per queue.
            run.service_queues();
            // Each engine keeps FIFO order. Normally retain descriptor order;
            // at a counter wait, advance the other engine until it can unblock us.
            // Never execute past an unsatisfied wait, or silently complete a stall.
            let mut stacks = saved.as_mut().map_or_else(
                || (0..submit.ibs.len()).map(|_| Vec::new()).collect(),
                |p| std::mem::take(&mut p.stacks),
            );
            let mut done = saved.as_mut().map_or_else(
                || vec![false; submit.ibs.len()],
                |p| std::mem::take(&mut p.done),
            );
            let mut blocked = 0u8;
            while done.iter().any(|&v| !v) {
                let heads = [0, 1].map(|kind| {
                    submit
                        .ibs
                        .iter()
                        .enumerate()
                        .position(|(i, ib)| !done[i] && ib.kind == kind)
                });
                let runnable = heads
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|&i| blocked & (1 << submit.ibs[i].kind) == 0)
                    .min();
                if runnable.is_none() && run.memory_blocked {
                    run.flush_draws("blocked_wait")?;
                    let budget = run.budget;
                    drop(run);
                    continuation = Some((commands.roots, stacks, done, budget));
                    return Ok(());
                }
                let index = runnable
                    .or_else(|| heads.iter().flatten().copied().min())
                    .unwrap();
                let ib = submit.ibs[index];
                if stacks[index].is_empty() {
                    // Retain snapshots until ordered draw publication finishes.
                    run.flush_command_dependency(ib)?;
                    let bytes = run.backing.roots[index].bytes.take().unwrap();
                    if let Some(trace) = run.trace {
                        trace.borrow_mut().root_index = index;
                    }
                    stacks[index].push(run.load(ib, 0, Some(bytes), None)?);
                }
                let before = run.sum.packets;
                match run.ib(index, &mut stacks[index], runnable.is_some()) {
                    Ok(true) => {
                        done[index] = true;
                        blocked = 0;
                    }
                    Ok(false) => {
                        if run.sum.packets != before {
                            blocked = 0;
                        }
                        blocked |= 1 << ib.kind;
                    }
                    Err(fault) => {
                        run.flush_draws("submit_completion")?;
                        return Err(fault);
                    }
                }
            }
            run.flush_draws("submit_completion")?;
            // Run compute work this submit unblocked or that arrived meanwhile.
            run.service_queues();
            Ok(())
        })();
        self.lane.checkpoints = VecDeque::new();
        if let Some((roots, stacks, done, budget)) = continuation {
            if let Some(draws) = &mut self.lane.draws {
                draws.end_submit();
            }
            self.pending.insert(
                submit.ctx,
                GraphicsResume {
                    submit: submit.clone(),
                    roots,
                    stacks,
                    done,
                    budget,
                    sum,
                    trace,
                },
            );
            self.last_summary = sum;
            return Ok(sum); // No completion or ERROR: the original request still owns its head.
        }
        match result {
            Ok(()) => {
                if let Some(trace) = trace {
                    self.fault_dump.recycle(trace.into_inner());
                }
                if let Some(engine) = &mut self.lane.draws {
                    engine.end_submit();
                }
                self.last_summary = sum;
                fence(Ordering::Release);
                sink.event(Event::SubmitComplete {
                    ctx: submit.ctx,
                    submit_id: submit.submit_id,
                });
                self.display.completed(submit.ctx, submit.submit_id);
                Ok(sum)
            }
            Err(fault) => {
                if let Some(engine) = self.lane.draws.as_mut() {
                    // ERROR is also a CPU-visible boundary. Preserve the
                    // completed prefix, just as immediate per-draw publication
                    // did; the faulting draw never committed its scratch image.
                    if let Err(publication) = engine.flush(&self.device.mappings, backing) {
                        eprintln!("opgpu: completed draw publication before submit error failed: {publication}");
                    }
                    engine.discard_pending();
                    engine.end_submit();
                }
                if let Some(trace) = trace {
                    let interval = self
                        .lane
                        .draws
                        .as_ref()
                        .map(|d| d.fault_dump_state())
                        .unwrap_or_default();
                    self.fault_dump.finish(
                        trace.into_inner(),
                        submit,
                        self.lane.states.get(&submit.ctx),
                        &self.device.mappings,
                        backing,
                        &fault,
                        &interval,
                    );
                }
                sum.faults += 1;
                self.last_summary = sum;
                sink.event(Event::Error {
                    ctx: submit.ctx,
                    submit_id: submit.submit_id,
                    fault: fault.clone(),
                });
                Err(fault)
            }
        }
    }
}

/// Execute one queue's ring from its read pointer (S35 batch 11). Acquires an
/// immutable snapshot up to the doorbell, runs it on a ring-mode Run with the
/// queue's own registers, and publishes the read pointer after the retired
/// packets. Blocked waits keep their frames for the next service point.
#[allow(clippy::too_many_arguments)]
fn service_queue<B: Backing, C: Clock, S: Sink, const DISCOVERY: bool>(
    maps: &Mappings,
    queue: &mut crate::compute_queue::Queue,
    ctx: u32,
    backing: &mut B,
    clock: &mut C,
    sink: &mut S,
    draws: &mut Option<crate::draw::DrawEngine>,
    last_ns: &mut Option<u128>,
    limits: Limits,
    response_sum: &mut Summary,
) -> bool {
    use crate::compute_queue::{acquire_to, publish_rptr, MAX_ACQUISITIONS};
    if queue.fault.is_some() {
        return false;
    }
    let submit = Submit {
        ctx,
        queue: queue.map.queue,
        submit_id: 0,
        flip_token: 0,
        flags: 0,
        ibs: Vec::new(),
    };
    let mask = queue.map.ring_dwords() - 1;
    let mut progress = false;
    for _ in 0..MAX_ACQUISITIONS {
        if queue.pending.is_none() {
            match acquire_to(maps, backing, ctx, &queue.map, queue.rptr, queue.wptr) {
                Ok(None) => break,
                Ok(Some(a)) => {
                    queue.acquisitions += 1;
                    let dwords = (a.bytes.len() / 4) as u32;
                    if sink.observe_ib_faults() {
                        sink.ring_ib(RingIb {
                            ctx,
                            queue: queue.map.queue,
                            depth: 0,
                            va: queue.map.ring_address(u64::from(a.start)),
                            bytes: &a.bytes,
                        });
                    }
                    queue.pending = Some(RingResume {
                        start: a.start,
                        end: a.end,
                        frames: vec![Frame {
                            trace_ib: None,
                            bytes: a.bytes,
                            // Unwrapped VA: packets past the seam keep increasing
                            // addresses; faults are folded back into the ring.
                            ib: Ib {
                                va: queue.map.ring_address(u64::from(a.start)),
                                dwords,
                                kind: 0,
                            },
                            depth: 0,
                            resume: 0,
                        }],
                    });
                }
                Err(fault) => {
                    fail_queue(queue, ctx, fault);
                    break;
                }
            }
        }
        let pending = queue.pending.as_mut().expect("acquired ring");
        let labels_before = response_sum.labels;
        let mut sum = Summary {
            labels: labels_before,
            ..Summary::default()
        };
        let mut checkpoints = VecDeque::new();
        let (draw_base, refusal_base) = draws
            .as_ref()
            .map_or((0, 0), |d| (d.executed, d.refusals.values().sum::<u64>()));
        let result = Run::<_, _, _, DISCOVERY> {
            maps,
            state: &mut queue.state,
            backing: &mut *backing,
            clock: &mut *clock,
            sink: &mut *sink,
            submit: &submit,
            sum: &mut sum,
            limits,
            budget: 0,
            last_ns: &mut *last_ns,
            draws: &mut *draws,
            draw_base,
            refusal_base,
            other_skipped_draws: 0,
            checkpoints: &mut checkpoints,
            reported_shader_fault: None,
            trace: None,
            ring: Some(queue.map.queue),
            queues: None,
            yielded: false,
            defer_wait: false,
            memory_blocked: false,
        }
        .ib(0, &mut pending.frames, false);
        queue.packets += sum.packets;
        queue.dispatches += sum.executed_dispatches;
        queue.labels += sum.labels - labels_before;
        response_sum.labels = sum.labels;
        progress |= sum.packets != 0;
        // frames[0] is the ring until it finishes; its resume is the retired
        // position (precise: the yielded or faulting packet is not retired).
        let retired = match pending.frames.first() {
            Some(ring) => pending.start.wrapping_add(ring.resume as u32) & mask,
            None => pending.end,
        };
        let done = matches!(result, Ok(true));
        if done {
            queue.pending = None;
        }
        progress |= retired != queue.rptr;
        queue.rptr = retired;
        if queue.published != Some(retired) {
            if let Err(fault) = publish_rptr(maps, backing, ctx, &queue.map, retired) {
                fail_queue(queue, ctx, fault);
                break;
            }
            queue.published = Some(retired);
        }
        match result {
            Ok(true) => continue,
            Ok(false) => break,
            Err(fault) => {
                fail_queue(queue, ctx, fault);
                break;
            }
        }
    }
    progress
}

/// A queue fault stops that queue (on hardware: a hung HQD). Its later fences
/// stay unpublished; graphics waits on them become UnsatisfiedWait faults.
fn fail_queue(queue: &mut crate::compute_queue::Queue, ctx: u32, fault: Fault) {
    let bytes = u64::from(queue.map.ring_dwords()) * 4;
    let fault = match fault {
        Fault::BadPacket { va, reason }
            if va >= queue.map.ring_va + bytes && va < queue.map.ring_va + 2 * bytes =>
        {
            Fault::BadPacket {
                va: va - bytes,
                reason,
            }
        }
        other => other,
    };
    eprintln!(
        "opgpu: compute queue fault ctx={ctx} queue={} pipe={} slot={} rptr={:#x}: {fault}; queue stopped, no later fence of it is published",
        queue.map.queue, queue.map.pipe, queue.map.slot, queue.rptr
    );
    queue.pending = None;
    queue.fault = Some(fault);
}

fn item_dwords(item: &Item<'_>) -> usize {
    match item {
        Item::Type3 { header, .. } | Item::Type0 { header, .. } => 1 + header.body_len(),
        _ => 1,
    }
}

pub(crate) fn validate_ib(ib: Ib) -> Result<(), Fault> {
    if ib.kind > 1 || ib.dwords == 0 || ib.dwords > 0xf_ffff || ib.va & 3 != 0 {
        return Err(Fault::BadMessage("IB kind/size/alignment".into()));
    }
    Ok(())
}

fn jump_fault(at: u64, j: Jump, reason: &str) -> Fault {
    Fault::packet(
        at,
        format!(
            "unsupported IB {reason}: base_lo={:#010x} base_hi={:#010x} control={:#010x}",
            j.base_lo, j.base_hi, j.control
        ),
    )
}

fn validate_jump(at: u64, j: Jump) -> Result<(), Fault> {
    // GFX7 DE/CE and MEC share VMID[27:24]: Linux v6.12
    // gfx_v7_0_ring_emit_ib_gfx/compute (the latter also emits VALID):
    // https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/amd/amdgpu/gfx_v7_0.c
    // TCL2_VOLATILE[22], VALID[23], CACHE_POLICY[29:28] (0 LRU, 1 Stream,
    // 2 Bypass) are documented in the same version's cikd.h:
    // https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/amd/amdgpu/cikd.h
    // VMID never selects a runtime context: all fetches use submit.ctx's MAP
    // table. Cache/valid hints have no effect on our acquired byte snapshots.
    // CHAIN[20] is implemented by the frame stack (refused at the ring root);
    // PRE_ENA[21] and the base word's SWAP remain explicit refusals.
    const SIZE: u32 = 0x000f_ffff;
    const CHAIN: u32 = 1 << 20;
    const TCL2_VOLATILE: u32 = 1 << 22;
    const VALID: u32 = 1 << 23;
    const VMID: u32 = 0xf << 24;
    const CACHE_POLICY: u32 = 3 << 28;
    const SUPPORTED: u32 = SIZE | CHAIN | TCL2_VOLATILE | VALID | VMID | CACHE_POLICY;
    let reason = if j.swap() != 0 {
        Some("SWAP")
    } else if j.pre_ena() {
        Some("PRE_ENA")
    } else if j.control & !SUPPORTED != 0 {
        Some("reserved control bits")
    } else if j.control & CACHE_POLICY == CACHE_POLICY {
        Some("reserved CACHE_POLICY=3")
    } else if j.base_hi & !0xff != 0 {
        Some("address bits above 39")
    } else {
        None
    };
    if let Some(reason) = reason {
        return Err(jump_fault(at, j, reason));
    }
    Ok(())
}

pub(crate) struct Frame {
    trace_ib: Option<usize>,
    bytes: Vec<u8>,
    ib: Ib,
    depth: u8,
    resume: usize,
}

/// A compute ring's acquired snapshot and its resumable frames. frames\[0\] is
/// the ring; nested indirect buffers sit above it while they run.
pub(crate) struct RingResume {
    start: u32,
    end: u32,
    frames: Vec<Frame>,
}

impl RingResume {
    /// The packet the stopped ring resumes at, for an unsatisfied-wait report:
    /// the WAIT_REG_MEM's address, reference, mask and function. A ring VA past
    /// the seam is folded back into the ring.
    pub(crate) fn blocked_at(&self, map: &crate::compute_queue::QueueMap) -> String {
        let Some(top) = self.frames.last() else {
            return "blocked".into();
        };
        let mut at = top.ib.va + top.resume as u64 * 4;
        let bytes = u64::from(map.ring_dwords()) * 4;
        if top.depth == 0 && at >= map.ring_va + bytes {
            at -= bytes;
        }
        let depth = top.depth;
        match Walker::at(&top.bytes, top.ib.va, top.resume).next() {
            Some(Item::Type3 {
                op: Op::WaitRegMem(w),
                ..
            }) => format!(
                "blocked at a wait: packet_va={at:#x} depth={depth} address={:#x} reference={:#x} mask={:#x} function={:?}",
                w.addr(),
                w.reference,
                w.mask,
                w.function()
            ),
            _ => format!("blocked at packet_va={at:#x} depth={depth} (not a WAIT_REG_MEM)"),
        }
    }
}

pub(crate) struct RootCommands {
    segments: Vec<(u32, u64, usize)>,
    bytes: Option<Result<Vec<u8>, Fault>>,
}

/// Envelope checks that need no memory: run before root acquisition, so a
/// refused SUBMIT reads nothing.
fn submit_envelope(submit: &Submit) -> Result<(), Fault> {
    if submit.queue != 0
        || submit.flags != 0
        || (submit.ibs.is_empty() && submit.flip_token != 0)
        || submit.ibs.len() > 128
    {
        return Err(Fault::BadMessage("SUBMIT queue/flags/count".into()));
    }
    for ib in &submit.ibs {
        validate_ib(*ib)?;
    }
    Ok(())
}

/// Copy every root IB of one submit within the submit's dword budget. Each
/// root is read exactly once; a later root's read fault is kept and reported
/// at its execution position, so completed prefix labels keep their ordinary
/// semantics. The budget bounds the copy (limits.max_dwords, 16 MiB), so no
/// root is ever executed from live memory and no fingerprint fallback exists.
fn acquire_roots<B: Backing>(
    maps: &Mappings,
    inner: &B,
    submit: &Submit,
    limits: Limits,
) -> Vec<RootCommands> {
    let mut budget = 0u64;
    submit
        .ibs
        .iter()
        .map(|ib| {
            budget = budget.saturating_add(u64::from(ib.dwords));
            let mut segments = Vec::new();
            let bytes = if budget > limits.max_dwords {
                Err(Fault::packet(
                    ib.va,
                    "IB dword budget exhausted (root acquisition)",
                ))
            } else {
                (|| {
                    let mut bytes = vec![0; ib.dwords as usize * 4];
                    segments = maps.read_segments(submit.ctx, ib.va, bytes.len())?;
                    maps.read(inner, submit.ctx, ib.va, &mut bytes)?;
                    Ok(bytes)
                })()
            };
            RootCommands {
                segments,
                bytes: Some(bytes),
            }
        })
        .collect()
}

/// Own root command bytes for one submit, while preserving ordered GPU writes
/// to future commands, including physical aliases and cross-fragment writes.
/// CPU recycling after a published label cannot change the admitted stream.
/// This wrapper also sees DrawEngine writeback; resource reads remain live.
struct CommandBacking<'a, B> {
    inner: &'a mut B,
    roots: Vec<RootCommands>,
    trace: Option<&'a std::cell::RefCell<crate::fault_dump::Trace>>,
}
impl<'a, B: Backing> CommandBacking<'a, B> {
    #[cfg(test)]
    fn new(maps: &Mappings, inner: &'a mut B, submit: &Submit, limits: Limits) -> Self {
        let roots = acquire_roots(maps, inner, submit, limits);
        Self {
            inner,
            roots,
            trace: None,
        }
    }
}
impl<B> CommandBacking<'_, B> {
    fn patch_roots(&mut self, id: u32, offset: u64, data: &[u8]) {
        let end = offset + data.len() as u64;
        for root in &mut self.roots {
            let Some(Ok(bytes)) = root.bytes.as_mut() else {
                continue;
            };
            let mut at = 0;
            for &(backing, off, n) in &root.segments {
                if backing == id {
                    let lo = off.max(offset);
                    let hi = (off + n as u64).min(end);
                    if lo < hi {
                        let dst = at + (lo - off) as usize;
                        let src = (lo - offset) as usize;
                        let count = (hi - lo) as usize;
                        bytes[dst..dst + count].copy_from_slice(&data[src..src + count]);
                    }
                }
                at += n;
            }
        }
    }
}
impl<B: Backing> Backing for CommandBacking<'_, B> {
    fn cpu_memory_wait(&self) {
        self.inner.cpu_memory_wait();
    }

    fn begin_gpu_write(
        &self,
        spans: &[(u32, u64, usize)],
    ) -> Option<opgpu_vhost::write_tracking::GpuWriteGuard> {
        self.inner.begin_gpu_write(spans)
    }

    fn gpu_publication(&self) -> bool {
        self.inner.gpu_publication()
    }

    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        self.inner.shared_regions()
    }
    fn shared_region(
        &self,
        id: u32,
        offset: u64,
        len: usize,
    ) -> Option<opgpu_vulkan::SharedRegion> {
        let region = self.inner.shared_region(id, offset, len);
        if let Some(trace) = self.trace {
            trace.borrow_mut().access(
                if region.is_some() {
                    "import"
                } else {
                    "import_unavailable"
                },
                id,
                offset,
                len,
                None,
                None,
            );
        }
        region
    }
    fn shared_write_region(
        &self,
        id: u32,
        offset: u64,
        len: usize,
    ) -> Result<opgpu_vulkan::SharedRegion, &'static str> {
        let end = offset
            .checked_add(len as u64)
            .ok_or("backing_range_overflow")?;
        // GPU stores do not call patch_roots(). Future admitted IB bytes must
        // still be patched by ordered guest stores, so publish these ranges via
        // the existing CPU write path. Shader/resource reads remain live.
        if self.roots.iter().any(|root| {
            root.bytes.is_some()
                && root
                    .segments
                    .iter()
                    .any(|&(backing, off, n)| backing == id && offset < off + n as u64 && off < end)
        }) {
            return Err("admitted_root_overlap");
        }
        self.inner.shared_write_region(id, offset, len)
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

    fn generation(&self, id: u32, offset: u64, len: usize) -> Result<Option<u64>, String> {
        self.inner.generation(id, offset, len)
    }
    fn read_changed(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<bool, String> {
        let result = self.inner.read_changed(id, offset, out);
        if let Some(trace) = self.trace {
            trace.borrow_mut().access(
                "read_changed",
                id,
                offset,
                out.len(),
                result.as_ref().ok().map(|_| &*out),
                result.as_ref().err().map(|_| "backing_read_failed"),
            );
        }
        result
    }

    fn check(&self, id: u32, offset: u64, len: usize, write: bool) -> Result<(), String> {
        self.inner.check(id, offset, len, write)
    }
    fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String> {
        let result = self.inner.read(id, offset, out);
        if let Some(trace) = self.trace {
            trace.borrow_mut().access(
                "read",
                id,
                offset,
                out.len(),
                result.as_ref().ok().map(|_| &*out),
                result.as_ref().err().map(|_| "backing_read_failed"),
            );
        }
        result
    }
    fn write(&mut self, id: u32, offset: u64, data: &[u8]) -> Result<(), String> {
        self.inner.write(id, offset, data)?;
        self.patch_roots(id, offset, data);
        Ok(())
    }
    fn read_acquire(&self, spans: &[(u32, u64, usize)], out: &mut [u8]) -> Result<(), String> {
        self.inner.read_acquire(spans, out)
    }
    fn write_release(&mut self, spans: &[(u32, u64, usize)], data: &[u8]) -> Result<(), String> {
        // No guest store may follow publication. Updating our owned command
        // snapshots is private bookkeeping, never a second write to guest RAM.
        self.inner.write_release(spans, data)?;
        let mut at = 0;
        for &(id, off, n) in spans {
            self.patch_roots(id, off, &data[at..at + n]);
            at += n;
        }
        Ok(())
    }
    fn publish(&mut self) -> Result<(), String> {
        self.inner.publish()
    }
}
#[cfg(test)]
thread_local! {
    pub(crate) static CHECKPOINT_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct DrawCheckpoint {
    trace_ib: Option<usize>,
    trace_ib_count: usize,
    trace_packet_order: u64,
    serial: u64,
    state: State,
    summary: Summary,
    log: Log,
    ib: Ib,
    consumed: Option<Vec<u8>>,
}
struct Run<'a, B, C, S, const DISCOVERY: bool = false> {
    maps: &'a Mappings,
    state: &'a mut State,
    backing: &'a mut B,
    clock: &'a mut C,
    sink: &'a mut S,
    submit: &'a Submit,
    sum: &'a mut Summary,
    limits: Limits,
    budget: u64,
    last_ns: &'a mut Option<u128>,
    draws: &'a mut Option<crate::draw::DrawEngine>,
    draw_base: u64,
    refusal_base: u64,
    other_skipped_draws: u64,
    checkpoints: &'a mut VecDeque<DrawCheckpoint>,
    reported_shader_fault: Option<u64>,
    trace: Option<&'a std::cell::RefCell<crate::fault_dump::Trace>>,
    /// Some(queue) when this run executes a compute ring.
    ring: Option<u32>,
    /// A graphics run's view of the lane's compute queues (None on rings).
    queues: Option<&'a mut crate::compute_queue::Queues>,
    /// An unsatisfied ring or live graphics memory wait yields its saved frame.
    yielded: bool,
    defer_wait: bool,
    memory_blocked: bool,
}
// Checkpoints arrive in serial order. Skipped/immediate draws are removed at
// the tail on that draw; completed prefixes leave at the head. Each prune has
// constant overhead plus the checkpoints removed exactly once.
fn prune_serials<T>(
    queue: &mut VecDeque<T>,
    pending: Option<(u64, u64)>,
    serial: impl Fn(&T) -> u64,
) {
    let Some((first, last)) = pending else {
        queue.clear();
        return;
    };
    while queue.front().is_some_and(|c| serial(c) < first) {
        queue.pop_front();
    }
    while queue.back().is_some_and(|c| serial(c) > last) {
        queue.pop_back();
    }
}

impl<B: Backing, C: Clock, S: Sink, const DISCOVERY: bool> Run<'_, B, C, S, DISCOVERY> {
    fn prune_checkpoints(&mut self) {
        prune_serials(
            &mut self.checkpoints,
            self.draws
                .as_ref()
                .and_then(|engine| engine.pending_serial_bounds()),
            |c| {
                #[cfg(test)]
                CHECKPOINT_WORK.with(|n| n.set(n.get() + 1));
                c.serial
            },
        );
    }
    fn update_draw_summary(&mut self) {
        if let Some(engine) = self.draws.as_ref() {
            self.sum.executed_draws = engine.executed - self.draw_base;
            self.sum.skipped_draws = self.other_skipped_draws
                + engine.refusals.values().sum::<u64>()
                - self.refusal_base;
        }
    }
    fn restore_fault_state(&mut self) {
        if let Some(serial) = self.draws.as_ref().and_then(|d| d.fault_serial) {
            if let Some(checkpoint) = self.checkpoints.iter().find(|c| c.serial == serial) {
                *self.state = checkpoint.state.clone();
                *self.sum = checkpoint.summary;
                if self.reported_shader_fault != Some(serial) {
                    let mut log = checkpoint.log.clone();
                    log.action = "fault";
                    self.sink.log(log.clone());
                    eprintln!("opgpu: fault IB ctx={} submit={} ib={} kind={} va={:#x} dwords={} packet_offset={} deferred_shader=true",
                        log.ctx,log.submit_id,log.ib_index,log.kind,checkpoint.ib.va,checkpoint.ib.dwords,log.packet_va-checkpoint.ib.va);
                    if let Some(bytes) = &checkpoint.consumed {
                        let mut current = vec![0; bytes.len()];
                        let reread = self
                            .maps
                            .read(self.backing, log.ctx, checkpoint.ib.va, &mut current)
                            .map(|()| current);
                        self.sink.ib_fault(IbFault {
                            ctx: log.ctx,
                            submit_id: log.submit_id,
                            root_index: log.ib_index,
                            depth: log.depth,
                            ib: checkpoint.ib,
                            packet_offset: log.packet_va - checkpoint.ib.va,
                            consumed: bytes.clone(),
                            reread,
                            segments: self
                                .maps
                                .read_segments(log.ctx, checkpoint.ib.va, bytes.len())
                                .unwrap_or_default(),
                        });
                    }
                    if let Some(trace) = self.trace {
                        let mut trace = trace.borrow_mut();
                        trace.serial = serial;
                        trace.packet_va = checkpoint.log.packet_va;
                        trace.packet_ib = checkpoint.trace_ib;
                        trace.packet_ib_count = checkpoint.trace_ib_count;
                        trace.packet_order = checkpoint.trace_packet_order;
                    }
                    self.reported_shader_fault = Some(serial);
                }
            }
        }
        self.update_draw_summary();
    }
    fn flush_draws(&mut self, reason: &'static str) -> Result<(), Fault> {
        if let Some(engine) = self.draws.as_mut() {
            if let Some(trace) = self.trace {
                trace.borrow_mut().interval_state = Some(engine.fault_dump_snapshot());
            }
            let result = engine.flush_for(reason, self.maps, self.backing);
            self.restore_fault_state();
            result?;
            // A recorded visibility boundary has not resolved GPU status yet.
            // Retain checkpoints until that serial actually completes.
            self.prune_checkpoints();
        }
        Ok(())
    }
    fn flush_command_dependency(&mut self, ib: Ib) -> Result<(), Fault> {
        if self.draws.as_ref().is_some_and(|d| {
            d.needs_memory_read(self.maps, self.submit.ctx, ib.va, u64::from(ib.dwords) * 4)
        }) {
            self.flush_draws("command_dependency")?;
        }
        Ok(())
    }
    fn load(
        &mut self,
        ib: Ib,
        depth: u8,
        prepared: Option<Result<Vec<u8>, Fault>>,
        parent_ib: Option<usize>,
    ) -> Result<Frame, Fault> {
        self.flush_command_dependency(ib)?;
        validate_ib(ib).map_err(|_| Fault::packet(ib.va, "invalid indirect buffer"))?;
        self.budget = self
            .budget
            .checked_add(ib.dwords as u64)
            .filter(|&n| n <= self.limits.max_dwords)
            .ok_or_else(|| {
                Fault::packet(
                    ib.va,
                    format!(
                        "IB dword budget exhausted: charged={} next={} limit={} depth={depth}",
                        self.budget, ib.dwords, self.limits.max_dwords
                    ),
                )
            })?;
        let bytes = if let Some(bytes) = prepared {
            bytes
        } else {
            let mut bytes = vec![0; ib.dwords as usize * 4];
            self.maps
                .read(self.backing, self.submit.ctx, ib.va, &mut bytes)
                .map(|()| bytes)
        };
        let trace_ib = self.trace.and_then(|trace| {
            trace
                .borrow_mut()
                .ib(ib, depth, bytes.as_ref().map(Vec::as_slice), parent_ib)
        });
        let bytes = bytes?;
        if let Some(queue) = self.ring.filter(|_| self.sink.observe_ib_faults()) {
            self.sink.ring_ib(RingIb {
                ctx: self.submit.ctx,
                queue,
                depth,
                va: ib.va,
                bytes: &bytes,
            });
        }
        Ok(Frame {
            trace_ib,
            bytes,
            ib,
            depth,
            resume: 0,
        })
    }
    fn ib(
        &mut self,
        index: usize,
        stack: &mut Vec<Frame>,
        yield_wait: bool,
    ) -> Result<bool, Fault> {
        if let Some(trace) = self.trace {
            trace.borrow_mut().root_index = index;
        }
        while let Some(top) = stack.last_mut() {
            let mut walker = Walker::at(&top.bytes, top.ib.va, top.resume);
            let mut jump = None;
            let mut blocked_at = None;
            for item in walker.by_ref() {
                if yield_wait && self.counter_blocked(&item, top.ib.kind) {
                    blocked_at = Some(((item.va() - top.ib.va) / 4) as usize);
                    break;
                }
                self.sum.packets += 1;
                let mut log = Log {
                    ctx: self.submit.ctx,
                    submit_id: self.submit.submit_id,
                    ib_index: index,
                    kind: top.ib.kind,
                    depth: top.depth,
                    packet_va: item.va(),
                    opcode: None,
                    action: "state",
                    selectors: None,
                };
                if let Some(trace) = self.trace {
                    let mut trace = trace.borrow_mut();
                    trace.packet(top.trace_ib, item.va());
                }
                let result = self.packet(&item, top.ib.kind, &mut log, top);
                // A later host decode/admission failure cannot outrank a queued
                // shader fault. Resolve and publish the earlier GPU prefix first.
                let result = match result {
                    Err(fault) => self.flush_draws("packet_fault").and(Err(fault)),
                    ok => ok,
                };
                // Stop before an unsatisfied memory wait and reuse this frame
                // at the next service point; the wait did not execute.
                if result.is_ok() && std::mem::take(&mut self.yielded) {
                    self.sum.packets -= 1;
                    blocked_at = Some(((item.va() - top.ib.va) / 4) as usize);
                    break;
                }
                if result.is_err() && self.draws.as_ref().and_then(|d| d.fault_serial).is_some() {
                    log.action = "deferred_shader_fault";
                } else if result.is_err() {
                    log.action = "fault";
                    let hash = top.bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
                        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
                    });
                    eprintln!("opgpu: fault IB ctx={} submit={} ib={} kind={} va={:#x} dwords={} packet_offset={} fnv1a64={hash:016x}", self.submit.ctx,self.submit.submit_id,index,top.ib.kind,top.ib.va,top.ib.dwords,item.va()-top.ib.va);
                    if self.sink.observe_ib_faults() {
                        let mut current = vec![0; top.bytes.len()];
                        let reread = self
                            .maps
                            .read(self.backing, self.submit.ctx, top.ib.va, &mut current)
                            .map(|()| current);
                        self.sink.ib_fault(IbFault {
                            ctx: self.submit.ctx,
                            submit_id: self.submit.submit_id,
                            root_index: index,
                            depth: top.depth,
                            ib: top.ib,
                            packet_offset: item.va() - top.ib.va,
                            consumed: top.bytes.clone(),
                            reread,
                            segments: self
                                .maps
                                .read_segments(self.submit.ctx, top.ib.va, top.bytes.len())
                                .unwrap_or_default(),
                        });
                    }
                }
                let skipped = DISCOVERY && log.action == "discovery_skipped";
                self.sink.log(log);
                result?;
                if self.ring.is_some() {
                    // Retired position, so a later fault publishes a precise
                    // read pointer: every packet before it has executed.
                    top.resume = ((item.va() - top.ib.va) / 4) as usize + item_dwords(&item);
                }
                if DISCOVERY && skipped {
                    continue;
                }
                if let Some(j) = item.jump() {
                    jump = Some(*j);
                    break;
                }
            }
            if let Some(resume) = blocked_at {
                top.resume = resume;
                return Ok(false);
            }
            top.resume = walker.offset() / 4;
            let Some(j) = jump else {
                stack.pop();
                continue;
            };
            let at = top.ib.va + (top.resume * 4) as u64 - 16;
            validate_jump(at, j)?;
            let depth = if j.chain() {
                top.depth
            } else {
                top.depth
                    .checked_add(1)
                    .filter(|&d| d <= self.limits.max_depth)
                    .ok_or_else(|| Fault::packet(at, "IB call depth exhausted"))?
            };
            let target = Ib {
                va: j.target(),
                dwords: j.size_dw(),
                kind: if j.engine == Engine::Constant { 1 } else { 0 },
            };
            let parent_ib = top.trace_ib;
            if j.chain() {
                stack.pop();
            }
            stack.push(self.load(target, depth, None, parent_ib)?);
        }
        Ok(true)
    }
    /// MEC packet admission on a compute ring (S35 batch 11). Unlisted packets,
    /// including all graphics state, draws and CE work, are explicit refusals.
    /// Admitted packets are then validated by the shared arms, exactly as on the
    /// graphics queue (EVENT_WRITE and EVENT_WRITE_EOS keep their refusals there).
    /// `Ok(Some(reason))` is a refusal of this packet alone (a discovery skip);
    /// `Err` is a ring framing fault that always stops the queue.
    fn ring_admit(&self, item: &Item<'_>, depth: u8) -> Result<Option<String>, Fault> {
        let at = item.va();
        let refuse = |what: String| Ok(Some(format!("compute ring: unsupported {what}")));
        let (header, op) = match item {
            Item::Type2 { .. } | Item::NopPad { .. } => return Ok(None),
            Item::Type3 { header, op, .. } => (header, op),
            // The ring holds whole packets up to the doorbell: a partial one
            // means the producer published too early. Nested IBs keep their rule.
            Item::Truncated { .. } if depth == 0 => {
                return Err(Fault::packet(
                    at,
                    "compute ring: unsupported packet crossing the doorbell write pointer",
                ))
            }
            Item::Truncated { .. } => return Ok(None),
            other => return refuse(format!("{other:?}")),
        };
        let admitted = match op {
            Op::Nop { .. }
            | Op::DispatchDirect { .. }
            | Op::AcquireMem(_)
            | Op::EventWrite { .. }
            | Op::EndOfShader(_) => true,
            // COMPUTE_* registers only: SH dwords 0x2e00..0x2e80 (Mesa gfx7.json).
            Op::SetReg(r) => {
                r.window == opgpu_pm4::Window::Sh
                    && r.first_dword() >= 0x2e00
                    && r.first_dword() + r.values.len() as u32 <= 0x2e80
            }
            Op::DispatchIndirect {
                args: opgpu_pm4::packet::DispatchArgs::Addr(_),
                ..
            } => true,
            Op::WriteData(w) => w.engine_sel() == 0,
            Op::WaitRegMem(w) => !w.pfp(),
            Op::DmaData(d) => !d.pfp(),
            // The ring is a snapshot up to the doorbell: a CHAIN out of it
            // would leave the read pointer undefined.
            Op::Jump(j) if depth == 0 && j.chain() => {
                return Err(jump_fault(at, *j, "CHAIN from the ring itself"))
            }
            Op::Jump(j) => j.engine == Engine::Draw,
            // INT_SEL != 0 is admitted: the label is written faithfully and
            // only the interrupt is a recorded gap (`Run::packet`).
            Op::EndOfPipe(e) => e.release_mem,
            _ => false,
        };
        if admitted {
            Ok(None)
        } else {
            refuse(format!(
                "{}: {op:?}",
                opcode::name(header.opcode()).unwrap_or("opcode")
            ))
        }
    }
    /// One policy for memory waits: the stream owns its saved position; producer
    /// service never consumes it. Graphics retains its CPU polling budget, while
    /// compute yields after one observation. Live graphics may then suspend until
    /// ingress or a timer wake; synchronous execution has bounded service rounds.
    fn wait_memory(&mut self, at: u64, w: &opgpu_pm4::packet::WaitRegMem) -> Result<(), Fault> {
        let ctx = self.submit.ctx;
        let mut last = None;
        let polls = if self.ring.is_some() {
            1
        } else {
            self.limits.wait_polls
        };
        for _ in 0..polls {
            if self.wait_ready(w, &mut last)? {
                return Ok(());
            }
            std::hint::spin_loop();
        }
        if self.ring.is_some() {
            self.yielded = true;
            return Ok(());
        }
        let has_queues = self.queues.as_ref().is_some_and(|q| q.has(ctx));
        if has_queues || self.defer_wait {
            let rounds = if self.defer_wait {
                self.limits.queue_wait_rounds
            } else {
                self.limits.queue_wait_rounds.saturating_mul(16)
            };
            let mut idle = 0u32;
            for _ in 0..=rounds {
                let progressed = self.service_queues();
                if self.wait_ready(w, &mut last)? {
                    return Ok(());
                }
                if progressed {
                    idle = 0;
                    continue;
                }
                idle += 1;
                if self.defer_wait || idle > self.limits.queue_wait_rounds {
                    break;
                }
                if self.limits.queue_wait_sleep_us != 0 {
                    std::thread::sleep(std::time::Duration::from_micros(u64::from(
                        self.limits.queue_wait_sleep_us,
                    )));
                }
            }
        }
        if self.defer_wait {
            self.yielded = true;
            self.memory_blocked = true;
            return Ok(());
        }
        Err(Fault::UnsatisfiedWait {
            va: at,
            address: w.addr(),
            reference: w.reference,
            mask: w.mask,
            function: format!("{:?}", w.function()),
            last,
            producers: if has_queues {
                self.queues.as_ref().unwrap().describe(ctx)
            } else {
                "no compute queue is mapped for this context".into()
            },
        })
    }

    fn wait_ready(
        &mut self,
        w: &opgpu_pm4::packet::WaitRegMem,
        last: &mut Option<u32>,
    ) -> Result<bool, Fault> {
        let mut bytes = [0; 4];
        self.maps
            .read_acquire(self.backing, self.submit.ctx, w.addr(), &mut bytes)?;
        fence(Ordering::Acquire);
        let value = u32::from_le_bytes(bytes);
        *last = Some(value);
        Ok(w.function().holds(value, w.mask, w.reference) == Some(true))
    }
    /// Run this context's compute queues until each is idle, blocked or faulted.
    /// Returns whether any queue executed a packet or moved its read pointer.
    /// A queue fault stops that queue only; it never fails the graphics submit.
    fn service_queues(&mut self) -> bool {
        let ctx = self.submit.ctx;
        // Titles without compute queues (Celeste) stop at this map lookup.
        let Some(queues) = self.queues.as_deref_mut().filter(|q| q.has(ctx)) else {
            return false;
        };
        let mut progress = false;
        for id in queues.ids(ctx) {
            let queue = queues.get_mut(ctx, id).expect("listed compute queue");
            progress |= service_queue::<_, _, _, DISCOVERY>(
                self.maps,
                queue,
                ctx,
                &mut *self.backing,
                &mut *self.clock,
                &mut *self.sink,
                &mut *self.draws,
                &mut *self.last_ns,
                self.limits,
                self.sum,
            );
        }
        progress
    }
    fn counter_blocked(&self, item: &Item<'_>, kind: u32) -> bool {
        let Item::Type3 { header, op, .. } = item else {
            return false;
        };
        if header.predicate()
            || header.reserved_bits() != 0
            || header.reset_filter_cam()
            || header.body_len() != 1
        {
            return false;
        }
        match op {
            Op::WaitOnCeCounter { control } if kind == 0 && control & !0x0800_0003 == 0 => {
                self.state.ce.credits == 0
            }
            Op::WaitOnDeCounterDiff { diff } if kind == 1 => {
                self.state
                    .ce
                    .compare_count
                    .wrapping_sub(self.state.ce.de_count)
                    >= u64::from(*diff)
            }
            _ => false,
        }
    }
    fn barrier(&mut self, reason: &'static str) -> Result<(), Fault> {
        if let Some(engine) = self.draws.as_mut() {
            if let Some(trace) = self.trace {
                trace.borrow_mut().interval_state = Some(engine.fault_dump_snapshot());
            }
            let result = engine.flush_for(reason, self.maps, self.backing);
            self.restore_fault_state();
            result?;
            self.prune_checkpoints();
        }
        if !self
            .draws
            .as_ref()
            .is_some_and(|engine| engine.visibility_is_recorded())
        {
            self.backing
                .publish()
                .map_err(|s| Fault::address(0, 0, s))?;
            fence(Ordering::SeqCst);
        }
        self.sum.barriers += 1;
        Ok(())
    }
    fn label(
        &mut self,
        at: u64,
        va: u64,
        value: u64,
        width: u32,
        int_sel: u32,
    ) -> Result<(), Fault> {
        if va & (width as u64 - 1) != 0 {
            return Err(Fault::packet(at, "unaligned label"));
        }
        // Reserve its event before the store: no guest-visible completion may
        // be written without room to report it. State/NOP work emits no LABEL.
        if self.sum.labels >= self.limits.max_labels {
            return Err(Fault::packet(at, "LABEL event budget exhausted"));
        }
        self.flush_draws("guest_label")?;
        // WRITE_DATA and EOP/EOS labels share this release path. Publish an
        // overlapping attachment before the store, even through another VA or
        // context, so equal-value CP writes also supersede native pixels.
        if self
            .draws
            .as_ref()
            .is_some_and(|d| d.needs_memory_write(self.maps, self.submit.ctx, va, width as usize))
        {
            self.flush_draws("cp_write_overlap")?;
        }
        self.maps.write_release(
            self.backing,
            self.submit.ctx,
            va,
            &value.to_le_bytes()[..width as usize],
        )?;
        self.sum.labels += 1;
        if self.sink.observe_ib_faults() {
            // The write already succeeded; diagnostic lookup cannot alter it.
            self.sink.label_write(LabelWrite {
                ctx: self.submit.ctx,
                submit_id: self.submit.submit_id,
                packet_va: at,
                va,
                value,
                width,
                segments: self
                    .maps
                    .write_segments(self.submit.ctx, va, width as usize)
                    .unwrap_or_default(),
            });
        }
        self.sink.event(Event::Label {
            ctx: self.submit.ctx,
            va,
            value,
            width,
            int_sel,
        });
        Ok(())
    }
    /// After the RELEASE_MEM's barrier or label: the interrupt is not delivered.
    /// One log line per process; every occurrence reaches the sink (inventory).
    fn ring_interrupt_gap(&mut self, at: u64, data_sel: u8, int_sel: u8) {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        let queue = self.ring.unwrap_or(0);
        if !LOGGED.swap(true, Ordering::Relaxed) {
            eprintln!(
                "opgpu: gap {RING_INTERRUPT_GAP} ctx={} queue={queue} packet_va={at:#x} data_sel={data_sel} int_sel={int_sel}: {RING_INTERRUPT_REASON} (logged once)",
                self.submit.ctx
            );
        }
        self.sink.gap(Gap {
            ctx: self.submit.ctx,
            queue,
            packet_va: at,
            name: RING_INTERRUPT_GAP,
            reason: RING_INTERRUPT_REASON,
            selectors: (data_sel, int_sel),
        });
    }
    fn dma(&mut self, at: u64, kind: u32, d: opgpu_pm4::packet::DmaData) -> Result<(), Fault> {
        // Mesa sid.h/pkt3.json: S_501_* control, S_415_* command.
        // SRC_SEL=3 bypasses SAS and selects L2 memory explicitly.
        // The sequential host path completes every DMA before the next packet,
        // satisfying CP_SYNC, RAW_WAIT and write-confirm ordering as well.
        let register_dst = d.dst_sel() == 0 && d.das();
        let read_tags = register_dst && d.dst() == 0x3022c && d.daic();
        if let Some(reason) = dma_form_refusal(kind, d) {
            return Err(Fault::packet(at, reason));
        }
        let n = d.byte_count() as usize;
        // Classify accepted forms without changing their flush/fault ordering.
        if n == 0 {
            self.sum.dma_zero += 1;
        } else if read_tags {
            self.sum.dma_read_tags += 1;
        } else if d.src_sel() == 2 {
            self.sum.dma_fill += 1;
        } else {
            self.sum.dma_memory += 1;
        }
        // READ_TAGS only prefetches into a register sink; it publishes no memory.
        // Source faults still resolve queued draws in the packet-fault path.
        // An attachment source is an actual CP reader even for READ_TAGS;
        // include retained HTILE aliases in the ordinary dependency test.
        let attachment_read = self.draws.as_ref().is_some_and(|draws| {
            draws.needs_memory_read(self.maps, self.submit.ctx, d.src(), n as u64)
        });
        if !read_tags || n == 0 || attachment_read {
            self.flush_draws("dma_data")?;
        }
        if n == 0 {
            return Ok(()); // Mesa's zero-byte DMA synchronization form.
        }
        if (d.saic() || d.daic() || d.src_sel() == 2 || register_dst)
            && (n & 3 != 0 || (d.src_sel() != 2 && d.src() & 3 != 0) || d.dst() & 3 != 0)
        {
            return Err(Fault::packet(at, "unaligned fixed-address/fill DMA_DATA"));
        }
        // Check the full destination before reading or writing any of it. A
        // register sink has no memory destination; it still reads every source
        // byte through MAP and faults on missing or unreadable source ranges.
        let dst_len = if d.daic() { 4 } else { n };
        if !read_tags {
            self.maps
                .check_write(self.backing, self.submit.ctx, d.dst(), dst_len)?;
        }
        let mut bytes = vec![0; n];
        if d.src_sel() == 2 {
            for word in bytes.chunks_exact_mut(4) {
                word.copy_from_slice(&d.src_lo.to_le_bytes());
            }
        } else if d.saic() {
            let mut word = [0; 4];
            self.maps
                .read(self.backing, self.submit.ctx, d.src(), &mut word)?;
            for chunk in bytes.chunks_exact_mut(4) {
                chunk.copy_from_slice(&word);
            }
        } else {
            self.maps
                .read(self.backing, self.submit.ctx, d.src(), &mut bytes)?;
        }
        if !read_tags {
            let data = if d.daic() { &bytes[n - 4..] } else { &bytes };
            self.maps
                .write(self.backing, self.submit.ctx, d.dst(), data)?;
        }
        Ok(())
    }
    #[cold]
    fn skip(&mut self, item: &Item<'_>, kind: u32, reason: &str) {
        let site = SkipSite {
            maps: self.maps,
            ctx: self.submit.ctx,
            state: self.state,
            item,
            engine: kind,
            reason,
        };
        self.sink.discovery_skip(site, &*self.backing);
    }
    fn packet(
        &mut self,
        item: &Item<'_>,
        kind: u32,
        log: &mut Log,
        frame: &Frame,
    ) -> Result<(), Fault> {
        let at = item.va();
        if self.ring.is_some() {
            if let Some(reason) = self.ring_admit(item, frame.depth)? {
                if DISCOVERY {
                    // Ring work is skippable like graphics work; framing
                    // faults (Err above) still stop the queue.
                    self.skip(item, kind, &reason);
                    if matches!(
                        item,
                        Item::Type3 {
                            op: Op::DispatchDirect { .. } | Op::DispatchIndirect { .. },
                            ..
                        }
                    ) {
                        self.sum.skipped_dispatches += 1;
                    }
                    log.action = "discovery_skipped";
                    return Ok(());
                }
                return Err(Fault::packet(at, reason));
            }
        }
        let (header, op) = match *item {
            Item::Type0 { .. } => {
                let applied = self
                    .state
                    .regs
                    .apply(item)
                    .map_err(|e| Fault::packet(at, e.to_string()))?;
                if let Applied::Wrote(n) = applied {
                    self.sum.state += n as u64;
                }
                return Ok(());
            }
            Item::Type2 { .. } | Item::NopPad { .. } => {
                self.sum.nops += 1;
                log.action = "nop";
                return Ok(());
            }
            Item::Truncated { header, .. }
                if header.packet_type() == opgpu_pm4::PacketType::Type3
                    && header.opcode() == opcode::NOP
                    && !header.predicate()
                    && header.reserved_bits() == 0
                    && !header.reset_filter_cam() =>
            {
                // ASSUMED (owner accepted 2026-10-27): an ordinary NOP whose
                // header is in the IB but whose body overruns it exhausts this
                // IB. S24 r9 submit 541: ioctl entry, admission and host all
                // name 670 dwords; this is ShellUI's own submission. Walker
                // has already stopped at the submitted extent: do not fetch
                // the body, grow the IB or invent a label/interrupt. The next
                // root starts independently (a nested IB returns to its caller).
                // OPEN console probe: authored progress label + terminal NOP,
                // complete NOP/type-2/header-only controls, mapped out-of-extent
                // body + sentinel WRITE_DATA, independent next-root EOP and
                // bounded watchdog; check sentinel, completion, fault/reset,
                // valid-submit/flip recovery and +/-1 dword, with a truncated
                // non-NOP control.
                // See docs/research/t5-setup-page.md, "NOP past the IB end".
                self.sum.nops += 1;
                log.opcode = Some(opcode::NOP);
                log.action = "nop_ib_end";
                return Ok(());
            }
            Item::Type3 { header, op, .. } => (header, op),
            _ => return Err(Fault::packet(at, format!("malformed PM4: {item:?}"))),
        };
        // A compute ring's RELEASE_MEM interrupt has no v1 LABEL identity (SPEC
        // "Fences"). Fences are written faithfully (chapter 09): the packet runs
        // as its INT_SEL=0 form, reports LABEL with int_sel 0, and the interrupt
        // alone becomes a named gap. The graphics queue keeps its EOP rules.
        let (op, ring_interrupt) = match op {
            Op::EndOfPipe(e) if self.ring.is_some() && e.release_mem && e.int_sel() != 0 => (
                Op::EndOfPipe(EndOfPipe {
                    sel: e.sel & !(3 << 24),
                    ..e
                }),
                Some(e.int_sel()),
            ),
            op => (op, None),
        };
        let code = header.opcode();
        log.opcode = Some(code);
        if let Some(engine) = self.draws.as_mut() {
            *engine.packets.entry((self.submit.ctx, code)).or_default() += 1;
        }
        if DISCOVERY {
            // Bounds are memory safety, even when the packet's form is refused.
            match op {
                Op::LoadConstRam { offset, dwords, .. } => {
                    ConstantEngine::range(at, offset, dwords)?;
                }
                Op::WriteConstRam { offset, data } => {
                    ConstantEngine::range(at, offset, data.len() as u32)?;
                }
                Op::DumpConstRam {
                    control, dwords, ..
                } => {
                    ConstantEngine::range(at, control & 0xffff, dwords)?;
                }
                _ => (),
            }
            if let Some(reason) = packet_header_refusal(header)
                .or_else(|| packet_form_refusal(kind, op, header.body_len()))
            {
                self.flush_draws("discovery_refusal")?;
                self.skip(item, kind, reason);
                match op {
                    Op::DispatchDirect { .. } | Op::DispatchIndirect { .. } => {
                        self.sum.skipped_dispatches += 1
                    }
                    _ if opgpu_drawstate::state::DrawPacket::from_op(header, &op).is_some() => {
                        self.sum.skipped_draws += 1;
                        self.other_skipped_draws += 1;
                    }
                    _ => (),
                }
                log.action = "discovery_skipped";
                return Ok(());
            }
        }
        if let Some(reason) = packet_header_refusal(header) {
            return Err(Fault::packet(at, reason));
        }
        match op {
            Op::Nop { body } => {
                self.sum.nops += 1;
                log.action = "nop";
                if let Some(engine) = self.draws.as_mut() {
                    engine.note_nop(self.submit.ctx, body);
                }
            }
            Op::SetReg(_) => {
                // GFX7's indexed SET_UCONFIG_REG VGT_PRIMITIVE_TYPE form is
                // present in r86. Other indexed register banks are not modeled.
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "unsupported indexed register write"));
                }
                let applied = self
                    .state
                    .regs
                    .apply(item)
                    .map_err(|e| Fault::packet(at, e.to_string()))?;
                if let Applied::Wrote(n) = applied {
                    self.sum.state += n as u64;
                }
            }
            Op::SetPredication { .. } => {
                // Mesa ac_emit_cp_set_predication: GFX7 clear-predicate is two
                // zero words (PREDICATION_OP_CLEAR). Active predicates need a
                // query-memory model; keep those forms as strict faults.
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(
                        at,
                        "unsupported SET_PREDICATION engine/address/control",
                    ));
                }
                self.state.predication = Some(false);
                self.sum.state += 1;
            }
            Op::EventWrite {
                reserved,
                event_type,
                event_index,
                addr,
            } => {
                if kind != 0 || addr.is_some() || header.body_len() != 1 {
                    return Err(Fault::packet(
                        at,
                        "unsupported EVENT_WRITE engine/control/event",
                    ));
                }
                let reason = match event_write_kind(event_type, event_index, reserved) {
                    Some(EventWriteKind::Barrier(reason)) => reason,
                    // Mesa si_barrier.c PIPELINESTAT_START/STOP: drain prior
                    // draws before changing collection state. Sampling still
                    // faults; never fabricate query values.
                    Some(EventWriteKind::PipelineStats) => {
                        self.flush_draws("pipeline_stats_control")?;
                        self.state.pipeline_stats_enabled = Some(event_type == 0x19);
                        self.sum.state += 1;
                        return Ok(());
                    }
                    None => {
                        return Err(Fault::packet(
                            at,
                            format!(
                                "unsupported EVENT_WRITE engine/control/event: kind={kind} shader={:?} type={event_type:#x} index={event_index} control={reserved:#x}",
                                header.shader_type()
                            ),
                        ));
                    }
                };
                log.action = "event_write_barrier";
                // Do not turn these into CPU-memory acquires or completion
                // labels. Resolve the recorded prefix through the same GPU
                // publication barrier used by SURFACE_SYNC/ACQUIRE_MEM.
                self.barrier(reason)?;
            }
            Op::DrawPreamble { values } => {
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "DRAW_PREAMBLE on CE"));
                }
                // AMD CIK PM4CMDDRAWPREAMBLE; Mesa gfx7.json register byte
                // addresses 030908, 028aa8, 028b58, divided by four for ShadowRegs.
                for (reg, value) in [0xc242, 0xa2aa, 0xa2d6].into_iter().zip(values) {
                    self.state
                        .regs
                        .write(reg, [value])
                        .map_err(|e| Fault::packet(at, e.to_string()))?;
                }
                self.sum.state += 3;
            }
            Op::LoadConstRam {
                addr,
                dwords,
                offset,
            } => {
                let range = ConstantEngine::range(at, offset, dwords)?;
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "invalid LOAD_CONST_RAM engine/alignment"));
                }
                self.flush_draws("load_const_ram")?;
                let mut bytes = vec![0; range.len()];
                self.maps
                    .read(self.backing, self.submit.ctx, addr, &mut bytes)?;
                Arc::make_mut(&mut self.state.ce.ram)[range.clone()].copy_from_slice(&bytes);
                Arc::make_mut(&mut self.state.ce.valid)[range.start / 4..range.end / 4].fill(true);
                self.sum.state += u64::from(dwords);
            }
            Op::WriteConstRam { offset, data } => {
                let range = ConstantEngine::range(at, offset, data.len() as u32)?;
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "WRITE_CONST_RAM on DE"));
                }
                for (chunk, word) in Arc::make_mut(&mut self.state.ce.ram)[range.clone()]
                    .chunks_exact_mut(4)
                    .zip(data.iter())
                {
                    chunk.copy_from_slice(&word.to_le_bytes());
                }
                Arc::make_mut(&mut self.state.ce.valid)[range.start / 4..range.end / 4].fill(true);
                self.sum.state += data.len() as u64;
            }
            Op::DumpConstRam {
                control,
                dwords,
                addr,
            } => {
                let range = ConstantEngine::range(at, control & 0xffff, dwords)?;
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(
                        at,
                        "invalid DUMP_CONST_RAM engine/control/address",
                    ));
                }
                if !self.state.ce.valid[range.start / 4..range.end / 4]
                    .iter()
                    .all(|&v| v)
                {
                    return Err(Fault::packet(at, "DUMP_CONST_RAM reads unwritten CE RAM"));
                }
                self.flush_draws("dump_const_ram")?;
                self.maps.write(
                    self.backing,
                    self.submit.ctx,
                    addr,
                    &self.state.ce.ram[range],
                )?;
                log.action = "dump_const_ram";
            }
            Op::IncrementCeCounter { .. } => {
                // SI/CIK use a dummy word (SI guide section 2.3.2); PAL emits
                // 1 for its combined SI/CI/VI builder. Admit 0 and that form;
                // VI's additional CS-counter selection remains unsupported.
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(
                        at,
                        "unsupported INCREMENT_CE_COUNTER engine/control",
                    ));
                }
                self.state.ce.credits = self.state.ce.credits.wrapping_add(1);
                self.state.ce.compare_count = self.state.ce.compare_count.wrapping_add(1);
            }
            Op::IncrementDeCounter => {
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "INCREMENT_DE_COUNTER on CE"));
                }
                self.flush_draws("increment_de_counter")?;
                self.state.ce.de_count = self.state.ce.de_count.wrapping_add(1);
            }
            Op::WaitOnCeCounter { .. } => {
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(
                        at,
                        "unsupported WAIT_ON_CE_COUNTER engine/control",
                    ));
                }
                if self.state.ce.credits == 0 {
                    return Err(Fault::packet(
                        at,
                        "CE/DE counter deadlock: WAIT_ON_CE_COUNTER",
                    ));
                }
                self.barrier("wait_on_ce_counter")?;
                self.state.ce.credits -= 1;
            }
            Op::WaitOnDeCounterDiff { diff } => {
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "WAIT_ON_DE_COUNTER_DIFF on DE"));
                }
                if self
                    .state
                    .ce
                    .compare_count
                    .wrapping_sub(self.state.ce.de_count)
                    >= u64::from(diff)
                {
                    return Err(Fault::packet(
                        at,
                        "CE/DE counter deadlock: WAIT_ON_DE_COUNTER_DIFF",
                    ));
                }
            }
            Op::DmaData(d) => {
                self.dma(at, kind, d)?;
                log.action = "dma_data";
            }
            Op::ClearState => {
                self.state.regs.clear_state();
                self.sum.state += 1;
            }
            Op::ContextControl { load, shadow } => {
                self.state.context_control = Some((load, shadow));
                self.sum.state += 1;
            }
            Op::IndexType { value } => {
                self.state.index_type = Some(value);
                self.sum.state += 1;
            }
            Op::IndexBase { addr } => {
                self.state.index_base = Some(addr);
                self.sum.state += 1;
            }
            Op::IndexBufferSize { count } => {
                self.state.index_buffer_size = Some(count);
                self.sum.state += 1;
            }
            Op::NumInstances { count } => {
                self.state.instances = Some(count);
                self.sum.state += 1;
            }
            Op::SetBase { index, addr } => {
                self.state.bases.insert(index, addr);
                self.sum.state += 1;
            }
            Op::Jump(_) => {
                log.action = "ib";
            }
            Op::EndOfPipe(e) => {
                log.selectors = Some((e.data_sel(), ring_interrupt.unwrap_or(e.int_sel())));
                log.action = "eop";
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(
                        at,
                        format!(
                            "unsupported EOP dst_sel={} data_sel={} int_sel={} kind={kind}",
                            e.dst_sel(),
                            e.data_sel(),
                            e.int_sel()
                        ),
                    ));
                }
                if e.data_sel() == 0 {
                    self.barrier("eop_without_label")?;
                    if let Some(int_sel) = ring_interrupt {
                        self.ring_interrupt_gap(at, e.data_sel(), int_sel);
                    }
                    return Ok(());
                }
                // Timestamp the completed prefix, after Vulkan completion and
                // guest render-target writeback, before publishing the scalar.
                self.flush_draws("eop_label")?;
                let (value, width) = match e.data_sel() {
                    1 => (e.data as u32 as u64, 4),
                    2 => (e.data, 8),
                    4 => {
                        let ns = self.clock.elapsed_ns();
                        if self.last_ns.is_some_and(|last| ns < last) {
                            return Err(Fault::packet(at, "clock moved backwards"));
                        }
                        *self.last_ns = Some(ns);
                        (
                            clock::ticks(ns).map_err(|e| Fault::packet(at, e.to_string()))?,
                            8,
                        )
                    }
                    _ => unreachable!(),
                };
                self.label(at, e.addr, value, width, e.int_sel() as u32)?;
                if let Some(int_sel) = ring_interrupt {
                    self.ring_interrupt_gap(at, e.data_sel(), int_sel);
                }
            }
            Op::EndOfShader(e) => {
                log.action = "eos";
                log.selectors = Some((e.data_sel, 0));
                // Mesa sid.h EOS_DATA_SEL_GDS=1, EOS_DATA_SEL_VALUE_32BIT=2;
                // ac_emit_cp_release_mem emits the latter as a four-dword EOS.
                // There is no GDS model yet; treating CMD=1 as an immediate
                // scalar would manufacture completion data (S11).
                match packet_form_refusal(kind, op, header.body_len()) {
                    None => (),
                    Some(EOS_FORM_REFUSAL) => {
                        return Err(Fault::packet(
                            at,
                            format!(
                                "unsupported EVENT_WRITE_EOS engine/control/event: kind={kind} {e:?}"
                            ),
                        ));
                    }
                    Some(_) => {
                        return Err(Fault::packet(
                            at,
                            format!("unsupported EVENT_WRITE_EOS data_sel={} (0 requires append counters, 1 requires GDS, 2 is a scalar fence)", e.data_sel),
                        ));
                    }
                }
                // label() completes recorded Vulkan work and publishes prior
                // render-target writes before the release store and LABEL.
                // CS_DONE/PS_DONE need no interrupt or 64-bit neighbour store.
                self.label(at, e.addr, u64::from(e.data), 4, 0)?;
            }
            Op::WriteData(w) => {
                log.action = if w.wr_confirm() {
                    "write_data_confirmed"
                } else {
                    "write_data"
                };
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(
                        at,
                        "unsupported WRITE_DATA destination/engine/control",
                    ));
                }
                // WR_ONE_ADDR is independent of WR_CONFIRM; CPU stores are always
                // confirmed before publication, including the async-memory form.
                for (i, word) in w.data.iter().enumerate() {
                    let va = w
                        .addr()
                        .checked_add(if w.wr_one_addr() { 0 } else { i as u64 * 4 })
                        .ok_or_else(|| Fault::packet(at, "WRITE_DATA address overflow"))?;
                    self.label(at, va, word as u64, 4, 0)?;
                }
            }
            Op::AcquireMem(_) | Op::SurfaceSync { .. } | Op::PfpSyncMe => {
                log.action = "cpu_shared_memory_barrier";
                self.barrier(match op {
                    Op::PfpSyncMe => "pfp_sync_me",
                    Op::SurfaceSync { .. } => "surface_sync",
                    _ => "acquire_mem",
                })?;
            }
            Op::WaitRegMem(w) => {
                self.flush_draws("wait_reg_mem")?;
                log.action = "wait_reg_mem";
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "unsupported WAIT_REG_MEM control"));
                }
                // Own output was joined above. Keep CPU observations and
                // compute producer service under the same wait policy.
                self.wait_memory(at, &w)?;
                if self.yielded {
                    return Ok(());
                }
                // A constant condition observes no CPU-to-GPU dependency.
                // The ordinary first successful poll still counts as an acquire.
                if w.function() != opgpu_pm4::packet::Compare::Always && w.mask != 0 {
                    self.backing.cpu_memory_wait();
                }
            }
            Op::DispatchDirect { .. } | Op::DispatchIndirect { .. } => {
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "dispatch on constant engine"));
                }
                // Preserve the explicit synchronization-only (--no-draw) mode.
                // Compute drains only at dispatch: ordinary draws pay no new cost.
                if self.draws.is_none() {
                    log.action = "skipped_no_draw";
                    if DISCOVERY {
                        self.skip(item, kind, log.action);
                        log.action = "discovery_skipped";
                    }
                    self.sum.skipped_dispatches += 1;
                    return Ok(());
                }
                // A CPU wave must see completed graphics writes, including resident
                // attachments and aliases. Resolve deferred draw faults first.
                self.flush_draws("compute_dispatch")?;
                let op = match op {
                    // Compute-ring layout (three-dword body, pm4 DispatchArgs::Addr):
                    // group counts at an absolute VA, read after the drain above.
                    Op::DispatchIndirect {
                        args: opgpu_pm4::packet::DispatchArgs::Addr(va),
                        initiator,
                    } if self.ring.is_some() => {
                        if va & 3 != 0 {
                            return Err(Fault::packet(
                                at,
                                "compute ring: unaligned DISPATCH_INDIRECT arguments",
                            ));
                        }
                        let mut bytes = [0; 12];
                        self.maps
                            .read(self.backing, self.submit.ctx, va, &mut bytes)?;
                        let word = |i: usize| {
                            u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
                        };
                        Op::DispatchDirect {
                            x: word(0),
                            y: word(1),
                            z: word(2),
                            initiator,
                        }
                    }
                    other => other,
                };
                // Graphics queues and compute-queue rings (service_queue) both
                // reach here: one route selection for every dispatch.
                let engine = self.draws.as_mut().expect("checked above");
                let executed = if DISCOVERY {
                    // Skip only this dispatch's admission/interpreter refusal;
                    // nothing was committed. Memory faults still fail the submit.
                    // A GPU-route refusal on the Gpu route falls back to the
                    // interpreter inside and is no skip.
                    match crate::compute::execute_discovery(
                        engine,
                        self.maps,
                        self.backing,
                        self.submit.ctx,
                        &self.state.regs,
                        self.state.bases.get(&1).copied(),
                        &op,
                        at,
                    )? {
                        Ok(executed) => executed,
                        Err(reason) => {
                            self.skip(item, kind, &reason);
                            self.sum.skipped_dispatches += 1;
                            log.action = "discovery_skipped";
                            return Ok(());
                        }
                    }
                } else {
                    crate::compute::execute(
                        engine,
                        self.maps,
                        self.backing,
                        self.submit.ctx,
                        &self.state.regs,
                        self.state.bases.get(&1).copied(),
                        &op,
                        at,
                    )?
                };
                use crate::compute::Executed;
                self.sum.executed_dispatches += u64::from(executed != Executed::Nothing);
                log.action = match executed {
                    Executed::Nothing => "compute_no_work",
                    Executed::Interpreter => "executed_compute",
                    Executed::Gpu => "executed_compute_gpu",
                    Executed::Compared => "executed_compute_compared",
                };
            }
            Op::DrawIndex2 { .. }
            | Op::DrawIndexOffset2 { .. }
            | Op::DrawIndexAuto { .. }
            | Op::DrawIndirect { .. } => {
                if packet_form_refusal(kind, op, header.body_len()).is_some() {
                    return Err(Fault::packet(at, "draw/dispatch on constant engine"));
                }
                log.action = "skipped_no_draw";
                if let Some(engine) = self.draws.as_mut() {
                    if let Some(draw) = opgpu_drawstate::state::DrawPacket::from_op(header, &op) {
                        let packets = opgpu_drawstate::state::PacketState {
                            index_type: self.state.index_type,
                            index_base: self.state.index_base,
                            index_buffer_size: self.state.index_buffer_size,
                            num_instances: self.state.instances,
                            indirect_base: self.state.bases.get(&1).copied(),
                        };
                        if let Some(trace) = self.trace {
                            let mut trace = trace.borrow_mut();
                            trace.serial = engine.next_serial();
                            trace.packet(frame.trace_ib, at);
                            trace.interval_state = Some(engine.fault_dump_snapshot());
                        }
                        self.checkpoints.push_back(DrawCheckpoint {
                            trace_ib: frame.trace_ib,
                            trace_ib_count: self
                                .trace
                                .map_or(0, |trace| trace.borrow().packet_ib_count),
                            trace_packet_order: self
                                .trace
                                .map_or(0, |trace| trace.borrow().packet_order),
                            serial: engine.next_serial(),
                            state: self.state.clone(),
                            summary: *self.sum,
                            log: log.clone(),
                            ib: frame.ib,
                            consumed: self.sink.observe_ib_faults().then(|| frame.bytes.clone()),
                        });
                        let outcome = if DISCOVERY {
                            engine.execute_discovery(
                                self.maps,
                                self.backing,
                                self.submit.ctx,
                                &self.state.regs,
                                &packets,
                                draw,
                            )
                        } else {
                            engine.execute(
                                self.maps,
                                self.backing,
                                self.submit.ctx,
                                &self.state.regs,
                                &packets,
                                draw,
                            )
                        };
                        self.restore_fault_state();
                        log.action = outcome?;
                        if DISCOVERY {
                            // Resolve each draw before following CP state: a later
                            // deferred refusal cannot erase the continuation point.
                            self.flush_draws("discovery_draw")?;
                            if crate::draw::discovery_skip_has_detail(log.action) {
                                // The draw ran and faulted at run time, or its
                                // program could not be read: the message is
                                // this skip's diagnostic, not a submit failure.
                                let fault = self
                                    .draws
                                    .as_mut()
                                    .and_then(|engine| engine.discovery_shader_fault.take())
                                    .unwrap_or_default();
                                self.skip(item, kind, &format!("{}: {fault}", log.action));
                                log.action = "discovery_skipped";
                            } else if !crate::draw::completed_action(log.action) {
                                self.skip(item, kind, log.action);
                                log.action = "discovery_skipped";
                            }
                        }
                        self.prune_checkpoints();
                        return Ok(());
                    }
                }
                if DISCOVERY {
                    self.skip(item, kind, log.action);
                    log.action = "discovery_skipped";
                }
                self.sum.skipped_draws += 1;
                self.other_skipped_draws += 1;
            }
            _ => {
                return Err(Fault::packet(
                    at,
                    format!(
                        "unsupported {}: {op:?}",
                        opcode::name(code).unwrap_or("unknown opcode")
                    ),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod memory_wait_tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ, GPU_WRITE};
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use std::cell::Cell;

    #[derive(Default)]
    struct Capture(Vec<Event>);
    impl Sink for Capture {
        fn event(&mut self, event: Event) {
            self.0.push(event);
        }
        fn log(&mut self, _: Log) {}
    }

    struct CpuRelease {
        pages: PageImages,
        polls: Cell<u32>,
        release_at: u32,
    }
    impl Backing for CpuRelease {
        fn check(&self, id: u32, off: u64, n: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, off, n, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            if off == 0x100 && out.len() == 4 {
                self.polls.set(self.polls.get() + 1);
                out.copy_from_slice(&u32::from(self.polls.get() >= self.release_at).to_le_bytes());
                return Ok(());
            }
            self.pages.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.pages.write(id, off, bytes)
        }
    }

    #[test]
    fn live_graphics_preserves_cpu_release_poll_budget_without_compute() {
        for defer in [false, true] {
            for release_at in [2, Limits::default().wait_polls] {
                let mut runtime = Runtime::default();
                runtime.defer_waits = defer;
                runtime.create(1).unwrap();
                runtime
                    .device
                    .mappings
                    .map(
                        1,
                        Map {
                            va: 0x10000,
                            size: 0x1000,
                            attr: GPU_READ | GPU_WRITE,
                            backing: 1,
                            backing_offset: 0,
                        },
                    )
                    .unwrap();
                let words = [
                    pkt3(opcode::WAIT_REG_MEM, 5, false),
                    0x13,
                    0x10100,
                    0,
                    1,
                    !0,
                    10,
                    pkt3(opcode::EVENT_WRITE_EOP, 4, false),
                    0x514,
                    0x10104,
                    1 << 29,
                    99,
                    0,
                ];
                let mut pages = PageImages::default();
                pages.insert(1, 0, vec![0; 0x1000]).unwrap();
                pages.write(1, 0, &to_bytes(&words)).unwrap();
                let mut backing = CpuRelease {
                    pages,
                    polls: Cell::new(0),
                    release_at,
                };
                let submit = Submit {
                    ctx: 1,
                    queue: 0,
                    submit_id: 7,
                    flip_token: 0,
                    flags: 0,
                    ibs: vec![Ib {
                        va: 0x10000,
                        dwords: words.len() as u32,
                        kind: 0,
                    }],
                };
                let mut sink = Capture::default();
                let summary = runtime
                    .submit(
                        &submit,
                        &mut backing,
                        &mut clock::HostClock::default(),
                        &mut sink,
                    )
                    .unwrap();
                assert!(matches!(
                    sink.0.last(),
                    Some(Event::SubmitComplete {
                        ctx: 1,
                        submit_id: 7
                    })
                ));
                assert_eq!(backing.polls.get(), release_at);
                assert!(!runtime.submit_pending(1));
                assert_eq!(summary.labels, 1);
                let mut fence = [0; 4];
                backing.pages.read(1, 0x104, &mut fence).unwrap();
                assert_eq!(u32::from_le_bytes(fence), 99);
            }
        }
    }
}

#[cfg(test)]
mod import_capability_tests {
    use super::*;
    use std::{os::fd::IntoRawFd, sync::Arc};
    #[test]
    fn checkpoint_pruning_inspects_linear_work_across_a_long_submit() {
        use std::cell::Cell;
        const N: u64 = 65536;
        let mut checkpoints = VecDeque::new();
        let comparisons = Cell::new(0usize);
        let serial = |s: &u64| {
            comparisons.set(comparisons.get() + 1);
            assert!(
                comparisons.get() < 5 * N as usize,
                "nonlinear checkpoint pruning"
            );
            *s
        };
        for next in 1..=N {
            checkpoints.push_back(next);
            // One draw per acquired interval; all preceding versions remain
            // pending. Barriers also prune without completing those intervals.
            prune_serials(&mut checkpoints, Some((1, next)), serial);
            prune_serials(&mut checkpoints, Some((1, next)), serial);
            assert_eq!(checkpoints.len(), next as usize);
        }
        assert!(comparisons.get() <= 4 * N as usize);
        // Complete a prefix, skip a new draw, then queue another interval.
        checkpoints.push_back(N + 1);
        prune_serials(&mut checkpoints, Some((N / 2, N)), serial);
        assert_eq!(checkpoints.front(), Some(&(N / 2)));
        assert_eq!(checkpoints.back(), Some(&N));
        checkpoints.push_back(N + 2);
        prune_serials(&mut checkpoints, Some((N / 2, N + 2)), serial);
        assert_eq!(checkpoints.back(), Some(&(N + 2)));
        prune_serials(&mut checkpoints, None, serial);
        assert!(checkpoints.is_empty());
        assert!(comparisons.get() < 5 * N as usize);
    }

    #[test]
    fn executor_prunes_one_checkpoint_per_interval_with_linear_serial_work() {
        struct NullSink;
        impl Sink for NullSink {
            fn event(&mut self, _: Event) {}
            fn log(&mut self, _: Log) {}
        }
        let maps = Mappings::default();
        let mut state = State::default();
        let mut backing = crate::PageImages::default();
        let mut clock = clock::HostClock::default();
        let mut sink = NullSink;
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![],
        };
        let mut sum = Summary::default();
        let mut last_ns = None;
        let mut draws = Some(crate::draw::DrawEngine::default());
        let mut run = Run::<_, _, _, false> {
            maps: &maps,
            state: &mut state,
            backing: &mut backing,
            clock: &mut clock,
            sink: &mut sink,
            submit: &submit,
            sum: &mut sum,
            limits: Limits::default(),
            budget: 0,
            last_ns: &mut last_ns,
            draws: &mut draws,
            draw_base: 0,
            refusal_base: 0,
            other_skipped_draws: 0,
            checkpoints: &mut VecDeque::new(),
            reported_shader_fault: None,
            trace: None,
            ring: None,
            queues: None,
            yielded: false,
            defer_wait: false,
            memory_blocked: false,
        };
        CHECKPOINT_WORK.with(|n| n.set(0));
        for serial in 1..=512 {
            run.draws
                .as_mut()
                .unwrap()
                .test_seal_checkpoint_interval(serial);
            run.checkpoints.push_back(DrawCheckpoint {
                trace_ib: None,
                trace_ib_count: 0,
                trace_packet_order: 0,
                serial,
                state: run.state.clone(),
                summary: *run.sum,
                log: Log {
                    ctx: 1,
                    submit_id: 1,
                    ib_index: 0,
                    kind: 0,
                    depth: 0,
                    packet_va: 0,
                    opcode: None,
                    action: "draw",
                    selectors: None,
                },
                ib: Ib {
                    va: 0,
                    dwords: 3,
                    kind: 0,
                },
                consumed: None,
            });
            run.prune_checkpoints();
            run.prune_checkpoints(); // the acquire following each draw
            assert_eq!(run.checkpoints.len(), serial as usize);
            assert!(
                CHECKPOINT_WORK.with(|n| n.get()) <= 4 * serial as usize,
                "checkpoint pruning repeatedly scans completed/retained prefixes"
            );
        }
        *run.draws = None;
        run.prune_checkpoints();
        assert!(run.checkpoints.is_empty());
    }

    #[test]
    fn deferred_fault_restores_the_exact_ib_load_identity() {
        struct NullSink;
        impl Sink for NullSink {
            fn event(&mut self, _: Event) {}
            fn log(&mut self, _: Log) {}
        }
        let maps = Mappings::default();
        let mut state = State::default();
        let mut backing = crate::PageImages::default();
        let mut clock = clock::HostClock::default();
        let mut sink = NullSink;
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![],
        };
        let mut sum = Summary::default();
        let mut last_ns = None;
        let mut draws = Some(crate::draw::DrawEngine::default());
        draws.as_mut().unwrap().fault_serial = Some(7);
        let trace = std::cell::RefCell::new(crate::fault_dump::Trace::default());
        trace.borrow_mut().serial = 8;
        trace.borrow_mut().packet_ib = Some(3);
        trace.borrow_mut().packet_ib_count = 4;
        trace.borrow_mut().packet_order = 8;
        let mut checkpoints = VecDeque::new();
        for (serial, trace_ib) in [(7, Some(1)), (8, Some(3))] {
            checkpoints.push_back(DrawCheckpoint {
                trace_ib,
                trace_ib_count: trace_ib.unwrap() + 1,
                trace_packet_order: serial,
                serial,
                state: state.clone(),
                summary: sum,
                log: Log {
                    ctx: 1,
                    submit_id: 1,
                    ib_index: 0,
                    kind: 0,
                    depth: 1,
                    packet_va: 0x8000,
                    opcode: None,
                    action: "draw",
                    selectors: None,
                },
                ib: Ib {
                    va: 0x8000,
                    dwords: 6,
                    kind: 0,
                },
                consumed: None,
            });
        }
        let mut run = Run::<_, _, _, false> {
            maps: &maps,
            state: &mut state,
            backing: &mut backing,
            clock: &mut clock,
            sink: &mut sink,
            submit: &submit,
            sum: &mut sum,
            limits: Limits::default(),
            budget: 0,
            last_ns: &mut last_ns,
            draws: &mut draws,
            draw_base: 0,
            refusal_base: 0,
            other_skipped_draws: 0,
            checkpoints: &mut checkpoints,
            reported_shader_fault: None,
            trace: Some(&trace),
            ring: None,
            queues: None,
            yielded: false,
            defer_wait: false,
            memory_blocked: false,
        };
        run.restore_fault_state();
        assert_eq!(trace.borrow().serial, 7);
        assert_eq!(trace.borrow().packet_ib, Some(1));
        assert_eq!(trace.borrow().packet_ib_count, 2);
        assert_eq!(trace.borrow().packet_order, 7);
        assert_eq!(trace.borrow().packet_va, 0x8000);
    }

    #[test]
    fn command_snapshot_wrapper_forwards_shared_reads_and_guards_ordered_stores() {
        let path =
            std::env::temp_dir().join(format!("opgpu-command-import-{}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(32768).unwrap();
        let mut ram = opgpu_vhost::mem::GuestRam::default();
        ram.add(file.into_raw_fd(), 0, 32768, 0, 0).unwrap();
        let mut inner = crate::vhost::RamBacking(&ram);
        let mut maps = Mappings::default();
        maps.create(7).unwrap();
        maps.map(
            7,
            crate::Map {
                va: 0x10000,
                size: 32768,
                attr: crate::GPU_READ | crate::GPU_WRITE,
                backing: 0,
                backing_offset: 0,
            },
        )
        .unwrap();
        let submit = Submit {
            ctx: 7,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![
                Ib {
                    va: 0x10000,
                    dwords: 1,
                    kind: 0,
                },
                Ib {
                    va: 0x14000,
                    dwords: 1,
                    kind: 0,
                },
            ],
        };
        let original = inner.shared_region(0, 16384, 16384).unwrap();
        let mut commands = CommandBacking::new(&maps, &mut inner, &submit, Limits::default());
        let table = commands
            .shared_regions()
            .expect("wrapper must retain the complete shared-file table");
        assert_eq!(table.len(), 1);
        let forwarded = commands
            .shared_region(0, 16384, 16384)
            .expect("resource reads remain importable, including command aliases");
        assert!(Arc::ptr_eq(&original.file, &forwarded.file));
        assert_eq!(
            (original.offset, original.len),
            (forwarded.offset, forwarded.len)
        );
        assert_eq!(
            commands.shared_write_region(0, 0, 4).unwrap_err(),
            "admitted_root_overlap"
        );
        assert_eq!(
            commands.shared_write_region(0, 16380, 8).unwrap_err(),
            "admitted_root_overlap"
        );
        assert!(
            commands.shared_write_region(0, 4, 16380).is_ok(),
            "adjacent bytes do not overlap root commands"
        );
        assert!(commands.shared_write_region(0, 16388, 4).is_ok());
        // The CPU fallback must preserve the owned future command snapshot.
        let nop = 0x80000000u32.to_le_bytes();
        commands.write(0, 16384, &nop).unwrap();
        assert_eq!(
            commands.roots[1].bytes.as_ref().unwrap().as_ref().unwrap(),
            &nop
        );
    }
}

/// Pure wire-header gate shared with decode-only requirement inspection.
#[inline]
pub(crate) fn packet_header_refusal(header: opgpu_pm4::Header) -> Option<&'static str> {
    let code = header.opcode();
    if header.predicate() || header.reserved_bits() != 0 || header.reset_filter_cam() {
        return Some("predicated/reserved packet header");
    }
    let expected = match code {
        opcode::EVENT_WRITE_EOP => Some(5),
        opcode::DRAW_PREAMBLE => Some(3),
        opcode::LOAD_CONST_RAM | opcode::DUMP_CONST_RAM => Some(4),
        opcode::DMA_DATA => Some(6),
        opcode::INCREMENT_CE_COUNTER
        | opcode::INCREMENT_DE_COUNTER
        | opcode::WAIT_ON_CE_COUNTER
        | opcode::WAIT_ON_DE_COUNTER_DIFF => Some(1),
        opcode::RELEASE_MEM | opcode::WAIT_REG_MEM | opcode::ACQUIRE_MEM => Some(6),
        opcode::INDIRECT_BUFFER | opcode::INDIRECT_BUFFER_CONST | opcode::SET_BASE => Some(3),
        opcode::DRAW_INDEX_2 => Some(5),
        opcode::DRAW_INDEX_OFFSET_2
        | opcode::DRAW_INDIRECT
        | opcode::DRAW_INDEX_INDIRECT
        | opcode::DISPATCH_DIRECT
        | opcode::SURFACE_SYNC => Some(4),
        opcode::CONTEXT_CONTROL
        | opcode::SET_PREDICATION
        | opcode::INDEX_BASE
        | opcode::DRAW_INDEX_AUTO => Some(2),
        opcode::DISPATCH_INDIRECT => {
            // SHADER_TYPE selects CS registers, not the queue/ring ABI.
            // Graphics-queue indirect dispatches also set this bit. Decode
            // both layouts; the execution lane refuses the ring VA form.
            Some(if header.body_len() == 3 { 3 } else { 2 })
        }
        opcode::EVENT_WRITE_EOS => Some(4),
        opcode::INDEX_TYPE
        | opcode::INDEX_BUFFER_SIZE
        | opcode::NUM_INSTANCES
        | opcode::CLEAR_STATE
        | opcode::PFP_SYNC_ME => Some(1),
        _ => None,
    };
    if expected.is_some_and(|n| n != header.body_len()) {
        return Some("incorrect PM4 body length");
    }
    None
}

/// EVENT_WRITE actions admitted by the executor; shared with decode-only gates.
pub(crate) enum EventWriteKind {
    Barrier(&'static str),
    PipelineStats,
}

#[inline]
pub(crate) fn event_write_kind(
    event_type: u8,
    event_index: u8,
    reserved: u32,
) -> Option<EventWriteKind> {
    // Linux sid.h EVENT_INDEX/INV_L2 and Mesa VGT_EVENT_TYPE;
    // Mesa's event_write emits index 4 for partial flushes and 0
    // for other simple events. SI additionally defines index 7
    // for CACHE_FLUSH/CACHE_FLUSH_AND_INV with optional INV_L2.
    // GFX7 CB/DB metadata flushes also use index 7 (ln7 witness),
    // without INV_L2. Do not extend that alias to other events.
    Some(EventWriteKind::Barrier(
        match (event_type, event_index, reserved) {
            // Finish prior CS, VS or PS work. The Vulkan backend uses
            // one ordered stream; a full dependency is conservative.
            (0x07, 4, 0) => "event_cs_partial_flush",
            (0x0f, 4, 0) => "event_vs_partial_flush",
            (0x10, 4, 0) => "event_ps_partial_flush",
            // Publish CB/DB data, invalidating caches for 0x16. The
            // backend's publication path resolves both attachments;
            // native consumers get its ordinary Vulkan dependencies.
            (0x06 | 0x16, 0, 0) | (0x06 | 0x16, 7, 0 | 0x0010_0000) => "event_cache_flush",
            // Drain vertex/primitive work before changing VGT state.
            (0x24, 0, 0) => "event_vgt_flush",
            // DB data+metadata; DB metadata only; CB metadata only;
            // CB pixel data only. Publishing all attachment planes is
            // stronger than these individual hardware cache actions.
            (0x2a | 0x2c | 0x2e | 0x31, 0, 0) => "event_attachment_flush",
            (0x2c | 0x2e, 7, 0) => "event_attachment_flush",
            // Mesa si_barrier.c PIPELINESTAT_START/STOP.
            (0x19 | 0x1a, 0, 0) => return Some(EventWriteKind::PipelineStats),
            _ => return None,
        },
    ))
}

/// Packet form admission without memory reads, waits, publication or execution.
/// Each live branch invokes this at its original validation point, preserving
/// flush/fault ordering; the inventory can use it after another packet refused.
#[inline]
pub(crate) fn packet_form_refusal(kind: u32, op: Op<'_>, body_len: usize) -> Option<&'static str> {
    match op {
        Op::SetReg(s)
            if s.reserved != 0
                || (s.index != 0
                    && !(s.window == opgpu_pm4::Window::Uconfig
                        && s.offset == 0x242
                        && s.index == 1)) =>
        {
            Some("unsupported indexed register write")
        }
        Op::SetPredication { addr_lo, control } if kind != 0 || addr_lo != 0 || control != 0 => {
            Some("unsupported SET_PREDICATION engine/address/control")
        }
        Op::EventWrite {
            reserved,
            event_type,
            event_index,
            addr,
        } if kind != 0
            || addr.is_some()
            || body_len != 1
            || event_write_kind(event_type, event_index, reserved).is_none() =>
        {
            Some("unsupported EVENT_WRITE engine/control/event")
        }
        Op::DrawPreamble { .. } if kind != 0 => Some("DRAW_PREAMBLE on CE"),
        Op::LoadConstRam {
            addr,
            dwords,
            offset,
        } if kind != 1 || addr & 31 != 0 || offset & 31 != 0 || dwords & 7 != 0 => {
            Some("invalid LOAD_CONST_RAM engine/alignment")
        }
        Op::WriteConstRam { .. } if kind != 1 => Some("WRITE_CONST_RAM on DE"),
        Op::DumpConstRam { control, addr, .. }
            if kind != 1
                || control & !0x0600_ffff != 0
                || (control >> 25) & 3 == 3
                || addr & 3 != 0 =>
        {
            Some("invalid DUMP_CONST_RAM engine/control/address")
        }
        Op::IncrementCeCounter { control } if kind != 1 || control > 1 => {
            Some("unsupported INCREMENT_CE_COUNTER engine/control")
        }
        Op::IncrementDeCounter if kind != 0 => Some("INCREMENT_DE_COUNTER on CE"),
        Op::WaitOnCeCounter { control } if kind != 0 || control & !0x0800_0003 != 0 => {
            Some("unsupported WAIT_ON_CE_COUNTER engine/control")
        }
        Op::WaitOnDeCounterDiff { .. } if kind != 1 => Some("WAIT_ON_DE_COUNTER_DIFF on DE"),
        Op::EndOfPipe(e)
            if kind == 1
                || e.sel & !0xe303_0000 != 0
                || e.dst_sel() > 1
                || !matches!(e.int_sel(), 0 | 2)
                || !matches!(e.data_sel(), 0 | 1 | 2 | 4)
                || (e.data_sel() == 0 && e.int_sel() != 0) =>
        {
            Some("unsupported EOP selectors/engine")
        }
        Op::WriteData(w)
            if !matches!(w.dst_sel(), 1 | 2 | 5)
                || w.data.is_empty()
                || w.engine_sel() > 2
                || (w.engine_sel() == 2 && kind != 1)
                || w.control & !0xc611_0f00 != 0 =>
        {
            Some("unsupported WRITE_DATA destination/engine/control")
        }
        Op::WaitRegMem(w)
            if w.mem_space() != 1
                || w.operation() != 0
                || w.control & !0x137 != 0
                || w.function() == opgpu_pm4::packet::Compare::Reserved =>
        {
            Some("unsupported WAIT_REG_MEM control")
        }
        Op::DrawIndex2 { .. }
        | Op::DrawIndexOffset2 { .. }
        | Op::DrawIndexAuto { .. }
        | Op::DrawIndirect { .. }
            if kind == 1 =>
        {
            Some("draw/dispatch on constant engine")
        }
        Op::DispatchDirect { .. } | Op::DispatchIndirect { .. } if kind == 1 => {
            Some("dispatch on constant engine")
        }
        Op::EndOfShader(e)
            if kind != 0
                || e.event & !0x0f3f != 0
                || e.event_index() != 6
                || !matches!(e.event_type(), 0x2f | 0x30)
                || e.reserved != 0 =>
        {
            Some(EOS_FORM_REFUSAL)
        }
        // Mesa sid.h EOS_DATA_SEL_GDS=1, EOS_DATA_SEL_VALUE_32BIT=2. There is
        // no GDS or append-counter model; only the scalar fence is admitted.
        Op::EndOfShader(e) if e.data_sel != 2 => Some("unsupported EVENT_WRITE_EOS data_sel"),
        Op::DmaData(d) => dma_form_refusal(kind, d),
        Op::Jump(j)
            if j.swap() != 0
                || j.pre_ena()
                || j.control & !0x0f9f_ffff != 0
                || j.base_hi & !0xff != 0 =>
        {
            Some("unsupported IB swap/preemption/control/address")
        }
        Op::Other { .. } | Op::Unknown { .. } | Op::Short { .. } => {
            Some("unsupported packet layout/opcode")
        }
        _ => None,
    }
}

const EOS_FORM_REFUSAL: &str = "unsupported EVENT_WRITE_EOS engine/control/event";

#[inline]
pub(crate) fn dma_form_refusal(kind: u32, d: opgpu_pm4::packet::DmaData) -> Option<&'static str> {
    let register_dst = d.dst_sel() == 0 && d.das();
    let read_tags = register_dst && d.dst() == 0x3022c && d.daic();
    if kind != 0
        || d.control & !0xee30_e001 != 0
        || d.src_cache_policy() == 3
        || d.dst_cache_policy() == 3
        || !matches!(d.src_sel(), 0 | 2 | 3)
        || !matches!(d.dst_sel(), 0 | 3)
        || (d.src_sel() == 0 && d.sas())
        || (register_dst && !read_tags)
        || d.command & 0x8000_0000 != 0
        || d.src_swap() != 0
        || d.dst_swap() != 0
    {
        Some("unsupported DMA_DATA engine/control/address space/swap")
    } else {
        None
    }
}
