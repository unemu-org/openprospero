// SPDX-License-Identifier: BSD-2-Clause
//! Opt-in, decode-only requirement census. Never executes packets, polls waits,
//! writes guest memory, creates a GPU or repairs missing capture bytes.
//!
//! The live census runs on the submit path, so recording is bounded per
//! packet (ln15: a 17 MB pretty-printed summary written on the submit path
//! made compositor submits ~6 s; per-draw shader compilation made p50 8x).
//! A requirement key is serialized once per distinct record. Repeated inputs
//! replay memoized count deltas, keyed by a fingerprint of exactly the values
//! the record is built from. Programs (with their descriptor plan) and
//! compiler outcomes are cached; a cached program is revalidated against the
//! current bytes at its address before every use. The live summary is
//! compact JSON, snapshotted at most every five seconds and written by a
//! writer thread, which also prints the full new-skip diagnostics.
use crate::{
    executor::{SkipSite, State},
    Backing, Event, Fault, Ib, Log, Mappings, Runtime, Sink, Submit, Summary,
};
use opgpu_drawstate::{
    descriptor::{BufferRsrc, ImageRsrc, Sampler as SSharp},
    regs::reg as regs,
    state::{self, PacketState, Shader, Stage},
};
use opgpu_gcn::{cfg::Program, decode::Body};
use opgpu_gcn_spirv::{
    image::{Resource, Sampler},
    CompileError,
};
use opgpu_pm4::{Item, Op, Walker};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    hash::{Hash, Hasher},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

const MAX_RECORDS: usize = 65536;
/// Discovery keeps distinct skip signatures up to both limits. Signatures carry
/// register state, so changing user data can make every skip distinct; later
/// new signatures are counted in one overflow bucket, logged once.
const MAX_SKIP_SIGNATURES: usize = 4096;
const MAX_SKIP_SIGNATURE_BYTES: usize = 16 * 1024 * 1024;
const MAX_IB_BYTES: u64 = 4 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MANIFEST_LINE: u64 = 64 * 1024;
const MAX_DUMP_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_DIRECTORY_DEPTH: usize = 64;
/// Memo tables are cleared when full; a miss only recomputes the record.
const MAX_MEMO: usize = 1 << 16;
const MAX_GROUP_DELTAS: usize = 1 << 22;
const MAX_PROGRAMS: usize = 4096;
const MAX_PROGRAM_WORDS: usize = 1 << 22;
const MAX_COMPILES: usize = 1 << 14;
/// Live summary snapshots: the first submit, then at most one per period.
const SNAPSHOT_PERIOD: Duration = Duration::from_secs(5);
const MAX_PENDING_LINES: usize = 1024;

/// A separate inode per writer is essential: a writer must never retain an
/// open descriptor to another writer's published snapshot.
fn atomic_write(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Temporary(PathBuf);
    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    for _ in 0..128 {
        let temporary = path.with_extension(format!(
            "json.{}.{}.partial",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = match options.open(&temporary) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // This inode belongs to another writer; do not remove it.
                continue;
            }
            Err(e) => return Err(e),
        };
        let temporary = Temporary(temporary);
        write(&mut file)?;
        drop(file);
        std::fs::rename(&temporary.0, path)?;
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "inventory temporary filename collisions",
    ))
}

/// Reject special files before opening (e.g. a FIFO would block), and check
/// size before allocating or reading. Callers also cap reads against growth.
fn bounded_file(path: &Path, limit: u64) -> std::io::Result<std::fs::File> {
    let validate = |m: std::fs::Metadata| {
        if !m.is_file() || m.len() > limit {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "inventory input must be a regular file within the size limit",
            ))
        } else {
            Ok(())
        }
    };
    validate(std::fs::metadata(path)?)?;
    let file = std::fs::File::open(path)?;
    validate(file.metadata()?)?;
    Ok(file)
}

fn read_ib(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    bounded_file(path, MAX_IB_BYTES)?
        .take(MAX_IB_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if !(4..=MAX_IB_BYTES as usize).contains(&bytes.len()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid IB capture size",
        ));
    }
    Ok(bytes)
}

/// Memo fingerprints (never written out). Each memo site hashes a domain tag
/// and every value its record is built from; extra inputs only cost reuse.
struct Fx(u64);
impl Fx {
    fn new(domain: u8) -> Self {
        Self(0x243f_6a88_85a3_08d3 ^ u64::from(domain))
    }
    #[inline]
    fn mix(&mut self, word: u64) {
        self.0 = (self.0 ^ word)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29);
    }
}
impl Hasher for Fx {
    fn finish(&self) -> u64 {
        // murmur3 fmix64
        let mut h = self.0;
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 33;
        h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        h ^ (h >> 33)
    }
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.mix(u64::from_le_bytes(*word));
        }
        let mut tail = [0; 8];
        tail[..rest.len()].copy_from_slice(rest);
        self.mix(u64::from_le_bytes(tail) ^ ((rest.len() as u64) << 59));
    }
    fn write_u8(&mut self, v: u8) {
        self.mix(u64::from(v));
    }
    fn write_u16(&mut self, v: u16) {
        self.mix(u64::from(v));
    }
    fn write_u32(&mut self, v: u32) {
        self.mix(u64::from(v));
    }
    fn write_u64(&mut self, v: u64) {
        self.mix(v);
    }
    fn write_usize(&mut self, v: usize) {
        self.mix(v as u64);
    }
}
/// Debug output streamed into a fingerprint, without allocating a String.
impl std::fmt::Write for Fx {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        Hasher::write(self, s.as_bytes());
        Ok(())
    }
}
fn fingerprint(domain: u8, value: &impl Hash) -> u64 {
    let mut h = Fx::new(domain);
    value.hash(&mut h);
    h.finish()
}
const D_QUEUE: u8 = 1;
const D_GAP: u8 = 2;
const D_MALFORMED: u8 = 3;
const D_TYPE0: u8 = 4;
const D_PM4: u8 = 5;
const D_COLOUR_BLOCK: u8 = 6;
const D_FIXED: u8 = 7;
const D_ATTACHMENTS: u8 = 8;
const D_COLOUR_FORMAT: u8 = 9;
const D_LAUNCH: u8 = 10;
const D_INSTRUCTIONS: u8 = 11;
const D_TSHARP: u8 = 12;
const D_SSHARP: u8 = 13;
const D_VSHARP: u8 = 14;
const D_FETCH: u8 = 15;
const D_COMPILE: u8 = 16;
const D_TRANSLATION: u8 = 17;
const D_CS_LAUNCH: u8 = 18;
const D_LABEL: u8 = 19;
const D_COMPLETION: u8 = 20;
const D_LOG: u8 = 21;
const D_SKIP: u8 = 22;
const D_CONTENT: u8 = 23;
const D_IB_CONTROL: u8 = 24;
const D_LIVE_GAP: u8 = 25;

#[derive(Default, Clone, Copy)]
struct Counts {
    decoded: u64,
    admitted: u64,
    refused: u64,
    unresolved: u64,
    executed: u64,
    completed: u64,
}
struct Record {
    /// The compact JSON requirement (including its refusal): its identity.
    key: Arc<str>,
    counts: Counts,
}
const DECODED: u8 = 1;
const REFUSED: u8 = 2;
const UNRESOLVED: u8 = 4;
const ADMITTED: u8 = 8;
const COMPLETED: u8 = 16;
const EXECUTED: u8 = 32;
/// An executor observation: never counted as decoded.
const LIVE: u8 = 64;
const OVERFLOW: u32 = u32::MAX;
/// One record occurrence: which counters it adds to which record. Replaying
/// a memoized delta is exactly equivalent to rebuilding the same record.
#[derive(Clone, Copy)]
struct Delta {
    index: u32,
    flags: u8,
}
impl Delta {
    fn record(self) -> Option<u32> {
        (self.index != OVERFLOW).then_some(self.index)
    }
}

/// A program with the exact words it was decoded from. A cache hit requires
/// the same words at the same address now; the decode depends on nothing else.
struct Analyzed {
    program: Program,
    plan: Option<crate::shader_analysis::Plan>,
    words: Vec<u32>,
    content: u64,
}

/// Shared by the census and discovery signature details. Holds results, not
/// record indices, so it is valid for any Inventory.
#[derive(Default)]
struct Caches {
    programs: HashMap<(u32, u64, bool), Arc<Analyzed>>,
    program_words: usize,
    compiles: HashMap<u64, Result<(), CompileError>>,
    scratch: Vec<u8>,
    cost: Cost,
}
impl Caches {
    fn program(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        subroutine: bool,
    ) -> Result<Arc<Analyzed>, Fault> {
        let key = (ctx, va, subroutine);
        if let Some(cached) = self.programs.get(&key) {
            let bytes = cached.words.len() * 4;
            self.scratch.resize(bytes, 0);
            if maps
                .read(backing, ctx, va, &mut self.scratch[..bytes])
                .is_ok()
                && self.scratch[..bytes]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(&cached.words)
                    .all(|(b, w)| u32::from_le_bytes(*b) == *w)
            {
                return Ok(cached.clone());
            }
        }
        self.cost.program_decodes += 1;
        let (program, words) = crate::draw::read_program_words(maps, backing, ctx, va, subroutine)?;
        let analyzed = Arc::new(Analyzed {
            plan: (!subroutine).then(|| crate::shader_analysis::Plan::new(&program)),
            content: fingerprint(D_CONTENT, &(subroutine, &words)),
            program,
            words,
        });
        if self.programs.len() >= MAX_PROGRAMS
            || self.program_words + analyzed.words.len() > MAX_PROGRAM_WORDS
        {
            self.programs.clear();
            self.program_words = 0;
        }
        self.program_words += analyzed.words.len();
        if let Some(old) = self.programs.insert(key, analyzed.clone()) {
            self.program_words -= old.words.len();
        }
        Ok(analyzed)
    }
}

/// Work counters for cost tests and the benchmark; not part of the summary.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cost {
    /// Requirement keys serialized (memo misses and unmemoized records).
    pub serialized: u64,
    /// Programs decoded (cache misses or changed bytes).
    pub program_decodes: u64,
    /// gcn-spirv translations run for admission.
    pub compiles: u64,
    /// Full discovery skip signatures built.
    pub signatures: u64,
    /// Summary snapshots taken.
    pub snapshots: u64,
}

/// A summary taken under the submit thread's ownership in O(records) Arc
/// copies; rendering and file IO happen on the writer thread.
struct Snapshot {
    discovery: bool,
    scalars: [u64; 7],
    records: Vec<(Arc<str>, Counts)>,
    skipped: Vec<(Arc<str>, u64)>,
    skipped_overflow: u64,
}
impl Snapshot {
    /// Compact JSON with the same structure (and sorted key order) as the
    /// previous serde_json summary.
    fn render(mut self) -> String {
        use std::fmt::Write as _;
        self.records.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        self.skipped.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let [submits, completed_submits, failed_submits, executed_draws, published_labels, overflow, input_errors] =
            self.scalars;
        let bytes = self.records.iter().map(|r| r.0.len() + 128).sum::<usize>()
            + self.skipped.iter().map(|s| s.0.len() + 32).sum::<usize>();
        let mut out = String::with_capacity(bytes + 1024);
        let total = self.skipped.iter().map(|s| s.1).sum::<u64>() + self.skipped_overflow;
        let _ = write!(
            out,
            "{{\"basis\":{},\"completed_submits\":{completed_submits},\"counts_scope\":{},\"discovery_mode\":{},\"executed_draws\":{executed_draws},\"failed_submits\":{failed_submits},\"faithful_output\":{},\"input_errors\":{input_errors},\"overflow_occurrences\":{overflow},\"published_labels\":{published_labels},\"requirements\":[",
            Value::from("submit_ingress_snapshot; inline registers only; no simulated memory writes"),
            Value::from("static occurrence counts per named gate; live outcomes separate; no decode implies execution"),
            self.discovery,
            !self.discovery,
        );
        for (n, (key, c)) in self.records.iter().enumerate() {
            let _ = write!(
                out,
                "{}{{\"counts\":{{\"admitted\":{},\"completed\":{},\"decoded\":{},\"executed\":{},\"refused\":{},\"unresolved\":{}}},\"requirement\":{key}}}",
                if n == 0 { "" } else { "," },
                c.admitted, c.completed, c.decoded, c.executed, c.refused, c.unresolved
            );
        }
        let _ = write!(
            out,
            "],\"skipped\":{{\"overflow\":{{\"max_bytes\":{MAX_SKIP_SIGNATURE_BYTES},\"max_signatures\":{MAX_SKIP_SIGNATURES},\"occurrences\":{}}},\"records\":[",
            self.skipped_overflow
        );
        for (n, (signature, count)) in self.skipped.iter().enumerate() {
            let _ = write!(
                out,
                "{}{{\"count\":{count},\"signature\":{signature}}}",
                if n == 0 { "" } else { "," }
            );
        }
        let _ = writeln!(
            out,
            "],\"total\":{total}}},\"submits\":{submits},\"version\":1}}"
        );
        out
    }
}

#[derive(Default)]
struct Outbox {
    snapshot: Option<Snapshot>,
    lines: Vec<String>,
    dropped_lines: u64,
    busy: bool,
    stop: bool,
}
/// The live summary writer. Submits only swap in the latest snapshot (an
/// older unwritten one is dropped) or queue a bounded diagnostic line.
struct Writer {
    shared: Arc<(Mutex<Outbox>, Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Writer {
    fn spawn(path: PathBuf) -> std::io::Result<Self> {
        let shared = Arc::new((Mutex::new(Outbox::default()), Condvar::new()));
        let inner = shared.clone();
        let thread = std::thread::Builder::new()
            .name("opgpu-inventory".into())
            .spawn(move || writer_loop(&inner, &path))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }
    fn send(&self, snapshot: Option<Snapshot>, line: Option<String>) {
        let (outbox, wake) = &*self.shared;
        let replaced = {
            let mut o = outbox.lock().unwrap();
            if let Some(line) = line {
                if o.lines.len() < MAX_PENDING_LINES {
                    o.lines.push(line);
                } else {
                    o.dropped_lines += 1;
                }
            }
            snapshot.and_then(|s| o.snapshot.replace(s))
        };
        wake.notify_all();
        drop(replaced);
    }
    /// Block until everything queued so far is written (tests, shutdown).
    fn wait_idle(&self) {
        let (outbox, wake) = &*self.shared;
        let mut o = outbox.lock().unwrap();
        while o.busy || o.snapshot.is_some() || !o.lines.is_empty() {
            o = wake.wait(o).unwrap();
        }
    }
    fn finish(mut self, snapshot: Option<Snapshot>) {
        self.send(snapshot, None);
        self.shared.0.lock().unwrap().stop = true;
        self.shared.1.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
fn writer_loop(shared: &(Mutex<Outbox>, Condvar), path: &Path) {
    let (outbox, wake) = shared;
    loop {
        let (snapshot, lines, dropped, stop) = {
            let mut o = outbox.lock().unwrap();
            while o.snapshot.is_none() && o.lines.is_empty() && !o.stop {
                o = wake.wait(o).unwrap();
            }
            o.busy = true;
            (
                o.snapshot.take(),
                std::mem::take(&mut o.lines),
                std::mem::take(&mut o.dropped_lines),
                o.stop,
            )
        };
        for line in lines {
            eprintln!("{line}");
        }
        if dropped != 0 {
            eprintln!("opgpu: inventory writer dropped {dropped} diagnostic lines (backlog)");
        }
        if let Some(snapshot) = snapshot {
            let text = snapshot.render();
            if let Err(e) = atomic_write(path, |file| file.write_all(text.as_bytes())) {
                eprintln!("opgpu: inventory summary write failed: {e}");
            }
        }
        let mut o = outbox.lock().unwrap();
        o.busy = false;
        wake.notify_all();
        if stop && o.snapshot.is_none() && o.lines.is_empty() {
            return;
        }
    }
}

/// One aggregate per backend session or offline invocation. None on Runtime is
/// the default; no scanner, diagnostic allocations or file IO then run.
#[derive(Default)]
pub struct Inventory {
    records: Vec<Record>,
    index: HashMap<Arc<str>, u32>,
    /// Fingerprint -> delta of one record built from exactly those inputs.
    memo: HashMap<u64, Delta>,
    /// Fingerprint -> deltas of a group of records (e.g. a program's instructions).
    groups: HashMap<u64, Arc<[Delta]>>,
    group_deltas: usize,
    captures: Vec<Vec<Delta>>,
    packet_keys: HashMap<(u32, u64), u32>,
    caches: Caches,
    output: Option<PathBuf>,
    last_write: Option<Instant>,
    writer: Option<Writer>,
    pub submits: u64,
    pub completed_submits: u64,
    pub failed_submits: u64,
    pub executed_draws: u64,
    pub published_labels: u64,
    overflow: u64,
    input_errors: u64,
    current_queue: u32,
    discovery: bool,
    skip_detail: bool,
    skipped: Vec<(Arc<str>, u64)>,
    skipped_index: HashMap<Arc<str>, u32>,
    /// Skip-site fingerprint -> catalogue slot (OVERFLOW: counted as overflow).
    skipped_sites: HashMap<u64, u32>,
    skipped_bytes: usize,
    skipped_overflow: u64,
}
impl Inventory {
    pub fn new(path: PathBuf) -> std::io::Result<Self> {
        let mut inventory = Self::default();
        inventory.output = Some(path);
        inventory.flush()?;
        Ok(inventory)
    }
    /// Discovery uses this same optional submit boundary, keeping the disabled
    /// executor specialization free of per-packet mode checks.
    pub fn enable_discovery(&mut self) {
        self.discovery = true;
        eprintln!("opgpu: discovery_mode=true faithful_output=false; GPU gaps are skipped; output is not faithful");
    }
    pub fn discovery_enabled(&self) -> bool {
        self.discovery
    }

    /// Configure only at process launch, never on a submit or draw hot path.
    pub fn from_env() -> std::io::Result<Option<Self>> {
        let discovery = std::env::var("OPGPU_DISCOVERY").as_deref() == Ok("1");
        let path = std::env::var_os("OPGPU_INVENTORY").filter(|p| !p.is_empty());
        if path.is_none() && !discovery {
            return Ok(None);
        }
        let path = path
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("gpu-requirements.json"));
        let mut inventory = Self::default();
        inventory.output = Some(path.clone());
        if discovery {
            inventory.enable_discovery();
        }
        inventory.flush()?;
        inventory.background(path)?;
        Ok(Some(inventory))
    }
    /// Live mode: snapshots and full skip diagnostics leave the submit path.
    pub fn background(&mut self, path: PathBuf) -> std::io::Result<()> {
        self.output = Some(path.clone());
        self.writer = Some(Writer::spawn(path)?);
        Ok(())
    }
    /// Wait until the writer thread has written everything queued so far.
    pub fn wait_written(&self) {
        if let Some(writer) = &self.writer {
            writer.wait_idle();
        }
    }
    pub fn cost(&self) -> Cost {
        self.caches.cost
    }
    fn line(&self, line: String) {
        match &self.writer {
            Some(writer) => writer.send(None, Some(line)),
            None => eprintln!("{line}"),
        }
    }

    fn apply(&mut self, d: Delta) {
        for capture in &mut self.captures {
            capture.push(d);
        }
        let Some(index) = d.record() else {
            self.overflow += 1;
            return;
        };
        let c = &mut self.records[index as usize].counts;
        let bit = |flag| u64::from(d.flags & flag != 0);
        c.decoded += bit(DECODED);
        c.refused += bit(REFUSED);
        c.unresolved += bit(UNRESOLVED);
        c.admitted += bit(ADMITTED);
        c.completed += bit(COMPLETED);
        c.executed += bit(EXECUTED);
    }
    /// `live` flags mark executor observations: they never count as decoded.
    fn record(
        &mut self,
        mut requirement: Value,
        refusal: Option<&str>,
        unresolved: bool,
        live: u8,
    ) -> Delta {
        requirement["refusal"] = refusal.map_or(Value::Null, |v| json!(v));
        // Admission always names its gate in the requirement. Decoded-only
        // records intentionally carry no admission claim.
        let admitted = refusal.is_none() && !unresolved && requirement["gate"] != "decode_only";
        let key = requirement.to_string();
        self.caches.cost.serialized += 1;
        let flags = if live == 0 { DECODED } else { live }
            | if refusal.is_some() && !unresolved {
                REFUSED
            } else {
                0
            }
            | if unresolved { UNRESOLVED } else { 0 }
            | if admitted { ADMITTED } else { 0 };
        let index = match self.index.get(key.as_str()) {
            Some(&index) => index,
            None if self.records.len() >= MAX_RECORDS => OVERFLOW,
            None => {
                let key: Arc<str> = key.into();
                let index = self.records.len() as u32;
                self.records.push(Record {
                    key: key.clone(),
                    counts: Counts::default(),
                });
                self.index.insert(key, index);
                index
            }
        };
        let d = Delta { index, flags };
        self.apply(d);
        d
    }
    fn add(&mut self, requirement: Value, refusal: Option<&str>, unresolved: bool) -> Delta {
        self.record(requirement, refusal, unresolved, 0)
    }
    /// The record `build` returns depends only on the values hashed into `fp`.
    fn add_cached(
        &mut self,
        fp: u64,
        build: impl FnOnce() -> (Value, Option<String>, bool),
    ) -> Delta {
        self.cached(fp, 0, || {
            let (requirement, refusal, unresolved) = build();
            (requirement, refusal, unresolved)
        })
    }
    fn cached(
        &mut self,
        fp: u64,
        live: u8,
        build: impl FnOnce() -> (Value, Option<String>, bool),
    ) -> Delta {
        if let Some(&d) = self.memo.get(&fp) {
            self.apply(d);
            return d;
        }
        let (requirement, refusal, unresolved) = build();
        let d = self.record(requirement, refusal.as_deref(), unresolved, live);
        if self.memo.len() >= MAX_MEMO {
            self.memo.clear();
        }
        self.memo.insert(fp, d);
        d
    }
    /// Replay or record every delta `f` produces; `f` may read only the
    /// values hashed into `fp` (and memory those values identify exactly).
    fn group(&mut self, fp: u64, f: impl FnOnce(&mut Self)) {
        if let Some(deltas) = self.groups.get(&fp).cloned() {
            for &d in deltas.iter() {
                self.apply(d);
            }
            return;
        }
        self.captures.push(Vec::new());
        f(self);
        let deltas = self.captures.pop().expect("group capture");
        if self.groups.len() >= MAX_MEMO || self.group_deltas + deltas.len() > MAX_GROUP_DELTAS {
            self.groups.clear();
            self.group_deltas = 0;
        }
        self.group_deltas += deltas.len();
        self.groups.insert(fp, deltas.into());
    }
    fn gap(&mut self, area: &str, reason: &str) {
        self.add_cached(fingerprint(D_GAP, &(area, reason)), || {
            (
                json!({"kind":"unresolved", "area":area, "gate":"decode_only"}),
                Some(reason.to_owned()),
                true,
            )
        });
    }
    /// Scan with root bytes read live (offline sources and tests). Inline
    /// register updates are followed; memory writes/CE transfers are never
    /// simulated.
    pub fn scan(
        &mut self,
        runtime: &Runtime,
        backing: &impl Backing,
        submit: &Submit,
    ) -> Option<State> {
        self.scan_admitted(runtime, backing, submit, None)
    }
    /// Live scan: `roots` are the root IB bytes the executor acquired at
    /// admission and will execute (None for a root whose acquisition failed).
    /// The census describes exactly the admitted stream; nested IBs, shaders
    /// and descriptors are still read from memory.
    pub(crate) fn scan_admitted(
        &mut self,
        runtime: &Runtime,
        backing: &impl Backing,
        submit: &Submit,
        roots: Option<&[Option<&[u8]>]>,
    ) -> Option<State> {
        self.submits += 1;
        self.current_queue = submit.queue;
        self.packet_keys.clear();
        let (ctx, queue, flags) = (submit.ctx, submit.queue, submit.flags);
        let refused = queue != 0 || flags != 0 || submit.ibs.is_empty() || submit.ibs.len() > 128;
        self.add_cached(fingerprint(D_QUEUE, &(ctx, queue, flags, refused)), || {
            (
                json!({"kind":"queue", "ctx":ctx, "queue":queue, "flags":flags, "gate":"submit_envelope"}),
                refused.then(|| "SUBMIT queue/flags/count".to_owned()),
                false,
            )
        });
        let Some(mut shadow) = runtime.state(submit.ctx).cloned() else {
            self.gap("submit", "missing context");
            return None;
        };
        let mut budget = runtime.limits.max_dwords;
        for (index, &ib) in submit.ibs.iter().enumerate() {
            let admitted = roots.map(|roots| roots.get(index).copied().flatten());
            self.ib(
                runtime,
                backing,
                submit.ctx,
                ib,
                0,
                &mut budget,
                &mut shadow,
                admitted,
            );
        }
        Some(shadow)
    }
    #[allow(clippy::too_many_arguments)]
    fn ib(
        &mut self,
        runtime: &Runtime,
        backing: &impl Backing,
        ctx: u32,
        mut ib: Ib,
        depth: u8,
        budget: &mut u64,
        shadow: &mut State,
        // Some: this root was acquired at admission (Some(None): its
        // acquisition failed). A chain target is always read from memory.
        mut admitted: Option<Option<&[u8]>>,
    ) {
        // Chains stay at the same depth and consume the shared dword budget.
        loop {
            if crate::executor::validate_ib(ib).is_err()
                || u64::from(ib.dwords) > *budget
                || depth > runtime.limits.max_depth
            {
                self.gap("IB", "invalid descriptor or depth/dword budget");
                forget_registers(shadow);
                return;
            }
            *budget -= u64::from(ib.dwords);
            let bytes = match admitted.take() {
                Some(Some(bytes)) if bytes.len() == ib.dwords as usize * 4 => {
                    Some(std::borrow::Cow::Borrowed(bytes))
                }
                Some(_) => None,
                None => {
                    let mut bytes = vec![0; ib.dwords as usize * 4];
                    runtime
                        .device
                        .mappings
                        .read(backing, ctx, ib.va, &mut bytes)
                        .is_ok()
                        .then_some(std::borrow::Cow::Owned(bytes))
                }
            };
            let Some(bytes) = bytes else {
                self.gap("IB", "unavailable mapped bytes");
                forget_registers(shadow);
                return;
            };
            let mut resume = 0;
            let mut chain = None;
            loop {
                let mut walker = Walker::at(&bytes, ib.va, resume);
                let mut jump = None;
                for item in walker.by_ref() {
                    if matches!(
                        item,
                        Item::Type1 { .. } | Item::Truncated { .. } | Item::TrailingBytes { .. }
                    ) {
                        let form = match item {
                            Item::Type1 { .. } => "reserved_type1",
                            Item::Truncated { .. } => "truncated",
                            _ => "trailing_bytes",
                        };
                        let engine = ib.kind;
                        self.add_cached(fingerprint(D_MALFORMED, &(engine, form)), || {
                            (
                                json!({"kind":"malformed_pm4", "engine":engine, "gate":"decode_only", "form":form}),
                                Some("malformed stream; no resynchronization".to_owned()),
                                false,
                            )
                        });
                        forget_registers(shadow);
                        return;
                    }
                    let at = ((item.va() - ib.va) as usize).min(bytes.len());
                    let len = match item {
                        Item::Type3 { header, .. } => header.body_len() * 4 + 4,
                        _ => 0,
                    };
                    let raw = &bytes[at..(at + len).min(bytes.len())];
                    let index = self.packet(runtime, backing, ctx, ib.kind, shadow, &item, raw);
                    if let Some(index) = index {
                        if self.packet_keys.len() < MAX_RECORDS {
                            self.packet_keys.insert((ib.kind, item.va()), index);
                        }
                    }
                    if let Item::Type3 {
                        header,
                        op: Op::Jump(j),
                        ..
                    } = item
                    {
                        if crate::executor::packet_header_refusal(header).is_none() {
                            jump = Some((header, j));
                            break;
                        }
                    }
                }
                resume = walker.offset() / 4;
                let Some((header, j)) = jump else {
                    break;
                };
                if j.swap() != 0
                    || j.pre_ena()
                    || j.control & !0x0f9f_ffff != 0
                    || j.base_hi & !0xff != 0
                {
                    let engine = ib.kind;
                    let queue = self.current_queue;
                    self.add_cached(
                        fingerprint(D_IB_CONTROL, &(engine, queue, header.0, j.base_lo & 3, j.base_hi & !0xff, j.control & !0xf_ffff)),
                        || {
                            (
                                json!({"kind":"indirect_buffer", "gate":"ib_control", "engine":engine, "queue":queue,
                                    "opcode":header.opcode(), "control_flags":j.control & !0xf_ffff, "swap":j.swap(),
                                    "base_hi_high_bits":j.base_hi & !0xff, "vmid":(j.control >> 24) & 0xf,
                                    "cache_policy":(j.control >> 28) & 3}),
                                Some("unsupported IB swap/preemption/control/address".to_owned()),
                                false,
                            )
                        },
                    );
                    self.gap("IB", "unsupported IB swap/preemption/control/address");
                    forget_registers(shadow);
                    // A valid caller suffix has known packet boundaries.
                    continue;
                }
                let next = Ib {
                    va: j.target(),
                    dwords: j.size_dw(),
                    kind: if j.engine == opgpu_pm4::packet::Engine::Constant {
                        1
                    } else {
                        0
                    },
                };
                if j.chain() {
                    chain = Some(next);
                    break;
                }
                self.ib(
                    runtime,
                    backing,
                    ctx,
                    next,
                    depth.saturating_add(1),
                    budget,
                    shadow,
                    None,
                );
            }
            match chain {
                Some(next) => ib = next,
                None => return,
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn packet(
        &mut self,
        runtime: &Runtime,
        backing: &impl Backing,
        ctx: u32,
        engine: u32,
        shadow: &mut State,
        item: &Item<'_>,
        raw: &[u8],
    ) -> Option<u32> {
        let Item::Type3 { header, op, .. } = *item else {
            let invalid = shadow.regs.apply(item).is_err();
            let form = if matches!(item, Item::Type0 { .. }) {
                "type0"
            } else {
                "padding"
            };
            return self
                .add_cached(fingerprint(D_TYPE0, &(engine, form, invalid)), || {
                    (
                        json!({"kind":"pm4", "engine":engine, "form":form, "gate":"shadow_register"}),
                        invalid.then(|| "invalid register write".to_owned()),
                        false,
                    )
                })
                .record();
        };
        let mut gate = "pm4_form";
        let mut refusal = crate::executor::packet_header_refusal(header)
            .or_else(|| crate::executor::packet_form_refusal(engine, op, header.body_len()));
        if refusal.is_none() {
            match op {
                Op::SetReg(_) => {
                    gate = "indexed_register";
                    if shadow.regs.apply(item).is_err() {
                        refusal = Some("invalid register span");
                    }
                }
                Op::ClearState => {
                    shadow.regs.clear_state();
                    gate = "shadow_register";
                }
                Op::IndexType { value } => shadow.index_type = Some(value),
                Op::IndexBase { addr } => shadow.index_base = Some(addr),
                Op::IndexBufferSize { count } => shadow.index_buffer_size = Some(count),
                Op::NumInstances { count } => shadow.instances = Some(count),
                Op::SetBase { index, addr } => {
                    shadow.bases.insert(index, addr);
                }
                Op::DrawPreamble { values } if engine == 0 => {
                    for (reg, value) in [0xc242, 0xa2aa, 0xa2d6].into_iter().zip(values) {
                        let _ = shadow.regs.write(reg, [value]);
                    }
                }
                Op::Other { .. } | Op::Unknown { .. } | Op::Short { .. } => {
                    refusal = Some("unsupported packet layout/opcode")
                }
                _ => (),
            }
        }
        let queue = self.current_queue;
        let with_ctx = matches!(op, Op::WaitRegMem(_) | Op::EndOfPipe(_) | Op::WriteData(_));
        let mut h = Fx::new(D_PM4);
        (
            engine,
            queue,
            header.0,
            gate,
            refusal,
            with_ctx.then_some(ctx),
        )
            .hash(&mut h);
        packet_fingerprint(op, raw, &mut h);
        let key = self
            .add_cached(h.finish(), || {
                let mut requirement = json!({"kind":"pm4", "opcode":header.opcode(), "name":opgpu_pm4::opcode::name(header.opcode()), "engine":engine, "queue":queue,
                    "shader_type":format!("{:?}",header.shader_type()), "predicate":header.predicate(), "reserved":header.reserved_bits(), "reset_filter_cam":header.reset_filter_cam(),
                    "gate":gate, "fields":packet_fields(op)});
                if with_ctx {
                    requirement["ctx"] = json!(ctx);
                }
                (requirement, refusal.map(str::to_owned), false)
            })
            .record();
        if refusal.is_some() {
            forget_registers(shadow);
        }
        // Refused headers do not contribute invented register state. Continue
        // at the next valid packet; draw/resource gates remain independent.
        if refusal.is_none() {
            let packets = PacketState {
                index_type: shadow.index_type,
                index_base: shadow.index_base,
                index_buffer_size: shadow.index_buffer_size,
                num_instances: shadow.instances,
                indirect_base: shadow.bases.get(&1).copied(),
            };
            if let Some(draw) = state::DrawPacket::from_op(header, &op) {
                let d = state::derive(&shadow.regs, &packets, draw);
                if let Some(mode) = crate::draw::colour_block_mode(&d) {
                    // Live execution runs colour-block operations (e.g. fast-clear
                    // eliminate) before the ordinary gates, without a pixel
                    // shader; their admission needs metadata memory and is
                    // observed live. Make no static claim.
                    let color_control = shadow.regs.get(regs::CB_COLOR_CONTROL);
                    self.add_cached(fingerprint(D_COLOUR_BLOCK, &(engine, mode, color_control)), || {
                        (
                            json!({"kind":"draw","gate":"colour_block","engine":engine,"mode":mode,"color_control":color_control}),
                            Some("colour-block admission is evaluated live".to_owned()),
                            true,
                        )
                    });
                    self.attachments(&shadow.regs);
                    return key;
                }
                let reason = crate::draw::DrawEngine::state_refusal(&shadow.regs, &packets, draw);
                let stages_en = shadow.regs.get(regs::VGT_SHADER_STAGES_EN);
                let primitive = shadow.regs.get(regs::VGT_PRIMITIVE_TYPE);
                let initiator = draw.initiator;
                self.add_cached(
                    fingerprint(D_FIXED, &(engine, stages_en, initiator, primitive, reason)),
                    || {
                        (
                            json!({"kind":"draw", "gate":"fixed_function", "engine":engine,"stages_en":stages_en,"initiator":initiator,"primitive":primitive}),
                            reason.map(str::to_owned),
                            false,
                        )
                    },
                );
                self.attachments(&shadow.regs);
                let color_control = shadow.regs.get(regs::CB_COLOR_CONTROL);
                // MRT draws are admitted as a whole (every attached slot's
                // export format and blend); single targets by their own gate.
                let mrt = crate::draw::colour::is_mrt(&d);
                let mrt_refusal = if mrt {
                    match crate::draw::colour::validate_mrt(&d, shadow.regs.get(0xa2dc), false) {
                        Err(crate::draw::DrawError::Skip(reason)) => Some(reason),
                        _ => None,
                    }
                } else {
                    None
                };
                for t in &d.targets {
                    let slot = t.slot;
                    let info = shadow.regs.get(regs::CB_COLOR0_INFO + u32::from(slot) * 15);
                    let view = shadow.regs.get(regs::CB_COLOR0_VIEW + u32::from(slot) * 15);
                    let known = info.is_some() && view.is_some() && color_control.is_some();
                    let format = info.map(|_| (t.format(), t.number_type(), t.comp_swap()));
                    let refusal = if !known {
                        None
                    } else if mrt {
                        mrt_refusal
                    } else {
                        crate::draw::target_format_refusal(t, d.blend.color_control)
                    };
                    self.add_cached(
                        fingerprint(D_COLOUR_FORMAT, &(slot, format, view, color_control, known, refusal)),
                        || {
                            (
                                json!({"kind":"attachment_admission","gate":"colour_format","slot":slot,"format":format.map(|f|f.0),"number_type":format.map(|f|f.1),"comp_swap":format.map(|f|f.2),"view":view,"color_control":color_control}),
                                refusal.map(str::to_owned),
                                !known,
                            )
                        },
                    );
                }
                if shadow.regs.get(regs::VGT_SHADER_STAGES_EN).is_some() {
                    for stage in d.stages_en.active() {
                        self.shader(
                            &runtime.device.mappings,
                            backing,
                            ctx,
                            &shadow.regs,
                            Some(&d),
                            stage,
                        );
                    }
                } else {
                    self.gap("shader stages", "missing stage-enable state");
                }
            } else if matches!(op, Op::DispatchDirect { .. } | Op::DispatchIndirect { .. }) {
                self.compute(&runtime.device.mappings, backing, ctx, &shadow.regs);
            }
        }
        key
    }
    fn attachments(&mut self, r: &opgpu_pm4::ShadowRegs) {
        // Preserve absent registers as null. In particular zero is not a
        // substitute for missing format/metadata/stage-enable state.
        let exports = [
            regs::SPI_SHADER_COL_FORMAT,
            regs::SPI_SHADER_Z_FORMAT,
            regs::VGT_SHADER_STAGES_EN,
        ]
        .map(|reg| r.get(reg));
        let slots: [[Option<u32>; 5]; 8] = std::array::from_fn(|slot| {
            let base = regs::CB_COLOR0_BASE + slot as u32 * 15;
            [base + 4, base + 5, base + 3, base + 1, base + 2].map(|reg| r.get(reg))
        });
        let depth = [
            regs::DB_Z_INFO,
            regs::DB_STENCIL_INFO,
            regs::DB_DEPTH_INFO,
            regs::DB_DEPTH_CONTROL,
            regs::DB_RENDER_CONTROL,
            regs::DB_HTILE_SURFACE,
            regs::DB_SHADER_CONTROL,
        ]
        .map(|reg| r.get(reg));
        self.group(fingerprint(D_ATTACHMENTS, &(exports, slots, depth)), |this| {
            this.add(json!({"kind":"exports", "gate":"decode_only", "col_format":exports[0], "z_format":exports[1], "stages_en":exports[2]}), None, false);
            for (slot, [info, attrib, view, pitch, slice]) in slots.into_iter().enumerate() {
                if let Some(info) = info {
                    this.add(json!({"kind":"attachment", "gate":"decode_only", "slot":slot, "format":(info>>2)&63, "number_type":(info>>12)&7,"info":info, "attrib":attrib, "view":view, "pitch":pitch, "slice":slice}),None,false);
                }
            }
            this.add(json!({"kind":"depth_stencil", "gate":"decode_only", "z_info":depth[0],"stencil_info":depth[1],"depth_info":depth[2],"depth_control":depth[3],"render_control":depth[4],"htile_surface":depth[5],"shader_control":depth[6]}),None,false);
        });
    }
    fn shader(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &opgpu_pm4::ShadowRegs,
        d: Option<&state::DrawState>,
        stage: Stage,
    ) {
        let sr = stage.regs();
        let (Some(lo), Some(hi), Some(rsrc1), Some(rsrc2)) = (
            r.get(sr.pgm_lo),
            r.get(sr.pgm_hi),
            r.get(sr.rsrc1),
            r.get(sr.rsrc2),
        ) else {
            self.gap(stage_name(stage), "missing shader launch registers");
            return;
        };
        let user_data = (0..((rsrc2 >> 1) & 31).min(16))
            .map(|n| r.get(sr.user_data_0 + n))
            .collect::<Option<Vec<_>>>();
        let Some(user_data) = user_data else {
            self.gap(stage_name(stage), "missing user SGPR words");
            return;
        };
        let shader = Shader {
            stage,
            addr: state::program_addr(lo, hi),
            rsrc1,
            rsrc2,
            user_data,
        };
        let launch = d.map(|d| d.launch(stage));
        self.inspect_shader(maps, backing, ctx, shader, launch, d);
    }
    fn compute(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &opgpu_pm4::ShadowRegs,
    ) {
        if self.skip_detail {
            self.add(json!({"kind":"shader_address","stage":"Cs",
                "address":r.get(0x2e0c).zip(r.get(0x2e0d)).map(|(lo,hi)| state::program_addr(lo,hi))}),None,false);
        }
        // CS has no graphics Stage variant. PGM_LO/HI and USER_DATA are in
        // drawstate's generated Mesa CATALOG (dword indices 0x2e0c/d, 0x2e40).
        // Use the same public register names
        // and launch decoder, retaining CS as the report's stage.
        let (Some(lo), Some(hi), Some(a), Some(b)) = (
            r.get(0x2e0c),
            r.get(0x2e0d),
            r.get(regs::COMPUTE_PGM_RSRC1),
            r.get(regs::COMPUTE_PGM_RSRC2),
        ) else {
            self.gap("Cs", "missing compute launch registers");
            return;
        };
        let user = (0..((b >> 1) & 31).min(16))
            .map(|n| r.get(0x2e40 + n))
            .collect::<Option<Vec<_>>>();
        let Some(user_data) = user else {
            self.gap("Cs", "missing user SGPR words");
            return;
        };
        let shader = Shader {
            stage: Stage::Vs,
            addr: state::program_addr(lo, hi),
            rsrc1: a,
            rsrc2: b,
            user_data,
        };
        self.program(maps, backing, ctx, &shader, "Cs", None);
        let threads = [
            regs::COMPUTE_NUM_THREAD_X,
            regs::COMPUTE_NUM_THREAD_Y,
            regs::COMPUTE_NUM_THREAD_Z,
        ]
        .map(|reg| r.get(reg));
        // The CPU wave executor's launch/program gates. Initiator, dimensions
        // and the per-dispatch thread budget are packet/live facts, and the
        // interpreter's dynamic refusals are observed only when run live.
        let (refusal, unresolved) = if threads.contains(&None) {
            // The shadow may have forgotten them; never claim a refusal.
            (Some("missing compute thread registers".to_owned()), true)
        } else {
            let caches = &mut self.caches;
            match crate::compute::static_admission_with(r, |code_va| {
                caches
                    .program(maps, backing, ctx, code_va, false)
                    .map(|p| ArcProgram(p))
            }) {
                Ok(()) => (None, false),
                Err(Fault::BadPacket { reason, .. }) => (Some(reason), false),
                Err(error) => (
                    Some(format!("compute admission unavailable: {error}")),
                    true,
                ),
            }
        };
        self.add_cached(
            fingerprint(D_CS_LAUNCH, &(a, b, threads, &refusal, unresolved)),
            || {
                (
                    json!({"kind":"shader_launch","stage":"Cs","gate":"compute_admission","rsrc1":a,"rsrc2":b,"num_thread":threads}),
                    refusal.clone(),
                    unresolved,
                )
            },
        );
    }
    fn inspect_shader(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        shader: Shader,
        launch: Option<Result<opgpu_drawstate::Launch, opgpu_drawstate::LaunchError>>,
        draw: Option<&state::DrawState>,
    ) {
        let name = stage_name(shader.stage);
        let reason = launch
            .as_ref()
            .and_then(|l| l.as_ref().err())
            .map(|e| e.reason());
        let (rsrc1, rsrc2, missing) = (shader.rsrc1, shader.rsrc2, launch.is_none());
        self.add_cached(
            fingerprint(D_LAUNCH, &(name, rsrc1, rsrc2, reason, missing)),
            || {
                (
                    json!({"kind":"shader_launch","stage":name,"gate":"launch","rsrc1":rsrc1,"rsrc2":rsrc2}),
                    reason.map(str::to_owned),
                    missing,
                )
            },
        );
        let compile = launch
            .and_then(Result::ok)
            .filter(|_| matches!(shader.stage, Stage::Vs | Stage::Ps))
            .and_then(|l| draw.map(|d| (l, d)));
        self.program(maps, backing, ctx, &shader, name, compile);
    }
    fn program(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        shader: &Shader,
        stage: &'static str,
        compile: Option<(opgpu_drawstate::Launch, &state::DrawState)>,
    ) {
        let p = match self.caches.program(maps, backing, ctx, shader.addr, false) {
            Ok(p) => p,
            Err(error) => {
                if self.skip_detail {
                    self.add(
                        json!({"kind":"shader_unavailable","gate":"decode_only",
                        "stage":stage,"shader_address":shader.addr,"error":error.to_string()}),
                        None,
                        true,
                    );
                }
                self.gap(stage, "shader read/CFG unavailable");
                return;
            }
        };
        let images = p
            .program
            .insts
            .iter()
            .any(|(_, i)| i.format == opgpu_gcn::Format::Mimg);
        let detail = self.skip_detail.then_some(shader.addr);
        self.group(
            fingerprint(D_INSTRUCTIONS, &(p.content, stage, detail)),
            |this| {
                for (offset, i) in &p.program.insts {
                    let mut req = instruction(
                        stage,
                        i,
                        if stage == "Cs" {
                            "decode_only"
                        } else {
                            "graphics_instruction"
                        },
                    );
                    if let Some(address) = detail {
                        req["shader_address"] = json!(address);
                        req["offset_dw"] = json!(offset);
                        req["instruction"] = json!(i.name());
                    }
                    this.add(
                        req,
                        if stage == "Cs" {
                            None
                        } else {
                            crate::draw::instruction_refusal(i, images)
                        },
                        false,
                    );
                }
                if stage != "Cs" {
                    this.add(
                        json!({"kind":"shader_program","stage":stage,"gate":"graphics_program"}),
                        crate::draw::DrawEngine::program_refusal(&p.program),
                        false,
                    );
                }
            },
        );
        let mut image_bindings = BTreeMap::new();
        let plan = p.plan.as_ref().expect("shader programs carry a plan");
        let result = crate::textures::inspect_descriptors(
            maps,
            backing,
            ctx,
            shader,
            plan,
            &mut |offset, i, r| {
                let words = |first: u8, n: usize| {
                    r.get(first as usize..first as usize + n)?
                        .iter()
                        .copied()
                        .collect::<Option<Vec<_>>>()
                };
                match i.body {
                    Body::Mimg {
                        srsrc, ssamp, r128, ..
                    } => {
                        let raw = words(srsrc, if r128 { 4 } else { 8 });
                        let Some(raw) = raw else {
                            self.gap("T#", "unresolved descriptor words");
                            return;
                        };
                        let mut padded = [0; 8];
                        padded[..raw.len()].copy_from_slice(&raw);
                        let t = ImageRsrc(padded);
                        let resource = Resource::new(&raw);
                        let long = raw.len() == 8;
                        let fields = (
                            (raw.len(), t.rsrc_type(), t.data_format(), t.num_format()),
                            (t.width(), t.height(), long.then(|| t.depth())),
                            long.then(|| [t.base_array(), t.last_array()]),
                            [t.base_level(), t.last_level()],
                            (t.tiling_index(), long.then(|| t.pitch()), t.pow2_pad()),
                            (
                                t.dst_sel(),
                                t.min_lod(),
                                [padded[2] >> 31, (padded[3] >> 27) & 1, padded[6] >> 20],
                            ),
                        );
                        let refusal = resource.as_ref().err().map(|e| e.reason());
                        self.add_cached(fingerprint(D_TSHARP, &(stage, &fields, refusal)), || {
                            let ((words, ty, data_format, num_format), (width, height, depth), array, mip, (tile, pitch, pow2_pad), (dst_sel, min_lod, flags)) = fields;
                            (
                                json!({"kind":"T#","stage":stage,"gate":"image_resource","words":words,"type":ty,"data_format":data_format,"num_format":num_format,"dims":[width,height,depth],"array":array,"mip":mip,"tile":tile,"pitch":pitch,"pow2_pad":pow2_pad,"dst_sel":dst_sel,"min_lod":min_lod,"flags":flags}),
                                refusal.map(str::to_owned),
                                false,
                            )
                        });
                        // CI ISA 8.2.2/8.2.6: only sample, gather and get_lod
                        // consume S#. SSAMP is unused for stores, atomics and
                        // get_resinfo as well as loads. Decoding those bits as
                        // a sampler invents requirements from unrelated SGPRs.
                        let uses_sampler = i.name().starts_with("image_sample")
                            || i.name().starts_with("image_gather4")
                            || i.name() == "image_get_lod";
                        let sampler = if uses_sampler {
                            words(ssamp, 4).map(|w| <[u32; 4]>::try_from(w).unwrap())
                        } else {
                            None
                        };
                        let admitted_sampler = sampler.map(|raw| {
                            let admitted = Sampler::new(raw);
                            let refusal = admitted.as_ref().err().map(|e| e.reason());
                            self.add_cached(fingerprint(D_SSHARP, &(stage, raw, refusal)), || {
                                let s = SSharp(raw);
                                (
                                    json!({"kind":"S#","stage":stage,"gate":"sampler","clamp":s.clamp(),"filters":s.filters(),"aniso":s.max_aniso_ratio(),"compare":s.depth_compare(),"unnormalized":s.unnormalized(),"disable_cube_wrap":s.disable_cube_wrap(),"lod_range":s.lod_range(),"lod_bias":s.lod_bias(),"border":s.border(),"raw":raw,"aniso_threshold":raw[0] >> 16 & 7,"mc_coord_trunc":raw[0] >> 19 & 1,"force_degamma":raw[0] >> 20 & 1,"aniso_bias":raw[0] >> 21 & 63,"trunc_coord":raw[0] >> 27 & 1,"filter_mode":raw[0] >> 29 & 3,"perf_mip":raw[1] >> 24 & 15,"perf_z":raw[1] >> 28,"lod_bias_sec":raw[2] >> 14 & 63}),
                                    refusal.map(str::to_owned),
                                    false,
                                )
                            });
                            admitted
                        });
                        if let Ok(resource) = resource {
                            if !uses_sampler {
                                image_bindings.insert(
                                    offset,
                                    opgpu_gcn_spirv::image::Bindings {
                                        resources: vec![resource],
                                        samplers: vec![],
                                    },
                                );
                            } else if let Some(Ok(sampler)) = admitted_sampler {
                                image_bindings.insert(
                                    offset,
                                    opgpu_gcn_spirv::image::Bindings {
                                        resources: vec![resource],
                                        samplers: vec![sampler],
                                    },
                                );
                            } else {
                                self.gap("S#", "unresolved or refused sampler");
                            }
                        }
                    }
                    Body::Buffer { srsrc, .. } | Body::Smrd { sbase: srsrc, .. }
                        if matches!(i.body, Body::Buffer { .. }) || matches!(i.op, 8..=12) =>
                    {
                        let Some(raw) = words(srsrc, 4) else {
                            self.gap("V#", "unresolved descriptor words");
                            return;
                        };
                        // Base address words are not part of the record.
                        let t = BufferRsrc(raw.try_into().unwrap());
                        let fields = (
                            (t.rsrc_type(), t.data_format(), t.num_format(), t.stride()),
                            (t.num_records(), t.swizzle_enable(), t.add_tid()),
                            (t.element_size(), t.index_stride(), t.dst_sel()),
                        );
                        self.add_cached(fingerprint(D_VSHARP, &(stage, &fields)), || {
                            let ((ty, data_format, num_format, stride), (records, swizzle, add_tid), (element_size, index_stride, dst_sel)) = fields;
                            (
                                json!({"kind":"V#","stage":stage,"gate":"decode_only","type":ty,"data_format":data_format,"num_format":num_format,"stride":stride,"records":records,"swizzle":swizzle,"add_tid":add_tid,"element_size":element_size,"index_stride":index_stride,"dst_sel":dst_sel}),
                                None,
                                false,
                            )
                        });
                    }
                    _ => (),
                }
            },
        );
        if let Err(e) = result {
            self.gap("descriptors", &format!("{e:?}"));
        }
        // Use the live target/CFG admission, including failure when a fetch
        // pointer or its current bytes are unavailable. Never compile an empty
        // map as a substitute for an unresolved fetch body.
        let caches = &mut self.caches;
        let fetched: Vec<_> = crate::draw::resolve_subroutines(shader, &p.program, |va| {
            caches.program(maps, backing, ctx, va, true)
        })
        .collect();
        let mut subs = Vec::new();
        let mut resolved = true;
        for result in fetched {
            match result {
                Ok((va, sub)) => {
                    let detail = self.skip_detail.then_some(va);
                    self.group(
                        fingerprint(D_FETCH, &(sub.content, stage, detail)),
                        |this| {
                            for (offset, i) in &sub.program.insts {
                                let mut req = instruction(stage, i, "decode_only");
                                if let Some(address) = detail {
                                    req["shader_address"] = json!(address);
                                    req["offset_dw"] = json!(offset);
                                    req["instruction"] = json!(i.name());
                                }
                                this.add(req, None, false);
                            }
                        },
                    );
                    subs.push((va, sub));
                }
                Err(_) => {
                    resolved = false;
                    self.gap(stage, "unresolved fetch subroutine");
                }
            }
        }
        if let Some((launch, draw)) = compile.filter(|_| resolved) {
            let mut abi =
                crate::draw::shader_abi(shader.clone(), launch, draw).with_images(image_bindings);
            // The live structural translation key plus the exact program and
            // fetch words: everything the compiler's admission reads.
            let compile_fp = fingerprint(
                D_COMPILE,
                &(
                    p.content,
                    subs.iter()
                        .map(|(va, s)| (*va, s.content))
                        .collect::<Vec<_>>(),
                    abi.compilation_key(),
                ),
            );
            let fetch: Vec<u64> = subs.iter().map(|(va, _)| *va).collect();
            let detail = self.skip_detail;
            let record_fp = fingerprint(
                D_TRANSLATION,
                &(compile_fp, stage, shader.addr, &fetch, detail),
            );
            if let Some(&d) = self.memo.get(&record_fp) {
                self.apply(d);
                return;
            }
            let result = match self.caches.compiles.get(&compile_fp) {
                Some(result) => result.clone(),
                None => {
                    self.caches.cost.compiles += 1;
                    let owned: BTreeMap<u64, Program> = subs
                        .iter()
                        .map(|(va, s)| (*va, s.program.clone()))
                        .collect();
                    let result = opgpu_gcn_spirv::compile_full(
                        &p.program,
                        &owned,
                        &mut abi,
                        &opgpu_gcn_spirv::Options::default(),
                    )
                    .map(|_| ());
                    if self.caches.compiles.len() >= MAX_COMPILES {
                        self.caches.compiles.clear();
                    }
                    self.caches.compiles.insert(compile_fp, result.clone());
                    result
                }
            };
            let address = shader.addr;
            self.cached(record_fp, 0, || match result {
                Ok(()) => (
                    json!({"kind":"shader_translation","stage":stage,"gate":"gcn_spirv"}),
                    None,
                    false,
                ),
                Err(e) => {
                    let offset = match &e {
                        CompileError::Unimplemented { offset, .. }
                        | CompileError::Unsupported { offset, .. } => Some(*offset),
                        CompileError::Abi { offset, .. } => *offset,
                        _ => None,
                    };
                    // CompileError offsets are local to a program. With fetch
                    // bodies present they cannot identify a caller instruction.
                    let mut req = offset
                        .filter(|_| fetch.is_empty())
                        .and_then(|o| p.program.insts.iter().find(|(at, _)| *at == o))
                        .map_or(
                            json!({"kind":"shader_translation","stage":stage,"gate":"gcn_spirv"}),
                            |(_, i)| instruction(stage, i, "gcn_spirv"),
                        );
                    if detail {
                        req["shader_address"] = if fetch.is_empty() {
                            json!(address)
                        } else {
                            Value::Null
                        };
                        req["translation_root_shader_address"] = json!(address);
                        req["fetch_shader_addresses"] = json!(fetch);
                        req["offset_dw"] = json!(offset);
                        req["offset_scope"] = json!(if fetch.is_empty() {
                            "shader"
                        } else {
                            "shader_translation_including_fetch"
                        });
                        req["compiler_error"] = json!(e.to_string());
                    }
                    req["compiler_refusal"] = json!(e.reason());
                    (req, Some(e.reason().to_owned()), false)
                }
            });
        }
    }
    pub(crate) fn execution(&mut self, s: &Summary, completed: bool) {
        self.completed_submits += u64::from(completed);
        self.failed_submits += u64::from(!completed);
        self.executed_draws += s.executed_draws;
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            discovery: self.discovery,
            scalars: [
                self.submits,
                self.completed_submits,
                self.failed_submits,
                self.executed_draws,
                self.published_labels,
                self.overflow,
                self.input_errors,
            ],
            records: self
                .records
                .iter()
                .map(|r| (r.key.clone(), r.counts))
                .collect(),
            skipped: self.skipped.clone(),
            skipped_overflow: self.skipped_overflow,
        }
    }
    /// The summary as JSON, for tests and callers that inspect it in process.
    pub fn summary(&self) -> Value {
        serde_json::from_str(&self.snapshot().render()).expect("inventory summary is JSON")
    }
    /// Synchronous compact write (offline, creation, tests).
    pub fn flush(&mut self) -> std::io::Result<()> {
        let Some(path) = self.output.clone() else {
            return Ok(());
        };
        self.caches.cost.snapshots += 1;
        let text = self.snapshot().render();
        atomic_write(&path, |file| file.write_all(text.as_bytes()))?;
        self.last_write = Some(Instant::now());
        Ok(())
    }
    /// At most one snapshot per period. Live: a few Arc copies on the submit
    /// thread; rendering and the file write happen on the writer thread.
    pub(crate) fn periodic(&mut self) {
        if self.output.is_none()
            || !(self.submits == 1
                || self
                    .last_write
                    .is_none_or(|t| t.elapsed() >= SNAPSHOT_PERIOD))
        {
            return;
        }
        if self.writer.is_some() {
            self.caches.cost.snapshots += 1;
            let snapshot = self.snapshot();
            if let Some(writer) = &self.writer {
                writer.send(Some(snapshot), None);
            }
            self.last_write = Some(Instant::now());
        } else if let Err(e) = self.flush() {
            eprintln!("opgpu: inventory summary write failed: {e}");
        }
    }
}
impl Drop for Inventory {
    fn drop(&mut self) {
        if let Some(writer) = self.writer.take() {
            let snapshot = self.output.is_some().then(|| self.snapshot());
            writer.finish(snapshot);
        } else if let Err(e) = self.flush() {
            eprintln!("opgpu: inventory final summary write failed: {e}");
        }
    }
}

/// `Arc<Analyzed>` as a program for the shared compute admission gate.
struct ArcProgram(Arc<Analyzed>);
impl std::borrow::Borrow<Program> for ArcProgram {
    fn borrow(&self) -> &Program {
        &self.0.program
    }
}

fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Ls => "Ls",
        Stage::Hs => "Hs",
        Stage::Es => "Es",
        Stage::Gs => "Gs",
        Stage::Vs => "Vs",
        Stage::Ps => "Ps",
    }
}

/// Covers every input of `packet_fields(op)` (keep the two in step); other
/// packets hash their raw dwords, which only reduces reuse.
fn packet_fingerprint(op: Op<'_>, raw: &[u8], h: &mut Fx) {
    match op {
        Op::SetReg(s) => (s.offset, s.index, s.reserved, s.values.len()).hash(h),
        Op::AcquireMem(a) => (a.coher_cntl, a.size_256b, a.poll_interval).hash(h),
        Op::SurfaceSync {
            coher_cntl,
            size_256b,
            poll_interval,
            ..
        } => (coher_cntl, size_256b, poll_interval).hash(h),
        Op::EndOfShader(e) => (e.event, e.data_sel, e.reserved).hash(h),
        Op::LoadConstRam { offset, dwords, .. } => (offset, dwords).hash(h),
        Op::WriteConstRam { offset, data } => (offset, data.len()).hash(h),
        Op::WriteData(w) => w.control.hash(h),
        Op::DmaData(d) => (d.control, d.command).hash(h),
        Op::Jump(j) => j.control.hash(h),
        Op::SetPredication { control, .. }
        | Op::IncrementCeCounter { control }
        | Op::WaitOnCeCounter { control }
        | Op::DumpConstRam { control, .. } => control.hash(h),
        Op::SetBase { index, .. } => index.hash(h),
        Op::DrawIndex2 { initiator, .. }
        | Op::DrawIndexOffset2 { initiator, .. }
        | Op::DrawIndexAuto { initiator, .. }
        | Op::DrawIndirect { initiator, .. }
        | Op::DispatchDirect { initiator, .. }
        | Op::DispatchIndirect { initiator, .. } => initiator.hash(h),
        // packet_fields is null for these; their values vary per draw.
        Op::Nop { .. }
        | Op::ClearState
        | Op::DrawPreamble { .. }
        | Op::IndexBase { .. }
        | Op::IndexBufferSize { .. }
        | Op::NumInstances { .. }
        | Op::IncrementDeCounter
        | Op::PfpSyncMe => (),
        _ => raw.hash(h),
    }
}

/// Forward every normal event unchanged. Outcome counts are observed from the
/// real executor, never from the static pass (offline leaves them zero).
pub(crate) struct Observed<'a, S> {
    pub inventory: &'a mut Inventory,
    pub sink: &'a mut S,
}
impl<S: Sink> Sink for Observed<'_, S> {
    fn discovery_skip<B: Backing>(&mut self, site: SkipSite<'_>, backing: &B) {
        self.inventory.skip(site, backing);
        self.sink.discovery_skip(site, backing);
    }

    fn event(&mut self, event: Event) {
        let queue = self.inventory.current_queue;
        match event {
            Event::Label {
                ctx,
                va,
                width,
                int_sel,
                ..
            } => {
                self.inventory.published_labels += 1;
                self.inventory.cached(
                    fingerprint(D_LABEL, &(ctx, queue, va, width, int_sel)),
                    LIVE | COMPLETED,
                    || {
                        (
                            json!({"kind":"publication","gate":"live_completion","ctx":ctx,"queue":queue,"dependency_address":va,"width":width,"int_sel":int_sel}),
                            None,
                            false,
                        )
                    },
                );
            }
            Event::SubmitComplete { ctx, .. } => {
                self.inventory
                    .cached(fingerprint(D_COMPLETION, &(ctx, queue)), LIVE | COMPLETED, || {
                        (
                            json!({"kind":"submit_completion","gate":"live_completion","ctx":ctx,"queue":queue}),
                            None,
                            false,
                        )
                    });
            }
            _ => (),
        }
        self.sink.event(event);
    }
    fn log(&mut self, log: Log) {
        let inventory = &mut *self.inventory;
        let packet = inventory
            .packet_keys
            .get(&(log.kind, log.packet_va))
            .copied();
        let refused = log.action == "fault"
            || log.action == "discovery_skipped"
            || log.action.starts_with("skipped_")
            || log.action == "deferred_shader_fault";
        let live = LIVE
            | if !refused && log.action != "draw_executed" {
                EXECUTED
            } else {
                0
            };
        let (opcode, kind, action) = (log.opcode, log.kind, log.action);
        let key = packet.map(|i| inventory.records[i as usize].key.clone());
        inventory.cached(fingerprint(D_LOG, &(packet, opcode, kind, action)), live, || {
            let packet = key
                .and_then(|key| serde_json::from_str::<Value>(&key).ok())
                .unwrap_or_else(|| json!({"opcode":opcode,"engine":kind,"basis":"live_only"}));
            (
                json!({"kind":"backend_packet","gate":"live_executor","packet":packet,"action":action}),
                refused.then(|| action.to_owned()),
                false,
            )
        });
        self.sink.log(log);
    }
    fn observe_ib_faults(&self) -> bool {
        self.sink.observe_ib_faults()
    }
    fn ib_fault(&mut self, f: crate::executor::IbFault) {
        self.sink.ib_fault(f);
    }
    fn label_write(&mut self, w: crate::executor::LabelWrite) {
        self.sink.label_write(w);
    }
    /// A named gap of an executed packet: unresolved (not refused, not
    /// admitted), so it never reads as a skip or as complete support.
    fn gap(&mut self, gap: crate::executor::Gap) {
        let (ctx, queue, name, reason, selectors) =
            (gap.ctx, gap.queue, gap.name, gap.reason, gap.selectors);
        self.inventory.cached(
            fingerprint(D_LIVE_GAP, &(ctx, queue, name, selectors)),
            LIVE | EXECUTED,
            || {
                (
                    json!({"kind":"gap","gate":"live_executor","name":name,"ctx":ctx,"queue":queue,"selectors":[selectors.0, selectors.1]}),
                    Some(reason.to_owned()),
                    true,
                )
            },
        );
        self.sink.gap(gap);
    }
    fn ring_ib(&mut self, ib: crate::executor::RingIb<'_>) {
        self.sink.ring_ib(ib);
    }
}

impl Inventory {
    /// Catalogue one built signature; returns its slot or OVERFLOW.
    fn skipped(&mut self, signature: Value) -> u32 {
        let key = signature.to_string();
        if let Some(&slot) = self.skipped_index.get(key.as_str()) {
            self.skipped[slot as usize].1 += 1;
            return slot;
        }
        // Only the compact key is retained.
        let bytes = key.len();
        if self.skipped.len() >= MAX_SKIP_SIGNATURES
            || self.skipped_bytes.saturating_add(bytes) > MAX_SKIP_SIGNATURE_BYTES
        {
            self.skip_overflow(Some(&key));
            return OVERFLOW;
        }
        self.line(format!("opgpu: discovery skip faithful_output=false {key}"));
        self.skipped_bytes += bytes;
        let key: Arc<str> = key.into();
        let slot = self.skipped.len() as u32;
        self.skipped.push((key.clone(), 1));
        self.skipped_index.insert(key, slot);
        slot
    }
    fn skip_overflow(&mut self, signature: Option<&str>) {
        if self.skipped_overflow == 0 {
            self.line(format!(
                "opgpu: discovery skip catalogue full ({} signatures, {} bytes); later new signatures are counted as overflow only: {}",
                self.skipped.len(),
                self.skipped_bytes,
                signature.unwrap_or("(not built)")
            ));
        }
        self.skipped_overflow += 1;
    }
    /// One ordered discovery skip. A repeat of the same packet, reason, engine
    /// and complete register/packet state is counted without rebuilding its
    /// signature (memory-only differences then share the first signature).
    fn skip(&mut self, site: SkipSite<'_>, backing: &impl Backing) {
        let fp = skip_fingerprint(&site);
        match self.skipped_sites.get(&fp) {
            Some(&OVERFLOW) => return self.skip_overflow(None),
            Some(&slot) => {
                self.skipped[slot as usize].1 += 1;
                return;
            }
            None => (),
        }
        let slot = if self.skipped.len() >= MAX_SKIP_SIGNATURES
            || self.skipped_bytes >= MAX_SKIP_SIGNATURE_BYTES
        {
            // A full catalogue cannot take a new signature: do not build it.
            self.skip_overflow(None);
            OVERFLOW
        } else {
            let mut detail = Inventory::default();
            detail.skip_detail = true;
            std::mem::swap(&mut detail.caches, &mut self.caches);
            let signature = detail.signature(
                site.maps,
                backing,
                site.ctx,
                site.state,
                site.item,
                site.engine,
                site.reason,
            );
            std::mem::swap(&mut detail.caches, &mut self.caches);
            self.caches.cost.signatures += 1;
            self.skipped(signature)
        };
        if self.skipped_sites.len() >= MAX_MEMO {
            self.skipped_sites.clear();
        }
        self.skipped_sites.insert(fp, slot);
    }

    /// Capture actual ordered state, rather than the ingress scanner's shadow
    /// (which intentionally forgets registers after an unsupported packet).
    #[allow(clippy::too_many_arguments)]
    fn signature(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        state: &State,
        item: &Item<'_>,
        engine: u32,
        reason: &str,
    ) -> Value {
        use opgpu_pm4::Window;
        let mut operation = "pm4";
        let mut packet = Value::Null;
        if let Item::Type3 { header, op, .. } = *item {
            packet = json!({"opcode":header.opcode(),"name":opgpu_pm4::opcode::name(header.opcode()),
                "predicate":header.predicate(),"reserved":header.reserved_bits(),"reset_filter_cam":header.reset_filter_cam(),
                "shader_type":format!("{:?}",header.shader_type()),"body_dwords":header.body_len(),"fields":packet_fields(op)});
            packet["operation_fields"] = match op {
                Op::DispatchDirect { x, y, z, initiator } => {
                    json!({"groups":[x,y,z],"initiator":initiator})
                }
                Op::DispatchIndirect { args, initiator } => {
                    json!({"args":format!("{args:?}"),"initiator":initiator})
                }
                Op::DrawIndexAuto { count, initiator } => {
                    json!({"count":count,"initiator":initiator})
                }
                Op::DrawIndex2 {
                    max_size,
                    index_addr,
                    count,
                    initiator,
                } => {
                    json!({"max_size":max_size,"address":index_addr,"count":count,"initiator":initiator})
                }
                Op::DrawIndexOffset2 {
                    max_size,
                    offset,
                    count,
                    initiator,
                } => {
                    json!({"max_size":max_size,"offset":offset,"count":count,"initiator":initiator})
                }
                Op::DrawIndirect {
                    indexed,
                    data_offset,
                    base_vertex_reg,
                    start_instance_reg,
                    initiator,
                } => {
                    json!({"indexed":indexed,"data_offset":data_offset,"base_vertex_reg":base_vertex_reg,"start_instance_reg":start_instance_reg,"initiator":initiator})
                }
                Op::Jump(j) => ib_control_fields(header.0, j),
                _ => Value::Null,
            };
            if matches!(op, Op::DispatchDirect { .. } | Op::DispatchIndirect { .. }) {
                operation = "dispatch";
                self.compute(maps, backing, ctx, &state.regs);
            } else if let Some(draw) = state::DrawPacket::from_op(header, &op) {
                operation = "draw";
                let packets = PacketState {
                    index_type: state.index_type,
                    index_base: state.index_base,
                    index_buffer_size: state.index_buffer_size,
                    num_instances: state.instances,
                    indirect_base: state.bases.get(&1).copied(),
                };
                let d = state::derive(&state.regs, &packets, draw);
                self.attachments(&state.regs);
                for stage in d.stages_en.active() {
                    let sr = stage.regs();
                    self.add(json!({"kind":"shader_address","stage":stage_name(stage),
                        "address":state.regs.get(sr.pgm_lo).zip(state.regs.get(sr.pgm_hi)).map(|(lo,hi)| state::program_addr(lo,hi))}),None,false);
                    self.shader(maps, backing, ctx, &state.regs, Some(&d), stage);
                }
            } else if let Op::Jump(_) = op {
                operation = "indirect_buffer";
            }
        }
        // Register values are state, never serialized shader bytes. Include known
        // banks and packet state so formats/launch/refusals have concrete evidence.
        let registers: Vec<_> = [Window::Config, Window::Sh, Window::Context, Window::Uconfig]
            .into_iter()
            .flat_map(|w| state.regs.iter(w))
            .collect();
        let mut keys: Vec<&Arc<str>> = self.records.iter().map(|r| &r.key).collect();
        keys.sort_unstable();
        let requirements: Vec<Value> = keys
            .into_iter()
            .map(|key| serde_json::from_str(key).expect("requirement keys are JSON"))
            .collect();
        json!({"operation":operation,"ctx":ctx,"engine":engine,"reason":reason,"packet":packet,
            "registers":registers,"index_type":state.index_type,"index_base":state.index_base,
            "index_buffer_size":state.index_buffer_size,"instances":state.instances,"bases":state.bases,
            "requirements":requirements})
    }
}

/// INDIRECT_BUFFER words for refused calls/chains: the raw packet and the
/// GFX7 CP control fields (IB_SIZE [19:0], CHAIN 20, PRE_ENA 21, VALID 23,
/// VMID [27:24], CACHE_POLICY [29:28] as later CP generations name it; the
/// executor admits only `control & !0x0f9f_ffff == 0`).
fn ib_control_fields(header: u32, j: opgpu_pm4::packet::Jump) -> Value {
    let refused_by = [
        (j.swap() != 0, "swap"),
        (j.pre_ena(), "pre_ena"),
        (j.control & !0x0f9f_ffff != 0, "control_bits"),
        (j.base_hi & !0xff != 0, "base_hi_bits"),
    ]
    .into_iter()
    .filter_map(|(hit, name)| hit.then_some(name))
    .collect::<Vec<_>>();
    json!({"raw_dwords":[header, j.base_lo, j.base_hi, j.control],
        "raw_hex":[format!("{header:#010x}"), format!("{:#010x}", j.base_lo), format!("{:#010x}", j.base_hi), format!("{:#010x}", j.control)],
        "engine":format!("{:?}", j.engine), "target":j.target(), "size_dw":j.size_dw(),
        "swap":j.swap(), "chain":j.chain(), "pre_ena":j.pre_ena(), "valid":j.valid(),
        "bit22":(j.control >> 22) & 1, "vmid":(j.control >> 24) & 0xf,
        "cache_policy":(j.control >> 28) & 3, "bits_31_30":j.control >> 30,
        "control_outside_admitted":j.control & !0x0f9f_ffff,
        "base_hi_outside_admitted":j.base_hi & !0xff, "refused_by":refused_by})
}

fn skip_fingerprint(site: &SkipSite<'_>) -> u64 {
    use opgpu_pm4::Window;
    use std::fmt::Write as _;
    let mut h = Fx::new(D_SKIP);
    (site.reason, site.engine, site.ctx).hash(&mut h);
    match site.item {
        Item::Type3 { header, op, .. } => {
            header.0.hash(&mut h);
            let _ = write!(h, "{op:?}");
        }
        other => {
            let _ = write!(h, "{other:?}");
        }
    }
    for window in [Window::Config, Window::Sh, Window::Context, Window::Uconfig] {
        for (reg, value) in site.state.regs.iter(window) {
            h.write_u32(reg);
            h.write_u32(value);
        }
        h.write_u8(0xff);
    }
    let s = site.state;
    (
        s.index_type,
        s.index_base,
        s.index_buffer_size,
        s.instances,
        &s.bases,
    )
        .hash(&mut h);
    h.finish()
}

/// A full skip signature from a fresh census.
#[cfg(test)]
pub(crate) fn skip_signature(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    state: &State,
    item: &Item<'_>,
    engine: u32,
    reason: &str,
) -> Value {
    let mut detail = Inventory::default();
    detail.skip_detail = true;
    detail.signature(maps, backing, ctx, state, item, engine, reason)
}

fn instruction(stage: &str, i: &opgpu_gcn::Instruction, gate: &str) -> Value {
    // Retain addressing/semantic flags, not register operands or literal code.
    let flags = match i.body {
        Body::Mimg {
            dmask,
            unorm,
            glc,
            da,
            r128,
            tfe,
            lwe,
            slc,
            ..
        } => {
            json!({"dmask":dmask,"unorm":unorm,"glc":glc,"da":da,"r128":r128,"tfe":tfe,"lwe":lwe,"slc":slc})
        }
        Body::Buffer {
            offen,
            idxen,
            glc,
            addr64,
            lds,
            dfmt,
            nfmt,
            slc,
            tfe,
            ..
        } => {
            json!({"offen":offen,"idxen":idxen,"glc":glc,"addr64":addr64,"lds":lds,"dfmt":dfmt,"nfmt":nfmt,"slc":slc,"tfe":tfe})
        }
        Body::Exp {
            en,
            target,
            compr,
            done,
            vm,
            ..
        } => json!({"en":en,"target":format!("{target:?}"),"compr":compr,"done":done,"vm":vm}),
        Body::Vop3 {
            abs,
            neg,
            clamp,
            omod,
            ..
        } => json!({"abs":abs,"neg":neg,"clamp":clamp,"omod":omod}),
        Body::Ds {
            offset0,
            offset1,
            gds,
            ..
        } => json!({"offset0":offset0,"offset1":offset1,"gds":gds}),
        Body::Smrd { offset, .. } => {
            json!({"offset_kind":match offset {opgpu_gcn::decode::SmrdOffset::Imm(_)=>"imm",opgpu_gcn::decode::SmrdOffset::Literal(_)=>"literal",opgpu_gcn::decode::SmrdOffset::Sgpr(_)=>"sgpr"}})
        }
        Body::Flat { glc, slc, tfe, .. } => json!({"glc":glc,"slc":slc,"tfe":tfe}),
        _ => Value::Null,
    };
    json!({"kind":"shader_instruction","stage":stage,"encoding":format!("{:?}",i.format),"opcode":i.op,"name":i.name(),"dwords":i.dwords,"flags":flags,"gate":gate})
}
/// Keep `packet_fingerprint` in step: it must hash every input used here.
fn packet_fields(op: Op<'_>) -> Value {
    match op {
        Op::SetReg(s) => {
            json!({"window":format!("{:?}",s.window),"offset":s.offset,"index":s.index,"reserved":s.reserved,"count":s.values.len()})
        }
        Op::AcquireMem(a) => {
            json!({"control":a.coher_cntl,"size_256b":a.size_256b,"poll_interval":a.poll_interval})
        }
        Op::SurfaceSync {
            coher_cntl,
            size_256b,
            poll_interval,
            ..
        } => json!({"control":coher_cntl,"size_256b":size_256b,"poll_interval":poll_interval}),
        Op::EndOfShader(e) => json!({"event":e.event,"data_sel":e.data_sel,"reserved":e.reserved}),
        Op::LoadConstRam { offset, dwords, .. } => json!({"offset":offset,"dwords":dwords}),
        Op::WriteConstRam { offset, data } => json!({"offset":offset,"dwords":data.len()}),
        Op::EndOfPipe(e) => {
            json!({"event":e.event,"dst_sel":e.dst_sel(),"data_sel":e.data_sel(),"int_sel":e.int_sel(),"selector":e.sel,"dependency_address":e.addr})
        }
        Op::WaitRegMem(w) => {
            json!({"control":w.control,"space":w.mem_space(),"function":format!("{:?}",w.function()),"operation":w.operation(),"dependency_address":w.addr(),"reference":w.reference,"mask":w.mask})
        }
        Op::WriteData(w) => {
            json!({"control":w.control,"dst_sel":w.dst_sel(),"engine_sel":w.engine_sel(),"one_addr":w.wr_one_addr(),"confirm":w.wr_confirm()})
        }
        Op::DmaData(d) => {
            json!({"control":d.control,"command":d.command,"src_sel":d.src_sel(),"dst_sel":d.dst_sel()})
        }
        Op::Jump(j) => {
            json!({"control":j.control,"engine":format!("{:?}",j.engine),"chain":j.chain()})
        }
        Op::EventWrite {
            reserved,
            event_type,
            event_index,
            addr,
        } => {
            json!({"reserved":reserved,"event_type":event_type,"event_index":event_index,"has_address":addr.is_some()})
        }
        Op::ContextControl { load, shadow } => json!({"load":load,"shadow":shadow}),
        Op::SetPredication { control, .. }
        | Op::IncrementCeCounter { control }
        | Op::WaitOnCeCounter { control }
        | Op::DumpConstRam { control, .. } => json!({"control":control}),
        Op::WaitOnDeCounterDiff { diff } => json!({"diff":diff}),
        Op::SetBase { index, .. } => json!({"index":index}),
        Op::IndexType { value } => json!({"value":value}),
        Op::DrawIndex2 { initiator, .. }
        | Op::DrawIndexOffset2 { initiator, .. }
        | Op::DrawIndexAuto { initiator, .. }
        | Op::DrawIndirect { initiator, .. }
        | Op::DispatchDirect { initiator, .. }
        | Op::DispatchIndirect { initiator, .. } => json!({"initiator":initiator}),
        _ => Value::Null,
    }
}

#[derive(Default)]
struct Quiet;
impl Sink for Quiet {
    fn event(&mut self, _: Event) {}
    fn log(&mut self, _: Log) {}
}

/// Traverse explicitly supplied paths only. Byte content is never printed;
/// directory order is deterministic and partial dump files are excluded.
pub fn offline(paths: &[PathBuf], output: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let mut inventory = Inventory::new(output)?;
    for path in paths {
        if let Err(error) = inventory.path(path) {
            inventory.input_error(path, &*error);
        }
    }
    inventory.flush()?;
    if inventory.input_errors != 0 {
        return Err("inventory has input errors; see the partial summary and diagnostics".into());
    }
    Ok(())
}
impl Inventory {
    fn input_error(&mut self, path: &Path, error: &dyn std::error::Error) {
        self.input_errors += 1;
        self.gap("capture_file", "invalid or unavailable capture");
        eprintln!("opgpu: inventory input {}: {error}", path.display());
    }
    fn path(&mut self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        self.path_at_depth(path, 0)
    }
    fn path_at_depth(
        &mut self,
        path: &Path,
        depth: usize,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if path.is_dir() {
            if depth >= MAX_DIRECTORY_DEPTH {
                return Err("inventory directory depth limit".into());
            }
            let mut entries = std::fs::read_dir(path)?
                .take(MAX_RECORDS + 1)
                .map(|e| e.map(|e| e.path()))
                .collect::<Result<Vec<_>, _>>()?;
            if entries.len() > MAX_RECORDS {
                return Err("inventory directory entry limit".into());
            }
            entries.sort();
            for entry in entries {
                // Do not follow symlinked directories back into parents or
                // inspect unrelated binary files in a private run directory.
                if std::fs::symlink_metadata(&entry)?.file_type().is_symlink() {
                    continue;
                }
                if entry.is_dir()
                    || entry.file_name().is_some_and(|s| s == "captures.jsonl")
                    || entry.extension().is_some_and(|s| s == "opgpdump")
                {
                    if let Err(error) = self.path_at_depth(&entry, depth + 1) {
                        self.input_error(&entry, &*error);
                    }
                }
            }
        } else if path.file_name().is_some_and(|s| s == "captures.jsonl") {
            self.manifest(path)?;
        } else if path.extension().is_some_and(|s| s == "opgpdump") {
            self.dump(path)?;
        } else {
            return Err(
                "inventory input must be a run directory, captures.jsonl or .opgpdump".into(),
            );
        }
        Ok(())
    }
    fn manifest(&mut self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        use std::io::{BufRead, Read};
        let root = path.parent().ok_or("manifest parent")?;
        let mut input = std::io::BufReader::new(
            bounded_file(path, MAX_MANIFEST_BYTES)?.take(MAX_MANIFEST_BYTES + 1),
        );
        let mut total = 0;
        loop {
            let mut line = Vec::new();
            let n = input
                .by_ref()
                .take(MAX_MANIFEST_LINE + 1)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if n as u64 > MAX_MANIFEST_LINE || total > MAX_MANIFEST_BYTES {
                return Err("inventory manifest size/line limit".into());
            }
            let row: Value = serde_json::from_slice(&line)?;
            let Some(name) = row["file"].as_str() else {
                self.gap("capture", "IB bytes not saved");
                continue;
            };
            let filename = Path::new(name);
            if filename.components().count() != 1
                || !matches!(
                    filename.components().next(),
                    Some(std::path::Component::Normal(_))
                )
            {
                return Err("capture filename must be a basename".into());
            }
            let bytes = read_ib(&root.join(filename))?;
            let va = row["address"].as_u64().ok_or("capture address")?;
            let engine = row["kind"].as_u64().unwrap_or(0) as u32;
            if row["complete"] != true
                || row["truncated"] == true
                || row["size"].as_u64().is_some_and(|n| n > bytes.len() as u64)
            {
                self.gap("capture", "IB capture prefix only; suffix unavailable");
            }
            let mut runtime = Runtime::default();
            runtime.create(1)?;
            runtime.device.mappings.map(
                1,
                crate::Map {
                    va,
                    size: bytes.len() as u64,
                    attr: crate::GPU_READ,
                    backing: 1,
                    backing_offset: 0,
                },
            )?;
            let mut pages = crate::PageImages::default();
            pages.insert(1, 0, bytes.clone())?;
            self.scan(
                &runtime,
                &pages,
                &Submit {
                    ctx: 1,
                    queue: row["queue"].as_u64().unwrap_or(0) as u32,
                    submit_id: 0,
                    flip_token: 0,
                    flags: 0,
                    ibs: vec![Ib {
                        va,
                        dwords: (bytes.len() / 4) as u32,
                        kind: engine,
                    }],
                },
            );
            if bytes.len() % 4 != 0 {
                self.gap("capture", "trailing captured bytes");
            }
            self.periodic();
        }
        Ok(())
    }
    fn dump(&mut self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dump::{RecordReader, WindowRecord};
        use std::io::Read;
        let mut reader = RecordReader::new(
            bounded_file(path, MAX_DUMP_BYTES)?.take(MAX_DUMP_BYTES + 1),
            MAX_DUMP_BYTES,
        )?;
        let mut runtime = Runtime::default();
        let mut pages = crate::PageImages::default();
        let mut coverage = Vec::new();
        while let Some(record) = reader.next_record()? {
            match record {
                WindowRecord::Page { id, offset, bytes } => {
                    // Full PAGE and explicit ZERO are captured evidence. SAME
                    // can refer only to already available bytes. A missing page
                    // stays missing, including after an incomplete capture.
                    coverage.push((id, offset, offset + bytes.len() as u64));
                    if pages.write(id, offset, &bytes).is_err() {
                        pages.insert(id, offset, bytes)?;
                    }
                }
                WindowRecord::Zero { id, offset, len } => {
                    let bytes = vec![0; usize::try_from(len)?];
                    coverage.push((id, offset, offset + len));
                    if pages.write(id, offset, &bytes).is_err() {
                        pages.insert(id, offset, bytes)?;
                    }
                }
                WindowRecord::Same { id, offset, len } => {
                    pages
                        .check(id, offset, usize::try_from(len)?, false)
                        .map_err(std::io::Error::other)?;
                    coverage.push((id, offset, offset + len));
                }
                WindowRecord::Message(bytes) => {
                    if reader.streamed && bytes[6..8] == 0x10u16.to_le_bytes() {
                        coverage.clear();
                    }
                    coverage.sort_unstable();
                    self.message(
                        &mut runtime,
                        &Covered {
                            pages: &pages,
                            coverage: reader.streamed.then_some(&coverage),
                        },
                        &bytes,
                    )?;
                }
                // Display/history/expected events describe capture provenance;
                // they are never replayed as fabricated execution/completion.
                WindowRecord::Ordered(_)
                | WindowRecord::Expected(_)
                | WindowRecord::LabelHistory { .. } => (),
            }
        }
        Ok(())
    }
    fn message(
        &mut self,
        runtime: &mut Runtime,
        pages: &impl Backing,
        bytes: &[u8],
    ) -> Result<(), Box<dyn std::error::Error>> {
        use opgpu_vhost::proto::Message;
        let header = opgpu_vhost::proto::Header::parse(bytes)
            .map_err(|e| format!("capture protocol header: {e:?}"))?;
        let message = Message::parse(bytes)
            .transpose()
            .map_err(|e| format!("capture protocol: {e:?}"))?
            .map(|(_, m)| m);
        if let Some(Message::Submit {
            ctx,
            queue,
            submit_id,
            flip_token,
            packets,
        }) = message
        {
            let submit = Submit {
                ctx,
                queue,
                submit_id,
                flip_token,
                flags: 0,
                ibs: packets
                    .into_iter()
                    .map(|ib| Ib {
                        va: ib.va,
                        dwords: ib.dwords,
                        kind: ib.kind,
                    })
                    .collect(),
            };
            if let Some(state) = self.scan(runtime, pages, &submit) {
                runtime.inventory_seed(ctx, state);
            }
            self.periodic();
        } else {
            // Lifecycle/MAP commands only. In particular never execute a FLIP,
            // SUBMIT, CPU memory wait, label publication or draw offline.
            let ty = header.ty;
            if ty == 0x10 {
                let ctx = crate::dump::create_context(bytes)?;
                if runtime.state(ctx).is_some() {
                    runtime.destroy(ctx)?;
                }
            }
            if matches!(
                ty,
                opgpu_vhost::proto::QUEUE_MAP | opgpu_vhost::proto::QUEUE_UNMAP
            ) {
                self.add(
                    json!({"kind":"protocol_queue","gate":"queue_executor","message_type":ty}),
                    Some("compute queue executor unavailable"),
                    false,
                );
            }
            if matches!(ty, 0x10 | 0x11 | 0x20 | 0x21 | 0x22) {
                crate::dump::execute_message(
                    runtime,
                    &mut crate::PageImages::default(),
                    bytes,
                    &mut crate::clock::HostClock::default(),
                    &mut Quiet,
                )?;
            }
        }
        Ok(())
    }
}

// Streamed snapshots must explicitly cover a range with PAGE/ZERO/SAME in
// this admission. Retained bytes from a previous snapshot are not authority.
struct Covered<'a> {
    pages: &'a crate::PageImages,
    coverage: Option<&'a [(u32, u64, u64)]>,
}
impl Backing for Covered<'_> {
    fn check(&self, id: u32, offset: u64, len: usize, write: bool) -> Result<(), String> {
        if write {
            return Err("inventory cannot write memory".into());
        }
        if let Some(coverage) = self.coverage {
            let end = offset
                .checked_add(len as u64)
                .ok_or("inventory range overflow")?;
            let mut cursor = offset;
            for &(backing, lo, hi) in coverage {
                if backing == id && lo <= cursor && hi > cursor {
                    cursor = hi;
                }
                if cursor >= end {
                    break;
                }
            }
            if cursor < end {
                return Err("capture admission has no coverage".into());
            }
        }
        self.pages.check(id, offset, len, false)
    }
    fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String> {
        self.check(id, offset, out.len(), false)?;
        self.pages.read(id, offset, out)
    }
    fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
        Err("inventory cannot write memory".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dump, Map, PageImages, GPU_READ, GPU_WRITE};
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    #[test]
    fn discovery_signature_catalogue_is_bounded_by_count_and_bytes() {
        // Distinct register values make every signature new (review 3 P1).
        let mut inventory = Inventory::default();
        for i in 0..MAX_SKIP_SIGNATURES + 3 {
            inventory.skipped(json!({"registers": [[0x2e40, i]]}));
        }
        // Known signatures still count after the catalogue is full.
        inventory.skipped(json!({"registers": [[0x2e40, 0]]}));
        assert_eq!(inventory.skipped.len(), MAX_SKIP_SIGNATURES);
        assert_eq!(inventory.skipped_overflow, 3);
        let summary = inventory.summary();
        assert_eq!(summary["skipped"]["total"], MAX_SKIP_SIGNATURES as u64 + 4);
        assert_eq!(summary["skipped"]["overflow"]["occurrences"], 3);
        assert_eq!(
            summary["skipped"]["records"].as_array().unwrap().len(),
            MAX_SKIP_SIGNATURES
        );

        // A few large signatures exhaust the byte budget before the count.
        // Only the compact key is retained, so each costs its own length.
        let mut inventory = Inventory::default();
        let large = "x".repeat(MAX_SKIP_SIGNATURE_BYTES / 4);
        for i in 0..8 {
            inventory.skipped(json!({"reason": large, "n": i}));
        }
        assert!(inventory.skipped.len() < 4);
        assert!(inventory.skipped_bytes <= MAX_SKIP_SIGNATURE_BYTES);
        assert_eq!(
            inventory.skipped.len() as u64 + inventory.skipped_overflow,
            8
        );
    }

    #[test]
    fn malformed_lifecycle_bodies_are_errors_before_context_replacement() {
        let mut runtime = Runtime::default();
        runtime.create(7).unwrap();
        let mut inventory = Inventory::default();
        let pages = PageImages::default();
        // Every short CREATE body, including a complete ctx but missing pid
        // or platform, must fail without destroying the existing snapshot.
        for len in 0..12 {
            let mut body = 7u32.to_le_bytes().to_vec();
            body.resize(len, 0);
            body.truncate(len);
            assert!(inventory
                .message(&mut runtime, &pages, &dump::message(0x10, 0, &body))
                .is_err());
            assert!(runtime.state(7).is_some());
        }
        for ty in [0x11, 0x20, 0x21, 0x22] {
            assert!(inventory
                .message(&mut runtime, &pages, &dump::message(ty, 0, &[]))
                .is_err());
        }
        let mut bytes = dump::create_message(7, 0, 0);
        bytes[24..28].copy_from_slice(&1u32.to_le_bytes());
        assert!(inventory.message(&mut runtime, &pages, &bytes).is_err());
        assert!(runtime.state(7).is_some());
        inventory
            .message(&mut runtime, &pages, &dump::create_message(7, 0, 0))
            .unwrap();
    }

    #[test]
    fn offline_manifest_caps_files_and_lines_before_unbounded_reads() {
        let dir = temp();
        let ib = dir.join("ib.bin");
        let manifest = dir.join("captures.jsonl");
        let file = std::fs::File::create(&ib).unwrap();
        // Sparse input: validation must reject this from metadata without
        // attempting to materialize its advertised contents.
        file.set_len(16 * 1024 * 1024 * 1024).unwrap();
        assert!(read_ib(&ib).is_err());
        std::fs::write(
            &manifest,
            json!({"file":"ib.bin","address":4096}).to_string(),
        )
        .unwrap();
        assert!(Inventory::default().manifest(&manifest).is_err());
        std::fs::write(&manifest, vec![b' '; MAX_MANIFEST_LINE as usize + 1]).unwrap();
        assert!(Inventory::default()
            .manifest(&manifest)
            .unwrap_err()
            .to_string()
            .contains("line limit"));
        let file = std::fs::File::create(&manifest).unwrap();
        file.set_len(MAX_MANIFEST_BYTES + 1).unwrap();
        assert!(bounded_file(&manifest, MAX_MANIFEST_BYTES).is_err());
        assert!(bounded_file(&dir, MAX_IB_BYTES).is_err());
        // The size boundary itself remains accepted, as does a final line
        // with no newline. No arbitrary capture bytes are needed.
        std::fs::File::create(&ib)
            .unwrap()
            .set_len(MAX_IB_BYTES)
            .unwrap();
        assert_eq!(read_ib(&ib).unwrap().len(), MAX_IB_BYTES as usize);
        std::fs::write(&ib, to_bytes(&[pkt3(opcode::NOP, 0, false), 0])).unwrap();
        std::fs::write(
            &manifest,
            json!({"file":"ib.bin","address":4096}).to_string(),
        )
        .unwrap();
        let mut inventory = Inventory::default();
        inventory.manifest(&manifest).unwrap();
        assert_eq!(inventory.submits, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn offline_directory_depth_is_bounded_and_independent_files_continue() {
        let dir = temp();
        std::fs::write(
            dir.join("authored.opgpdump"),
            crate::fixture::synthetic().encode(),
        )
        .unwrap();
        let mut nested = dir.clone();
        for _ in 0..MAX_DIRECTORY_DEPTH {
            nested.push("nested");
            std::fs::create_dir(&nested).unwrap();
        }
        let mut inventory = Inventory::default();
        inventory.path(&dir).unwrap();
        assert_eq!(inventory.submits, 1);
        assert_eq!(inventory.input_errors, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_writer_cannot_modify_another_writers_published_json() {
        use std::sync::mpsc::channel;
        let dir = temp();
        let output = dir.join("inventory.json");
        let path = output.clone();
        let (ready, wait) = channel();
        let (resume, next) = channel();
        let worker = std::thread::spawn(move || {
            atomic_write(&path, |file| {
                file.write_all(b"{\"writer\":")?;
                ready.send(()).unwrap();
                next.recv().unwrap();
                file.write_all(b"2}")?;
                ready.send(()).unwrap();
                next.recv().unwrap();
                Ok(())
            })
            .unwrap();
        });
        wait.recv().unwrap();
        let mut inventory = Inventory::new(output.clone()).unwrap();
        inventory.submits = 42;
        inventory.flush().unwrap();
        let published = std::fs::read(&output).unwrap();
        resume.send(()).unwrap();
        wait.recv().unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), published);
        assert_eq!(
            serde_json::from_slice::<Value>(&published).unwrap()["submits"],
            42
        );
        resume.send(()).unwrap();
        worker.join().unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&output).unwrap()).unwrap(),
            json!({"writer":2})
        );
        // A failed writer must clean its private file and preserve the last
        // published snapshot.
        assert!(atomic_write(&output, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::other("authored write failure"))
        })
        .is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        inventory.output = None;
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn temp() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "opgpu-inventory-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        p
    }
    fn mapped(words: &[u32]) -> (Runtime, PageImages, Submit) {
        let mut r = Runtime::default();
        r.create(1).unwrap();
        let mut p = PageImages::default();
        let bytes = to_bytes(words);
        r.device
            .mappings
            .map(
                1,
                Map {
                    va: 0x1000,
                    size: bytes.len() as u64,
                    attr: GPU_READ,
                    backing: 1,
                    backing_offset: 0,
                },
            )
            .unwrap();
        p.insert(1, 0, bytes).unwrap();
        r.device
            .mappings
            .map(
                1,
                Map {
                    va: 0x8000,
                    size: 16,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 2,
                    backing_offset: 0,
                },
            )
            .unwrap();
        p.insert(2, 0, vec![0; 16]).unwrap();
        (
            r,
            p,
            Submit {
                ctx: 1,
                queue: 0,
                submit_id: 1,
                flip_token: 0,
                flags: 0,
                ibs: vec![Ib {
                    va: 0x1000,
                    dwords: words.len() as u32,
                    kind: 0,
                }],
            },
        )
    }
    fn count(i: &Inventory, kind: &str, field: &str, value: Value, counter: &str) -> u64 {
        i.summary()["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["requirement"]["kind"] == kind && r["requirement"][field] == value)
            .map(|r| r["counts"][counter].as_u64().unwrap())
            .sum()
    }
    #[derive(Default)]
    struct Events {
        events: Vec<Event>,
        logs: Vec<Log>,
    }
    impl Sink for Events {
        fn event(&mut self, e: Event) {
            self.events.push(e);
        }
        fn log(&mut self, l: Log) {
            self.logs.push(l);
        }
    }

    #[test]
    fn continuation_dedup_form_refusals_and_live_fail_stop() {
        let words = [
            pkt3(0xfe, 0, false),
            0,
            pkt3(opcode::WAIT_REG_MEM, 5, false),
            0,
            0x8000,
            0,
            0,
            0,
            0,
            pkt3(opcode::WRITE_DATA, 3, false),
            0x500,
            0x8000,
            0,
            99,
            pkt3(opcode::WRITE_DATA, 3, false),
            0x500,
            0x8004,
            0,
            42,
        ];
        let (mut runtime, mut pages, submit) = mapped(&words);
        let mut i = Inventory::default();
        i.scan(&runtime, &pages, &submit);
        assert_eq!(
            count(&i, "pm4", "opcode", json!(opcode::WRITE_DATA), "decoded"),
            2
        );
        assert_eq!(
            count(&i, "pm4", "opcode", json!(opcode::WAIT_REG_MEM), "refused"),
            1
        );
        assert_eq!(i.executed_draws, 0);
        assert_eq!(i.completed_submits, 0);
        let before = i.summary();
        i.scan(&runtime, &pages, &submit);
        assert_eq!(
            count(&i, "pm4", "opcode", json!(opcode::WRITE_DATA), "decoded"),
            4
        );
        assert_eq!(
            i.summary()["requirements"].as_array().unwrap().len(),
            before["requirements"].as_array().unwrap().len()
        );
        runtime.inventory = Some(Inventory::default());
        let mut sink = Events::default();
        assert!(runtime
            .submit(
                &submit,
                &mut pages,
                &mut crate::clock::HostClock::default(),
                &mut sink
            )
            .is_err());
        let mut label = [0; 4];
        pages.read(2, 0, &mut label).unwrap();
        assert_eq!(label, [0; 4]);
        assert!(!sink
            .events
            .iter()
            .any(|e| matches!(e, Event::SubmitComplete { .. } | Event::Label { .. })));
        let i = runtime.inventory.as_ref().unwrap();
        assert_eq!(i.failed_submits, 1);
        assert_eq!(i.completed_submits, 0);
        assert_eq!(
            count(i, "pm4", "opcode", json!(opcode::WRITE_DATA), "decoded"),
            2
        );
        assert_eq!(
            count(i, "backend_packet", "action", json!("fault"), "refused"),
            1
        );
    }
    #[test]
    fn enabled_mode_preserves_actual_labels_completion_memory_and_logs() {
        let words = [pkt3(opcode::WRITE_DATA, 3, false), 0x500, 0x8000, 0, 99];
        let run = |enabled| {
            let (mut runtime, mut pages, s) = mapped(&words);
            if enabled {
                runtime.inventory = Some(Inventory::default());
            }
            let mut out = Events::default();
            let sum = runtime
                .submit(
                    &s,
                    &mut pages,
                    &mut crate::clock::HostClock::default(),
                    &mut out,
                )
                .unwrap();
            let mut label = [0; 4];
            pages.read(2, 0, &mut label).unwrap();
            (runtime, out, sum, label)
        };
        let (a, sa, xa, pa) = run(false);
        let (b, sb, xb, pb) = run(true);
        assert!(a.inventory.is_none());
        assert_eq!(sa.events, sb.events);
        assert_eq!(pa, pb);
        assert_eq!(xa.labels, xb.labels);
        assert_eq!(
            sa.logs.iter().map(|l| l.action).collect::<Vec<_>>(),
            sb.logs.iter().map(|l| l.action).collect::<Vec<_>>()
        );
        let i = b.inventory.as_ref().unwrap();
        assert_eq!(i.completed_submits, 1);
        assert_eq!(i.published_labels, 1);
        assert_eq!(
            count(
                i,
                "publication",
                "dependency_address",
                json!(0x8000),
                "completed"
            ),
            1
        );
    }
    /// S35 ln18: a guest rewrote a root IB with a shorter frame between the
    /// census read and the executor's read, and the walker parsed the new
    /// content with the old length (BadPacket at a stale tail dword). Roots
    /// are now read once at admission; census and execution share the bytes.
    #[test]
    fn root_ib_is_read_once_at_admission_and_a_later_rewrite_is_not_executed() {
        struct Rewriting {
            pages: std::cell::RefCell<PageImages>,
            ib_reads: std::cell::Cell<usize>,
            rewrite: Vec<u8>,
        }
        impl Backing for Rewriting {
            fn check(&self, id: u32, offset: u64, len: usize, write: bool) -> Result<(), String> {
                self.pages.borrow().check(id, offset, len, write)
            }
            fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String> {
                self.pages.borrow().read(id, offset, out)?;
                if id == 1 {
                    // The guest writes its next, shorter frame right after
                    // the first read of the command buffer.
                    self.ib_reads.set(self.ib_reads.get() + 1);
                    self.pages.borrow_mut().write(1, 0, &self.rewrite)?;
                }
                Ok(())
            }
            fn write(&mut self, id: u32, offset: u64, data: &[u8]) -> Result<(), String> {
                self.pages.get_mut().write(id, offset, data)
            }
        }
        // Admitted: NOP(2 body dwords) + WRITE_DATA 99. Rewritten: WRITE_DATA
        // 77 over the first 5 dwords; the stale tail starts with 0x8000, a
        // type-0 header for a register outside every window.
        let words = [
            pkt3(opcode::NOP, 1, false),
            0,
            0,
            pkt3(opcode::WRITE_DATA, 3, false),
            0x500,
            0x8000,
            0,
            99,
        ];
        let rewrite = to_bytes(&[pkt3(opcode::WRITE_DATA, 3, false), 0x500, 0x8000, 0, 77]);
        for census in [false, true] {
            let (mut runtime, pages, s) = mapped(&words);
            if census {
                runtime.inventory = Some(Inventory::default());
            }
            let mut backing = Rewriting {
                pages: std::cell::RefCell::new(pages),
                ib_reads: std::cell::Cell::new(0),
                rewrite: rewrite.clone(),
            };
            let mut out = Events::default();
            runtime
                .submit(
                    &s,
                    &mut backing,
                    &mut crate::clock::HostClock::default(),
                    &mut out,
                )
                .unwrap_or_else(|e| panic!("census={census}: {e:?}"));
            assert_eq!(backing.ib_reads.get(), 1, "census={census}");
            let mut label = [0; 4];
            backing.pages.borrow().read(2, 0, &mut label).unwrap();
            assert_eq!(u32::from_le_bytes(label), 99, "census={census}");
            if census {
                let i = runtime.inventory.as_ref().unwrap();
                assert_eq!(i.completed_submits, 1);
                assert_eq!(
                    count(i, "malformed_pm4", "form", json!("type0"), "decoded")
                        + count(i, "pm4", "form", json!("type0"), "decoded"),
                    0,
                    "the census described the admitted stream, not the rewrite"
                );
            }
        }
    }

    #[test]
    fn nested_and_independent_roots_continue_but_malformed_stream_does_not_resync() {
        let words = [
            pkt3(0xfe, 0, false),
            0,
            pkt3(opcode::INDIRECT_BUFFER, 2, false),
            0x9000,
            0,
            2 | 1 << 23,
            pkt3(opcode::NOP, 0, false),
            0,
        ];
        let (mut r, mut p, mut s) = mapped(&words);
        r.device
            .mappings
            .map(
                1,
                Map {
                    va: 0x9000,
                    size: 8,
                    attr: GPU_READ,
                    backing: 3,
                    backing_offset: 0,
                },
            )
            .unwrap();
        p.insert(3, 0, to_bytes(&[pkt3(opcode::NOP, 0, false), 0]))
            .unwrap();
        s.ibs.push(Ib {
            va: 0x9000,
            dwords: 2,
            kind: 1,
        });
        let mut i = Inventory::default();
        i.scan(&r, &p, &s);
        assert_eq!(count(&i, "pm4", "opcode", json!(opcode::NOP), "decoded"), 3);
        let (r, p, s) = mapped(&[0x40000000, pkt3(opcode::NOP, 0, false), 0]);
        let mut i = Inventory::default();
        i.scan(&r, &p, &s);
        assert_eq!(count(&i, "pm4", "opcode", json!(opcode::NOP), "decoded"), 0);
        assert_eq!(
            count(
                &i,
                "malformed_pm4",
                "form",
                json!("reserved_type1"),
                "refused"
            ),
            1
        );
        let (r, p, s) = mapped(&[
            pkt3(opcode::INDIRECT_BUFFER, 2, true),
            0x8000,
            0,
            2 | 1 << 23,
            pkt3(opcode::NOP, 0, false),
            0,
        ]);
        let mut i = Inventory::default();
        i.scan(&r, &p, &s);
        assert_eq!(count(&i, "pm4", "form", json!("type0"), "decoded"), 0);
        assert_eq!(count(&i, "pm4", "opcode", json!(opcode::NOP), "decoded"), 1);
    }
    #[test]
    fn cyclic_chain_and_missing_nested_memory_are_bounded_and_reported() {
        let (mut r, p, s) = mapped(&[
            pkt3(opcode::INDIRECT_BUFFER, 2, false),
            0x1000,
            0,
            4 | 1 << 20 | 1 << 23,
        ]);
        r.limits.max_dwords = 12;
        let mut i = Inventory::default();
        i.scan(&r, &p, &s);
        assert_eq!(
            count(
                &i,
                "pm4",
                "opcode",
                json!(opcode::INDIRECT_BUFFER),
                "decoded"
            ),
            3
        );
        assert_eq!(
            count(&i, "unresolved", "area", json!("IB"), "unresolved"),
            1
        );
        let (r, p, s) = mapped(&[
            pkt3(opcode::INDIRECT_BUFFER, 2, false),
            0x9000,
            0,
            2 | 1 << 23,
            pkt3(opcode::NOP, 0, false),
            0,
        ]);
        let mut i = Inventory::default();
        i.scan(&r, &p, &s);
        assert_eq!(count(&i, "pm4", "opcode", json!(opcode::NOP), "decoded"), 1);
    }
    #[test]
    fn shader_and_resource_refusals_do_not_hide_later_decoded_instructions_or_descriptors() {
        use opgpu_gcn::cfg::{Kind, Program};
        // Two image_load sites use distinct authored inline T#s. The first is
        // a volume TYPE, the second has an unsupported packed format.
        let p = Program::build(
            &[0xf0000100, 0, 0xf0000100, 2 << 16, 0xbf810000],
            Kind::Shader,
        )
        .unwrap();
        let mut user = vec![0; 16];
        user[3] = 10 << 28;
        user[8 + 1] = 8 << 20;
        user[8 + 3] = 9 << 28;
        let shader = Shader {
            stage: Stage::Ps,
            addr: 0x9000,
            rsrc1: 0,
            rsrc2: 16 << 1,
            user_data: user,
        };
        let (mut r, mut pages, _) = mapped(&[pkt3(opcode::NOP, 0, false), 0]);
        let bytes = to_bytes(&[0xf0000100, 0, 0xf0000100, 2 << 16, 0xbf810000]);
        r.device
            .mappings
            .map(
                1,
                Map {
                    va: 0x9000,
                    size: bytes.len() as u64,
                    attr: GPU_READ,
                    backing: 3,
                    backing_offset: 0,
                },
            )
            .unwrap();
        pages.insert(3, 0, bytes).unwrap();
        let mut i = Inventory::default();
        i.program(&r.device.mappings, &pages, 1, &shader, "Ps", None);
        assert_eq!(count(&i, "T#", "type", json!(10), "refused"), 1);
        assert_eq!(count(&i, "T#", "type", json!(9), "refused"), 1);
        assert_eq!(
            count(
                &i,
                "shader_instruction",
                "name",
                json!("s_endpgm"),
                "decoded"
            ),
            1
        );
        assert_eq!(p.insts.len(), 3);
        // Every DS site is classified, including the second site after the
        // first compiler/backend refusal. The following ALU remains decoded.
        let words = [0xd8000000, 0, 0xd8000000, 0, 0x7e000280, 0xbf810000];
        let p = Program::build(&words, Kind::Shader).unwrap();
        assert_eq!(
            crate::draw::DrawEngine::program_refusal(&p),
            Some("skipped_lds_8f")
        );
        let mut i = Inventory::default();
        for (_, inst) in &p.insts {
            i.add(
                instruction("Vs", inst, "graphics_instruction"),
                crate::draw::instruction_refusal(inst, false),
                false,
            );
        }
        assert_eq!(
            count(&i, "shader_instruction", "encoding", json!("Ds"), "refused"),
            2
        );
        assert_eq!(
            count(
                &i,
                "shader_instruction",
                "name",
                json!("v_mov_b32"),
                "decoded"
            ),
            1
        );
    }
    #[test]
    fn missing_descriptor_memory_never_becomes_zero_or_hides_later_known_descriptor() {
        use opgpu_gcn::cfg::{Kind, Program};
        // s_load_dwordx8 s[8:15], s[0:1], 0 from an unmapped pointer;
        // unresolved first T#, then a known independent inline T# in s[0:7].
        let code = [0xc0c40100, 0xf0000100, 2 << 16, 0xf0000100, 0, 0xbf810000];
        let p = Program::build(&code, Kind::Shader).unwrap();
        let shader = Shader {
            stage: Stage::Ps,
            addr: 0,
            rsrc1: 0,
            rsrc2: 16 << 1,
            user_data: vec![
                0xdead0000,
                0,
                0,
                10 << 28,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        };
        let (r, pages, _) = mapped(&[pkt3(opcode::NOP, 0, false), 0]);
        let mut known = Vec::new();
        crate::textures::inspect_descriptors(
            &r.device.mappings,
            &pages,
            1,
            &shader,
            &crate::shader_analysis::Plan::new(&p),
            &mut |_, inst, regs| {
                if let Body::Mimg { srsrc, .. } = inst.body {
                    known.push(
                        regs[srsrc as usize..srsrc as usize + 8]
                            .iter()
                            .all(Option::is_some),
                    );
                }
            },
        )
        .unwrap();
        assert_eq!(known, vec![false, true]);
    }
    #[test]
    fn atomic_private_summary_periodic_and_drop_and_offline_sources() {
        let dir = temp();
        let output = dir.join("summary.json");
        let mut i = Inventory::new(output.clone()).unwrap();
        let (r, p, s) = mapped(&[pkt3(0xfe, 0, false), 0, pkt3(opcode::NOP, 0, false), 0]);
        i.scan(&r, &p, &s);
        i.periodic();
        let v: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
        assert_eq!(v["submits"], 1);
        i.scan(&r, &p, &s);
        drop(i);
        let v: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
        assert_eq!(v["submits"], 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&output).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let dump = crate::fixture::synthetic();
        let input = dir.join("authored.opgpdump");
        std::fs::write(&input, dump.encode()).unwrap();
        let mut i = Inventory::default();
        i.dump(&input).unwrap();
        assert!(i.submits > 0);
        assert_eq!(i.completed_submits, 0);
        assert_eq!(i.executed_draws, 0);
        assert_eq!(i.published_labels, 0);
        let ibdir = dir.join("opgpu-ibs");
        std::fs::create_dir(&ibdir).unwrap();
        std::fs::write(
            ibdir.join("ib.bin"),
            to_bytes(&[pkt3(0xfe, 0, false), 0, pkt3(opcode::NOP, 0, false), 0]),
        )
        .unwrap();
        std::fs::write(ibdir.join("captures.jsonl"),json!({"file":"ib.bin","address":0x1000,"kind":0,"queue":0,"size":1024,"complete":true,"truncated":true}).to_string()+"\n").unwrap();
        let mut i = Inventory::default();
        i.path(&ibdir).unwrap();
        assert_eq!(count(&i, "pm4", "opcode", json!(opcode::NOP), "decoded"), 1);
        assert_eq!(
            count(&i, "unresolved", "area", json!("capture"), "unresolved"),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn streamed_snapshots_require_current_coverage_and_same_requires_prior_bytes() {
        use dump::WindowRecord as W;
        let dir = temp();
        let file = dir.join("window.opgpdump");
        let s = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 2,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: 0x1000,
                dwords: 2,
                kind: 0,
            }],
        };
        let map = Map {
            va: 0x1000,
            size: 8,
            attr: GPU_READ,
            backing: 1,
            backing_offset: 0,
        };
        let mut data = b"OPGPDUMP".to_vec();
        data.extend(1u32.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        for record in [
            W::Message(dump::create_message(1, 0, 1)),
            W::Message(dump::map_message(1, &map, 1)),
            W::Page {
                id: 1,
                offset: 0,
                bytes: to_bytes(&[pkt3(opcode::NOP, 0, false), 0]),
            },
            W::Message(dump::submit_message(&s, 1)),
            W::Message(dump::create_message(1, 0, 1)),
            W::Message(dump::map_message(1, &map, 1)),
            W::Same {
                id: 1,
                offset: 0,
                len: 8,
            },
            W::Message(dump::submit_message(&s, 1)),
            W::Message(dump::create_message(1, 0, 1)),
            W::Message(dump::map_message(1, &map, 1)),
            W::Message(dump::submit_message(&s, 1)),
        ] {
            dump::write_window_record(&mut data, &record).unwrap();
        }
        std::fs::write(&file, &data).unwrap();
        let mut i = Inventory::default();
        i.dump(&file).unwrap();
        assert_eq!(i.submits, 3);
        assert_eq!(count(&i, "pm4", "opcode", json!(opcode::NOP), "decoded"), 2);
        assert_eq!(
            count(&i, "unresolved", "area", json!("IB"), "unresolved"),
            1
        );
        let mut data = b"OPGPDUMP".to_vec();
        data.extend(1u32.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        dump::write_window_record(
            &mut data,
            &W::Same {
                id: 1,
                offset: 0,
                len: 8,
            },
        )
        .unwrap();
        std::fs::write(&file, data).unwrap();
        assert!(Inventory::default().dump(&file).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn compiler_admission_includes_resolved_fetch_bodies_and_missing_targets() {
        let (mut runtime, mut pages, submit) =
            mapped(&[pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
        let mut shadow = runtime.state(1).unwrap().clone();
        for (reg, value) in [
            (regs::VGT_SHADER_STAGES_EN, 0),
            (regs::VGT_PRIMITIVE_TYPE, 4),
            (regs::VGT_PRIMITIVEID_EN, 0),
            (regs::SPI_SHADER_PGM_LO_VS, 0x90),
            (regs::SPI_SHADER_PGM_HI_VS, 0),
            (regs::SPI_SHADER_PGM_RSRC1_VS, 0),
            (regs::SPI_SHADER_PGM_RSRC2_VS, 6 << 1),
            (regs::CB_COLOR0_INFO, 1 << 2),
            (regs::SPI_SHADER_COL_FORMAT, 4),
        ] {
            shadow.regs.write(reg, [value]).unwrap();
        }
        shadow
            .regs
            .write(regs::SPI_SHADER_USER_DATA_VS_0, [0, 0, 0, 0, 0xa000, 0])
            .unwrap();
        shadow.instances = Some(1);
        runtime.inventory_seed(1, shadow.clone());
        for (va, backing, code) in [
            (0x9000, 3, vec![0xbe862104, 0xbf810000, 0xbf810000]), // swappc s[6:7], s[4:5]
            (0xa000, 4, vec![0xd8000000, 0, 0xbe802006]),          // DS then return
        ] {
            let bytes = to_bytes(&code);
            runtime
                .device
                .mappings
                .map(
                    1,
                    Map {
                        va,
                        size: bytes.len() as u64,
                        attr: GPU_READ,
                        backing,
                        backing_offset: 0,
                    },
                )
                .unwrap();
            pages.insert(backing, 0, bytes).unwrap();
        }
        let mut inventory = Inventory::default();
        inventory.scan(&runtime, &pages, &submit);
        let translations = |i: &Inventory, counter: &str| -> u64 {
            i.summary()["requirements"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["requirement"]["gate"] == "gcn_spirv")
                .map(|r| r["counts"][counter].as_u64().unwrap())
                .sum()
        };
        assert_eq!(translations(&inventory, "admitted"), 0);
        assert_eq!(translations(&inventory, "refused"), 1);
        assert_eq!(
            count(
                &inventory,
                "shader_instruction",
                "encoding",
                json!("Ds"),
                "decoded"
            ),
            1
        );
        // The identical caller is admitted when the current fetch body is
        // supported. This also catches accidentally retaining an empty map.
        pages
            .write(4, 0, &to_bytes(&[0x7e000280, 0xbe802006, 0xbe802006]))
            .unwrap();
        let mut inventory = Inventory::default();
        inventory.scan(&runtime, &pages, &submit);
        assert_eq!(translations(&inventory, "admitted"), 1);
        assert_eq!(translations(&inventory, "refused"), 0);
        for pointer in [0xb000, 0] {
            shadow
                .regs
                .write(regs::SPI_SHADER_USER_DATA_VS_0 + 4, [pointer, 0])
                .unwrap();
            runtime.inventory_seed(1, shadow.clone());
            let mut inventory = Inventory::default();
            inventory.scan(&runtime, &pages, &submit);
            assert_eq!(translations(&inventory, "admitted"), 0);
            assert_eq!(
                count(&inventory, "unresolved", "area", json!("Vs"), "unresolved"),
                1
            );
        }
        // A missing first fetch cannot hide a separately known second body,
        // but the incomplete set must still prevent compiler admission.
        shadow
            .regs
            .write(regs::SPI_SHADER_USER_DATA_VS_0 + 4, [0xa000, 0])
            .unwrap();
        runtime.inventory_seed(1, shadow);
        pages
            .write(3, 0, &to_bytes(&[0xbe862100, 0xbe862104, 0xbf810000]))
            .unwrap();
        let mut inventory = Inventory::default();
        inventory.scan(&runtime, &pages, &submit);
        assert_eq!(translations(&inventory, "admitted"), 0);
        assert_eq!(
            count(
                &inventory,
                "shader_instruction",
                "name",
                json!("v_mov_b32"),
                "decoded"
            ),
            1
        );
        // A target outside the declared user data is the same live resolution
        // refusal, without attempting to read guessed addresses.
        pages
            .write(3, 0, &to_bytes(&[0xbe862114, 0xbf810000, 0xbf810000]))
            .unwrap();
        let mut inventory = Inventory::default();
        inventory.scan(&runtime, &pages, &submit);
        assert_eq!(translations(&inventory, "admitted"), 0);
        assert_eq!(
            count(&inventory, "unresolved", "area", json!("Vs"), "unresolved"),
            1
        );
    }

    #[test]
    fn full_draw_scan_uses_the_live_abi_compiler_after_fixed_function_refusal() {
        let (mut runtime, mut pages, submit) =
            mapped(&[pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
        let mut shadow = runtime.state(1).unwrap().clone();
        for (reg, value) in [
            (regs::VGT_SHADER_STAGES_EN, 0),
            (regs::VGT_PRIMITIVE_TYPE, 4),
            (regs::VGT_PRIMITIVEID_EN, 0),
            (regs::SPI_SHADER_PGM_LO_VS, 0x90),
            (regs::SPI_SHADER_PGM_HI_VS, 0),
            (regs::SPI_SHADER_PGM_RSRC1_VS, 0),
            (regs::SPI_SHADER_PGM_RSRC2_VS, 0),
            (regs::CB_COLOR0_INFO, 1 << 2),
            (regs::SPI_SHADER_COL_FORMAT, 4),
        ] {
            shadow.regs.write(reg, [value]).unwrap();
        }
        shadow.instances = Some(1);
        runtime.inventory_seed(1, shadow);
        let bytes = to_bytes(&[0xd8000000, 0, 0x7e000280, 0xbf810000]);
        runtime
            .device
            .mappings
            .map(
                1,
                Map {
                    va: 0x9000,
                    size: bytes.len() as u64,
                    attr: GPU_READ,
                    backing: 3,
                    backing_offset: 0,
                },
            )
            .unwrap();
        pages.insert(3, 0, bytes).unwrap();
        let mut i = Inventory::default();
        i.scan(&runtime, &pages, &submit);
        assert_eq!(
            count(
                &i,
                "shader_instruction",
                "gate",
                json!("gcn_spirv"),
                "refused"
            ),
            1
        );
        assert_eq!(
            count(
                &i,
                "shader_instruction",
                "name",
                json!("v_mov_b32"),
                "decoded"
            ),
            1
        );
        assert_eq!(count(&i, "exports", "col_format", json!(4), "decoded"), 1);
        assert_eq!(count(&i, "attachment", "format", json!(1), "decoded"), 1);
        assert_eq!(i.executed_draws, 0);
        let command = to_bytes(&[pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
        let item = Walker::new(&command, 0x1000).next().unwrap();
        let signature = skip_signature(
            &runtime.device.mappings,
            &pages,
            1,
            runtime.state(1).unwrap(),
            &item,
            0,
            "skipped_buffer_LDS",
        );
        let requirements = signature["requirements"].as_array().unwrap();
        assert!(requirements.iter().any(|r| r["encoding"] == "Ds"
            && r["shader_address"] == 0x9000
            && r["offset_dw"] == 0
            && !r["refusal"].is_null()));
        assert!(requirements.iter().any(|r| r["gate"] == "gcn_spirv"
            && r["shader_address"] == 0x9000
            && r["offset_dw"] == 0
            && r["compiler_error"].is_string()));
        assert!(requirements
            .iter()
            .any(|r| r["kind"] == "attachment" && r["format"] == 1));
        let missing = skip_signature(
            &crate::Mappings::default(),
            &pages,
            1,
            runtime.state(1).unwrap(),
            &item,
            0,
            "skipped_buffer_LDS",
        );
        assert!(missing["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["kind"] == "shader_unavailable"
                && r["shader_address"] == 0x9000
                && r["error"].is_string()));
    }

    #[test]
    fn only_sample_gather_and_get_lod_consume_sampler_descriptors() {
        for &(op, name) in opgpu_gcn::opcodes::MIMG {
            let code = [0xf0000100 | u32::from(op) << 18, 2 << 21, 0xbf810000];
            let (mut runtime, mut pages, _) = mapped(&[pkt3(opcode::NOP, 0, false), 0]);
            let bytes = to_bytes(&code);
            runtime
                .device
                .mappings
                .map(
                    1,
                    Map {
                        va: 0x9000,
                        size: bytes.len() as u64,
                        attr: GPU_READ,
                        backing: 3,
                        backing_offset: 0,
                    },
                )
                .unwrap();
            pages.insert(3, 0, bytes).unwrap();
            // Deliberately invalid T#/S# words: resource refusal must not
            // turn an unused SSAMP into either an S# profile or an S# gap.
            let mut user = vec![0; 12];
            user[1] = 7 << 20;
            user[3] = 10 << 28;
            user[8..12].fill(u32::MAX);
            let shader = Shader {
                stage: Stage::Vs,
                addr: 0x9000,
                rsrc1: 0,
                rsrc2: 12 << 1,
                user_data: user,
            };
            let mut i = Inventory::default();
            i.program(&runtime.device.mappings, &pages, 1, &shader, "Cs", None);
            let uses_sampler = name.starts_with("image_sample")
                || name.starts_with("image_gather4")
                || name == "image_get_lod";
            assert_eq!(
                count(&i, "S#", "stage", json!("Cs"), "decoded"),
                u64::from(uses_sampler),
                "{name}"
            );
            assert!(
                !i.summary()["requirements"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["requirement"]["kind"] == "unresolved"
                        && r["requirement"]["area"] == "S#"),
                "{name}"
            );
        }
    }

    #[test]
    fn buffer_and_sampler_profiles_survive_a_refused_texture() {
        let sample = opgpu_gcn::opcodes::MIMG
            .iter()
            .find(|(_, name)| *name == "image_sample")
            .unwrap()
            .0;
        let code = [
            0xf0000100 | u32::from(sample) << 18,
            2 << 21,
            0xe0300000,
            0x04000000,
            0xbf810000,
        ];
        let (mut runtime, mut pages, _) = mapped(&[pkt3(opcode::NOP, 0, false), 0]);
        let bytes = to_bytes(&code);
        runtime
            .device
            .mappings
            .map(
                1,
                Map {
                    va: 0x9000,
                    size: bytes.len() as u64,
                    attr: GPU_READ,
                    backing: 3,
                    backing_offset: 0,
                },
            )
            .unwrap();
        pages.insert(3, 0, bytes).unwrap();
        let mut user = vec![0; 12];
        user[1] = 7 << 20;
        user[3] = 10 << 28;
        let raw_sampler = [
            7 << 16 | 1 << 19 | 1 << 20 | 41 << 21 | 1 << 27 | 2 << 29,
            9 << 24 | 10 << 28,
            13 << 14,
            0,
        ];
        user[8..12].copy_from_slice(&raw_sampler);
        let shader = Shader {
            stage: Stage::Ps,
            addr: 0x9000,
            rsrc1: 0,
            rsrc2: 12 << 1,
            user_data: user,
        };
        let mut i = Inventory::default();
        i.program(&runtime.device.mappings, &pages, 1, &shader, "Ps", None);
        assert_eq!(count(&i, "T#", "type", json!(10), "refused"), 1);
        assert_eq!(count(&i, "S#", "stage", json!("Ps"), "decoded"), 1);
        assert_eq!(count(&i, "V#", "stage", json!("Ps"), "decoded"), 1);
        let summary = i.summary();
        let sampler = &summary["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["requirement"]["kind"] == "S#")
            .unwrap()["requirement"];
        for (field, value) in [
            ("aniso_threshold", 7),
            ("mc_coord_trunc", 1),
            ("force_degamma", 1),
            ("aniso_bias", 41),
            ("trunc_coord", 1),
            ("filter_mode", 2),
            ("perf_mip", 9),
            ("perf_z", 10),
            ("lod_bias_sec", 13),
        ] {
            assert_eq!(sampler[field], value, "{field}");
        }
        assert_eq!(sampler["raw"], json!(raw_sampler));
    }

    #[test]
    fn release_control_profiles_keep_engine_and_selectors_after_a_refusal() {
        let mut words = vec![pkt3(0xfe, 0, false), 0];
        words.extend([
            pkt3(opcode::RELEASE_MEM, 5, false),
            0x514,
            0x40000000,
            0x8000,
            0,
            7,
            0,
        ]);
        let (runtime, pages, mut submit) = mapped(&words);
        submit.ibs[0].kind = 1;
        let mut i = Inventory::default();
        i.scan(&runtime, &pages, &submit);
        let rows = i.summary();
        let release = rows["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| {
                r["requirement"]["kind"] == "pm4"
                    && r["requirement"]["opcode"] == opcode::RELEASE_MEM
            })
            .unwrap();
        assert_eq!(release["requirement"]["engine"], 1);
        assert_eq!(release["requirement"]["fields"]["data_sel"], 2);
        assert_eq!(release["counts"]["refused"], 1);
    }

    /// A draw followed by a WRITE_DATA label; the draw's GPU result is the
    /// injected fault mask/detail (the real immediate-path value classes).
    fn faulting_draw(
        discovery: bool,
        flags: u32,
    ) -> (Runtime, Events, Result<Summary, Fault>, u32) {
        let words = [
            pkt3(opcode::DRAW_INDEX_AUTO, 1, false),
            3,
            2,
            pkt3(opcode::WRITE_DATA, 3, false),
            0x500,
            0x8000,
            0,
            99,
        ];
        let (mut runtime, mut pages, s) = mapped(&words);
        let mut engine = crate::draw::DrawEngine::default();
        // ln15 ctx3 submit 177: PS ImageCoordinate, value 0xffc00000 (NaN),
        // PS dword 172. Kind = fault bit | PS stage | value-present.
        let kind = flags | (1 << 16) | (1 << 18);
        let detail: Vec<u8> = [kind, 172, 0xffc0_0000]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        engine.test_shader_fault = Some((flags, detail.try_into().unwrap()));
        runtime.lane.draws = Some(engine);
        let mut inventory = Inventory::default();
        if discovery {
            inventory.enable_discovery();
        }
        runtime.inventory = Some(inventory);
        let mut out = Events::default();
        let result = runtime.submit(
            &s,
            &mut pages,
            &mut crate::clock::HostClock::default(),
            &mut out,
        );
        let mut label = [0; 4];
        pages.read(2, 0, &mut label).unwrap();
        (runtime, out, result, u32::from_le_bytes(label))
    }
    #[test]
    fn discovery_skips_a_runtime_shader_fault_and_publishes_a_later_label() {
        use opgpu_gcn_spirv::abi::Fault as ShaderFault;
        let coordinate = ShaderFault::ImageCoordinate.bit();
        assert!(crate::draw::discovery_skips_shader_fault(coordinate));

        // Discovery: the faulting draw is a skip with the fault as its
        // diagnostic; the later label publishes and the submit completes.
        let (runtime, out, result, label) = faulting_draw(true, coordinate);
        let summary = result.expect("discovery continues after a run-time shader fault");
        assert_eq!(label, 99);
        assert_eq!(summary.skipped_draws, 1);
        assert!(out.events.iter().any(|e| matches!(e, Event::Label { .. })));
        assert!(out
            .events
            .iter()
            .any(|e| matches!(e, Event::SubmitComplete { .. })));
        assert!(out.logs.iter().any(|l| l.action == "discovery_skipped"));
        let inventory = runtime.inventory.as_ref().unwrap();
        assert_eq!(inventory.published_labels, 1);
        let skipped = inventory.summary()["skipped"].clone();
        assert_eq!(skipped["total"], 1);
        let reason = skipped["records"][0]["signature"]["reason"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            reason.starts_with("skipped_shader_runtime_fault: graphics shader fault mask 0x2000"),
            "{reason}"
        );
        assert!(
            reason.contains("first=ImageCoordinate stage=PS instruction dword 172 value_class=NaN bits=0xffc00000"),
            "{reason}"
        );
        assert_eq!(skipped["records"][0]["signature"]["operation"], "draw");

        // Discovery off: today's behaviour, the submit fails at the draw.
        let (_, out, result, label) = faulting_draw(false, coordinate);
        match result {
            Err(Fault::BadPacket { reason, .. }) => assert!(
                reason.starts_with("graphics shader fault mask 0x2000"),
                "{reason}"
            ),
            other => panic!("strict mode must fail the submit: {other:?}"),
        }
        assert_eq!(label, 0);
        assert!(!out
            .events
            .iter()
            .any(|e| matches!(e, Event::Label { .. } | Event::SubmitComplete { .. })));

        // Memory-safety faults (and uncatalogued bits) fail even in discovery.
        for flags in [
            ShaderFault::Memory.bit(),
            coordinate | ShaderFault::Memory.bit(),
            1 << 20,
        ] {
            assert!(!crate::draw::discovery_skips_shader_fault(flags));
            let (_, out, result, label) = faulting_draw(true, flags);
            assert!(
                matches!(&result, Err(Fault::BadPacket { reason, .. }) if reason.starts_with("graphics shader fault mask")),
                "{result:?}"
            );
            assert_eq!(label, 0);
            assert!(!out.events.iter().any(|e| matches!(e, Event::Label { .. })));
        }
    }
    #[test]
    fn ib_vmid_is_ignored_by_execution_inventory_and_discovery() {
        for size in [0x39, 0x8a] {
            for vmid in 0..16 {
                for discovery in [false, true] {
                    let control = (1 << 23) | (vmid << 24) | size;
                    let root = [pkt3(opcode::INDIRECT_BUFFER, 2, false), 0x9000, 0, control];
                    let (mut runtime, mut pages, submit) = mapped(&root);
                    // The exact ln16 lengths, filled with authored NOP payload.
                    let mut child = vec![0; size as usize];
                    child[..5].copy_from_slice(&[
                        pkt3(opcode::WRITE_DATA, 3, false),
                        0x500,
                        0x8000,
                        0,
                        99,
                    ]);
                    child[5] = pkt3(opcode::NOP, (size - 7) as u16, false);
                    pages.insert(3, 0, to_bytes(&child)).unwrap();
                    runtime
                        .device
                        .mappings
                        .map(
                            1,
                            Map {
                                va: 0x9000,
                                size: u64::from(size) * 4,
                                attr: GPU_READ,
                                backing: 3,
                                backing_offset: 0,
                            },
                        )
                        .unwrap();
                    let mut inventory = Inventory::default();
                    if discovery {
                        inventory.enable_discovery();
                    }
                    inventory.scan(&runtime, &pages, &submit);
                    assert_eq!(
                        count(
                            &inventory,
                            "pm4",
                            "opcode",
                            json!(opcode::WRITE_DATA),
                            "decoded"
                        ),
                        1
                    );
                    runtime.inventory = Some(inventory);
                    runtime
                        .submit(
                            &submit,
                            &mut pages,
                            &mut crate::clock::HostClock::default(),
                            &mut Events::default(),
                        )
                        .unwrap();
                    let mut label = [0; 4];
                    pages.read(2, 0, &mut label).unwrap();
                    assert_eq!(u32::from_le_bytes(label), 99, "control={control:#x}");
                    assert!(
                        runtime.inventory.as_ref().unwrap().summary()["skipped"]["records"]
                            .as_array()
                            .unwrap()
                            .is_empty()
                    );
                }
            }
        }
        // VMID is the only expansion of the early filter's control mask.
        for bit in [21, 22, 28, 29, 30, 31] {
            let control = 0x0180_0039 | (1 << bit);
            let words = [pkt3(opcode::INDIRECT_BUFFER, 2, false), 0x9000, 0, control];
            let bytes = to_bytes(&words);
            let Item::Type3 { op, .. } = Walker::new(&bytes, 0x1000).next().unwrap() else {
                panic!()
            };
            assert!(
                crate::executor::packet_form_refusal(0, op, 3).is_some(),
                "bit={bit}"
            );
            let Op::Jump(j) = op else { panic!() };
            assert!(!ib_control_fields(words[0], j)["refused_by"]
                .as_array()
                .unwrap()
                .is_empty());
            let (runtime, pages, submit) = mapped(&words);
            let mut inventory = Inventory::default();
            inventory.scan(&runtime, &pages, &submit);
            assert!(inventory.summary()["requirements"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["requirement"]["gate"] == "ib_control"));
        }
    }

    #[test]
    fn refused_indirect_buffer_skip_records_its_control_words() {
        // VALID, VMID 5, CACHE_POLICY 2, 4 dwords: refused by its control bits.
        let control = (1 << 23) | (5 << 24) | (2 << 28) | 4;
        let header = pkt3(opcode::INDIRECT_BUFFER, 2, false);
        let words = [
            header,
            0x9000,
            0,
            control,
            pkt3(opcode::WRITE_DATA, 3, false),
            0x500,
            0x8000,
            0,
            99,
        ];
        let (mut runtime, mut pages, s) = mapped(&words);
        let mut inventory = Inventory::default();
        inventory.enable_discovery();
        runtime.inventory = Some(inventory);
        let mut out = Events::default();
        runtime
            .submit(
                &s,
                &mut pages,
                &mut crate::clock::HostClock::default(),
                &mut out,
            )
            .unwrap();
        let mut label = [0; 4];
        pages.read(2, 0, &mut label).unwrap();
        assert_eq!(u32::from_le_bytes(label), 99);
        let summary = runtime.inventory.as_ref().unwrap().summary();
        let signature = &summary["skipped"]["records"][0]["signature"];
        assert_eq!(signature["operation"], "indirect_buffer");
        assert_eq!(
            signature["reason"],
            "unsupported IB swap/preemption/control/address"
        );
        let fields = &signature["packet"]["operation_fields"];
        assert_eq!(fields["raw_dwords"], json!([header, 0x9000, 0, control]));
        assert_eq!(fields["raw_hex"][3], format!("{control:#010x}"));
        assert_eq!(fields["vmid"], 5);
        assert_eq!(fields["cache_policy"], 2);
        assert_eq!(fields["valid"], true);
        assert_eq!(fields["size_dw"], 4);
        assert_eq!(fields["target"], 0x9000);
        assert_eq!(fields["control_outside_admitted"], control & !0x0f9f_ffff);
        assert_eq!(fields["refused_by"], json!(["control_bits"]));
        // The static census keeps a control-word profile of the refusal too.
        assert!(summary["requirements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["requirement"]["kind"] == "indirect_buffer"
                && r["requirement"]["vmid"] == 5
                && r["requirement"]["cache_policy"] == 2
                && r["counts"]["refused"] == 1));
    }
}

fn forget_registers(shadow: &mut State) {
    shadow.regs = opgpu_pm4::ShadowRegs::with_ps4_clear_state();
    shadow.index_type = None;
    shadow.index_base = None;
    shadow.index_buffer_size = None;
    shadow.instances = None;
    shadow.bases.clear();
}
