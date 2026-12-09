// SPDX-License-Identifier: BSD-2-Clause
//! Bounded command/event framing on the existing single virtqueue.
//! Commands are readable-only; event receives are writable-only. PING/SUM keep
//! their paired request/reply chains. A used command is not a SUBMIT_ACK.
use crate::{
    clock::{Clock, HostClock},
    dump, Backing, Event, Fault, Log, Runtime, Sink,
};
use opgpu_vhost::{
    mem::GuestRam,
    proto::{self, Header},
    virtq::{Buf, Queue},
    Backend,
};
use opgpu_vulkan::trace::{self, Connection, Request, Scope};
use opgpu_vulkan::{profile_eprintln, profile_println};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        atomic::{fence, Ordering},
        Arc, Mutex, OnceLock,
    },
};

pub const MAX_EVENTS: usize = 16_384;
pub const MAX_COMMAND: usize = 16 + 32 + 128 * 16;
/// Profiling identities kept to suppress duplicate cadence lines, bounded to
/// about 256 * MAX_COMMAND bytes. Executed requests log exactly once (cached
/// replays never log). A rejected request logs once while its identity is among
/// the last 256 profiled ones; a stream of more distinct rejections can log a
/// retransmitted rejection again. Requests the virtqueue drops before parsing
/// (outside 16..=MAX_COMMAND bytes) are not logged. Diagnostics only: error
/// counts are a lower bound in those cases.
const PROFILED_IDENTITIES: usize = 256;
const FLIP_GRACE: std::time::Duration = std::time::Duration::from_millis(1);

fn submit_profile_line(bytes: &[u8], t_us: u128, execute_us: u128, ok: bool) -> Option<String> {
    let ctx = u32::from_le_bytes(bytes.get(16..20)?.try_into().ok()?);
    let submit = u64::from_le_bytes(bytes.get(24..32)?.try_into().ok()?);
    let flip_token = u64::from_le_bytes(bytes.get(32..40)?.try_into().ok()?);
    let result = if ok { "ok" } else { "error" };
    Some(format!("opgpu: phase=submit ctx={ctx} submit={submit} flip_token={flip_token} t_us={t_us} execute_us={execute_us} result={result}"))
}

fn flip_profile_line(bytes: &[u8], t_us: u128, flip_us: u128, ok: bool) -> Option<String> {
    let ctx = u32::from_le_bytes(bytes.get(16..20)?.try_into().ok()?);
    let port = u32::from_le_bytes(bytes.get(20..24)?.try_into().ok()?);
    let index = u32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?);
    let mode = u32::from_le_bytes(bytes.get(28..32)?.try_into().ok()?);
    let submit = u64::from_le_bytes(bytes.get(40..48)?.try_into().ok()?);
    let result = if ok { "ok" } else { "error" };
    Some(format!("opgpu: phase=flip ctx={ctx} port={port} index={index} mode={mode} submit={submit} t_us={t_us} flip_us={flip_us} result={result}"))
}

/// Logical guest-RAM aperture (backing 0). Every access revalidates the current
/// SET_MEM_TABLE; the worker holds its read lock for this entire borrowed call.
pub struct RamBacking<'a>(pub &'a GuestRam);
impl Backing for RamBacking<'_> {
    fn cpu_memory_wait(&self) {
        opgpu_vhost::write_tracking::cpu_memory_wait();
    }

    fn submit_ingress(&mut self) -> Result<(), Fault> {
        opgpu_vhost::write_tracking::ingress(self.0);
        Ok(())
    }
    fn generation(&self, id: u32, off: u64, len: usize) -> Result<Option<u64>, String> {
        if !opgpu_vhost::write_tracking::enabled() {
            return Ok(None);
        }
        self.check(id, off, len, false)?;
        Ok(opgpu_vhost::write_tracking::generation_checked(
            self.0, off, len,
        ))
    }
    fn gpu_input_epoch(&self, spans: &[(u32, u64, usize)]) -> Option<(u64, u64)> {
        opgpu_vhost::write_tracking::gpu_input_epoch(spans)
    }
    fn gpu_input_unchanged(&self, epoch: (u64, u64), spans: &[(u32, u64, usize)]) -> Option<bool> {
        opgpu_vhost::write_tracking::gpu_input_unchanged(epoch, spans)
    }
    fn revision(&self) -> Option<u64> {
        opgpu_vhost::write_tracking::revision()
    }
    fn changes_since(&self, rev: u64) -> Option<Vec<(u32, u64, u64)>> {
        opgpu_vhost::write_tracking::changes_since(rev)
    }
    fn begin_gpu_write(
        &self,
        spans: &[(u32, u64, usize)],
    ) -> Option<opgpu_vhost::write_tracking::GpuWriteGuard> {
        opgpu_vhost::write_tracking::begin_gpu_write(spans)
    }

    fn gpu_publication(&self) -> bool {
        true
    }

    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        if opgpu_vhost::write_tracking::check_active() {
            return None;
        }
        Some(
            self.0
                .regions
                .iter()
                .filter_map(|r| {
                    let (file, region_offset, region_len) = r.shared_metadata()?;
                    let offset = region_offset;
                    Some((
                        0,
                        r.gpa,
                        opgpu_vulkan::SharedRegion {
                            file,
                            region_offset,
                            region_len,
                            offset,
                            len: 1,
                        },
                    ))
                })
                .collect(),
        )
    }

    fn shared_region(&self, id: u32, off: u64, len: usize) -> Option<opgpu_vulkan::SharedRegion> {
        if id != 0 || opgpu_vhost::write_tracking::check_active() {
            return None;
        }
        let (file, region_offset, region_len, offset) = self.0.shared_file(off, len)?;
        Some(opgpu_vulkan::SharedRegion {
            file,
            region_offset,
            region_len,
            offset,
            len,
        })
    }

    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        self.check(id, off, out.len(), false)?;
        self.0.read_changed(off, out)
    }

    fn check(&self, id: u32, off: u64, n: usize, _: bool) -> Result<(), String> {
        if id != 0 {
            return Err("only logical RAM backing 0 is supported".into());
        }
        self.0.check(off, n)
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.check(id, off, out.len(), false)?;
        self.0.read(off, out)
    }
    fn write(&mut self, id: u32, off: u64, data: &[u8]) -> Result<(), String> {
        self.check(id, off, data.len(), true)?;
        self.0.write(off, data)?;
        Ok(())
    }
    fn read_acquire(&self, spans: &[(u32, u64, usize)], out: &mut [u8]) -> Result<(), String> {
        let &(id, base, _) = spans.first().ok_or("empty acquire mapping")?;
        let mut at = 0;
        for &(part_id, off, n) in spans {
            if part_id != id || off != base + at as u64 {
                return Err("acquire scalar crosses discontiguous physical mappings".into());
            }
            self.check(part_id, off, n, false)?;
            at += n;
        }
        if at != out.len() {
            return Err("acquire mapping size mismatch".into());
        }
        self.0.read_acquire(base, out)
    }
    fn write_release(&mut self, spans: &[(u32, u64, usize)], data: &[u8]) -> Result<(), String> {
        let mut at = 0;
        let &(id, base, _) = spans.first().ok_or("empty completion mapping")?;
        for &(part_id, off, n) in spans {
            if part_id != id || off != base + at as u64 {
                return Err("completion scalar crosses discontiguous physical mappings".into());
            }
            self.check(part_id, off, n, true)?;
            at += n;
        }
        if at != data.len() {
            return Err("completion mapping size mismatch".into());
        }
        self.0.write_release(base, data)?;
        trace::mark("scalar_publication", "");
        Ok(())
    }
    fn publish(&mut self) -> Result<(), String> {
        fence(Ordering::Release);
        trace::mark("publication", "");
        Ok(())
    }
}
type Frames = Arc<Vec<Vec<u8>>>;
type SharedResult = Arc<OnceLock<Frames>>;
struct Executed {
    seq: u32,
    command: Vec<u8>,
    frames: SharedResult,
}
enum Admission {
    Execute,
    Reply(Vec<Vec<u8>>),
    Replay(Frames),
    Waiting(SharedResult),
}
struct Command {
    received_us: u128,
    head: u16,
    bytes: Vec<u8>,
    request: Option<Request>,
    admission: Admission,
}
// One retained command head per blocked graphics context. Only synchronized
// MAP/DOORBELL ingress may pass it; retries never renew the absolute deadline.
struct PendingWait {
    head: u16,
    bytes: Vec<u8>,
    frames: Vec<Vec<u8>>,
    deadline: std::time::Instant,
    poll_at: std::time::Instant,
    ready: bool,
}
const MEMORY_WAIT_POLL: std::time::Duration = std::time::Duration::from_millis(1);
const MEMORY_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

struct PendingFlip {
    head: u16,
    bytes: Vec<u8>,
}

// Counters replace per-packet I/O on the queue worker. Error details have a
// connection-wide budget; --verbose restores the diagnostic event stream.
#[derive(Default, Debug)]
struct Diagnostics {
    commands: u64,
    submits: u64,
    events: u64,
    errors: u64,
    packets: u64,
    execute_us: u128,
    execute_max_us: u128,
    execute_hist: [u64; 8], // <= 50,100,250,500,1000,5000,10000 us, then overflow
    queue_high: usize,
    display_wait_us: u128,
    display_flips: u64,
    other_ctx_exec_in_tail: u64,
}
impl Diagnostics {
    fn execution(&mut self, us: u128) {
        self.submits += 1;
        self.execute_us += us;
        self.execute_max_us = self.execute_max_us.max(us);
        let bucket = [50, 100, 250, 500, 1000, 5000, 10000]
            .iter()
            .position(|&bound| us <= bound)
            .unwrap_or(7);
        self.execute_hist[bucket] += 1;
    }
    fn error_detail(&mut self, verbose: bool) -> bool {
        self.errors += 1;
        verbose || self.errors <= 8
    }
    fn summary_due(&self) -> bool {
        self.commands.is_multiple_of(4096)
    }
}
struct Events<'a> {
    events: Vec<Event>,
    verbose: bool,
    packets: u64,
    capture_ib_faults: bool,
    ib_faults: Vec<crate::executor::IbFault>,
    label_writes: Vec<crate::executor::LabelWrite>,
    ring_capture: Option<&'a mut crate::capture::Capture>,
    log_us: u64,
}
impl Sink for Events<'_> {
    fn label_write(&mut self, write: crate::executor::LabelWrite) {
        self.label_writes.push(write);
    }
    fn observe_ib_faults(&self) -> bool {
        self.capture_ib_faults
    }
    fn ib_fault(&mut self, fault: crate::executor::IbFault) {
        self.ib_faults.push(fault);
    }
    fn ring_ib(&mut self, ib: crate::executor::RingIb<'_>) {
        if let Some(capture) = &mut self.ring_capture {
            if let Err(error) = capture.ring_ibs(&[ib]) {
                profile_eprintln!("opgpu: compute ring IB capture failed: {error}");
            }
        }
    }
    fn event(&mut self, event: Event) {
        self.events.push(event);
    }
    fn log(&mut self, log: Log) {
        self.packets += 1;
        if self.verbose
            && matches!(
                log.action,
                "skipped_no_draw" | "fault" | "cpu_shared_memory_barrier"
            )
        {
            let started = std::time::Instant::now();
            profile_println!("opgpu: {log:?}");
            self.log_us += started.elapsed().as_micros() as u64;
        }
    }
}

/// Diagnostic threshold, never a work limit or a reason to skip/complete work.
pub const PIPELINE_COMPILE_WARN_THRESHOLD: u64 = 8;

pub struct Session<C = HostClock> {
    // Drop/join the display writer before runtime authority and the presenter.
    display: crate::display_scheduler::Scheduler,
    pub runtime: Runtime,
    pub pad: Option<opgpu_vhost::pad::Source>,
    pub capture: Option<crate::capture::Capture>,
    pub verbose: bool,
    pub presenter: Option<crate::scanout::Presenter>,
    pids: BTreeMap<u32, u32>,
    diagnostics: Diagnostics,
    clock: C,
    profile_sync: bool,
    cpu_depth_stencil_tiling: bool,
    immediate_htile: bool,
    profiled: BTreeSet<Vec<u8>>,
    profiled_order: VecDeque<Vec<u8>>,
    event_seq: u32,
    admission: Mutex<proto::Dedup>,
    history: VecDeque<Executed>,
    pending: VecDeque<Vec<u8>>,
    receives: VecDeque<(u16, Vec<Buf>)>,
    commands: VecDeque<Command>,
    flips: BTreeMap<u32, PendingFlip>,
    waits: BTreeMap<u32, PendingWait>,
    display_completions: VecDeque<crate::display_scheduler::Completion>,
    pending_head: Option<u16>,
    flip_grace: Option<(u32, std::time::Instant)>,
    // One terminal successful submit per context, until its dependent FLIP.
    submit_tails: BTreeMap<u32, (u64, u64)>,
    #[cfg(test)]
    policy_interleave: Option<Box<dyn FnOnce() + Send>>,
    lifecycle: Option<std::sync::Arc<Connection>>,
    pending_trace: Option<Request>,
}
impl<C: Clock> Session<C> {
    pub fn new(clock: C) -> Self {
        let mut runtime = Runtime::default();
        // Bound event traffic independently of work. R10 submit 564 has 16,493
        // root dwords but only 81 labels: charging state/NOP dwords against
        // event slots falsely withheld its final interrupt. The executor checks
        // this label limit before each store, leaving one completion/Error slot.
        // Cache 64 bounded results with original sequences; never truncate them.
        runtime.limits.max_labels = MAX_EVENTS as u64 - 1;
        Self {
            runtime,
            pad: None,
            capture: None,
            verbose: false,
            presenter: None,
            pids: BTreeMap::new(),
            diagnostics: Diagnostics::default(),
            clock,
            profile_sync: std::env::var_os("OPGPU_PROFILE_SYNC").is_some(),
            cpu_depth_stencil_tiling: std::env::var_os("OPGPU_CPU_DEPTH_STENCIL_TILING").is_some(),
            immediate_htile: std::env::var_os("OPGPU_IMMEDIATE_HTILE").is_some(),
            profiled: BTreeSet::new(),
            profiled_order: VecDeque::new(),
            event_seq: 0,
            admission: Mutex::new(proto::Dedup::default()),
            history: VecDeque::new(),
            pending: VecDeque::new(),
            receives: VecDeque::new(),
            commands: VecDeque::new(),
            display: crate::display_scheduler::Scheduler::new(),
            flips: BTreeMap::new(),
            waits: BTreeMap::new(),
            display_completions: VecDeque::new(),
            lifecycle: Connection::new(std::env::var_os("OPGPU_PROFILE_LIFECYCLE").is_some()),
            pending_trace: None,
            pending_head: None,
            flip_grace: None,
            submit_tails: BTreeMap::new(),
            #[cfg(test)]
            policy_interleave: None,
        }
    }
    pub fn pending_events(&self) -> usize {
        self.pending.len()
    }
    pub fn event_sequence(&self) -> u32 {
        self.event_seq
    }
    fn error(seq: u32, ctx: u32, submit_id: u64, code: u32) -> Vec<Vec<u8>> {
        vec![proto::error(seq, ctx, submit_id, code).to_vec()]
    }
    /// Reserve/remember before execution. Synchronous core execution under the
    /// session lock is its in-flight state: duplicates cannot enter it twice.
    pub fn command(&mut self, ram: &GuestRam, bytes: &[u8]) -> Vec<Vec<u8>> {
        let _logs = opgpu_vulkan::profile_log::Batch::new();
        let request = self.lifecycle.as_ref().and_then(|c| c.request(bytes));
        if let Some(r) = &request {
            r.emit("ingress", "");
        }
        self.command_traced(ram, bytes, request, None, None, None)
    }
    fn command_traced(
        &mut self,
        ram: &GuestRam,
        bytes: &[u8],
        request: Option<Request>,
        admission: Option<Admission>,
        async_head: Option<u16>,
        received_us: Option<u128>,
    ) -> Vec<Vec<u8>> {
        let dispatch_us = received_us.map(|_| self.clock.elapsed_ns() / 1000);
        let _scope = request.clone().map(Scope::enter);
        let mut completion = Some((0, false)); // Rejections perform no execution.
        let frames = self.command_frames(ram, bytes, &mut completion, admission, async_head);
        // Cadence timestamps drive dev readiness and FPS in both modes. This
        // logs once per submit/flip and never introduces a GPU profiling wait.
        if !self.profiled.contains(bytes) {
            if let Some((elapsed_us, ok)) = completion {
                let ty = bytes
                    .get(6..8)
                    .map(|b| u16::from_le_bytes(b.try_into().unwrap()));
                // Live flip_us measures validation/enqueue on this worker.
                // Display pacing is reported separately at semantic completion.
                // The synchronous command/replay helper still includes its wait.
                let line = match ty {
                    Some(0x30) => {
                        submit_profile_line(bytes, self.clock.elapsed_ns() / 1000, elapsed_us, ok)
                    }
                    Some(0x31) => {
                        flip_profile_line(bytes, self.clock.elapsed_ns() / 1000, elapsed_us, ok)
                    }
                    _ => None,
                };
                if let Some(line) = line {
                    // Keep exact identities, independently of replay eviction: even
                    // malformed requests may be retransmitted. Bounded FIFO.
                    if self.profiled.insert(bytes.to_vec()) {
                        self.profiled_order.push_back(bytes.to_vec());
                        while self.profiled_order.len() > PROFILED_IDENTITIES {
                            if let Some(old) = self.profiled_order.pop_front() {
                                self.profiled.remove(&old);
                            }
                        }
                        // Distinguish time awaiting a guest submission from
                        // backend queueing and execution when diagnosing tails.
                        if let (Some(received_us), Some(dispatch_us)) = (received_us, dispatch_us) {
                            profile_println!("{line} received_us={received_us} dispatch_us={dispatch_us} queue_us={}",
                                dispatch_us.saturating_sub(received_us));
                        } else {
                            profile_println!("{line}");
                        }
                    }
                }
            }
        }
        if completion.is_none() {
            trace::mark("replay", "");
        }
        if request.is_some() {
            for frame in &frames {
                if let Ok(h) = Header::parse(frame) {
                    trace::fields("event_ready", || {
                        format!("event_seq={} event_type={:#x}", h.seq, h.ty)
                    });
                }
            }
        }
        if async_head.is_some() && self.flips.values().any(|f| f.bytes == bytes) {
            return frames; // The display thread owns semantic completion now.
        }
        trace::fields("request_end", || {
            format!("events={} replay={}", frames.len(), completion.is_none())
        });
        // Start after summary formatting, just before publishing completion.
        // Replays, failures and younger submits in an existing grace cannot
        // renew it and keep independent contexts waiting indefinitely.
        if async_head.is_some()
            && matches!(completion, Some((_, true)))
            && Header::parse(bytes).is_ok_and(|h| h.ty == proto::SUBMIT)
            && self.flip_grace.is_none()
            && u64::from_le_bytes(bytes[32..40].try_into().unwrap()) != 0
        {
            let ctx = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
            self.flip_grace = Some((ctx, self.display.now() + FLIP_GRACE));
        }
        frames
    }
    /// Check fixed fields and variable-array framing before reserving identity.
    /// Runtime validation still decides field values and authority at dispatch.
    fn valid_framing(ty: u16, body: &[u8]) -> bool {
        match ty {
            0x10 => body.len() == 12 && body[8..12] == 0u32.to_le_bytes(),
            0x33 | 0x41 => body.len() == 12,
            0x11 => body.len() == 4,
            0x20 => body.len() == 36,
            0x21 | 0x42 => body.len() == 20,
            0x22 => body.len() == 24,
            0x32 => body.len() == 48,
            0x34 => body.len() == 8,
            0x40 => body.len() == 40,
            0x31 => matches!(body.len(), 32 | 48),
            0x30 => body.get(28..32).is_some_and(|count| {
                let count = u32::from_le_bytes(count.try_into().unwrap()) as usize;
                count <= 128 && body.len() == 32 + count * 16
            }),
            _ => true, // Unsupported commands retain their ordinary error.
        }
    }
    fn reserve_command(&mut self, bytes: &[u8]) -> Admission {
        let h = match Header::parse(bytes) {
            Ok(h) => h,
            Err(_) => {
                if bytes.len() >= 16 && bytes[..4] == proto::MAGIC.to_le_bytes() {
                    return Admission::Reply(Self::error(
                        u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
                        0,
                        0,
                        proto::E_BAD_MESSAGE,
                    ));
                }
                return Admission::Reply(Vec::new());
            }
        };
        let ctx = bytes
            .get(16..20)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .unwrap_or(0);
        let submit_id = if h.ty == 0x30 {
            bytes
                .get(24..32)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .unwrap_or(0)
        } else {
            0
        };
        if h.version != 1
            || bytes.len() != 16 + h.length as usize
            || bytes.len() > MAX_COMMAND
            || !Self::valid_framing(h.ty, &bytes[16..])
            || !self.admission.lock().unwrap().admit(h.seq)
        {
            return Admission::Reply(Self::error(h.seq, ctx, submit_id, proto::E_BAD_MESSAGE));
        }
        if let Some(old) = self.history.iter().find(|old| old.seq == h.seq) {
            if old.command == bytes {
                return match old.frames.get() {
                    Some(frames) => Admission::Replay(frames.clone()),
                    None => Admission::Waiting(old.frames.clone()),
                };
            } else {
                return Admission::Reply(Self::error(h.seq, ctx, submit_id, proto::E_BAD_MESSAGE));
            }
        }
        if self
            .history
            .back()
            .is_some_and(|old| h.seq.wrapping_sub(old.seq) as i32 <= 0)
        {
            return Admission::Reply(Self::error(h.seq, ctx, submit_id, proto::E_STALE));
        }
        self.history.push_back(Executed {
            seq: h.seq,
            command: bytes.to_vec(),
            frames: Arc::new(OnceLock::new()),
        });
        Admission::Execute
    }
    fn trim_history(&mut self) {
        // In-flight reservations are additionally bounded by owned ring heads.
        // Malformed queued requests must not evict a completed replay result.
        while self
            .history
            .iter()
            .filter(|old| old.frames.get().is_some())
            .count()
            > 64
        {
            let Some(i) = self
                .history
                .iter()
                .position(|old| old.frames.get().is_some())
            else {
                break;
            };
            self.history.remove(i);
        }
    }
    fn set_frames(&mut self, seq: u32, frames: Vec<Vec<u8>>) {
        self.history
            .iter()
            .find(|old| old.seq == seq)
            .expect("reserved request")
            .frames
            .set(Arc::new(frames))
            .expect("result completed once");
    }
    fn remember_frames(&mut self, seq: u32, frames: Vec<Vec<u8>>) {
        self.set_frames(seq, frames);
        self.trim_history();
    }
    fn command_frames(
        &mut self,
        ram: &GuestRam,
        bytes: &[u8],
        completion: &mut Option<(u128, bool)>,
        admission: Option<Admission>,
        async_head: Option<u16>,
    ) -> Vec<Vec<u8>> {
        let h = match Header::parse(bytes) {
            Ok(h) => h,
            Err(_) => {
                if bytes.len() >= 16 && bytes[..4] == proto::MAGIC.to_le_bytes() {
                    return Self::error(
                        u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
                        0,
                        0,
                        proto::E_BAD_MESSAGE,
                    );
                }
                return Vec::new();
            }
        };
        let ctx = bytes
            .get(16..20)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .unwrap_or(0);
        let submit_id = if h.ty == 0x30 {
            bytes
                .get(24..32)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .unwrap_or(0)
        } else {
            0
        };
        match admission.unwrap_or_else(|| self.reserve_command(bytes)) {
            Admission::Execute => {}
            Admission::Reply(frames) => return frames,
            Admission::Replay(frames) => {
                *completion = None;
                return (*frames).clone();
            }
            Admission::Waiting(result) => {
                *completion = None;
                // Queue dispatch waits for publication. The synchronous helper
                // may also inspect a duplicate while its live flip is pending.
                return result
                    .get()
                    .map_or_else(Vec::new, |frames| frames.as_ref().clone());
            }
        }
        self.diagnostics.commands += 1;
        if h.ty == proto::SUBMIT {
            self.submit_tails.remove(&ctx);
            for (&owner, (_, count)) in &mut self.submit_tails {
                if owner != ctx {
                    *count += 1;
                }
            }
        }
        if self.verbose && matches!(h.ty, 0x31 | 0x40) {
            profile_println!(
                "opgpu: request_seq={} display_command={:#x} ctx={ctx} body={:02x?}",
                h.seq,
                h.ty,
                &bytes[20..]
            );
        }
        let capture_publication = if self.capture.is_some() {
            if let Some(engine) = &mut self.runtime.lane.draws {
                engine.flush_for(
                    "byte_capture",
                    &self.runtime.device.mappings,
                    &mut RamBacking(ram),
                )
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };
        let captured_mode =
            if self.capture.is_some() {
                self.runtime.lane.draws.as_mut().map(|engine| {
                    std::mem::replace(&mut engine.mode, crate::draw::GpuMode::Faithful)
                })
            } else {
                None
            };
        if let Some(capture) = &mut self.capture {
            if let Err(error) = capture.observe(&self.runtime, &RamBacking(ram), bytes) {
                if self.diagnostics.error_detail(self.verbose) {
                    profile_eprintln!("opgpu: IB capture failed: {error}");
                }
            }
        }
        let previous_policy = if h.ty == 0x42 {
            Some(self.runtime.scanout_policy_revision())
        } else {
            None
        };
        if let Some(d) = &mut self.runtime.lane.draws {
            d.verbose = self.verbose;
            d.profile_other = self.profile_sync;
            d.profile_sync = self.profile_sync;
            d.cpu_depth_stencil_tiling = self.cpu_depth_stencil_tiling;
            d.immediate_htile = self.immediate_htile;
            if h.ty == 0x30 {
                // A SUBMIT rejected while decoding never reaches begin_submit;
                // do not report the previous batch's range counts for it.
                d.mirror_normalized_ranges_per_draw.clear();
            }
        }
        let normal_before = (!self.profile_sync && h.ty == proto::SUBMIT)
            .then(|| {
                self.runtime
                    .lane
                    .draws
                    .as_ref()
                    .map(|d| (d.executed, d.pipeline_stats()))
            })
            .flatten();
        let draw_before = self
            .runtime
            .lane
            .draws
            .as_ref()
            .filter(|_| self.profile_sync && h.ty == proto::SUBMIT)
            .map(|d| {
                (
                    d.phase_stats(),
                    d.heap_stats,
                    d.pipeline_stats(),
                    d.mirror_stats,
                    d.sync_points,
                    d.mirror_uploaded_bytes,
                    d.resource_drains,
                    d.executed,
                    d.host_stats(),
                    d.other_stats(),
                    self.profile_sync.then(|| d.prep_stats()),
                    d.host_import_stats(),
                    d.sync_reasons.clone(),
                    d.surface_stats(),
                    [
                        d.clean_drops,
                        d.immediate_draws,
                        d.reloads_same_surface,
                        d.feedback_retries,
                        d.target_loads,
                        d.target_readbacks,
                        d.read_set_bytes,
                        d.read_set_attachment_bytes,
                        d.deferred_htile_draws,
                    ],
                    d.overlap_us,
                )
            });
        let old_residency = self
            .runtime
            .lane
            .draws
            .as_ref()
            .filter(|_| self.profile_sync && h.ty == proto::SUBMIT)
            .map(|d| d.resident_stats.clone());
        let execute_start = std::time::Instant::now();
        let labels_before = self.runtime.flip_label_stats();
        trace::mark("execution_start", "");
        // A byte-capture publication fault is reported through the ordinary
        // error path below; it never schedules a display job.
        if let Some(head) =
            async_head.filter(|_| h.ty == proto::FLIP && capture_publication.is_ok())
        {
            if self.schedule_flip(ram, bytes, head).is_ok() {
                self.finish_submit_tail(ctx, bytes);
                if let (Some(mode), Some(engine)) = (captured_mode, &mut self.runtime.lane.draws) {
                    engine.mode = mode;
                }
                trace::mark("execution_end", "result=ok display=pending");
                *completion = Some((execute_start.elapsed().as_micros(), true));
                return Vec::new();
            }
            // Reuse the ordinary error framing and profiling below. A rejected
            // FLIP performs no wait or scalar publication on either path.
        }
        // Policy mutation, pending-job permissions and presenter invalidation
        // share the same gate as display completion. Destroy/unregister can also
        // change selection; revocations use the same lock order.
        let mut policy_gate = matches!(h.ty, 0x11 | 0x21 | 0x22 | 0x40 | 0x41 | 0x42)
            .then(|| self.display.policy_gate());
        // Read-only presentation has its own RAM snapshot. Retiring mappings
        // must drain just the memory read, never disk I/O or window work.
        if matches!(h.ty, 0x11 | 0x21 | 0x22 | 0x40 | 0x41) {
            if let Some(presenter) = &mut self.presenter {
                presenter.invalidate();
            }
        }
        // Yield only on the live queue, whose command head can be retained.
        // Synchronous replay keeps its original bounded failure contract.
        self.runtime.defer_waits = async_head.is_some()
            && !self
                .waits
                .get(&ctx)
                .is_some_and(|w| std::time::Instant::now() >= w.deadline);
        let saved_rounds = self.runtime.limits.queue_wait_rounds;
        if async_head.is_some() && !self.runtime.defer_waits {
            self.runtime.limits.queue_wait_rounds = 0;
        }
        let mut events = Events {
            events: Vec::new(),
            verbose: self.verbose,
            packets: 0,
            capture_ib_faults: self.capture.is_some(),
            ib_faults: Vec::new(),
            label_writes: Vec::new(),
            ring_capture: self.capture.as_mut(),
            log_us: 0,
        };
        let result = if let Err(fault) = capture_publication {
            Err(fault)
        } else if matches!(
            h.ty,
            0x10 | 0x11
                | 0x20
                | 0x21
                | 0x22
                | 0x30
                | 0x31
                | 0x32
                | 0x33
                | 0x34
                | 0x40
                | 0x41
                | 0x42
        ) {
            dump::execute_message(
                &mut self.runtime,
                &mut RamBacking(ram),
                bytes,
                &mut self.clock,
                &mut events,
            )
        } else {
            Err(Fault::BadMessage("unsupported live command".into()))
        };
        // Ring records were selected and charged synchronously while their
        // execution bytes were borrowed; no response-wide snapshots remain.
        let events: Events<'static> = Events {
            ring_capture: None,
            ..events
        };
        self.runtime.limits.queue_wait_rounds = saved_rounds;
        if result.is_ok() && h.ty == proto::DOORBELL {
            if let Some(wait) = self.waits.get_mut(&ctx) {
                wait.ready = true;
            }
        }
        let waiting = h.ty == proto::SUBMIT && self.runtime.submit_pending(ctx);
        if let (Some(mode), Some(engine)) = (captured_mode, &mut self.runtime.lane.draws) {
            engine.mode = mode;
        }
        trace::mark(
            "execution_end",
            if result.is_ok() {
                "result=ok"
            } else {
                "result=error"
            },
        );
        *completion = (!waiting).then(|| (execute_start.elapsed().as_micros(), result.is_ok()));
        if self.verbose && h.ty == 0x31 {
            let labels = self.runtime.flip_label_stats();
            profile_println!(
                "opgpu: flip-label ctx={ctx} released={} skipped={} released_total={} skipped_total={}",
                labels.released - labels_before.released,
                labels.skipped - labels_before.skipped,
                labels.released, labels.skipped,
            );
        }
        if let Some(previous) = previous_policy {
            if previous != self.runtime.scanout_policy_revision() {
                profile_println!(
                    "opgpu: scanout selection {:?} (ASSUMED application-focus policy)",
                    self.runtime.scanout_selection()
                );
                if let Some(presenter) = &mut self.presenter {
                    presenter.invalidate();
                }
            }
        }
        #[cfg(test)]
        if h.ty == 0x42 {
            if let Some(interleave) = self.policy_interleave.take() {
                interleave();
            }
        }
        if let Some(gate) = &mut policy_gate {
            gate.policy(|ctx, port| self.runtime.scanout_allowed(ctx, port));
        }
        drop(policy_gate);
        // Compute queues are rare and long-lived: always name their lifecycle.
        if matches!(h.ty, 0x32 | 0x34) {
            profile_eprintln!(
                "opgpu: {} ctx={ctx} bytes={:02x?} result={}",
                if h.ty == 0x32 {
                    "queue_map"
                } else {
                    "queue_unmap"
                },
                &bytes[16..],
                if result.is_ok() { "ok" } else { "error" }
            );
        }
        if result.is_ok() && !waiting {
            if h.ty == proto::SUBMIT {
                self.submit_tails.insert(ctx, (submit_id, 0));
            } else if h.ty == proto::FLIP {
                self.finish_submit_tail(ctx, bytes);
            } else if h.ty == 0x11 {
                self.submit_tails.remove(&ctx);
                if self.flip_grace.is_some_and(|(owner, _)| owner == ctx) {
                    self.flip_grace = None;
                }
            }
        }
        let execute_us = execute_start.elapsed().as_micros();
        if let Some(capture) = &mut self.capture {
            if h.ty == 0x30 {
                if let Err(error) = capture.complete_window(
                    ctx,
                    submit_id,
                    self.runtime.last_summary.executed_draws,
                    result.is_ok(),
                ) {
                    profile_eprintln!("opgpu: capture_window write failed: {error}");
                }
            }
            capture.label_writes(events.label_writes);
            for fault in &events.ib_faults {
                if let Err(error) = capture.fault(fault) {
                    profile_eprintln!("opgpu: consumed IB capture failed: {error}");
                }
            }
        }
        self.diagnostics.packets += events.packets;
        if h.ty == 0x30 {
            self.diagnostics.execution(execute_us);
        }
        let summary_log_started = self.profile_sync.then(std::time::Instant::now);
        // Bounded startup proof at normal verbosity. These events were produced
        // in packet order after their fenced work; frame delivery is still done
        // by the ordinary pending/receive path below, never a draw-specific ACK.
        if h.ty == 0x30 && self.diagnostics.submits <= 8 {
            let labels: Vec<_> = events
                .events
                .iter()
                .filter_map(|event| {
                    if let Event::Label {
                        va,
                        value,
                        width,
                        int_sel,
                        ..
                    } = event
                    {
                        Some((*va, *value, *width, *int_sel))
                    } else {
                        None
                    }
                })
                .collect();
            let complete = events
                .events
                .iter()
                .any(|event| matches!(event, Event::SubmitComplete { .. }));
            profile_println!("opgpu: submit events ctx={ctx} submit={submit_id} us={execute_us} labels(va,value,width,int_sel)={labels:x?} submit_complete={complete} result={}", if result.is_ok() { "ok" } else { "error" });
        }
        if h.ty == 0x30 {
            if let (
                Some((
                    old,
                    old_heaps,
                    old_p,
                    old_m,
                    old_sync,
                    old_upload,
                    old_resource,
                    old_draws,
                    old_host,
                    old_other,
                    old_prep,
                    old_import,
                    old_reasons,
                    old_surface,
                    old_counters,
                    old_overlap,
                )),
                Some(d),
            ) = (draw_before, self.runtime.lane.draws.as_ref())
            {
                let phases = d.phase_stats();
                let pipelines = d.pipeline_stats();
                profile_println!(
                    "opgpu: phase=textures ctx={ctx} submit={submit_id} host={:?} cpu={:?} buffers={:?}",
                    d.texture_stats(),
                    d.native_texture_stats(), d.buffer_stats
                );
                let created = pipelines.pipelines_created - old_p.pipelines_created;
                if created > PIPELINE_COMPILE_WARN_THRESHOLD {
                    profile_eprintln!("opgpu: warning: submit compiles many pipelines ctx={ctx} submit={submit_id} created={created} threshold={PIPELINE_COMPILE_WARN_THRESHOLD} compile_us={}", pipelines.compile_us-old_p.compile_us);
                }
                if created != 0 {
                    profile_println!("opgpu: phase=cache_key_fields ctx={ctx} submit={submit_id} pipelines={:?} translations={:?}", d.pipeline_key_histogram(), d.translation_key_histogram());
                }
                if d.mirror_stats.wide_draws != old_m.wide_draws {
                    profile_println!(
                        "opgpu: phase=mirror ctx={ctx} submit={submit_id} wide_reasons_total={:?}",
                        d.mirror_wide_reasons
                    );
                }
                let host = d.host_stats();
                let tiling_us = host.tiling_us - old_host.tiling_us;
                let refresh_us = host.refresh_us - old_host.refresh_us;
                let log_us = host.log_us - old_host.log_us + events.log_us;
                let writeback_us = host.writeback_us - old_host.writeback_us;
                let measured_us = tiling_us
                    + refresh_us
                    + log_us
                    + writeback_us
                    + (phases.staging_us - old.staging_us)
                    + (phases.record_us - old.record_us)
                    + (phases.wait_us - old.wait_us)
                    + (phases.queue_submit_us - old.queue_submit_us)
                    + (phases.readback_us - old.readback_us)
                    + (pipelines.compile_us - old_p.compile_us);
                // Explicit remainder: program/descriptor decoding, allocation,
                // resource planning and CP work are not hidden in GPU waits.
                let other_us = execute_us.saturating_sub(u128::from(measured_us));
                let phase_overlap_us = u128::from(measured_us).saturating_sub(execute_us);
                let names = [
                    "program_decode",
                    "native_compile_attachments",
                    "geometry_mirror",
                    "device_load",
                    "heap_parameters",
                    "pipeline_draw_prepare",
                    "publication",
                    "draw_residual",
                ];
                let times = d.other_stats();
                let imports = d.host_import_stats();
                profile_println!("opgpu: phase=draw_cpu ctx={ctx} submit={submit_id} {} import_view_hits={} import_view_misses={}",
                    names.iter().enumerate().map(|(i, name)| format!("{name}_us={}", times[i]-old_other[i])).collect::<Vec<_>>().join(" "),
                    imports.read_view_hits-old_import.read_view_hits, imports.read_view_misses-old_import.read_view_misses);
                let sync_reasons = format!(
                    "{{{}}}",
                    d.sync_reasons
                        .iter()
                        .filter_map(|(reason, count)| {
                            let delta = count - old_reasons.get(reason).copied().unwrap_or(0);
                            (delta != 0).then(|| format!("{reason}:{delta}"))
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                );
                // A framing error can reject SUBMIT before Runtime::submit,
                // leaving last_summary from a different submit. Only use that
                // fallback when the executor emitted this submit's Error event.
                let summary = match &result {
                    Ok(Some(summary)) => *summary,
                    Err(_)
                        if events
                            .events
                            .iter()
                            .any(|e| matches!(e, Event::Error { .. })) =>
                    {
                        self.runtime.last_summary
                    }
                    _ => Default::default(),
                };
                let htile_fallbacks = d
                    .htile_fallbacks
                    .iter()
                    .map(|(why, n)| format!("{why}:{n}"))
                    .collect::<Vec<_>>()
                    .join(",");
                let diagnostics = format!("deferred_htile_draws={} htile_fallbacks_cumulative={} sync_reasons={} clean_drops={} immediate_draws={} reloads_same_surface={} feedback_retries={} target_loads={} target_readbacks={} read_set_bytes={} read_set_attachment_bytes={} dma_read_tags={} dma_memory={} dma_fill={} dma_zero={} labels={} batches={} queued_draws={} upload_commands={} clear_commands={} redundant_writes_us={} staged_bytes={} cleared_bytes={} buffer_allocs={} buffer_alloc_us={} mirror_rebuild_missing={} mirror_rebuild_ctx={} mirror_rebuild_maps={} mirror_rebuild_layout={} mirror_changed_entering={} mirror_changed_revalidated={} mirror_refresh_us={} target_check_us={} target_load_read_us={} publication_read_us={} texture_refresh_us={} stencil_read_us={}",
                    d.deferred_htile_draws-old_counters[8], htile_fallbacks,
                    sync_reasons,
                    d.clean_drops-old_counters[0],
                    d.immediate_draws-old_counters[1],
                    d.reloads_same_surface-old_counters[2],
                    d.feedback_retries-old_counters[3],
                    d.target_loads-old_counters[4],
                    d.target_readbacks-old_counters[5],
                    d.read_set_bytes-old_counters[6],
                    d.read_set_attachment_bytes-old_counters[7],
                    summary.dma_read_tags,
                    summary.dma_memory,
                    summary.dma_fill,
                    summary.dma_zero,
                    summary.labels,
                    phases.batches-old.batches,
                    phases.queued_draws-old.queued_draws,
                    phases.upload_commands-old.upload_commands,
                    phases.clear_commands-old.clear_commands,
                    phases.redundant_writes_us-old.redundant_writes_us,
                    phases.staged_bytes-old.staged_bytes,
                    phases.cleared_bytes-old.cleared_bytes,
                    phases.buffer_allocs-old.buffer_allocs,
                    phases.buffer_alloc_us-old.buffer_alloc_us,
                    d.mirror_stats.rebuild_missing-old_m.rebuild_missing,
                    d.mirror_stats.rebuild_ctx-old_m.rebuild_ctx,
                    d.mirror_stats.rebuild_maps-old_m.rebuild_maps,
                    d.mirror_stats.rebuild_layout-old_m.rebuild_layout,
                    d.mirror_stats.changed_entering-old_m.changed_entering,
                    d.mirror_stats.changed_revalidated-old_m.changed_revalidated,
                    host.mirror_refresh_us-old_host.mirror_refresh_us,
                    host.target_check_us-old_host.target_check_us,
                    host.target_load_read_us-old_host.target_load_read_us,
                    host.publication_read_us-old_host.publication_read_us,
                    host.texture_refresh_us-old_host.texture_refresh_us,
                    host.stencil_read_us-old_host.stencil_read_us,
                );
                let surface = d.surface_stats();
                let diagnostics = format!("{diagnostics} gpu_depth_detile_bytes={} gpu_depth_tile_bytes={} gpu_stencil_detile_bytes={} gpu_stencil_tile_bytes={} cpu_depth_tiling_control={} cpu_depth_tiling_plan={}",
                    surface.depth_detile_bytes-old_surface.depth_detile_bytes,
                    surface.depth_tile_bytes-old_surface.depth_tile_bytes,
                    surface.stencil_detile_bytes-old_surface.stencil_detile_bytes,
                    surface.stencil_tile_bytes-old_surface.stencil_tile_bytes,
                    host.cpu_depth_tiling_control-old_host.cpu_depth_tiling_control,
                    host.cpu_depth_tiling_plan-old_host.cpu_depth_tiling_plan);
                let preparation = old_prep.map_or_else(String::new, |before| {
                    format!(
                        "{} prep_mirror_checked_pieces={} prep_mirror_compared_pieces={} prep_mirror_generation_reused_pieces={} prep_mirror_imported_pieces={} prep_mirror_layout_reused_pieces={}",
                        d.prep_stats().fields_since(before, other_us),
                        d.mirror_stats.checked_pieces - old_m.checked_pieces,
                        d.mirror_stats.compared_pieces - old_m.compared_pieces,
                        d.mirror_stats.generation_reused_pieces - old_m.generation_reused_pieces,
                        d.mirror_stats.imported_checked_pieces - old_m.imported_checked_pieces,
                        d.mirror_stats.layout_reused_pieces - old_m.layout_reused_pieces
                    )
                });
                let heaps = d.heap_stats.fields_since(old_heaps);
                let residency = old_residency
                    .as_ref()
                    .map_or_else(String::new, |before| d.resident_stats.fields_since(before));
                let mode = d.mode;
                let join_origins = d.join_origin_summary();
                let eager_submit = d.eager_submit;
                let overlap_us = d.overlap_us - old_overlap;
                let wait_origins = if phases.fence_waits != old.fence_waits {
                    d.wait_origin_summary()
                } else {
                    "{}".into()
                };
                let wait_origin_us = if phases.fence_waits != old.fence_waits {
                    d.wait_origin_us_summary()
                } else {
                    "{}".into()
                };
                let layout_reused =
                    d.mirror_stats.layout_reused_pieces - old_m.layout_reused_pieces;
                let range_diagnostics = format!(
                    "mirror_normalized_ranges_per_draw={:?} mirror_certification_hits={} mirror_certification_misses={} mirror_certification_miss_index_unavailable={} mirror_certification_miss_not_imported={} mirror_index_authority_resets={} mirror_residency_walk_pages={} mirror_refresh_walk_pieces={}",
                    d.mirror_normalized_ranges_per_draw,
                    d.mirror_stats.certification_hits - old_m.certification_hits,
                    d.mirror_stats.certification_misses - old_m.certification_misses,
                    d.mirror_stats.certification_miss_index_unavailable - old_m.certification_miss_index_unavailable,
                    d.mirror_stats.certification_miss_not_imported - old_m.certification_miss_not_imported,
                    d.mirror_stats.index_authority_resets - old_m.index_authority_resets,
                    d.mirror_stats.residency_walk_pages - old_m.residency_walk_pages,
                    d.mirror_stats.refresh_walk_pieces - old_m.refresh_walk_pieces,
                );
                let tracker = opgpu_vhost::write_tracking::profile_fields();
                let command_lifecycle =
                    phases.command_lifecycle.fields_since(old.command_lifecycle);
                let summary_log_us = summary_log_started.unwrap().elapsed().as_micros();
                let signalled_scratch_bytes =
                    phases.signalled_scratch_bytes - old.signalled_scratch_bytes;
                let idle_submits = phases.idle_submits - old.idle_submits;
                if self.profile_sync {
                    profile_println!(
                        "opgpu: phase=seal_queue ctx={ctx} submit={submit_id} seals_idle={} seals_busy={} idle_submits={idle_submits}",
                        phases.seals_idle - old.seals_idle,
                        phases.seals_busy - old.seals_busy,
                    );
                }
                profile_println!(
                    "opgpu: phase=draw_batch ctx={ctx} submit={submit_id} draws={} pipelines_created={} distinct_keys={} pipeline_hits={} compile_us={} compile_sum_us={} fence_waits={} wait_origins={wait_origins} wait_origin_us={wait_origin_us} join_origins={join_origins} eager_submit={eager_submit:?} overlap_us={overlap_us} queue_submissions={} idle_submits={idle_submits} command_buffers={} vertex_prepasses={} render_passes={} merged_draws={} attachment_copies={} sync_points={} resource_drains={} signalled_scratch_bytes={signalled_scratch_bytes} recovery_waits={} mirror_refreshed_bytes={} mirror_uploaded_bytes={} mirror_reused_bytes={} mirror_checked_pieces={} mirror_layout_reused_pieces={layout_reused} mirror_changed_pieces={} mirror_bounded_draws={} mirror_wide_draws={} mirror_rebuilds={} mirror_metadata_bytes={} mirror_copied_payload_bytes={} mirror_launch_bytes={} mirror_residency_checked_pages={} mirror_residency_entered_pages={} mirror_residency_left_pages={} staging_us={} record_us={} wait_us={} queue_submit_us={} queue_idle_us={} gpu_draw_ns={} gpu_batch_ns={} readback_us={} tiling_us={tiling_us} refresh_us={refresh_us} log_us={log_us} writeback_us={writeback_us} other_us={other_us} execute_us={execute_us} phase_overlap_us={phase_overlap_us} summary_log_us={summary_log_us} target_written_bytes={} unchanged_publications={} mode={mode:?} {residency} {heaps} {diagnostics} {range_diagnostics} {preparation} {command_lifecycle} {tracker}",
                    d.executed - old_draws,
                    pipelines.pipelines_created - old_p.pipelines_created,
                    pipelines.distinct_keys,
                    pipelines.pipeline_hits - old_p.pipeline_hits,
                    pipelines.compile_us - old_p.compile_us,
                    pipelines.compile_sum_us - old_p.compile_sum_us,
                    phases.fence_waits - old.fence_waits,
                    phases.queue_submissions - old.queue_submissions,
                    phases.command_buffers - old.command_buffers,
                    phases.vertex_prepasses - old.vertex_prepasses,
                    phases.render_passes - old.render_passes,
                    phases.merged_draws - old.merged_draws,
                    phases.attachment_copies - old.attachment_copies,
                    d.sync_points - old_sync,
                    d.resource_drains - old_resource,
                    phases.recovery_waits - old.recovery_waits,
                    d.mirror_stats.refreshed_bytes - old_m.refreshed_bytes,
                    d.mirror_uploaded_bytes - old_upload,
                    d.mirror_stats.reused_bytes - old_m.reused_bytes,
                    d.mirror_stats.checked_pieces - old_m.checked_pieces,
                    d.mirror_stats.changed_pieces - old_m.changed_pieces,
                    d.mirror_stats.bounded_draws - old_m.bounded_draws,
                    d.mirror_stats.wide_draws - old_m.wide_draws,
                    d.mirror_stats.rebuilds - old_m.rebuilds,
                    d.mirror_stats.metadata_bytes,
                    d.mirror_stats.copied_payload_bytes,
                    d.mirror_stats.launch_bytes,
                    d.mirror_stats.residency_checked_pages - old_m.residency_checked_pages,
                    d.mirror_stats.residency_entered_pages - old_m.residency_entered_pages,
                    d.mirror_stats.residency_left_pages - old_m.residency_left_pages,
                    phases.staging_us - old.staging_us,
                    phases.record_us - old.record_us,
                    phases.wait_us - old.wait_us,
                    phases.queue_submit_us - old.queue_submit_us,
                    phases.queue_idle_us - old.queue_idle_us,
                    phases.gpu_draw_ns - old.gpu_draw_ns,
                    phases.gpu_batch_ns - old.gpu_batch_ns,
                    phases.readback_us - old.readback_us,
                    host.target_written_bytes - old_host.target_written_bytes,
                    host.unchanged_publications - old_host.unchanged_publications
                );
            }
        }
        if let (Some((old_draws, old_p)), Some(d)) =
            (normal_before, self.runtime.lane.draws.as_ref())
        {
            // Readiness and cadence consumers need one draw_batch marker per
            // submit in normal mode. Detailed fields belong to --profile-sync.
            let created = d.pipeline_stats().pipelines_created - old_p.pipelines_created;
            if created > PIPELINE_COMPILE_WARN_THRESHOLD {
                profile_eprintln!("opgpu: warning: submit compiles many pipelines ctx={ctx} submit={submit_id} created={created} threshold={PIPELINE_COMPILE_WARN_THRESHOLD} compile_us={}", d.pipeline_stats().compile_us-old_p.compile_us);
            }
            profile_println!(
                "opgpu: phase=draw_batch ctx={ctx} submit={submit_id} draws={}",
                d.executed - old_draws
            );
        }
        if self.verbose && h.ty == 0x30 {
            profile_println!(
                "opgpu: phase=execute ctx={ctx} submit={submit_id} us={} result={}",
                execute_us,
                if result.is_ok() { "ok" } else { "error" }
            );
        }
        let mut frames = Vec::new();
        if result.is_ok() {
            if h.ty == 0x10 && bytes.len() == 28 {
                self.pids
                    .insert(ctx, u32::from_le_bytes(bytes[20..24].try_into().unwrap()));
                profile_println!("opgpu: phase=context_create ctx={ctx} pid={}", self.pids[&ctx]);
            } else if h.ty == 0x11 {
                self.pids.remove(&ctx);
            }
            if let Some(presenter) = &mut self.presenter {
                if h.ty == 0x40 {
                    let port = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
                    let index = u32::from_le_bytes(bytes[24..28].try_into().unwrap());
                    if let Some(r) = self.runtime.registration(ctx, port, index) {
                        presenter.register(ctx, self.pids.get(&ctx).copied().unwrap_or(0), r);
                    }
                }
                for event in &events.events {
                    if let Event::FlipDone {
                        ctx,
                        videoout,
                        buffer_index,
                        ..
                    } = event
                    {
                        presenter.flip(&self.runtime, ram, *ctx, *videoout, *buffer_index);
                    }
                }
            }
        }
        let has_error = events
            .events
            .iter()
            .any(|e| matches!(e, Event::Error { .. }));
        for e in events.events {
            let seq = if matches!(e, Event::Error { .. }) {
                h.seq
            } else {
                self.event_seq = self.event_seq.wrapping_add(1);
                self.event_seq
            };
            self.diagnostics.events += 1;
            let error = matches!(e, Event::Error { .. });
            if (error && self.diagnostics.error_detail(self.verbose)) || self.verbose {
                profile_println!("opgpu: request_seq={} event_seq={seq} {e:?}", h.seq);
            }
            frames.push(dump::event_message(&e, seq));
        }
        if let Err(fault) = result {
            if !has_error {
                if self.diagnostics.error_detail(self.verbose) {
                    profile_eprintln!(
                        "opgpu: request_seq={} request_type={:#x} ctx={ctx} error={fault}",
                        h.seq,
                        h.ty
                    );
                }
                let code = if matches!(
                    h.ty,
                    0x10 | 0x11
                        | 0x20
                        | 0x21
                        | 0x22
                        | 0x30
                        | 0x31
                        | 0x32
                        | 0x33
                        | 0x34
                        | 0x40
                        | 0x41
                        | 0x42
                ) {
                    fault.code()
                } else {
                    proto::E_NOT_IMPLEMENTED
                };
                frames.extend(Self::error(h.seq, ctx, submit_id, code));
            }
            // Malformed commands never reached execution, so they do not evict
            // a valid side-effect request from the replay window.
            if matches!(fault, Fault::BadMessage(_))
                && matches!(
                    h.ty,
                    0x10 | 0x11
                        | 0x20
                        | 0x21
                        | 0x22
                        | 0x30
                        | 0x31
                        | 0x32
                        | 0x33
                        | 0x34
                        | 0x40
                        | 0x41
                        | 0x42
                )
            {
                // Already-admitted duplicates retain this terminal result even
                // though a rejected request does not occupy replay history.
                self.set_frames(h.seq, frames.clone());
                self.history.retain(|old| old.seq != h.seq);
                return frames;
            }
        }
        if self.diagnostics.summary_due() {
            profile_println!("opgpu: summary {:?}", self.diagnostics);
            if let Some(draws) = &self.runtime.lane.draws {
                profile_println!(
                    "opgpu: draws executed={} refusals={:?} shader_refusals={:?} textured_executed={}",
                    draws.executed, draws.refusals, draws.shader_refusals, draws.textured_executed
                );
                profile_println!(
                    "opgpu: draw cache pipelines={:?} translations={:?}",
                    draws.pipeline_stats(),
                    draws.translation_stats()
                );
                profile_println!(
                    "opgpu: draw phases batch={:?} mirror={:?} sync_points={}",
                    draws.phase_stats(),
                    draws.mirror_stats,
                    draws.sync_points
                );
                profile_println!("opgpu: draw transfers target_loads={} target_readbacks={} mirror_uploaded_bytes={} feedback_retries={}", draws.target_loads, draws.target_readbacks, draws.mirror_uploaded_bytes, draws.feedback_retries);
                // One bounded line: import windows, live heap budget/usage
                // and every idle pool's current/cap bytes (S35 LN20).
                if let Some(memory) = draws.memory_report() {
                    profile_println!("opgpu: memory {memory}");
                }
            }
        }
        assert!(
            frames.len() <= MAX_EVENTS,
            "executor exceeded its reserved event bound"
        );
        if waiting {
            let wait = self.waits.entry(ctx).or_insert_with(|| PendingWait {
                head: async_head.expect("only live commands defer waits"),
                bytes: bytes.to_vec(),
                frames: Vec::new(),
                deadline: std::time::Instant::now() + MEMORY_WAIT_TIMEOUT,
                poll_at: std::time::Instant::now() + MEMORY_WAIT_POLL,
                ready: false,
            });
            wait.poll_at = std::time::Instant::now() + MEMORY_WAIT_POLL;
            wait.frames.extend(frames.iter().cloned());
            // Prefix events may be delivered now; no terminal acknowledgement.
        } else if h.ty == proto::SUBMIT {
            let mut all = self.waits.remove(&ctx).map_or_else(Vec::new, |w| w.frames);
            all.extend(frames.iter().cloned());
            self.remember_frames(h.seq, all);
        } else {
            self.remember_frames(h.seq, frames.clone());
        }
        frames
    }
    fn schedule_flip(&mut self, ram: &GuestRam, bytes: &[u8], head: u16) -> Result<(), Fault> {
        use crate::display::{Flip, LabelBinding};
        let Some(Ok((
            _,
            proto::Message::Flip {
                ctx,
                videoout,
                buffer_index,
                flip_mode,
                flip_arg,
                submit_id,
                labels,
            },
        ))) = proto::Message::parse(bytes)
        else {
            return Err(Fault::BadMessage("FLIP framing".into()));
        };
        let prepared = self.runtime.prepare_flip(
            ctx,
            Flip {
                videoout,
                index: buffer_index,
                mode: flip_mode,
                argument: flip_arg,
                submit_id,
                labels: labels.map(|(base, slots)| LabelBinding { base, slots }),
            },
            &mut self.clock,
        )?;
        self.runtime.materialize_for_flip(&mut RamBacking(ram))?;
        let now = if prepared.deadline.is_some() {
            self.clock.elapsed_ns()
        } else {
            0
        };
        let host_now = self.display.now();
        let observation = self
            .presenter
            .as_ref()
            .map(|p| p.observation(&self.runtime, ctx, videoout, buffer_index));
        let request = self.pending_trace.clone();
        self.display.enqueue(
            crate::display_scheduler::Job::new(
                prepared,
                request,
                self.runtime.device.mappings.snapshot(ctx),
                observation,
                self.runtime.scanout_allowed(ctx, videoout),
                now,
                host_now,
            ),
            ram,
        );
        assert!(self
            .flips
            .insert(
                ctx,
                PendingFlip {
                    head,
                    bytes: bytes.to_vec()
                }
            )
            .is_none());
        Ok(())
    }
    fn collect_flip(&mut self) -> bool {
        // Keep a completed job pinned until its event can enter the single
        // publisher. Event sequences and used-ring delivery have one owner.
        let Some(done) = self.display_completions.pop_front() else {
            return false;
        };
        let ctx = done.prepared.ctx;
        let flip = self.flips.remove(&ctx).expect("pending display context");
        let seq = Header::parse(&flip.bytes).unwrap().seq;
        let _scope = done.request.clone().map(Scope::enter);
        self.runtime.retire_flip(done.prepared, done.stats);
        if self.verbose {
            let labels = self.runtime.flip_label_stats();
            profile_println!("opgpu: flip-label ctx={ctx} released={} skipped={} released_total={} skipped_total={}",
                done.stats.released, done.stats.skipped, labels.released, labels.skipped);
        }
        self.event_seq = self.event_seq.wrapping_add(1);
        // --verbose is the complete diagnostic event stream, in the same form
        // as events published by the execution path (run_nodraw's order check).
        if self.verbose {
            profile_println!(
                "opgpu: request_seq={seq} event_seq={} {:?}",
                self.event_seq,
                done.event
            );
        }
        let frames = vec![dump::event_message(&done.event, self.event_seq)];
        trace::fields("event_ready", || {
            format!("event_seq={} event_type=0x52", self.event_seq)
        });
        trace::mark("request_end", "events=1 replay=false");
        self.diagnostics.events += 1;
        self.diagnostics.display_flips += 1;
        self.diagnostics.display_wait_us += done.wait_us;
        if self.profile_sync {
            profile_println!(
                "opgpu: phase=display ctx={ctx} request_seq={seq} display_wait_us={} result=ok",
                done.wait_us
            );
        }
        self.remember_frames(seq, frames.clone());
        self.pending = frames.into();
        self.pending_head = Some(flip.head);
        self.pending_trace = done.request;
        true
    }
    fn finish_submit_tail(&mut self, ctx: u32, bytes: &[u8]) {
        let dependency = u64::from_le_bytes(bytes[40..48].try_into().unwrap());
        if self.flip_grace.is_some_and(|(owner, _)| owner == ctx) {
            self.flip_grace = None;
        }
        if let Some((submit, count)) = self.submit_tails.remove(&ctx) {
            if dependency == submit {
                self.diagnostics.other_ctx_exec_in_tail += count;
                if self.profile_sync {
                    profile_println!("opgpu: phase=flip_tail ctx={ctx} submit={submit} other_ctx_exec_in_tail={count}");
                }
            }
        }
    }
    fn deliver(&mut self, ram: &GuestRam, q: &mut Queue) -> u64 {
        let mut completed = 0;
        while let (Some(frame), Some(_)) = (self.pending.front(), self.receives.front()) {
            let (head, bufs) = self.receives.pop_front().unwrap();
            let capacity: usize = bufs.iter().map(|b| b.len as usize).sum();
            let valid = bufs
                .iter()
                .all(|b| ram.check(b.gpa, b.len as usize).is_ok());
            if capacity < frame.len() || !valid {
                // A short receive loses neither the frame nor its event seq.
                q.push(head, 0);
                q.recycle_buffers(bufs);
                completed += 1;
                continue;
            }
            let mut at = 0;
            for b in &bufs {
                let n = (frame.len() - at).min(b.len as usize);
                ram.write(b.gpa, &frame[at..at + n])
                    .expect("prevalidated RAM under memory-table lock");
                at += n;
                if at == frame.len() {
                    break;
                }
            }
            q.recycle_buffers(bufs);
            fence(Ordering::Release);
            q.push(head, frame.len() as u32);
            if let Some(r) = &self.pending_trace {
                if let Ok(h) = Header::parse(frame) {
                    r.emit(
                        "event_delivery",
                        &format!("event_seq={} event_type={:#x}", h.seq, h.ty),
                    );
                }
            }
            self.pending.pop_front();
            completed += 1;
        }
        if self.pending.is_empty() {
            if let Some(head) = self.pending_head.take() {
                // Returning a control head is its terminal acknowledgement.
                // Every ERROR/output must precede it in the used ring, even
                // when an earlier context exhausted the posted RX capacity.
                q.push(head, 0);
                completed += 1;
            }
            self.pending_trace = None;
        }
        completed
    }
}
impl<C: Clock + Send> Backend for Session<C> {
    fn pad_source(&self) -> Option<opgpu_vhost::pad::Source> {
        self.pad.clone()
    }
    fn process(&mut self, ram: &GuestRam, q: &mut Queue) -> u64 {
        let _logs = opgpu_vulkan::profile_log::Batch::new();
        self.display.resume(ram);
        self.display_completions.extend(self.display.completions());
        let mut completed = self.deliver(ram, q);
        // One valid split ring can own at most num outstanding heads. Consuming
        // RX even behind commands prevents command traffic starving completions.
        for _ in 0..q.num {
            if self.receives.len()
                + self.commands.len()
                + self.flips.len()
                + self.waits.len()
                + usize::from(self.pending_head.is_some())
                >= q.num as usize
            {
                break;
            }
            let Some(chain) = q.pop() else { break };
            let (head, bufs) = match chain {
                Ok(v) => v,
                Err(e) => {
                    if self.diagnostics.error_detail(self.verbose) {
                        profile_eprintln!("opgpu: bad chain {e}");
                    }
                    break;
                }
            };
            // A stopped ring may be replayed from used. An RX/command head we
            // still own must not be queued twice on that resume.
            if self.pending_head == Some(head)
                || self.receives.iter().any(|(h, _)| *h == head)
                || self.commands.iter().any(|c| c.head == head)
                || self.flips.values().any(|f| f.head == head)
                || self.waits.values().any(|w| w.head == head)
            {
                q.recycle_buffers(bufs);
                continue;
            }
            if bufs.iter().all(|b| b.write) {
                self.receives.push_back((head, bufs));
            } else if bufs.iter().any(|b| b.write) {
                let n = opgpu_vhost::test_request(ram, &self.admission, &bufs);
                q.recycle_buffers(bufs);
                q.push(head, n);
                completed += 1;
            } else {
                let n: usize = bufs.iter().map(|b| b.len as usize).sum();
                if !(16..=MAX_COMMAND).contains(&n) {
                    q.recycle_buffers(bufs);
                    q.push(head, 0);
                    completed += 1;
                    continue;
                }
                let mut bytes = vec![0; n];
                let mut at = 0;
                let mut valid = true;
                for b in &bufs {
                    let n = b.len as usize;
                    if ram.read(b.gpa, &mut bytes[at..at + n]).is_err() {
                        valid = false;
                        break;
                    }
                    at += n;
                }
                q.recycle_buffers(bufs);
                if valid {
                    let request = self.lifecycle.as_ref().and_then(|c| c.request(&bytes));
                    if let Some(r) = &request {
                        r.emit("ingress", "");
                    }
                    let admission = self.reserve_command(&bytes);
                    self.commands.push_back(Command {
                        received_us: self.clock.elapsed_ns() / 1000,
                        head,
                        bytes,
                        request,
                        admission,
                    });
                } else {
                    q.push(head, 0);
                    completed += 1;
                }
            }
        }
        self.diagnostics.queue_high = self.diagnostics.queue_high.max(self.commands.len());
        completed += self.deliver(ram, q);
        // Retry each timer-ready context once per backend pass, so a group of
        // expensive CPU waits cannot starve the ingress that releases them.
        let mut polled_waits = BTreeSet::new();
        while self.pending.is_empty() {
            self.display_completions.extend(self.display.completions());
            if self.collect_flip() {
                completed += self.deliver(ram, q);
                continue;
            }
            // Doorbells publish compute producers; timer wakes also observe CPU
            // writes. Neither changes the original terminal deadline.
            let resume = self
                .waits
                .iter()
                .find(|(ctx, w)| {
                    let now = std::time::Instant::now();
                    w.ready
                        || (!polled_waits.contains(*ctx) && (now >= w.poll_at || now >= w.deadline))
                })
                .map(|(&ctx, w)| (ctx, w.head, w.bytes.clone()));
            if let Some((ctx, head, bytes)) = resume {
                polled_waits.insert(ctx);
                self.waits.get_mut(&ctx).unwrap().ready = false;
                self.pending_head = Some(head);
                self.pending = self
                    .command_traced(
                        ram,
                        &bytes,
                        None,
                        Some(Admission::Execute),
                        Some(head),
                        None,
                    )
                    .into();
                if self.waits.contains_key(&ctx) {
                    self.pending_head = None;
                }
                completed += self.deliver(ram, q);
                continue;
            }
            let mut blocked = BTreeSet::new();
            if self
                .flip_grace
                .is_some_and(|(_, until)| self.display.now() >= until)
            {
                self.flip_grace = None;
            }
            let next = self.commands.iter().position(|command| {
                let ctx = command
                    .bytes
                    .get(16..20)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                    .unwrap_or(0);
                let producer_update = Header::parse(&command.bytes)
                    .is_ok_and(|h| matches!(h.ty, 0x20 | proto::DOORBELL));
                if self.waits.contains_key(&ctx) && producer_update {
                    return true;
                }
                let blocked_here = self.waits.contains_key(&ctx)
                    || self.flips.contains_key(&ctx)
                    || blocked.contains(&ctx)
                    // Treat a deferred SUBMIT as a blocked context head: its
                    // later controls/FLIPs must never pass it. Admission and
                    // dedup reservations have already happened in ring order.
                    || (self.flip_grace.is_some_and(|(owner, _)| owner != ctx)
                        && Header::parse(&command.bytes).is_ok_and(|h| h.ty == proto::SUBMIT))
                    || matches!(&command.admission, Admission::Waiting(result)
                        if result.get().is_none())
                    || (Header::parse(&command.bytes).is_ok_and(|h| h.ty == proto::FLIP)
                        && self.flips.len() >= crate::display_scheduler::MAX_DISPLAY_JOBS);
                if blocked_here {
                    blocked.insert(ctx);
                }
                !blocked_here
            });
            let Some(index) = next else {
                break;
            };
            let Command {
                received_us,
                head,
                bytes,
                request,
                admission,
            } = self.commands.remove(index).unwrap();
            self.pending_head = Some(head);
            self.pending_trace = request.clone();
            self.pending = self
                .command_traced(
                    ram,
                    &bytes,
                    request,
                    Some(admission),
                    Some(head),
                    Some(received_us),
                )
                .into();
            if self.flips.values().any(|f| f.head == head)
                || self.waits.values().any(|w| w.head == head)
            {
                self.pending_head = None;
                self.pending_trace = None;
            }
            completed += self.deliver(ram, q);
        }
        completed
    }
    fn poll_deadline(&self) -> Option<std::time::Instant> {
        // RX starvation waits for a kick. Suspended memory waits wake to
        // observe CPU stores as well as their fixed terminal deadline.
        if !self.pending.is_empty() {
            return None;
        }
        self.flip_grace
            .map(|(_, t)| t)
            .into_iter()
            .chain(self.waits.values().map(|w| w.poll_at.min(w.deadline)))
            .min()
    }

    fn completion_wakeup(
        &self,
    ) -> Option<(
        std::os::fd::RawFd,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    )> {
        Some(self.display.wakeup())
    }
    fn reset(&mut self) {
        self.display.reset();
        self.flips.clear();
        self.waits.clear();
        self.flip_grace = None;
        self.submit_tails.clear();
        self.display_completions.clear();
        profile_println!("opgpu: reset summary {:?}", self.diagnostics);
        if let Some(presenter) = &mut self.presenter {
            presenter.invalidate();
        }
        self.pids.clear();
        if let Some(capture) = &mut self.capture {
            capture.reset_contexts();
        }
        // The compute route is process policy and survives a transport reset.
        let compute_route = self.runtime.lane.draws.as_ref().map(|d| d.compute_route);
        let fault_dump = std::mem::take(&mut self.runtime.fault_dump);
        let inventory = self.runtime.inventory.take();
        self.runtime = Runtime::default();
        self.runtime.fault_dump = fault_dump;
        self.runtime.inventory = inventory;
        if let Some(route) = compute_route {
            self.runtime.lane.draws =
                Some(crate::draw::DrawEngine::default().with_compute_route(route));
        }
        self.runtime.limits.max_labels = MAX_EVENTS as u64 - 1;
        self.event_seq = 0;
        self.admission.get_mut().unwrap().clear();
        self.history.clear();
        self.profiled.clear();
        self.profiled_order.clear();
        self.pending.clear();
        self.receives.clear();
        self.commands.clear();
        self.pending_trace = None;
        self.pending_head = None;
        self.lifecycle = Connection::new(std::env::var_os("OPGPU_PROFILE_LIFECYCLE").is_some());
    }
    fn stopped(&mut self) {
        self.display.pause();
        if let Some(presenter) = &mut self.presenter {
            presenter.invalidate();
            profile_println!("opgpu: scanout dropped={}", presenter.dropped());
        }
        profile_println!("opgpu: stopped summary {:?}", self.diagnostics);
        if let Some(draws) = &self.runtime.lane.draws {
            if let Err(error) = draws.save_pipeline_cache() {
                profile_eprintln!("opgpu: pipeline cache save failed: {error}");
            }
            profile_println!(
                "opgpu: draws executed={} refusals={:?} shader_refusals={:?} textured_executed={}",
                draws.executed,
                draws.refusals,
                draws.shader_refusals,
                draws.textured_executed
            );
            profile_println!(
                "opgpu: draw cache pipelines={:?} translations={:?}",
                draws.pipeline_stats(),
                draws.translation_stats()
            );
            profile_println!(
                "opgpu: draw phases batch={:?} mirror={:?} sync_points={}",
                draws.phase_stats(),
                draws.mirror_stats,
                draws.sync_points
            );
            profile_println!("opgpu: draw transfers target_loads={} target_readbacks={} mirror_uploaded_bytes={} feedback_retries={}", draws.target_loads, draws.target_readbacks, draws.mirror_uploaded_bytes, draws.feedback_retries);
            profile_println!("opgpu: draw packets {:?}", draws.draws_by_packet);
            profile_println!(
                "opgpu: packet counts {:?}",
                draws
                    .packets
                    .iter()
                    .map(|((ctx, op), n)| (
                        *ctx,
                        opgpu_pm4::opcode::name(*op).unwrap_or("unknown"),
                        *n
                    ))
                    .collect::<Vec<_>>()
            );
            for (class, count) in draws.inventory_counts() {
                profile_println!("opgpu: draw class count={count} {class}");
            }
            profile_println!("opgpu: draw inventory uncatalogued={}", draws.uncatalogued);
        }
        // GPAs and heads remain valid on an ordinary stop/resume. Keep pending
        // events and their command head until delivery. Only reset
        // (a fresh ring/connection epoch) can discard them.
    }
    fn memory_changed(&mut self) {
        self.display.pause();
        if let Some(presenter) = &mut self.presenter {
            presenter.invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_capture_selects_and_spends_budgets_during_observation() {
        // Model one response observing 63 almost-16-MiB acquisitions/IBs.
        // The live sink borrows each snapshot and writes at most 512 KiB total,
        // including records observed by a later response after exhaustion.
        let bytes = vec![0x5a; (16 << 20) - 4];
        for selected in [None, Some(2), Some(3)] {
            let directory = std::env::temp_dir().join(format!(
                "opgpu-ring-capture-{}-{}-{selected:?}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let mut capture = crate::capture::Capture::new(directory.clone()).unwrap();
            if let Some(ctx) = selected {
                capture = capture.ib_context(ctx);
            }
            for response in 0..2 {
                let mut sink = Events {
                    events: Vec::new(),
                    verbose: false,
                    packets: 0,
                    capture_ib_faults: true,
                    ib_faults: Vec::new(),
                    label_writes: Vec::new(),
                    ring_capture: Some(&mut capture),
                    log_us: 0,
                };
                for i in 0..63 {
                    sink.ring_ib(crate::executor::RingIb {
                        ctx: 3,
                        queue: i + 1,
                        depth: (i % 2) as u8,
                        va: 0x10000,
                        bytes: &bytes,
                    });
                }
                // Records already exist before the response/sink is dropped.
                let manifest = std::fs::read_to_string(directory.join("captures.jsonl")).unwrap();
                let lines: Vec<_> = manifest.lines().collect();
                assert_eq!(lines.len(), if selected == Some(3) { 8 } else { 0 });
                let mut saved = 0;
                for (i, line) in lines.iter().enumerate() {
                    let record: serde_json::Value = serde_json::from_str(line).unwrap();
                    assert_eq!(record["size"], bytes.len());
                    assert_eq!(record["captured"], 65536);
                    assert_eq!(record["truncated"], true);
                    assert_eq!(record["depth"], i % 2);
                    let data =
                        std::fs::read(directory.join(record["file"].as_str().unwrap())).unwrap();
                    assert_eq!(data, bytes[..65536]);
                    saved += data.len();
                }
                assert!(saved <= 524288, "response {response}");
            }
            drop(capture);
            std::fs::remove_dir_all(directory).unwrap();
        }
    }

    mod display_scheduler_tests {
        use super::*;
        include!("vhost_display_tests.rs");
    }

    #[test]
    fn lifecycle_correlates_ingress_publication_delivery_flip_and_reset() {
        const CHILD: &str = "OPGPU_TEST_LIFECYCLE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let (ram, mut s, submit) = prepared();
            assert_eq!(
                s.lifecycle.is_some(),
                std::env::var_os("OPGPU_PROFILE_LIFECYCLE").is_some()
            );
            let mut q = queue(&ram);
            let seq = Header::parse(&submit).unwrap().seq;
            let ctx = u32::from_le_bytes(submit[16..20].try_into().unwrap());
            let id = u64::from_le_bytes(submit[24..32].try_into().unwrap());
            ram.write(0x20000, &submit).unwrap();
            post(&ram, 0, 0x20000, submit.len() as u32, false);
            s.process(&ram, &mut q);
            assert_eq!(s.pending_events(), 7);
            // Short receives cannot create delivery timestamps.
            post(&ram, 1, 0x30000, 1, true);
            s.process(&ram, &mut q);
            for _ in 0..7 {
                post(&ram, 1, 0x30000, 44, true);
                s.process(&ram, &mut q);
            }
            assert_eq!(s.pending_events(), 0);
            // Cache replay retains event sequences and performs no execution/stores.
            assert_eq!(s.command(&ram, &submit).len(), 7);
            let mut body = Vec::new();
            for value in [ctx, 0, u32::MAX, 3] {
                body.extend(value.to_le_bytes());
            }
            body.extend(99u64.to_le_bytes());
            body.extend(id.to_le_bytes());
            let flip = dump::message(0x31, seq + 1, &body);
            assert_eq!(s.command(&ram, &flip).len(), 1);
            s.reset();
            assert!(s.command(&ram, &dump::create_message(ctx, 1, 1)).is_empty());
            profile_println!("lifecycle_fixture seq={seq} ctx={ctx} submit={id}");
            return;
        }
        for enabled in [false, true] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", "vhost::tests::lifecycle_correlates_ingress_publication_delivery_flip_and_reset", "--nocapture"])
                .env(CHILD, "1").env_remove("OPGPU_PROFILE_LIFECYCLE");
            if enabled {
                child.env("OPGPU_PROFILE_LIFECYCLE", "1");
            }
            let output = child.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let stdout = String::from_utf8(output.stdout).unwrap();
            let lines: Vec<_> = stdout
                .lines()
                .filter(|l| l.starts_with("opgpu: lifecycle="))
                .collect();
            if !enabled {
                assert!(lines.is_empty(), "{stdout}");
                continue;
            }
            let field = |line: &str, name: &str| -> u128 {
                line.split_whitespace()
                    .find_map(|v| v.strip_prefix(name))
                    .unwrap()
                    .parse()
                    .unwrap()
            };
            let fixture = stdout
                .lines()
                .find(|l| l.starts_with("lifecycle_fixture "))
                .unwrap();
            let seq = field(fixture, "seq=");
            let ctx = field(fixture, "ctx=");
            let id = field(fixture, "submit=");
            let epoch = field(lines[0], "epoch=");
            let request: Vec<_> = lines
                .iter()
                .copied()
                .filter(|l| field(l, "request_seq=") == seq)
                .collect();
            assert!(request.iter().all(|l| field(l, "epoch=") == epoch
                && field(l, "ctx=") == ctx
                && field(l, "submit=") == id));
            let phase = |name: &str| -> Vec<&str> {
                request
                    .iter()
                    .copied()
                    .filter(|l| l.contains(&format!("lifecycle={name} ")))
                    .collect()
            };
            assert_eq!(phase("ingress").len(), 2); // execution + replay
            assert_eq!(phase("execution_start").len(), 1);
            assert_eq!(phase("execution_end").len(), 1);
            assert_eq!(phase("replay").len(), 1);
            assert_eq!(phase("scalar_publication").len(), 6);
            let start = field(phase("execution_start")[0], "t_ns=");
            let end = field(phase("execution_end")[0], "t_ns=");
            let ingress = field(phase("ingress")[0], "t_ns=");
            assert!(ingress <= start && start <= end);
            for publication in phase("scalar_publication") {
                assert!((start..=end).contains(&field(publication, "t_ns=")));
            }
            let delivery = phase("event_delivery");
            assert_eq!(delivery.len(), 7);
            for (i, line) in delivery.iter().enumerate() {
                assert_eq!(field(line, "event_seq="), i as u128 + 1);
                assert!(field(line, "t_ns=") >= end);
                assert!(line.contains(if i == 6 {
                    "event_type=0x51"
                } else {
                    "event_type=0x50"
                }));
            }
            // Queue delay + execution + delivery delay account for the interval.
            let retired = field(delivery[6], "t_ns=");
            assert_eq!(
                (start - ingress) + (end - start) + (retired - end),
                retired - ingress
            );
            let flip: Vec<_> = lines
                .iter()
                .copied()
                .filter(|l| field(l, "request_seq=") == seq + 1)
                .collect();
            let position = |phase: &str| {
                flip.iter()
                    .position(|l| l.contains(&format!("lifecycle={phase} ")))
                    .unwrap()
            };
            assert!(position("execution_start") < position("flip_ready"));
            assert!(position("flip_ready") < position("flip_deadline"));
            assert!(position("flip_deadline") < position("flip_completion"));
            assert!(position("flip_completion") < position("execution_end"));
            assert!(flip.iter().all(|l| field(l, "submit=") == id));
            assert_ne!(field(lines.last().unwrap(), "epoch="), epoch);
            for pair in lines
                .windows(2)
                .filter(|p| field(p[0], "epoch=") == field(p[1], "epoch="))
            {
                assert!(field(pair[0], "t_ns=") <= field(pair[1], "t_ns="));
                assert_eq!(field(pair[0], "ordinal=") + 1, field(pair[1], "ordinal="));
            }
        }
    }

    #[test]
    fn submit_profile_formats_ids_zero_token_and_both_results() {
        let mut submit = crate::Submit {
            ctx: 7,
            queue: 12,
            submit_id: 4_294_967_301,
            flip_token: 0,
            flags: 0,
            ibs: vec![crate::Ib {
                va: 0x1000,
                dwords: 1,
                kind: 0,
            }],
        };
        let bytes = dump::submit_message(&submit, 123);
        let line = submit_profile_line(&bytes, 20000, 345, true).unwrap();
        assert_eq!(line, "opgpu: phase=submit ctx=7 submit=4294967301 flip_token=0 t_us=20000 execute_us=345 result=ok");
        profile_println!("{line}");
        for len in 0..40 {
            assert_eq!(submit_profile_line(&bytes[..len], 0, 0, true), None);
        }
        submit.flip_token = u64::MAX;
        assert_eq!(
            submit_profile_line(&dump::submit_message(&submit, 124), 20001, 0, false).unwrap(),
            "opgpu: phase=submit ctx=7 submit=4294967301 flip_token=18446744073709551615 t_us=20001 execute_us=0 result=error"
        );
    }

    #[test]
    fn immediate_flip_reads_clock_for_cadence_and_optional_lifecycle() {
        struct ReadClock(usize);
        impl Clock for ReadClock {
            fn elapsed_ns(&mut self) -> u128 {
                self.0 += 1;
                1_000_000
            }
            fn wait_until_ns(&mut self, _: u128) -> Result<(), Fault> {
                Ok(())
            }
        }
        for enabled in [false, true] {
            let ram = ram();
            let mut s = Session::new(ReadClock(0));
            s.lifecycle = Connection::new(enabled);
            s.profile_sync = false;
            assert!(s.command(&ram, &dump::create_message(1, 1, 1)).is_empty());
            for (seq, mode) in [(2, 3), (3, 1)] {
                let mut body = Vec::new();
                for value in [1u32, 0, u32::MAX, mode] {
                    body.extend(value.to_le_bytes());
                }
                body.extend(0u64.to_le_bytes());
                body.extend(0u64.to_le_bytes());
                let before = s.clock.0;
                let events = s.command(&ram, &dump::message(0x31, seq, &body));
                assert_eq!(Header::parse(&events[0]).unwrap().ty, 0x52);
                assert_eq!(s.clock.0 - before, 1 + usize::from(enabled || mode != 3));
            }
        }
    }

    #[test]
    fn flip_profile_formats_dependency_not_argument_with_optional_labels() {
        let mut body = Vec::new();
        for value in [7u32, 2, u32::MAX, 1] {
            body.extend(value.to_le_bytes());
        }
        body.extend(999u64.to_le_bytes()); // argument is not a dependency
        body.extend(4_294_967_301u64.to_le_bytes());
        for labels in [false, true] {
            let mut body = body.clone();
            if labels {
                body.extend(0x1000u64.to_le_bytes());
                body.extend(16u32.to_le_bytes());
                body.extend(0u32.to_le_bytes());
            }
            let bytes = dump::message(0x31, 125, &body);
            let line = flip_profile_line(&bytes, 36683, 16683, true).unwrap();
            assert_eq!(line, "opgpu: phase=flip ctx=7 port=2 index=4294967295 mode=1 submit=4294967301 t_us=36683 flip_us=16683 result=ok");
            if !labels {
                profile_println!("{line}");
            }
            for len in 0..48 {
                assert_eq!(flip_profile_line(&bytes[..len], 0, 0, true), None);
            }
        }
        body[24..32].copy_from_slice(&0u64.to_le_bytes());
        assert_eq!(
            flip_profile_line(&dump::message(0x31, 126, &body), 36684, 1, false).unwrap(),
            "opgpu: phase=flip ctx=7 port=2 index=4294967295 mode=1 submit=0 t_us=36684 flip_us=1 result=error"
        );
    }

    #[test]
    fn draw_batch_readiness_survives_without_detailed_profile_formatting() {
        const CHILD: &str = "OPGPU_TEST_DRAW_BATCH_MODE_CHILD";
        if let Ok(arm) = std::env::var(CHILD) {
            let enabled = arm.starts_with("sync");
            let (ram, mut session, submit) =
                event_budget_fixture(&[opgpu_pm4::header::PKT2_NOP_PAD]);
            session.profile_sync = enabled;
            session.verbose = arm.ends_with("verbose");
            session.runtime.lane.draws = Some(Default::default());
            let frames = session.command(&ram, &submit);
            let engine = session.runtime.lane.draws.as_ref().unwrap();
            assert_eq!(engine.profile_other, enabled);
            assert_eq!(engine.profile_sync, enabled);
            assert_eq!(frames.len(), 1);
            assert_eq!(Header::parse(&frames[0]).unwrap().ty, 0x51);
            // Replay emits no second draw_batch marker or profile detail.
            assert_eq!(session.command(&ram, &submit), frames);
            return;
        }
        for arm in ["normal", "normal_verbose", "sync", "sync_verbose"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "vhost::tests::draw_batch_readiness_survives_without_detailed_profile_formatting", "--nocapture"])
                .env(CHILD, arm).env_remove("OPGPU_PROFILE_SYNC").output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let stdout = String::from_utf8(output.stdout).unwrap();
            let lines: Vec<_> = stdout
                .lines()
                .filter(|l| l.starts_with("opgpu: phase=draw_batch "))
                .collect();
            assert_eq!(lines.len(), 1, "{stdout}");
            let detailed = arm.starts_with("sync");
            if detailed {
                assert!(
                    lines[0].starts_with(
                        "opgpu: phase=draw_batch ctx=1 submit=1 draws=0 pipelines_created="
                    ),
                    "{stdout}"
                );
                for field in [
                    "wait_origins=",
                    "wait_origin_us=",
                    "join_origins=",
                    "eager_submit=",
                    "other_us=",
                    "summary_log_us=",
                    "prep_",
                    "mirror_normalized_ranges_per_draw=",
                    "cmd_",
                ] {
                    assert!(lines[0].contains(field), "missing {field}: {stdout}");
                }
            } else {
                assert_eq!(lines[0], "opgpu: phase=draw_batch ctx=1 submit=1 draws=0");
            }
            for phase in ["draw_cpu", "textures", "seal_queue"] {
                assert_eq!(
                    stdout.contains(&format!("opgpu: phase={phase} ")),
                    detailed,
                    "{stdout}"
                );
            }
            assert!(
                stdout.contains("opgpu: phase=submit ctx=1 submit=1 "),
                "{stdout}"
            );
        }
    }

    #[test]
    fn profile_sync_logs_once_at_completion() {
        const CHILD: &str = "OPGPU_TEST_CADENCE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            struct WaitClock(u128);
            impl Clock for WaitClock {
                fn elapsed_ns(&mut self) -> u128 {
                    self.0
                }
                fn wait_until_ns(&mut self, deadline: u128) -> Result<(), Fault> {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    self.0 = deadline;
                    Ok(())
                }
            }
            let (ram, prepared, submit) = prepared();
            let original_submit = submit.clone();
            let mut session = Session::new(WaitClock(1_000_000));
            session.runtime = prepared.runtime;
            let seq = Header::parse(&submit).unwrap().seq;
            let ctx = u32::from_le_bytes(submit[16..20].try_into().unwrap());
            let id = u64::from_le_bytes(submit[24..32].try_into().unwrap());
            let completed = session.command(&ram, &submit);
            assert_eq!(session.command(&ram, &submit), completed);
            let mut body = Vec::new();
            for value in [ctx, 0, u32::MAX, 1] {
                body.extend(value.to_le_bytes());
            }
            body.extend(0u64.to_le_bytes());
            body.extend(id.to_le_bytes());
            let flip = dump::message(0x31, seq + 1, &body);
            let completed = session.command(&ram, &flip);
            assert_eq!(Header::parse(&completed[0]).unwrap().ty, 0x52);
            assert_eq!(session.command(&ram, &flip), completed);
            body[4..8].copy_from_slice(&9u32.to_le_bytes()); // invalid port
            let invalid_flip = dump::message(0x31, seq + 2, &body);
            let failed = session.command(&ram, &invalid_flip);
            assert_eq!(Header::parse(&failed[0]).unwrap().ty, 0x5f);
            assert_eq!(session.command(&ram, &invalid_flip), failed);
            assert!(session.history.iter().all(|old| old.seq != seq + 2));
            let mut submit = submit;
            submit[12..16].copy_from_slice(&(seq + 3).to_le_bytes());
            submit[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
            let failed = session.command(&ram, &submit);
            assert_eq!(Header::parse(&failed[0]).unwrap().ty, 0x5f);
            assert_eq!(session.command(&ram, &submit), failed);
            submit[12..16].copy_from_slice(&(seq + 4).to_le_bytes());
            submit[44..48].copy_from_slice(&0u32.to_le_bytes()); // invalid IB count
            let failed = session.command(&ram, &submit);
            assert_eq!(failed[0][28..32], proto::E_BAD_MESSAGE.to_le_bytes());
            assert_eq!(session.command(&ram, &submit), failed);
            assert!(session.history.iter().all(|old| old.seq != seq + 4));
            for mut conflict in [original_submit.clone(), flip.clone()] {
                conflict[32] ^= 1;
                let failed = session.command(&ram, &conflict);
                assert_eq!(failed[0][28..32], proto::E_BAD_MESSAGE.to_le_bytes());
                assert_eq!(session.command(&ram, &conflict), failed);
            }
            assert_eq!(session.command(&ram, &flip), completed);
            // Evict replay history without forgetting profiling identities.
            for offset in 5..70 {
                assert!(session
                    .command(&ram, &dump::create_message(100 + offset, 1, seq + offset))
                    .is_empty());
            }
            assert_eq!(
                session.command(&ram, &invalid_flip)[0][28..32],
                proto::E_STALE.to_le_bytes()
            );
            assert_eq!(
                session.command(&ram, &original_submit)[0][28..32],
                proto::E_STALE.to_le_bytes()
            );
            return;
        }
        // Keep the environment shared by parallel unit tests unchanged.
        for enabled in [false, true] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command.args([
                "--exact",
                "vhost::tests::profile_sync_logs_once_at_completion",
                "--nocapture",
            ]);
            command.env(CHILD, "1").env_remove("OPGPU_PROFILE_SYNC");
            if enabled {
                command.env("OPGPU_PROFILE_SYNC", "1");
            }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let stdout = String::from_utf8(output.stdout).unwrap();
            let lines: Vec<_> = stdout
                .lines()
                .filter(|line| {
                    line.starts_with("opgpu: phase=submit ")
                        || line.starts_with("opgpu: phase=flip ")
                })
                .collect();
            assert_eq!(lines.len(), 7, "{stdout}");
            assert!(lines[0].contains(" t_us=1000 "));
            assert!(lines[1].contains(" t_us=16683 "));
            let flip_us: u128 = lines[1]
                .split_whitespace()
                .find_map(|field| {
                    field
                        .strip_prefix("flip_us=")
                        .map(|value| value.parse().unwrap())
                })
                .unwrap();
            assert!(flip_us >= 2000, "{stdout}");
            assert!(lines[0].ends_with("result=ok"));
            assert!(lines[1].ends_with("result=ok"));
            assert!(lines[2].ends_with("result=error"));
            assert!(lines[3].ends_with("result=error"));
            assert!(lines[4].ends_with("result=error"));
            assert!(lines[5].ends_with("result=error"));
            assert!(lines[6].ends_with("result=error"));
        }
    }

    #[test]
    fn profile_identities_stay_bounded() {
        let (ram, mut session, submit) = prepared();
        session.profile_sync = true;
        let seq = Header::parse(&submit).unwrap().seq;
        for index in 0..(PROFILED_IDENTITIES as u32 + 44) {
            let mut body = Vec::new();
            for value in [1u32, 0, index, 3] {
                body.extend(value.to_le_bytes());
            }
            body.extend(0u64.to_le_bytes());
            body.extend(0u64.to_le_bytes());
            let mut bytes = dump::message(0x31, seq, &body);
            bytes[0..4].copy_from_slice(&0u32.to_le_bytes()); // rejected: bad magic
            session.command(&ram, &bytes);
        }
        assert_eq!(session.profiled.len(), PROFILED_IDENTITIES);
        assert_eq!(session.profiled_order.len(), PROFILED_IDENTITIES);
        session.reset();
        assert!(session.profiled.is_empty() && session.profiled_order.is_empty());
    }

    #[test]
    fn profile_sync_logs_rejections_once() {
        const CHILD: &str = "OPGPU_TEST_CADENCE_REJECTION_CHILD";
        if std::env::var_os(CHILD).is_some() {
            for ty in [0x30, 0x31] {
                for rejection in [
                    "magic",
                    "version0",
                    "version2",
                    "length",
                    "oversize",
                    "admission",
                    "conflict",
                    "stale",
                ] {
                    let (ram, mut session, submit) = prepared();
                    let seq = Header::parse(&submit).unwrap().seq;
                    let mut bytes = if ty == 0x30 {
                        submit
                    } else {
                        let mut body = Vec::new();
                        for value in [1u32, 0, u32::MAX, 3] {
                            body.extend(value.to_le_bytes());
                        }
                        body.extend(0u64.to_le_bytes());
                        body.extend(0u64.to_le_bytes());
                        dump::message(ty, seq, &body)
                    };
                    match rejection {
                        "magic" => bytes[0..4].copy_from_slice(&0u32.to_le_bytes()),
                        "version0" => bytes[4..6].copy_from_slice(&0u16.to_le_bytes()),
                        "version2" => bytes[4..6].copy_from_slice(&2u16.to_le_bytes()),
                        "length" => bytes[8..12].copy_from_slice(&0u32.to_le_bytes()),
                        "oversize" => {
                            bytes.resize(MAX_COMMAND + 1, 0);
                            bytes[8..12]
                                .copy_from_slice(&((MAX_COMMAND + 1 - 16) as u32).to_le_bytes());
                        }
                        "admission" => bytes[12..16].copy_from_slice(&(seq + 65).to_le_bytes()),
                        "conflict" | "stale" => {
                            let latest = seq + u32::from(rejection == "stale");
                            assert!(session
                                .command(&ram, &dump::create_message(99, 1, latest))
                                .is_empty());
                        }
                        _ => unreachable!(),
                    }
                    let before = (
                        session.history.len(),
                        session.diagnostics.commands,
                        session.event_seq,
                    );
                    let failed = session.command(&ram, &bytes);
                    let expected = if rejection == "stale" {
                        proto::E_STALE
                    } else {
                        proto::E_BAD_MESSAGE
                    };
                    if rejection == "magic" {
                        assert!(failed.is_empty());
                    } else {
                        assert_eq!(failed[0][28..32], expected.to_le_bytes(), "{rejection}");
                    }
                    assert_eq!(session.command(&ram, &bytes), failed, "{rejection}");
                    assert_eq!(
                        (
                            session.history.len(),
                            session.diagnostics.commands,
                            session.event_seq
                        ),
                        before
                    );
                    assert_eq!(session.profiled.len(), 1);
                    session.reset();
                    assert!(session.profiled.is_empty());
                }
            }
            return;
        }
        for enabled in [false, true] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command.args([
                "--exact",
                "vhost::tests::profile_sync_logs_rejections_once",
                "--nocapture",
            ]);
            command.env(CHILD, "1").env_remove("OPGPU_PROFILE_SYNC");
            if enabled {
                command.env("OPGPU_PROFILE_SYNC", "1");
            }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let stdout = String::from_utf8(output.stdout).unwrap();
            let lines: Vec<_> = stdout
                .lines()
                .filter(|line| line.starts_with("opgpu: phase="))
                .collect();
            assert_eq!(lines.len(), 16, "{stdout}");
            for (i, line) in lines.iter().enumerate() {
                assert!(
                    line.starts_with(if i < 8 {
                        "opgpu: phase=submit "
                    } else {
                        "opgpu: phase=flip "
                    }),
                    "{line}"
                );
                assert!(line.contains(" t_us=1000 "), "{line}");
                assert!(
                    line.ends_with(if i < 8 {
                        "execute_us=0 result=error"
                    } else {
                        "flip_us=0 result=error"
                    }),
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn graphics_mode_survives_transport_reset() {
        use opgpu_vhost::Backend;
        let mut session = Session::new(crate::clock::HostClock::default());
        session.runtime.lane.draws = Some(
            crate::draw::DrawEngine::default()
                .with_compute_route(crate::compute_gpu::ComputeRoute::Gpu),
        );
        let mut inventory = crate::inventory::Inventory::default();
        inventory.submits = 7;
        session.runtime.inventory = Some(inventory);
        session.reset();
        assert_eq!(session.runtime.inventory.as_ref().unwrap().submits, 7);
        assert_eq!(
            session.runtime.lane.draws.as_ref().unwrap().compute_route,
            crate::compute_gpu::ComputeRoute::Gpu
        );
        assert_eq!(
            session.runtime.limits.max_dwords,
            crate::executor::Limits::default().max_dwords
        );
        assert_eq!(session.runtime.limits.max_labels, MAX_EVENTS as u64 - 1);
        session.runtime.lane.draws = None;
        session.reset();
        assert!(session.runtime.lane.draws.is_none());
    }

    #[test]
    fn flip_labels_use_shared_backing_before_completion_and_dedup_never_stores_again() {
        let ram = ram();
        let mut session = Session::new(Time);
        session.runtime.create(7).unwrap();
        session
            .runtime
            .device
            .mappings
            .map(
                7,
                crate::Map {
                    va: 0x20000a0,
                    size: 128,
                    attr: crate::GPU_READ | crate::GPU_WRITE,
                    backing: 0,
                    backing_offset: 0x20000,
                },
            )
            .unwrap();
        for index in [0, 15] {
            session
                .runtime
                .register(
                    7,
                    crate::display::Registration {
                        videoout: 1,
                        index,
                        va: 0x900000000,
                        width: 1,
                        height: 1,
                        pitch: 1,
                        format: 0x80000000,
                        tiling: 0,
                    },
                )
                .unwrap();
        }
        let mut last_message = Vec::new();
        let mut last_events = Vec::new();
        for (seq, index) in [(1, 0), (2, 15)] {
            ram.write(
                0x20000 + u64::from(index) * 8,
                &0x1234567800000001u64.to_le_bytes(),
            )
            .unwrap();
            let mut body = Vec::new();
            for v in [7u32, 1, index, 3] {
                body.extend(v.to_le_bytes());
            }
            body.extend(0u64.to_le_bytes());
            body.extend(0u64.to_le_bytes());
            body.extend(0x20000a0u64.to_le_bytes());
            body.extend(16u32.to_le_bytes());
            body.extend(0u32.to_le_bytes());
            last_message = dump::message(0x31, seq, &body);
            last_events = session.command(&ram, &last_message);
            assert_eq!(last_events.len(), 1);
            assert_eq!(Header::parse(&last_events[0]).unwrap().ty, 0x52);
        }
        let mut bytes = [0; 8];
        ram.read(0x20000, &mut bytes).unwrap();
        assert_eq!(bytes, 0u64.to_le_bytes());
        ram.read(0x20000 + 15 * 8, &mut bytes).unwrap();
        assert_eq!(bytes, 0x1234567800000001u64.to_le_bytes());
        assert_eq!(session.runtime.flip_label_stats().released, 1);
        // A producer can recycle the released slot as soon as completion arrives.
        ram.write(0x20000, &99u64.to_le_bytes()).unwrap();
        assert_eq!(session.command(&ram, &last_message), last_events);
        ram.read(0x20000, &mut bytes).unwrap();
        assert_eq!(bytes, 99u64.to_le_bytes());
        assert_eq!(session.runtime.flip_label_stats().released, 1);
    }

    #[test]
    fn completed_flip_writes_ppm_once_and_missing_scanout_never_faults_guest() {
        use crate::scanout::{Presenter, BGRA8_SRGB};
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "opgpu-frames-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let r = ram();
        let mut s = Session::new(Time);
        let (window_tx, window_rx) = std::sync::mpsc::sync_channel(1);
        s.presenter = Some(
            Presenter::new(
                Some(directory.clone()),
                std::time::Duration::ZERO,
                Some(window_tx.into()),
            )
            .unwrap(),
        );
        let mut create = Vec::new();
        create.extend(7u32.to_le_bytes());
        create.extend(123u32.to_le_bytes());
        create.extend(0u32.to_le_bytes());
        assert!(s.command(&r, &dump::message(0x10, 1, &create)).is_empty());
        s.runtime
            .device
            .mappings
            .map(
                7,
                crate::Map {
                    va: 0x900000000,
                    size: 8,
                    attr: crate::GPU_READ,
                    backing: 0,
                    backing_offset: 0x20000,
                },
            )
            .unwrap();
        r.write(0x20000, &[10, 20, 30, 40, 50, 60, 70, 80]).unwrap();
        let mut reg = Vec::new();
        for word in [7u32, 1, 0] {
            reg.extend(word.to_le_bytes());
        }
        reg.extend(0x900000000u64.to_le_bytes());
        for word in [2u32, 1, 2, BGRA8_SRGB, 0] {
            reg.extend(word.to_le_bytes());
        }
        assert!(s.command(&r, &dump::message(0x40, 2, &reg)).is_empty());
        let mut flip = Vec::new();
        for word in [7u32, 1, 0, 3] {
            flip.extend(word.to_le_bytes());
        }
        flip.extend(99u64.to_le_bytes());
        flip.extend(0u64.to_le_bytes());
        let message = dump::message(0x31, 3, &flip);
        let events = s.command(&r, &message);
        assert_eq!(events.len(), 1);
        assert_eq!(Header::parse(&events[0]).unwrap().ty, 0x52);
        assert_eq!(s.command(&r, &message), events); // dedup must not capture again
        let frame = window_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        assert_eq!(frame.rgba, [30, 20, 10, 40, 70, 60, 50, 80]);
        assert_eq!(
            std::fs::read(directory.join("frame-000001.ppm")).unwrap(),
            [b"P6\n2 1\n255\n".as_slice(), &[30, 20, 10, 70, 60, 50]].concat()
        );
        let manifest = std::fs::read_to_string(directory.join("frames.jsonl")).unwrap();
        assert!(manifest.contains("\"pid\":123"));
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
        // Unmapped pixels remain a presenter error, never a guest flip failure.
        s.runtime.device.mappings.unmap(7, 0x900000000, 8).unwrap();
        let events = s.command(&r, &dump::message(0x31, 4, &flip));
        assert_eq!(Header::parse(&events[0]).unwrap().ty, 0x52);
        s.presenter.take().unwrap().invalidate();
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn cpu_scanout_focus_switch_unregister_and_completion() {
        use crate::scanout::{Presenter, BGRA8_SRGB};
        use std::time::Duration;
        fn send(
            s: &mut Session<Time>,
            ram: &GuestRam,
            seq: &mut u32,
            ty: u16,
            body: &[u8],
        ) -> Vec<Vec<u8>> {
            *seq += 1;
            s.command(ram, &dump::message(ty, *seq, body))
        }
        fn words(words: &[u32]) -> Vec<u8> {
            words.iter().flat_map(|w| w.to_le_bytes()).collect()
        }
        fn flip(s: &mut Session<Time>, ram: &GuestRam, seq: &mut u32, ctx: u32, index: u32) {
            let mut body = words(&[ctx, 0, index, 3]);
            body.extend(42u64.to_le_bytes());
            body.extend(0u64.to_le_bytes());
            let events = send(s, ram, seq, 0x31, &body);
            assert_eq!(events.len(), 1);
            assert_eq!(Header::parse(&events[0]).unwrap().ty, 0x52);
        }
        let ram = ram();
        let mut s = Session::new(Time);
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        s.presenter = Some(Presenter::new(None, Duration::ZERO, Some(tx.into())).unwrap());
        let mut seq = 0;
        let mut registrations = Vec::new();
        for ctx in [7, 8, 9] {
            assert!(send(&mut s, &ram, &mut seq, 0x10, &words(&[ctx, 100 + ctx, 0])).is_empty());
            let va = 0x900000000 + u64::from(ctx) * 0x10000;
            // CPU-only VideoOut uses the same CTX_CREATE/MAP protocol;
            // neither a GC submit nor renderer initialization is required.
            let mut map = words(&[ctx]);
            map.extend(va.to_le_bytes());
            map.extend(256u64.to_le_bytes());
            map.extend(words(&[crate::GPU_READ, 0]));
            map.extend((u64::from(ctx) * 0x10000).to_le_bytes());
            assert!(send(&mut s, &ram, &mut seq, 0x20, &map).is_empty());
            let mut registration = words(&[ctx, 0, 0]);
            registration.extend(va.to_le_bytes());
            registration.extend(words(&[2, 1, 64, BGRA8_SRGB, 0]));
            assert!(send(&mut s, &ram, &mut seq, 0x40, &registration).is_empty());
            registrations.push(registration);
        }
        // CPU stores after registration, no GC submit or renderer involved.
        ram.write(0x70000, &[1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
        ram.write(0x80000, &[10, 20, 30, 255, 40, 50, 60, 255])
            .unwrap();
        ram.write(0x90000, &[70, 80, 90, 255, 100, 110, 120, 255])
            .unwrap();
        let policy = |ctx, title, selected| words(&[ctx, 0, title, selected, 0]);
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(8, 1, 0)).is_empty());
        flip(&mut s, &ram, &mut seq, 8, 0); // unfocused title completes, never observed
        assert!(rx.try_recv().is_err());
        flip(&mut s, &ram, &mut seq, 7, 0);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap().rgba,
            [3, 2, 1, 255, 6, 5, 4, 255]
        );
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(8, 1, 8)).is_empty());
        let revision = s.runtime.scanout_policy_revision();
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(8, 1, 8)).is_empty());
        // Steady flips do not cancel work.
        assert_eq!(s.runtime.scanout_policy_revision(), revision);
        // Compositor policies/flips and re-registration continue while the
        // title has focus. Every caller forwards the same global selection.
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(7, 0, 8)).is_empty());
        for _ in 0..3 {
            flip(&mut s, &ram, &mut seq, 7, 0);
            assert_eq!(s.runtime.scanout_selection(), Some((8, 0)));
        }
        assert_eq!(s.runtime.scanout_policy_revision(), revision + 1);
        assert!(send(&mut s, &ram, &mut seq, 0x40, &registrations[0]).is_empty());
        assert_eq!(s.runtime.scanout_selection(), Some((8, 0)));
        flip(&mut s, &ram, &mut seq, 7, 0);
        flip(&mut s, &ram, &mut seq, 7, u32::MAX); // background blank cannot erase the title
        assert!(rx.try_recv().is_err());
        flip(&mut s, &ram, &mut seq, 8, 0);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap().rgba,
            [30, 20, 10, 255, 60, 50, 40, 255]
        );
        ram.write(0x80000, &[11, 21, 31, 255, 41, 51, 61, 255])
            .unwrap();
        flip(&mut s, &ram, &mut seq, 8, 0);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap().rgba,
            [31, 21, 11, 255, 61, 51, 41, 255]
        );
        // SysCore explicitly returns application focus to ShellUI. Continued
        // title policies/flips must retain the selected composition output.
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(7, 0, 7)).is_empty());
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(8, 1, 7)).is_empty());
        flip(&mut s, &ram, &mut seq, 8, 0);
        assert!(rx.try_recv().is_err());
        flip(&mut s, &ram, &mut seq, 7, 0);
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap().ctx, 7);
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(9, 1, 9)).is_empty());
        flip(&mut s, &ram, &mut seq, 8, 0);
        assert!(rx.try_recv().is_err());
        flip(&mut s, &ram, &mut seq, 9, 0);
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap().ctx, 9);
        // Context death releases selection; explicit system policy restores ShellUI.
        assert!(send(&mut s, &ram, &mut seq, 0x11, &words(&[9])).is_empty());
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(7, 0, 0)).is_empty());
        flip(&mut s, &ram, &mut seq, 7, 0);
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap().ctx, 7);
        let unregister = words(&[8, 0, 0]);
        assert!(send(&mut s, &ram, &mut seq, 0x41, &unregister).is_empty());
        assert!(send(&mut s, &ram, &mut seq, 0x41, &unregister).is_empty());
        assert!(s.runtime.registration(8, 0, 0).is_none());
        assert!(send(&mut s, &ram, &mut seq, 0x40, &registrations[1]).is_empty());
        assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(8, 1, 8)).is_empty());
        flip(&mut s, &ram, &mut seq, 8, 0);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap().rgba,
            [31, 21, 11, 255, 61, 51, 41, 255]
        );
        // Malformed policy is side-effect free and cannot change selection.
        assert_eq!(
            Header::parse(&send(&mut s, &ram, &mut seq, 0x42, &words(&[8, 0, 2, 0, 0]))[0])
                .unwrap()
                .ty,
            0x5f
        );
        assert!(s.runtime.scanout_allowed(8, 0));
        assert!(!s.runtime.scanout_allowed(7, 0));
        assert_eq!(s.diagnostics.submits, 0);
        assert_eq!(s.diagnostics.errors, 1); // only the intentionally malformed policy
        s.presenter.take().unwrap().invalidate();
        // Reset/reconnect drops contexts and policy together. The guest must
        // recreate the context and send its initial policy again before FLIP.
        for restart in 0..2 {
            if restart == 0 {
                s.reset();
            } else {
                s = Session::new(Time);
            }
            assert!(s.runtime.state(8).is_none());
            assert_eq!(s.runtime.scanout_selection(), None);
            assert!(send(&mut s, &ram, &mut seq, 0x10, &words(&[8, 108, 0])).is_empty());
            assert!(send(&mut s, &ram, &mut seq, 0x42, &policy(8, 1, 8)).is_empty());
            flip(&mut s, &ram, &mut seq, 8, u32::MAX);
            flip(&mut s, &ram, &mut seq, 8, u32::MAX);
            assert_eq!(s.runtime.scanout_selection(), Some((8, 0)));
            assert_eq!(s.runtime.scanout_policy_revision(), 1);
        }
    }
    #[test]
    fn diagnostics_have_bounded_output_and_keep_execution_distribution() {
        let mut d = Diagnostics::default();
        let mut summaries = 0;
        for _ in 0..51_812 {
            d.commands += 1;
            summaries += u64::from(d.summary_due());
            d.execution(226);
        }
        assert_eq!(summaries, 12);
        assert_eq!(d.execute_hist[2], 51_812);
        assert_eq!(d.execute_max_us, 226);
        assert_eq!((0..1000).filter(|_| d.error_detail(false)).count(), 8);
        assert_eq!(d.errors, 1000);
        assert!(d.error_detail(true));
    }
    use crate::{dump::Record, fixture};
    use std::{fs::OpenOptions, os::fd::IntoRawFd};
    struct Time;
    impl Clock for Time {
        fn elapsed_ns(&mut self) -> u128 {
            1_000_000
        }
    }
    fn ram() -> GuestRam {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "opgpu-ram-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(0x100000).unwrap();
        let mut ram = GuestRam::default();
        ram.add(file.into_raw_fd(), 0, 0x100000, 0x100000, 0)
            .unwrap();
        ram
    }
    fn prepared() -> (GuestRam, Session<Time>, Vec<u8>) {
        let r = ram();
        let mut s = Session::new(Time);
        let mut submit = Vec::new();
        for record in fixture::synthetic().records {
            match record {
                Record::Page { offset, bytes, .. } => r.write(offset, &bytes).unwrap(),
                Record::Message(b) => {
                    if Header::parse(&b).unwrap().ty == 0x30 {
                        submit = b;
                    } else {
                        assert!(s.command(&r, &b).is_empty());
                    }
                }
                _ => {}
            }
        }
        (r, s, submit)
    }

    fn event_budget_fixture(words: &[u32]) -> (GuestRam, Session<Time>, Vec<u8>) {
        use crate::{Ib, Map, Submit, GPU_READ, GPU_WRITE};
        let r = ram();
        let mut s = Session::new(Time);
        s.runtime.create(1).unwrap();
        for (va, size, backing_offset) in [
            (0x400000, words.len() as u64 * 4, 0x10000),
            (0x500000, 8, 0x8000),
        ] {
            s.runtime
                .device
                .mappings
                .map(
                    1,
                    Map {
                        va,
                        size,
                        attr: GPU_READ | GPU_WRITE,
                        backing: 0,
                        backing_offset,
                    },
                )
                .unwrap();
        }
        r.write(0x10000, &opgpu_pm4::words::to_bytes(words))
            .unwrap();
        let submit = dump::submit_message(
            &Submit {
                ctx: 1,
                queue: 0,
                submit_id: 1,
                flip_token: 0,
                flags: 0,
                ibs: vec![Ib {
                    va: 0x400000,
                    dwords: words.len() as u32,
                    kind: 0,
                }],
            },
            1,
        );
        // This test deliberately fills the event bound; suppress the startup
        // proof that would print the entire label list at normal verbosity.
        s.diagnostics.submits = 4;
        (r, s, submit)
    }

    fn late_compute_fixture() -> (GuestRam, Session<Time>, Vec<u8>) {
        use crate::{compute_queue::QueueMap, Map, GPU_READ, GPU_WRITE};
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        // Publish a prefix, call a nested wait, then publish the final fence.
        let root = [
            pkt3(opcode::WRITE_DATA, 3, false),
            5 << 8,
            0x500004,
            0,
            7,
            pkt3(opcode::INDIRECT_BUFFER, 2, false),
            0x400100,
            0,
            7,
            pkt3(opcode::EVENT_WRITE_EOP, 4, false),
            0x514,
            0x500004,
            1 << 29,
            99,
            0,
        ];
        let (ram, mut s, submit) = event_budget_fixture(&root);
        let nested = [
            pkt3(opcode::WAIT_REG_MEM, 5, false),
            0x13,
            0x500000,
            0,
            1,
            !0,
            10,
        ];
        ram.write(0x10100, &to_bytes(&nested)).unwrap();
        for (va, size, offset, attr) in [
            (0x400100, 28, 0x10100, GPU_READ),
            (0x600000, 256, 0x40000, GPU_READ),
            (0x700000, 8, 0x9000, GPU_WRITE),
        ] {
            s.runtime
                .device
                .mappings
                .map(
                    1,
                    Map {
                        va,
                        size,
                        attr,
                        backing: 0,
                        backing_offset: offset,
                    },
                )
                .unwrap();
        }
        s.runtime
            .queue_map(
                1,
                QueueMap {
                    queue: 1,
                    pipe: 0,
                    slot: 0,
                    priority: 0,
                    ring_log2: 8,
                    ring_va: 0x600000,
                    rptr_va: 0x700000,
                    doorbell_va: 0x700004,
                },
            )
            .unwrap();
        (ram, s, submit)
    }

    #[test]
    fn late_compute_doorbell_resumes_graphics_wait_without_replaying_prefix() {
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        let (ram, mut s, submit) = late_compute_fixture();
        let mut q = queue(&ram);
        ram.write(0x20000, &submit).unwrap();
        post(&ram, 0, 0x20000, submit.len() as u32, false);
        post(&ram, 1, 0x30000, 44, true);
        assert_eq!(s.process(&ram, &mut q), 1); // Prefix RX only; SUBMIT retained.
        assert!(s.runtime.submit_pending(1));
        assert_eq!(u32at(&ram, 0x8004), 7);
        assert_eq!(s.diagnostics.errors, 0);
        let deadline = s.waits[&1].deadline;
        s.waits.get_mut(&1).unwrap().poll_at = deadline;
        let packets = s.diagnostics.packets;
        assert_eq!(s.process(&ram, &mut q), 0);
        assert_eq!(s.waits[&1].deadline, deadline);
        assert_eq!(
            s.diagnostics.packets, packets,
            "no polling before the scheduled wake"
        );
        // Recycling already acquired commands must not replace the saved frames.
        ram.write(0x10000, &[0; 60]).unwrap();
        ram.write(0x10100, &[0; 28]).unwrap();
        // A later control stays behind the retained submit, while MAP/DOORBELL
        // from the timer must pass it. The producer uses newly mapped storage.
        let unmap = dump::message(
            proto::QUEUE_UNMAP,
            2,
            &[1u32.to_le_bytes(), 1u32.to_le_bytes()].concat(),
        );
        ram.write(0x21000, &unmap).unwrap();
        post(&ram, 2, 0x21000, unmap.len() as u32, false);
        assert_eq!(s.process(&ram, &mut q), 0);
        assert!(s.runtime.queue_status(1, 1).is_some());
        let work = [
            pkt3(opcode::WRITE_DATA, 3, false) | 2,
            5 << 8,
            0x800000,
            0,
            42,
            pkt3(opcode::WRITE_DATA, 3, false) | 2,
            5 << 8,
            0x500000,
            0,
            1,
        ];
        ram.write(0x40000, &to_bytes(&work)).unwrap();
        ram.write_release(0x9004, &10u32.to_le_bytes()).unwrap();
        let map = dump::map_message(
            1,
            &crate::Map {
                va: 0x800000,
                size: 4,
                attr: crate::GPU_WRITE,
                backing: 0,
                backing_offset: 0xa000,
            },
            3,
        );
        ram.write(0x22000, &map).unwrap();
        post(&ram, 3, 0x22000, map.len() as u32, false);
        assert_eq!(s.process(&ram, &mut q), 1);
        assert_eq!(u32at(&ram, 0xa000), 0, "MAP alone does not acquire work");
        let bell = dump::doorbell_message(1, 1, 10, 4);
        ram.write(0x23000, &bell).unwrap();
        post(&ram, 4, 0x23000, bell.len() as u32, false);
        for (head, addr) in [(5, 0x31000), (6, 0x32000), (7, 0x33000), (1, 0x34000)] {
            post(&ram, head, addr, 44, true);
        }
        s.process(&ram, &mut q);
        assert!(s.waits.is_empty());
        assert!(!s.runtime.submit_pending(1));
        assert_eq!(u32at(&ram, 0xa000), 42);
        assert_eq!(u32at(&ram, 0x8000), 1);
        assert_eq!(
            u32at(&ram, 0x8004),
            99,
            "the original graphics fence resumed"
        );
        assert_eq!(u32at(&ram, 0x9000), 10);
        assert!(
            s.runtime.queue_status(1, 1).is_none(),
            "later control executes after completion"
        );
        assert_eq!(s.diagnostics.errors, 0);
        let frames = s.command(&ram, &submit);
        assert_eq!(
            frames.len(),
            5,
            "prefix, two compute writes, final fence, completion"
        );
        assert_eq!(Header::parse(&frames[4]).unwrap().ty, 0x51);
        assert_eq!(&frames[4][20..28], &1u64.to_le_bytes());
        let used_count = u16at(&ram, 0x3002);
        let used: Vec<_> = (used_count.saturating_sub(8)..used_count)
            .map(|i| u32at(&ram, 0x3004 + u64::from(i % 8) * 8))
            .collect();
        assert!(
            used.iter().position(|&h| h == 0).unwrap() < used.iter().position(|&h| h == 2).unwrap()
        );
        ram.write(0x8004, &0u32.to_le_bytes()).unwrap();
        assert_eq!(s.command(&ram, &submit), frames);
        assert_eq!(u32at(&ram, 0x8004), 0, "duplicate cannot execute again");
    }

    #[test]
    fn cpu_release_resumes_live_memory_wait_without_doorbell_or_compute_queue() {
        for mapped_compute in [false, true] {
            let (ram, mut s, submit) = late_compute_fixture();
            if !mapped_compute {
                s.runtime.queue_unmap(1, 1).unwrap();
            }
            let mut q = queue(&ram);
            ram.write(0x20000, &submit).unwrap();
            post(&ram, 0, 0x20000, submit.len() as u32, false);
            post(&ram, 1, 0x30000, 44, true);
            s.process(&ram, &mut q);
            assert!(s.runtime.submit_pending(1));
            assert_eq!(s.diagnostics.errors, 0);
            let deadline = s.waits[&1].deadline;
            assert!(s.poll_deadline().unwrap() < deadline);
            // A timer wake with no release retains the same owner/deadline.
            s.waits.get_mut(&1).unwrap().poll_at = std::time::Instant::now();
            s.process(&ram, &mut q);
            assert_eq!(s.waits[&1].deadline, deadline);
            assert_eq!(u32at(&ram, 0x8004), 7);
            // No ingress command follows the CPU's release store.
            ram.write_release(0x8000, &1u32.to_le_bytes()).unwrap();
            s.waits.get_mut(&1).unwrap().poll_at = std::time::Instant::now();
            for (head, addr) in [(1, 0x31000), (2, 0x32000)] {
                post(&ram, head, addr, 44, true);
            }
            s.process(&ram, &mut q);
            assert!(s.waits.is_empty());
            assert!(!s.runtime.submit_pending(1));
            assert_eq!(s.diagnostics.errors, 0);
            assert_eq!(u32at(&ram, 0x8004), 99);
            let frames = s.command(&ram, &submit);
            assert_eq!(frames.len(), 3); // Prefix, original final fence, completion.
            assert_eq!(Header::parse(&frames[2]).unwrap().ty, 0x51);
            assert_eq!(&frames[2][20..28], &1u64.to_le_bytes());
        }
    }

    #[test]
    fn cpu_memory_wait_without_compute_faults_only_at_absolute_timeout() {
        let (ram, mut s, submit) = late_compute_fixture();
        s.runtime.queue_unmap(1, 1).unwrap();
        let mut q = queue(&ram);
        ram.write(0x20000, &submit).unwrap();
        post(&ram, 0, 0x20000, submit.len() as u32, false);
        post(&ram, 1, 0x30000, 44, true);
        s.process(&ram, &mut q);
        assert_eq!(s.diagnostics.errors, 0);
        let deadline = s.waits[&1].deadline;
        s.waits.get_mut(&1).unwrap().poll_at = std::time::Instant::now();
        s.process(&ram, &mut q);
        assert_eq!(s.waits[&1].deadline, deadline);
        s.waits.get_mut(&1).unwrap().deadline = std::time::Instant::now();
        post(&ram, 1, 0x31000, 2048, true);
        s.process(&ram, &mut q);
        assert!(s.waits.is_empty());
        assert!(!s.runtime.submit_pending(1));
        assert_eq!(s.diagnostics.errors, 1);
        assert_eq!(u32at(&ram, 0x8004), 7, "no invented final fence");
        let frames = s.command(&ram, &submit);
        assert_eq!(frames.len(), 2); // Prefix and terminal error, no completion.
        assert_eq!(Header::parse(&frames[1]).unwrap().ty, 0x5f);
    }

    #[test]
    fn timer_retries_do_not_starve_ingress_with_multiple_cpu_waiters() {
        use crate::{Map, GPU_READ, GPU_WRITE};
        let (ram, mut s, submit) = late_compute_fixture();
        s.runtime.queue_unmap(1, 1).unwrap();
        // Deliberately exceed a timer interval in each unsuccessful poll batch.
        // The assertion is about progress and ownership, not elapsed time.
        s.runtime.limits.wait_polls = 16_384;
        let mut q = queue(&ram);
        for ctx in 1u32..=3 {
            if ctx != 1 {
                s.runtime.create(ctx).unwrap();
                for (va, size, backing_offset) in [
                    (0x400000, 60, 0x10000),
                    (0x400100, 28, 0x10100),
                    (0x500000, 8, 0x8000),
                ] {
                    s.runtime
                        .device
                        .mappings
                        .map(
                            ctx,
                            Map {
                                va,
                                size,
                                attr: GPU_READ | GPU_WRITE,
                                backing: 0,
                                backing_offset,
                            },
                        )
                        .unwrap();
                }
            }
            let mut bytes = submit.clone();
            bytes[12..16].copy_from_slice(&ctx.to_le_bytes());
            bytes[16..20].copy_from_slice(&ctx.to_le_bytes());
            let addr = 0x20000 + u64::from(ctx) * 0x1000;
            ram.write(addr, &bytes).unwrap();
            post(&ram, (ctx - 1) as u16, addr, bytes.len() as u32, false);
            post(
                &ram,
                (ctx + 2) as u16,
                0x30000 + u64::from(ctx) * 0x1000,
                2048,
                true,
            );
        }
        s.process(&ram, &mut q);
        assert_eq!(s.waits.len(), 3, "all three contexts reached their waits");
        assert!(
            s.commands.is_empty(),
            "timer retries allowed ingress to run"
        );
        assert_eq!(s.diagnostics.errors, 0);
        for ctx in 1..=3 {
            assert!(s.runtime.submit_pending(ctx));
        }
        s.reset();
    }

    #[test]
    fn blocked_graphics_wait_yields_to_another_context_and_keeps_its_replayed_head() {
        let (ram, mut s, submit) = late_compute_fixture();
        let mut q = queue(&ram);
        ram.write(0x20000, &submit).unwrap();
        post(&ram, 0, 0x20000, submit.len() as u32, false);
        post(&ram, 1, 0x30000, 44, true);
        assert_eq!(s.process(&ram, &mut q), 1);
        let deadline = s.waits[&1].deadline;
        s.stopped();
        post(&ram, 0, 0x20000, submit.len() as u32, false);
        s.runtime.create(2).unwrap();
        let other = dump::submit_message(
            &crate::Submit {
                ctx: 2,
                queue: 0,
                submit_id: 7,
                flip_token: 0,
                flags: 0,
                ibs: Vec::new(),
            },
            2,
        );
        ram.write(0x21000, &other).unwrap();
        post(&ram, 2, 0x21000, other.len() as u32, false);
        post(&ram, 3, 0x31000, 44, true);
        assert_eq!(s.process(&ram, &mut q), 2);
        assert_eq!(s.waits.len(), 1);
        assert_eq!((s.waits[&1].head, s.waits[&1].deadline), (0, deadline));
        assert_eq!(
            s.commands.len(),
            0,
            "replayed owned head is not admitted twice"
        );
        assert_eq!(u32at(&ram, 0x31010), 2);
        assert_eq!(u32at(&ram, 0x8004), 7);
        s.reset();
        assert!(s.waits.is_empty());
        assert!(!s.runtime.submit_pending(1));
    }

    #[test]
    fn blocked_graphics_wait_has_one_deadline_and_retains_head_until_error_delivery() {
        let (ram, mut s, submit) = late_compute_fixture();
        let mut q = queue(&ram);
        ram.write(0x20000, &submit).unwrap();
        post(&ram, 0, 0x20000, submit.len() as u32, false);
        post(&ram, 1, 0x30000, 44, true);
        s.process(&ram, &mut q);
        let deadline = s.waits[&1].deadline;
        // An unchanged acquired pointer may retry once, but never renews it.
        let bell = dump::doorbell_message(1, 1, 0, 2);
        ram.write(0x21000, &bell).unwrap();
        post(&ram, 2, 0x21000, bell.len() as u32, false);
        s.process(&ram, &mut q);
        assert_eq!(s.waits[&1].deadline, deadline);
        assert!(
            s.command(&ram, &submit).is_empty(),
            "in-flight duplicate has no terminal result"
        );
        s.stopped();
        assert_eq!(s.waits[&1].deadline, deadline);
        s.waits.get_mut(&1).unwrap().deadline = std::time::Instant::now();
        s.process(&ram, &mut q);
        assert!(s.waits.is_empty());
        assert_eq!(s.pending_head, Some(0));
        assert_eq!(
            s.pending_events(),
            1,
            "terminal error needs RX before returning head"
        );
        post(&ram, 1, 0x31000, 44, true);
        assert_eq!(
            s.process(&ram, &mut q),
            1,
            "short receive retains ERROR and head"
        );
        assert_eq!(s.pending_head, Some(0));
        post(&ram, 1, 0x31000, 2048, true);
        let completed = s.process(&ram, &mut q);
        assert_eq!(
            completed,
            2,
            "pending={} head={:?} receives={} used={}",
            s.pending_events(),
            s.pending_head,
            s.receives.len(),
            u16at(&ram, 0x3002)
        );
        assert_eq!(
            Header::parse(&s.command(&ram, &submit)[1]).unwrap().ty,
            0x5f
        );
        assert_eq!(u32at(&ram, 0x8004), 7, "no fabricated later fence");
        assert!(!s.runtime.submit_pending(1));
        s.reset();
        assert!(s.waits.is_empty());
    }

    #[test]
    fn doorbell_mapping_sync_bounds_live_queue_work_and_replays_once() {
        use crate::{compute_queue::QueueMap, Map, Submit, GPU_READ, GPU_WRITE};
        use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
        let (ram, mut s, _) = event_budget_fixture(&[pkt3(opcode::NOP, 0, false), 0]);
        for map in [
            Map {
                va: 0x600000,
                size: 256,
                attr: GPU_READ,
                backing: 0,
                backing_offset: 0x30000,
            },
            Map {
                va: 0x700000,
                size: 8,
                attr: GPU_WRITE,
                backing: 0,
                backing_offset: 0x9000,
            },
        ] {
            s.runtime.device.mappings.map(1, map).unwrap();
        }
        s.runtime
            .queue_map(
                1,
                QueueMap {
                    queue: 1,
                    pipe: 0,
                    slot: 0,
                    priority: 0,
                    ring_log2: 8,
                    ring_va: 0x600000,
                    rptr_va: 0x700000,
                    doorbell_va: 0x700004,
                },
            )
            .unwrap();
        let words = [
            pkt3(opcode::WRITE_DATA, 3, false) | 2,
            5 << 8,
            0x500000,
            0,
            7,
            pkt3(opcode::WRITE_DATA, 3, false) | 2,
            5 << 8,
            0x800000,
            0,
            42,
        ];
        ram.write(0x30000, &to_bytes(&words)).unwrap();
        // The guest publishes newer work after the first plan freezes. The
        // live doorbell is newer than the synchronized announcement from C0.
        ram.write_release(0x9004, &10u32.to_le_bytes()).unwrap();
        let bell = dump::doorbell_message(1, 1, 5, 1);
        assert!(s.command(&ram, &bell).is_empty());
        let mut submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: Vec::new(),
        };
        let events = s.command(&ram, &dump::submit_message(&submit, 2));
        assert_eq!(events.len(), 2);
        assert_eq!(Header::parse(&events[1]).unwrap().ty, 0x51);
        assert_eq!(u32at(&ram, 0x9000), 5);
        assert_eq!(u32at(&ram, 0x8000), 7);
        assert!(s.runtime.queue_status(1, 1).unwrap().fault.is_none());
        // The next kick exports the new buffer before announcing its pointer.
        let map = Map {
            va: 0x800000,
            size: 4,
            attr: GPU_WRITE,
            backing: 0,
            backing_offset: 0xa000,
        };
        assert!(s.command(&ram, &dump::map_message(1, &map, 3)).is_empty());
        assert!(s
            .command(&ram, &dump::doorbell_message(1, 1, 10, 4))
            .is_empty());
        assert!(s.command(&ram, &bell).is_empty()); // replay cannot rewind to 5
        submit.submit_id += 1;
        let events = s.command(&ram, &dump::submit_message(&submit, 5));
        assert_eq!(Header::parse(&events[1]).unwrap().ty, 0x51);
        assert_eq!(u32at(&ram, 0xa000), 42);
        assert_eq!(u32at(&ram, 0x9000), 10);
        assert!(s.runtime.queue_status(1, 1).unwrap().fault.is_none());
        let mut malformed = dump::doorbell_message(1, 1, 15, 6);
        malformed.pop();
        let error = s.command(&ram, &malformed);
        assert_eq!(Header::parse(&error[0]).unwrap().ty, 0x5f);
        assert_eq!(
            u32::from_le_bytes(error[0][28..32].try_into().unwrap()),
            proto::E_BAD_MESSAGE
        );
    }

    #[test]
    fn state_dwords_do_not_spend_label_event_slots() {
        use opgpu_pm4::{
            header::{pkt3, PKT2_NOP_PAD},
            opcode,
        };
        let mut words = vec![PKT2_NOP_PAD; MAX_EVENTS + 100];
        words.extend([
            pkt3(opcode::EVENT_WRITE_EOP, 4, false),
            0x514,
            0x500000,
            (2 << 29) | (2 << 24),
            99,
            0,
        ]);
        let (r, mut s, submit) = event_budget_fixture(&words);
        let events = s.command(&r, &submit);
        assert_eq!(events.len(), 2);
        assert_eq!(Header::parse(&events[0]).unwrap().ty, 0x50);
        assert_eq!(&events[0][40..44], &2u32.to_le_bytes());
        assert_eq!(Header::parse(&events[1]).unwrap().ty, 0x51);
        assert_eq!(u32at(&r, 0x8000), 99);
        assert_eq!(
            s.command(&r, &submit),
            events,
            "dedup keeps the original complete event list"
        );
    }

    #[test]
    fn compute_and_graphics_share_the_response_event_budget() {
        use opgpu_pm4::{header::pkt3, opcode};
        for compute_only in [false, true] {
            let graphics = [
                pkt3(opcode::EVENT_WRITE_EOP, 4, false),
                0x514,
                0x500000,
                1 << 29,
                0xfeed,
                0,
            ];
            let (r, mut s, mut submit) = event_budget_fixture(&graphics);
            if compute_only {
                submit = dump::submit_message(
                    &crate::Submit {
                        ctx: 1,
                        queue: 0,
                        submit_id: 1,
                        flip_token: 0,
                        flags: 0,
                        ibs: Vec::new(),
                    },
                    1,
                );
            }
            let mut ring = Vec::new();
            for value in 0..MAX_EVENTS as u32 - 1 {
                ring.extend([
                    pkt3(opcode::WRITE_DATA, 3, false) | 2,
                    5 << 8,
                    0x500000,
                    0,
                    value,
                ]);
            }
            s.runtime
                .device
                .mappings
                .map(
                    1,
                    crate::Map {
                        va: 0x600000,
                        size: 1 << 19,
                        attr: crate::GPU_READ,
                        backing: 0,
                        backing_offset: 0x30000,
                    },
                )
                .unwrap();
            s.runtime
                .device
                .mappings
                .map(
                    1,
                    crate::Map {
                        va: 0x700000,
                        size: 8,
                        attr: crate::GPU_WRITE,
                        backing: 0,
                        backing_offset: 0x9000,
                    },
                )
                .unwrap();
            s.runtime
                .queue_map(
                    1,
                    crate::compute_queue::QueueMap {
                        queue: 1,
                        pipe: 0,
                        slot: 0,
                        priority: 0,
                        ring_log2: 19,
                        ring_va: 0x600000,
                        rptr_va: 0x700000,
                        doorbell_va: 0x700004,
                    },
                )
                .unwrap();
            r.write(0x30000, &opgpu_pm4::words::to_bytes(&ring))
                .unwrap();
            r.write_release(0x9004, &(ring.len() as u32).to_le_bytes())
                .unwrap();
            s.runtime.queue_doorbell(1, 1, ring.len() as u32).unwrap();
            let events = s.command(&r, &submit);
            assert_eq!(events.len(), MAX_EVENTS);
            assert!(events[..MAX_EVENTS - 1]
                .iter()
                .all(|e| Header::parse(e).unwrap().ty == 0x50));
            assert_eq!(
                Header::parse(events.last().unwrap()).unwrap().ty,
                if compute_only { 0x51 } else { 0x5f }
            );
            assert_eq!(
                u32at(&r, 0x8000),
                MAX_EVENTS as u32 - 2,
                "the graphics label must fail before its unreported store"
            );
            assert_eq!(
                s.command(&r, &submit),
                events,
                "dedup retains the bounded prefix"
            );
        }
    }

    #[test]
    fn full_label_event_budget_reports_error_without_an_unreported_store() {
        use opgpu_pm4::{header::pkt3, opcode};
        let mut words = Vec::new();
        for value in 0..MAX_EVENTS as u32 {
            words.extend([
                pkt3(opcode::EVENT_WRITE_EOP, 4, false),
                0x514,
                0x500000,
                1 << 29,
                value,
                0,
            ]);
        }
        let (r, mut s, submit) = event_budget_fixture(&words);
        let events = s.command(&r, &submit);
        assert_eq!(events.len(), MAX_EVENTS);
        assert!(events[..MAX_EVENTS - 1]
            .iter()
            .all(|e| Header::parse(e).unwrap().ty == 0x50));
        assert_eq!(Header::parse(events.last().unwrap()).unwrap().ty, 0x5f);
        assert_eq!(u32at(&r, 0x8000), MAX_EVENTS as u32 - 2);
        assert_eq!(
            s.command(&r, &submit),
            events,
            "dedup neither loses labels nor repeats stores"
        );
        // The cap is per submit. A real later EOP still writes and reports its
        // completion on the same context after the bounded failure.
        r.write(0x10010, &99u32.to_le_bytes()).unwrap();
        let mut next = submit;
        next[12..16].copy_from_slice(&2u32.to_le_bytes());
        next[24..32].copy_from_slice(&2u64.to_le_bytes());
        next[56..60].copy_from_slice(&6u32.to_le_bytes());
        let recovered = s.command(&r, &next);
        assert_eq!(recovered.len(), 2);
        assert_eq!(Header::parse(&recovered[0]).unwrap().ty, 0x50);
        assert_eq!(Header::parse(&recovered[1]).unwrap().ty, 0x51);
        assert_eq!(u32at(&r, 0x8000), 99);
    }
    fn u32at(r: &GuestRam, at: u64) -> u32 {
        let mut b = [0; 4];
        r.read(at, &mut b).unwrap();
        u32::from_le_bytes(b)
    }
    fn u16at(r: &GuestRam, at: u64) -> u16 {
        let mut b = [0; 2];
        r.read(at, &mut b).unwrap();
        u16::from_le_bytes(b)
    }
    fn post(r: &GuestRam, head: u16, gpa: u64, len: u32, write: bool) {
        let mut desc = gpa.to_le_bytes().to_vec();
        desc.extend(len.to_le_bytes());
        desc.extend((if write { 2u16 } else { 0 }).to_le_bytes());
        desc.extend(0u16.to_le_bytes());
        r.write(0x1000 + head as u64 * 16, &desc).unwrap();
        let idx = u16at(r, 0x2002);
        r.write(0x2004 + (idx % 8) as u64 * 2, &head.to_le_bytes())
            .unwrap();
        r.write(0x2002, &idx.wrapping_add(1).to_le_bytes()).unwrap();
    }
    fn queue(r: &GuestRam) -> Queue {
        Queue::new(
            r,
            8,
            opgpu_vhost::virtq::VringAddr {
                desc: 0x101000,
                avail: 0x102000,
                used: 0x103000,
            },
            0,
        )
        .unwrap()
    }
    #[test]
    fn distinct_submits_reuse_maps_and_revocation_cannot_touch_replacement() {
        let (r, mut s, mut submit) = prepared();
        let mut seq = Header::parse(&submit).unwrap().seq;
        let mut run = |s: &mut Session<Time>, seq: u32, id: u64| {
            submit[12..16].copy_from_slice(&seq.to_le_bytes());
            submit[24..32].copy_from_slice(&id.to_le_bytes());
            s.command(&r, &submit)
        };
        for id in 1..=3 {
            let events = run(&mut s, seq, id);
            assert_eq!(events.len(), 7, "six labels and one completion, no re-MAP");
            assert_eq!(Header::parse(events.last().unwrap()).unwrap().ty, 0x51);
            seq += 1;
        }
        let va = fixture::IB_VAS[1];
        let mut body = 1u32.to_le_bytes().to_vec();
        body.extend(va.to_le_bytes());
        body.extend(4096u64.to_le_bytes());
        assert!(s.command(&r, &dump::message(0x21, seq, &body)).is_empty());
        seq += 1;
        let sentinel = [0xa5; 8];
        r.write(0x5600, &sentinel).unwrap();
        let errors = run(&mut s, seq, 4);
        assert_eq!(errors.len(), 1);
        assert_eq!(Header::parse(&errors[0]).unwrap().ty, 0x5f);
        seq += 1;
        let mut replacement = vec![0; 4096];
        r.read(0x5000, &mut replacement).unwrap();
        r.write(0x9000, &replacement).unwrap();
        assert!(s
            .command(
                &r,
                &dump::map_message(
                    1,
                    &crate::Map {
                        va,
                        size: 4096,
                        attr: crate::GPU_READ,
                        backing: 0,
                        backing_offset: 0x9000,
                    },
                    seq
                )
            )
            .is_empty());
        seq += 1;
        let errors = run(&mut s, seq, 5);
        assert_eq!(Header::parse(&errors[0]).unwrap().ty, 0x5f);
        seq += 1;
        body.extend((crate::GPU_READ | crate::GPU_WRITE).to_le_bytes());
        assert!(s.command(&r, &dump::message(0x22, seq, &body)).is_empty());
        seq += 1;
        assert_eq!(run(&mut s, seq, 6).len(), 7);
        let mut old = [0; 8];
        r.read(0x5600, &mut old).unwrap();
        assert_eq!(old, sentinel, "revoked backing never receives new writes");
        r.read(0x9600, &mut old).unwrap();
        assert_ne!(
            old, sentinel,
            "replacement is used only after MAP permission grant"
        );
    }

    #[test]
    fn flip_done_is_36_bytes_cached_once_wrapping_and_survives_short_receive() {
        let (r, mut s, submit) = prepared();
        let ctx = u32::from_le_bytes(submit[16..20].try_into().unwrap());
        let seq = Header::parse(&submit).unwrap().seq + 1;
        let mut b = ctx.to_le_bytes().to_vec();
        b.extend(1u32.to_le_bytes());
        b.extend(u32::MAX.to_le_bytes());
        b.extend(3u32.to_le_bytes());
        b.extend(u64::MAX.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        let flip = dump::message(0x31, seq, &b);
        s.event_seq = u32::MAX;
        let frames = s.command(&r, &flip);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].len(), 36);
        assert_eq!(Header::parse(&frames[0]).unwrap().ty, 0x52);
        assert_eq!(Header::parse(&frames[0]).unwrap().seq, 0);
        assert_eq!(s.command(&r, &flip), frames);
        assert_eq!(s.event_seq, 0, "duplicate does not schedule another flip");
        s.pending.extend(frames.clone());
        let mut q = queue(&r);
        post(&r, 0, 0x8000, 35, true);
        s.process(&r, &mut q);
        assert_eq!(s.pending_events(), 1);
        assert_eq!(u32at(&r, 0x3008), 0);
        post(&r, 1, 0x9000, 36, true);
        s.process(&r, &mut q);
        assert_eq!(s.pending_events(), 0);
        assert_eq!(u32at(&r, 0x3010), 36);
        let mut output = vec![0; 36];
        r.read(0x9000, &mut output).unwrap();
        assert_eq!(output, frames[0]);
    }
    #[test]
    fn labels_are_44_byte_events_multiple_per_submit_and_duplicates_keep_sequences() {
        let (r, mut s, submit) = prepared();
        let frames = s.command(&r, &submit);
        assert_eq!(frames.len(), 7);
        for (i, frame) in frames[..6].iter().enumerate() {
            assert_eq!(frame.len(), 44);
            assert_eq!(Header::parse(frame).unwrap().seq, i as u32 + 1);
        }
        assert_eq!(frames[6].len(), 28);
        r.write(0x5500, &0u64.to_le_bytes()).unwrap();
        assert_eq!(s.command(&r, &submit), frames);
        assert_eq!(
            u32at(&r, 0x5500),
            0,
            "a replay must not execute its writes again"
        );
        let mut changed = submit.clone();
        changed[32] = 1;
        assert_eq!(
            u32::from_le_bytes(s.command(&r, &changed)[0][28..32].try_into().unwrap()),
            1
        );
    }
    #[test]
    fn request_and_event_sequence_wrap_and_stale_window() {
        let (r, _, mut submit) = prepared();
        let mut s = Session::new(Time);
        let mut seq = u32::MAX - 3;
        for rec in fixture::synthetic().records {
            if let Record::Message(mut b) = rec {
                b[12..16].copy_from_slice(&seq.to_le_bytes());
                if Header::parse(&b).unwrap().ty == 0x30 {
                    submit = b;
                } else {
                    assert!(s.command(&r, &b).is_empty());
                }
                seq = seq.wrapping_add(1);
            }
        }
        s.event_seq = u32::MAX - 2;
        let frames = s.command(&r, &submit);
        assert_eq!(
            frames
                .iter()
                .map(|b| Header::parse(b).unwrap().seq)
                .collect::<Vec<_>>(),
            [u32::MAX - 1, u32::MAX, 0, 1, 2, 3, 4]
        );
        assert_eq!(s.command(&r, &submit), frames);
        for i in 0..65 {
            let b = dump::create_message(100 + i, 1, seq);
            assert!(s.command(&r, &b).is_empty());
            seq = seq.wrapping_add(1);
        }
        assert_eq!(
            u32::from_le_bytes(s.command(&r, &submit)[0][28..32].try_into().unwrap()),
            3
        );
    }
    #[test]
    fn backpressure_short_receives_and_receive_starvation_keep_every_event() {
        let (r, mut s, submit) = prepared();
        let mut q = queue(&r);
        r.write(0x20000, &submit).unwrap();
        post(&r, 0, 0x20000, submit.len() as u32, false);
        assert_eq!(s.process(&r, &mut q), 0);
        assert_eq!(s.pending_events(), 7);
        // A command behind a blocked submit cannot destroy its context early.
        let destroy = dump::message(0x11, 6, &1u32.to_le_bytes());
        r.write(0x21000, &destroy).unwrap();
        post(&r, 1, 0x21000, destroy.len() as u32, false);
        post(&r, 2, 0x30000, 32, true);
        s.process(&r, &mut q);
        assert_eq!(s.pending_events(), 7);
        assert!(s.runtime.state(1).is_some());
        assert_eq!(u32at(&r, 0x3004 + 4), 0, "short RX returned empty");
        for _ in 0..7 {
            post(&r, 2, 0x30000, 44, true);
            s.process(&r, &mut q);
        }
        assert_eq!(s.pending_events(), 0);
        assert!(s.runtime.state(1).is_none());
        assert_eq!(s.event_sequence(), 7);
    }

    #[test]
    fn rejected_control_keeps_its_head_until_error_delivery_after_rx_exhaustion() {
        let (r, mut s, submit) = prepared();
        let mut q = queue(&r);
        let seq = Header::parse(&submit).unwrap().seq + 1;
        // Another context's submit consumes every posted RX just before this
        // nonexistent context's DESTROY is rejected.
        let rejected = dump::message(0x11, seq, &99u32.to_le_bytes());
        r.write(0x20000, &submit).unwrap();
        r.write(0x21000, &rejected).unwrap();
        post(&r, 0, 0x20000, submit.len() as u32, false);
        post(&r, 1, 0x30000, 44, true);
        post(&r, 2, 0x21000, rejected.len() as u32, false);
        assert_eq!(s.process(&r, &mut q), 1);
        for _ in 1..7 {
            post(&r, 1, 0x30000, 44, true);
            s.process(&r, &mut q);
        }
        assert_eq!(u16at(&r, 0x3002), 8); // seven events, then SUBMIT head
        assert_eq!(u32at(&r, 0x3004 + 7 * 8), 0);
        assert_eq!(s.pending_head, Some(2));
        assert_eq!(s.pending_events(), 1);
        // Stop/resume cannot return or duplicate the retained head either.
        s.stopped();
        post(&r, 2, 0x21000, rejected.len() as u32, false);
        assert_eq!(s.process(&r, &mut q), 0);
        post(&r, 1, 0x30000, 1, true);
        assert_eq!(s.process(&r, &mut q), 1);
        assert_eq!(s.pending_head, Some(2));
        post(&r, 1, 0x30000, 44, true);
        assert_eq!(s.process(&r, &mut q), 2);
        assert_eq!(u16at(&r, 0x3002), 11);
        let mut error = [0; 32];
        r.read(0x30000, &mut error).unwrap();
        assert_eq!(Header::parse(&error).unwrap().ty, 0x5f);
        assert_eq!(Header::parse(&error).unwrap().seq, seq);
        assert_eq!(u32at(&r, 0x3004 + 1 * 8), 1); // ERROR RX first
        assert_eq!(u32at(&r, 0x3004 + 2 * 8), 2); // control head last
        assert!(s.pending_head.is_none());
        assert_eq!(s.pending_events(), 0);
    }

    #[test]
    fn replay_while_events_are_in_flight_preserves_frames_without_reexecuting() {
        let (r, mut s, submit) = prepared();
        let mut q = queue(&r);
        r.write(0x20000, &submit).unwrap();
        post(&r, 0, 0x20000, submit.len() as u32, false);
        s.process(&r, &mut q);
        assert_eq!(s.pending_events(), 7);
        r.write(0x5500, &0u64.to_le_bytes()).unwrap();
        post(&r, 1, 0x20000, submit.len() as u32, false);
        s.process(&r, &mut q);
        assert_eq!(s.commands.len(), 1);
        let mut received = Vec::new();
        for _ in 0..14 {
            post(&r, 2, 0x30000, 44, true);
            s.process(&r, &mut q);
            let mut header = [0; 16];
            r.read(0x30000, &mut header).unwrap();
            let n = 16 + Header::parse(&header).unwrap().length as usize;
            let mut frame = vec![0; n];
            r.read(0x30000, &mut frame).unwrap();
            received.push(frame);
        }
        assert_eq!(received[..7], received[7..]);
        assert_eq!(s.pending_events(), 0);
        assert_eq!(u32at(&r, 0x5500), 0);
        assert_eq!(s.event_sequence(), 7);
    }

    #[test]
    fn malformed_headers_and_far_ahead_sequences_do_not_execute_or_poison() {
        let (r, mut s, submit) = prepared();
        let mut bad = submit.clone();
        bad[4] = 2;
        assert_eq!(
            u32::from_le_bytes(s.command(&r, &bad)[0][28..32].try_into().unwrap()),
            1
        );
        bad = submit.clone();
        bad[12..16].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(
            u32::from_le_bytes(s.command(&r, &bad)[0][28..32].try_into().unwrap()),
            1
        );
        assert_eq!(s.command(&r, &submit).len(), 7);
    }
    #[test]
    fn remapped_memory_tables_are_revalidated_and_pending_events_survive_stop() {
        let (old, mut s, submit) = prepared();
        let new = ram();
        for record in fixture::synthetic().records {
            if let Record::Page { offset, bytes, .. } = record {
                new.write(offset, &bytes).unwrap();
            }
        }
        s.command(&new, &submit);
        assert_eq!(u32at(&new, 0x5500), 27001);
        assert_eq!(u32at(&old, 0x5500), 0);
        let empty = GuestRam::default();
        let mut next = submit;
        next[12..16].copy_from_slice(&6u32.to_le_bytes());
        let frames = s.command(&empty, &next);
        assert_eq!(u32::from_le_bytes(frames[0][28..32].try_into().unwrap()), 4);
        s.pending.push_back(vec![0; 44]);
        s.stopped();
        assert_eq!(s.pending_events(), 1);
        s.reset();
        assert!(s.runtime.state(1).is_none());
        assert_eq!(s.pending_events(), 0);
    }
}
