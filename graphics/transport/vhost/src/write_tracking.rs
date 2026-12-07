// SPDX-License-Identifier: BSD-2-Clause
//! Shared guest write tracking. Native little-endian shared bitmap plus a one-byte doorbell.
//! Missing transport/coverage is always unknown. No proof survives a failed harvest.
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const PAGES: usize = 1 << 22;
const WORDS: usize = PAGES / 64;
const SIZE: usize = 4096 + 3 * WORDS * 8;
const MAGIC: u64 = 0x533334545241434c;

// Masks include both partial edge words without shifts by 64.
fn range_mask(first: u32, end: u32) -> u64 {
    (u64::MAX << first) & (u64::MAX >> (64 - end))
}
fn bitmap_words(first: u64, end: u64) -> impl Iterator<Item = (usize, u64)> {
    (first / 64..=(end - 1) / 64).map(move |w| {
        let lo = first.saturating_sub(w * 64) as u32;
        let hi = (end - w * 64).min(64) as u32;
        (w as usize, range_mask(lo, hi))
    })
}

fn profile_enabled() -> bool {
    static PROFILE: OnceLock<bool> = OnceLock::new();
    *PROFILE.get_or_init(|| std::env::var_os("OPGPU_PROFILE_SYNC").is_some())
}
#[derive(Clone, Copy, Default)]
struct Profile {
    queries: u64,
    query_ns: u64,
    lease_ns: u64,
    host_ns: u64,
    meta_ns: u64,
    ingress_ns: u64,
    live_words: u64,
    result_words: u64,
    completed_granules: u64,
    version_runs: usize,
    pause_us: u64,
    collect_us: u64,
    bitmap_us: u64,
    census_us: u64,
    manual_dirty_granules: u64,
    manual_rearmed_granules: u64,
}
#[derive(Clone, Copy)]
enum Cost {
    Query,
    Lease,
    Host,
    Metadata,
    Ingress,
}
struct ProfileScope(Option<Instant>, Cost);
impl ProfileScope {
    fn new(cost: Cost) -> Self {
        Self(profile_enabled().then(Instant::now), cost)
    }
}
impl Drop for ProfileScope {
    fn drop(&mut self) {
        if let Some(start) = self.0 {
            let ns = start.elapsed().as_nanos() as u64;
            PROFILE.with(|p| {
                let mut v = p.get();
                match self.1 {
                    Cost::Query => {
                        v.queries += 1;
                        v.query_ns += ns;
                    }
                    Cost::Lease => v.lease_ns += ns,
                    Cost::Host => v.host_ns += ns,
                    Cost::Metadata => v.meta_ns += ns,
                    Cost::Ingress => v.ingress_ns += ns,
                }
                p.set(v);
            });
        }
    }
}
/// Per-lane submit costs. Query/metadata costs include their harvest roundtrips;
/// total excludes diagnostic printing and time host guards spend doing the store.
pub fn profile_fields() -> String {
    let (harvests, qemu_us, roundtrip_us) = submit_stats();
    PROFILE.with(|p| {
        let v = p.get();
        format!("s34_harvests={harvests} s34_qemu_us={qemu_us} s34_socket_ledger_us={roundtrip_us} s34_queries={} s34_query_us={} s34_lease_us={} s34_host_us={} s34_metadata_us={} s34_ingress_us={} s34_total_us={} s34_live_words={} s34_result_words={} s34_completed_granules={} s34_version_runs={} s34_pause_us={} s34_collect_us={} s34_bitmap_us={} s34_census_us={} s34_manual_dirty_granules={} s34_manual_rearmed_granules={}",
            v.queries, v.query_ns / 1000, v.lease_ns / 1000, v.host_ns / 1000,
            v.meta_ns / 1000, v.ingress_ns / 1000,
            (v.query_ns + v.lease_ns + v.host_ns + v.meta_ns + v.ingress_ns) / 1000,
            v.live_words, v.result_words, v.completed_granules, v.version_runs,
            v.pause_us, v.collect_us, v.bitmap_us, v.census_us,
            v.manual_dirty_granules, v.manual_rearmed_granules)
    })
}

fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("OPGPU_WRITE_TRACKING").as_deref() {
        Ok("check") => 2,
        Ok("1" | "on") => 1,
        _ => 0,
    })
}
// Once check loses its source, use the same byte/import path as off, including
// bypassing ledger locks in host-write and generation hooks. No reconnect.
static CHECK_FALLBACK: AtomicBool = AtomicBool::new(false);
pub fn enabled() -> bool {
    mode() != 0 && !CHECK_FALLBACK.load(Ordering::Acquire)
}
pub fn check_mode() -> bool {
    mode() == 2
}
static RACES: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
static GPU_COMPLETION_GRANULES: AtomicU64 = AtomicU64::new(0);
/// Candidate clean decisions contradicted across a synchronization boundary,
/// and CPU byte differences within an interval without a new acquire.
pub fn diagnostic_counts() -> (u64, u64) {
    (
        MISSES.load(Ordering::Relaxed),
        RACES.load(Ordering::Relaxed),
    )
}
pub fn compare(consumer: &str, predicted_clean: bool, equal: bool, ordered_clean: bool) {
    if check_mode() && predicted_clean && !equal {
        if ordered_clean {
            let n = MISSES.fetch_add(1, Ordering::Relaxed) + 1;
            eprintln!("opgpu: s34_missed_write={n} consumer={consumer}");
        } else {
            let n = RACES.fetch_add(1, Ordering::Relaxed) + 1;
            eprintln!("opgpu: s34_racing_difference={n} consumer={consumer}");
        }
    }
}

use crate::write_ledger::Ledger;

struct Client {
    map: *mut u64,
    stream: UnixStream,
    granule: u64,
    ledger: Ledger,
    table: Vec<(u64, u64, u64, u64, u64)>,
    // Physical aliases cannot inherit a proof from a different GPA's CPU log.
    alias_pages: Vec<(u64, u64)>,
    oracle: std::collections::BTreeMap<(u64, usize), (u64, u64, Vec<u8>)>,
    oracle_bytes: usize,
    failed: bool,
    sync_serial: u64,
    host_write_serial: u64,
    host_changes: Vec<(u64, u64, u64)>,
    host_history_floor: u64,
    harvested_serial: u64,
    subscribed_words: std::collections::BTreeSet<usize>,
}
// SAFETY: mmap and socket access are exclusively owned by the global mutex.
unsafe impl Send for Client {}
impl Drop for Client {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.map.cast(), SIZE);
        }
    }
}
impl Client {
    fn word(&self, i: usize) -> &AtomicU64 {
        // SAFETY: fixed-size mapping, every caller uses an in-range word index;
        // all interprocess mutable header/subscription words use aligned atomics.
        unsafe { &*self.map.add(i).cast::<AtomicU64>() }
    }
    fn open() -> Result<Self, String> {
        let path = std::env::var("OPGPU_TRACK_FILE").map_err(|_| "OPGPU_TRACK_FILE missing")?;
        Self::open_path(&path)
    }
    fn open_path(path: &str) -> Result<Self, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        let stream = UnixStream::connect(format!("{path}.sock")).map_err(|e| e.to_string())?;
        Self::from_file(file, stream)
    }
    fn from_file(file: std::fs::File, stream: UnixStream) -> Result<Self, String> {
        if file.metadata().map_err(|e| e.to_string())?.len() != SIZE as u64 {
            return Err("S34 bitmap size mismatch".into());
        }
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                SIZE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut c = Self {
            map: map.cast(),
            stream,
            granule: 0,
            ledger: Ledger::default(),
            table: Vec::new(),
            alias_pages: Vec::new(),
            oracle: Default::default(),
            oracle_bytes: 0,
            failed: false,
            sync_serial: 0,
            host_write_serial: 0,
            host_changes: Vec::new(),
            host_history_floor: 0,
            harvested_serial: 0,
            subscribed_words: Default::default(),
        };
        c.granule = c.word(1).load(Ordering::Acquire);
        if c.word(0).load(Ordering::Acquire) != MAGIC
            || c.word(2).load(Ordering::Acquire) != PAGES as u64
            || c.word(11).load(Ordering::Acquire) != 1
            || cfg!(target_endian = "big")
            || !c.granule.is_power_of_two()
            || !(4096..=65536).contains(&c.granule)
        {
            return Err("S34 ABI mismatch".into());
        }
        Ok(c)
    }
    fn extent(&self, off: u64, len: usize) -> Option<(u64, u64)> {
        if len == 0 {
            return None;
        }
        let end = off.checked_add(len as u64)?.div_ceil(self.granule);
        (end <= PAGES as u64).then_some((off / self.granule, end))
    }
    fn generation(&mut self, off: u64, len: usize) -> Option<u64> {
        let (first, end) = self.extent(off, len)?;
        if self
            .alias_pages
            .iter()
            .any(|&(lo, hi)| first < hi && lo < end)
        {
            return None;
        }
        self.subscribe_pages(first, end);
        if self.failed || self.word(3).load(Ordering::Acquire) != 1 {
            return None;
        }
        // A live first-write bit can conservatively revoke an ingress proof.
        // This also lets check mode identify a permitted racing difference.
        let mut words = 0;
        let live = bitmap_words(first, end).any(|(w, mask)| {
            words += 1;
            self.word(512 + 2 * WORDS + w).load(Ordering::Acquire) & mask != 0
        });
        if profile_enabled() {
            PROFILE.with(|p| {
                let mut v = p.get();
                v.live_words += words;
                p.set(v);
            });
        }
        if live {
            return None;
        }
        self.ledger.version(first, end)
    }
    fn subscribe_pages(&mut self, first: u64, end: u64) {
        if self.ledger.is_subscribed(first, end) {
            return;
        }
        self.ledger.subscribe_range(first, end);
        for (w, mask) in bitmap_words(first, end) {
            self.subscribed_words.insert(w);
            self.word(512 + w).fetch_or(mask, Ordering::Release);
        }
        self.word(10)
            .fetch_max((end - 1) / 64 + 1, Ordering::Release);
    }
    fn subscribe(&mut self, off: u64, len: usize) {
        if let Some((first, end)) = self.extent(off, len) {
            self.subscribe_pages(first, end);
        }
    }
    fn ingress(&mut self, ram: &crate::mem::GuestRam) -> Result<(), String> {
        use std::os::unix::fs::MetadataExt;
        // A replaced vhost table cannot inherit tokens from another backing.
        let mut table = Vec::new();
        for r in &ram.regions {
            let (fd, off, size) = r.shared_metadata().ok_or("S34 requires file-backed RAM")?;
            let st = std::fs::File::from(fd.try_clone().map_err(|e| e.to_string())?)
                .metadata()
                .map_err(|e| e.to_string())?;
            table.push((r.gpa, size, st.dev(), st.ino(), off));
        }
        // A system FlatView has disjoint GPAs, but q35 exposes remapped SMRAM
        // aliases of the same memfd bytes. Deny only the overlapping granules
        // in BOTH views; identity PAM slices at the same GPA are not aliases.
        let mut alias_pages = Vec::new();
        for (i, a) in table.iter().enumerate() {
            for b in &table[..i] {
                if a.0 < b.0 + b.1 && b.0 < a.0 + a.1 {
                    return Err("overlapping backend GPAs".into());
                }
                if (a.2, a.3) == (b.2, b.3) {
                    let lo = a.4.max(b.4);
                    let hi = (a.4 + a.1).min(b.4 + b.1);
                    if lo < hi {
                        for r in [a, b] {
                            let start = r.0 + (lo - r.4);
                            alias_pages.push((
                                start / self.granule,
                                (start + (hi - lo)).div_ceil(self.granule),
                            ));
                        }
                    }
                }
            }
        }
        self.alias_pages = alias_pages;
        if table != self.table {
            self.ledger.invalidate();
            self.oracle.clear();
            self.oracle_bytes = 0;
            self.table = table;
        }
        // Admission always advances freshness, even when this submit never
        // consumes a generation. Skipping consumers must never acknowledge or
        // clear that interval: the next cache query still has to harvest all
        // CPU writes ordered by the latest submit/completed memory wait.
        self.advance_sync();
        SUBMIT_STATS.with(|s| s.set((0, 0, 0)));
        Ok(())
    }
    fn live_dirty(&self) -> bool {
        self.subscribed_words.iter().any(|&w| {
            self.word(512 + 2 * WORDS + w).load(Ordering::Acquire)
                & self.word(512 + w).load(Ordering::Acquire)
                != 0
        })
    }
    fn ensure_range_harvest(&mut self, off: u64, len: usize) -> bool {
        let Some((first, end)) = self.extent(off, len) else {
            return false;
        };
        // A CPU rendezvous cannot certify active/abandoned GPU ownership or
        // physical aliases. Leave the freshness interval pending until a query
        // that could actually return a proof. Byte fallback stays authoritative.
        if self.failed
            || self.ledger.has_pending(first, end)
            || self
                .alias_pages
                .iter()
                .any(|&(lo, hi)| first < hi && lo < end)
        {
            return false;
        }
        self.ensure_harvest();
        true
    }
    fn note_host_write(&mut self, first: u64, end: u64) {
        self.host_write_serial = self
            .host_write_serial
            .checked_add(1)
            .expect("S34 host write exhaustion");
        self.host_changes.push((self.host_write_serial, first, end));
        if self.host_changes.len() > 65536 {
            self.host_history_floor = self.host_changes[32767].0;
            self.host_changes.drain(..32768);
        }
    }
    fn gpu_input_unchanged(&self, epoch: (u64, u64), spans: &[(u32, u64, usize)]) -> Option<bool> {
        let current = self.gpu_input_epoch(spans)?;
        if epoch.0 != current.0 {
            return Some(false);
        }
        if epoch.1 < self.host_history_floor || epoch.1 > current.1 {
            return None;
        }
        Some(
            !self.host_changes[self
                .host_changes
                .partition_point(|&(serial, _, _)| serial <= epoch.1)..]
                .iter()
                .any(|&(_, first, end)| {
                    spans.iter().any(|&(_, off, len)| {
                        off < end * self.granule && first * self.granule < off + len as u64
                    })
                }),
        )
    }
    fn capture_gpu_input_epoch(&mut self, spans: &[(u32, u64, usize)]) -> Option<(u64, u64)> {
        // LOAD is not a consumer of a freshness proof. Subscribe for later
        // queries, but never undo lazy harvest skipping just to retain pixels.
        for &(id, off, len) in spans {
            if id != 0 {
                return None;
            }
            self.subscribe(off, len);
        }
        self.gpu_input_epoch(spans)
    }
    fn gpu_input_epoch(&self, spans: &[(u32, u64, usize)]) -> Option<(u64, u64)> {
        if self.failed
            || self.word(3).load(Ordering::Acquire) != 1
            || self.sync_serial != self.harvested_serial
            || spans.is_empty()
        {
            return None;
        }
        for &(id, off, len) in spans {
            let (first, end) = self.extent(off, len)?;
            if id != 0
                || !self.range_identity(off, len)
                || self
                    .alias_pages
                    .iter()
                    .any(|&(lo, hi)| first < hi && lo < end)
                || !self.ledger.input_covered(first, end)
                || bitmap_words(first, end).any(|(w, mask)| {
                    self.word(512 + 2 * WORDS + w).load(Ordering::Acquire) & mask != 0
                })
            {
                return None;
            }
        }
        Some((self.sync_serial, self.host_write_serial))
    }
    fn advance_sync(&mut self) {
        self.sync_serial = self
            .sync_serial
            .checked_add(1)
            .expect("S34 sync exhaustion");
    }
    fn ensure_harvest(&mut self) {
        if self.sync_serial <= self.harvested_serial
            || self.failed
            || self.ledger.subscribed_granules == 0
        {
            return;
        }
        // The global client mutex orders submission/memory-wait admission and
        // collection across contexts and threads. One harvest covers every
        // boundary admitted before it. CPU stores after that point require a
        // new submission or CPU-memory-dependent wait to order a later GPU read.
        // GPU publications and outstanding leases introduce no such ordering.
        if let Err(e) = self.harvest() {
            eprintln!("opgpu: S34 unknown for this session: {e}");
            self.failed = true;
            self.ledger.invalidate();
        } else {
            self.harvested_serial = self.sync_serial;
        }
    }
    fn harvest(&mut self) -> Result<(), String> {
        let start = Instant::now();
        let epoch = self.word(4).load(Ordering::Acquire);
        self.stream.write_all(&[1]).map_err(|e| e.to_string())?;
        let mut ack = [0];
        self.stream
            .read_exact(&mut ack)
            .map_err(|e| e.to_string())?;
        if ack != [1]
            || self.word(3).load(Ordering::Acquire) != 1
            || self.word(4).load(Ordering::Acquire)
                != epoch.checked_add(1).ok_or("tracker epoch exhausted")?
        {
            return Err("S34 topology/transport qualification failed".into());
        }
        let ledger_started = Instant::now();
        self.ledger.certify_new();
        let mut dirty_runs = Vec::new();
        for &w in &self.subscribed_words {
            // Reply fences the immutable result bitmap. Inspect each word once,
            // then update contiguous dirty runs, never every subscribed granule.
            let mut bits = self.word(512 + WORDS + w).load(Ordering::Acquire)
                & self.word(512 + w).load(Ordering::Acquire);
            while bits != 0 {
                let lo = bits.trailing_zeros() as u64;
                let n = (bits >> lo).trailing_ones() as u64;
                let first = w as u64 * 64 + lo;
                let end = first + n;
                if let Some((_, hi)) = dirty_runs.last_mut().filter(|(_, hi)| *hi == first) {
                    *hi = end;
                } else {
                    dirty_runs.push((first, end));
                }
                bits &= !range_mask(lo as u32, (lo + n) as u32);
            }
        }
        for (first, end) in dirty_runs {
            self.ledger.host_write(first, end);
        }
        let ledger_us = ledger_started.elapsed().as_micros() as u64;
        if profile_enabled() {
            PROFILE.with(|p| {
                let mut v = p.get();
                v.result_words += self.subscribed_words.len() as u64;
                v.pause_us += self.word(12).load(Ordering::Acquire);
                v.collect_us += self.word(13).load(Ordering::Acquire);
                v.bitmap_us += self.word(14).load(Ordering::Acquire);
                v.census_us += self.word(15).load(Ordering::Acquire);
                v.manual_dirty_granules += self.word(17).load(Ordering::Acquire);
                v.manual_rearmed_granules += self.word(18).load(Ordering::Acquire);
                v.version_runs = self.ledger.run_count();
                p.set(v);
            });
        }
        let qemu_us = self.word(5).load(Ordering::Acquire);
        let roundtrip_us = start.elapsed().as_micros() as u64;
        SUBMIT_STATS.with(|s| {
            let (n, q, r) = s.get();
            s.set((n + 1, q + qemu_us, r + roundtrip_us));
        });
        if check_mode() || profile_enabled() {
            let line = format!("opgpu: s34_harvest_us={} s34_roundtrip_us={} s34_dirty_granules={} s34_faults={} s34_missed_writes={} s34_racing_differences={} s34_rearmed_granules={} s34_vcpu_barrier={} s34_pending_gpu_granules={} s34_gpu_completion_granules={} s34_ledger_us={} s34_version_runs={} s34_pause_us={} s34_collect_us={} s34_bitmap_us={} s34_census_us={} s34_manual_dirty_granules={} s34_manual_rearmed_granules={}\n",
            qemu_us, roundtrip_us, self.word(6).load(Ordering::Acquire),
            self.word(7).load(Ordering::Acquire), MISSES.load(Ordering::Relaxed), RACES.load(Ordering::Relaxed),
            self.word(8).load(Ordering::Acquire), self.word(9).load(Ordering::Acquire),
            self.ledger.pending_granules, GPU_COMPLETION_GRANULES.swap(0, Ordering::Relaxed), ledger_us, self.ledger.run_count(), self.word(12).load(Ordering::Acquire),
            self.word(13).load(Ordering::Acquire), self.word(14).load(Ordering::Acquire), self.word(15).load(Ordering::Acquire),
            self.word(17).load(Ordering::Acquire), self.word(18).load(Ordering::Acquire));
            // Format once: this profiled submit-ingress line otherwise writes
            // once per field on the vhost execution thread.
            std::io::stderr()
                .write_all(line.as_bytes())
                .expect("write tracker profile");
        }
        Ok(())
    }
}
static CLIENT: OnceLock<Option<Mutex<Client>>> = OnceLock::new();
fn client() -> Option<&'static Mutex<Client>> {
    if !enabled() {
        return None;
    }
    CLIENT
        .get_or_init(|| match Client::open() {
            Ok(c) => Some(Mutex::new(c)),
            Err(e) => {
                eprintln!("opgpu: S34 unknown: {e}");
                None
            }
        })
        .as_ref()
}
pub fn ingress(ram: &crate::mem::GuestRam) {
    PROFILE.with(|p| p.set(Profile::default()));
    SUBMIT_STATS.with(|s| s.set((0, 0, 0)));
    if let Some(c) = client() {
        let _profile = ProfileScope::new(Cost::Ingress);
        let mut c = c.lock().unwrap();
        if c.failed {
            return;
        }
        if let Err(e) = c.ingress(ram) {
            eprintln!("opgpu: S34 unknown for this session: {e}");
            c.failed = true;
            c.ledger.invalidate();
        }
    }
}
/// A completed GPU acquire/control dependency on guest-CPU-written memory.
/// Call after observing the condition, even if its first poll succeeds. The word
/// may be GPU-written: its producer can inherit CPU writes through a submission
/// or another wait. Cache/engine ordering and GPU-to-CPU releases alone do not
/// establish a new CPU-to-GPU dependency.
/// The shared serial also covers queries on a different execution thread.
pub fn cpu_memory_wait() {
    if let Some(c) = client() {
        c.lock().unwrap().advance_sync();
    }
}
/// The byte oracle needs copied inputs only while its source is viable. A
/// revoked/missing source has no candidate proof to check and uses off-mode
/// import capabilities. This API is called outside the ledger mutex.
pub fn check_active() -> bool {
    if !check_mode() || CHECK_FALLBACK.load(Ordering::Acquire) {
        return false;
    }
    let Some(c) = client() else {
        CHECK_FALLBACK.store(true, Ordering::Release);
        return false;
    };
    let mut c = c.lock().unwrap();
    if c.word(3).load(Ordering::Acquire) == 0 && !c.failed {
        eprintln!(
            "opgpu: S34 unknown for this session: source revoked; restoring ordinary imports"
        );
        c.failed = true;
        c.ledger.invalidate();
    }
    if c.failed {
        c.oracle.clear();
        c.oracle_bytes = 0;
        CHECK_FALLBACK.store(true, Ordering::Release);
    }
    !c.failed
}
pub fn generation_checked(ram: &crate::mem::GuestRam, off: u64, len: usize) -> Option<u64> {
    let client = client()?;
    let _profile = ProfileScope::new(Cost::Query);
    let mut c = client.lock().unwrap();
    c.subscribe(off, len); // subscribe before the first lazy harvest
    if !c.ensure_range_harvest(off, len) {
        return None;
    }
    if !c.range_identity(off, len) {
        return None;
    }
    let token = c.generation(off, len)?;
    if !check_mode() {
        return Some(token);
    }
    // Check is deliberately expensive and never authorizes reuse. Retain the
    // exact bytes for each candidate range; a same-token difference is diagnostic.
    // Buffered KVM stores need not set a live bit. Without a new synchronization
    // boundary, a CPU byte difference is racing even when the generation and
    // live bitmap are unchanged. Across a boundary it is a candidate missed write
    // to investigate (the oracle cannot timestamp guest stores).
    const BUDGET: usize = 128 * 1024 * 1024;
    if len > 64 * 1024 * 1024 {
        return None;
    }
    if c.oracle.len() >= 256 || c.oracle_bytes.saturating_add(len) > BUDGET {
        c.oracle.clear();
        c.oracle_bytes = 0;
    }
    let mut bytes = vec![0; len];
    if ram.read(off, &mut bytes).is_err() {
        return None;
    }
    if let Some((old_serial, old_token, old)) = c.oracle.get(&(off, len)) {
        compare(
            "range",
            *old_token == token,
            *old == bytes,
            // Equal generations across a new synchronization boundary would
            // miss an ordered store. Within one interval a CPU byte change is
            // concurrent with GPU execution, including buffered KVM stores.
            *old_serial != c.harvested_serial && c.generation(off, len) == Some(token),
        );
    }
    let serial = c.harvested_serial;
    if let Some((_, _, old)) = c.oracle.insert((off, len), (serial, token, bytes)) {
        c.oracle_bytes -= old.len();
    }
    c.oracle_bytes += len;
    None
}

/// Private ledger query used by host regression models.
#[cfg(test)]
fn generation(off: u64, len: usize) -> Option<u64> {
    let mut c = client()?.lock().unwrap();
    c.ensure_harvest();
    c.generation(off, len)
}
/// Hold the ledger mutex across a host mutation, including release publication.
/// A guest can observe a completion and submit before the writer thread resumes;
/// ingress then waits for this guard, so it cannot overtake version accounting.
pub struct HostWriteGuard {
    client: Option<std::sync::MutexGuard<'static, Client>>,
    extent: Option<(u64, u64)>,
}
pub fn begin_host_write(off: u64, len: usize) -> HostWriteGuard {
    let source = client();
    let _profile = source.map(|_| ProfileScope::new(Cost::Host));
    let mut client = source.map(|c| c.lock().unwrap());
    let extent = client.as_ref().and_then(|c| c.extent(off, len));
    if let (Some(c), Some((first, end))) = (client.as_mut(), extent) {
        c.note_host_write(first, end);
        c.ledger.host_write(first, end);
    }
    HostWriteGuard { client, extent }
}
impl Drop for HostWriteGuard {
    fn drop(&mut self) {
        if let (Some(c), Some((first, end))) = (self.client.as_mut(), self.extent) {
            let _profile = ProfileScope::new(Cost::Host);
            c.note_host_write(first, end);
            c.ledger.host_write(first, end);
        }
    }
}
/// Provenance for ordered native consumers in one CPU synchronization interval.
/// Unlike a RAM generation, own GPU leases do not revoke this proof. An
/// overlapping host mutation or CPU acquire does. Range identity, coverage and
/// live-write checks stay mandatory. Unavailable in off/check mode.
pub fn gpu_input_epoch(spans: &[(u32, u64, usize)]) -> Option<(u64, u64)> {
    if check_mode() {
        return None;
    }
    let source = client()?;
    let _profile = ProfileScope::new(Cost::Metadata);
    let mut c = source.lock().unwrap();
    c.capture_gpu_input_epoch(spans)
}
/// This is exclusively an ordered-producer proof, never a RAM generation.
/// Missing/truncated mutation history and every new CPU acquire revoke reuse.
pub fn gpu_input_unchanged(epoch: (u64, u64), spans: &[(u32, u64, usize)]) -> Option<bool> {
    if check_mode() {
        return None;
    }
    let source = client()?;
    let _profile = ProfileScope::new(Cost::Metadata);
    source.lock().unwrap().gpu_input_unchanged(epoch, spans)
}
pub fn revision() -> Option<u64> {
    if check_mode() {
        return None;
    }
    let source = client()?;
    let _profile = ProfileScope::new(Cost::Metadata);
    let mut c = source.lock().unwrap();
    // Aggregate proofs are impossible while any GPU writer/physical alias is
    // unknown. A later per-range query still harvests its required CPU interval.
    if c.ledger.pending_granules != 0 || !c.alias_pages.is_empty() {
        return None;
    }
    c.ensure_harvest();
    c.revision()
}
pub fn changes_since(rev: u64) -> Option<Vec<(u32, u64, u64)>> {
    if check_mode() {
        return None;
    }
    let source = client()?;
    let _profile = ProfileScope::new(Cost::Metadata);
    let mut c = source.lock().unwrap();
    // Aggregate proofs are impossible while any GPU writer/physical alias is
    // unknown. A later per-range query still harvests its required CPU interval.
    if c.ledger.pending_granules != 0 || !c.alias_pages.is_empty() {
        return None;
    }
    c.ensure_harvest();
    c.changes_since(rev)
}
impl Client {
    fn range_identity(&self, off: u64, len: usize) -> bool {
        let Some(end) = off.checked_add(len as u64) else {
            return false;
        };
        let count = self.word(16).load(Ordering::Acquire) as usize;
        if count > 64 {
            return false;
        }
        let mut at = off;
        while at < end {
            let Some(r) = self.table.iter().find(|r| r.0 <= at && at < r.0 + r.1) else {
                return false;
            };
            let mut next = None;
            for i in 0..count {
                let w = 64 + i * 6;
                let gpa = self.word(w).load(Ordering::Acquire);
                let size = self.word(w + 1).load(Ordering::Acquire);
                if gpa <= at
                    && size.checked_add(gpa).is_some_and(|e| at < e)
                    && self.word(w + 2).load(Ordering::Acquire) == r.2
                    && self.word(w + 3).load(Ordering::Acquire) == r.3
                    && self
                        .word(w + 4)
                        .load(Ordering::Acquire)
                        .checked_add(at - gpa)
                        == r.4.checked_add(at - r.0)
                    && self.word(w + 5).load(Ordering::Acquire) == 1
                {
                    next = Some(end.min(gpa + size).min(r.0 + r.1));
                    break;
                }
            }
            let Some(n) = next else {
                return false;
            };
            at = n;
        }
        off < end
    }
    fn revision(&self) -> Option<u64> {
        (self.ledger.valid
            // Aggregate proofs must not let an unqueried aliased range skip
            // its byte refresh. Per-range generations outside aliases work.
            && self.alias_pages.is_empty()
            && self.ledger.unharvested == 0
            && !self.failed
            && self.word(3).load(Ordering::Acquire) == 1
            && self.ledger.pending_granules == 0
            // A valid bitmap from another VM must never certify the backend's
            // copied mirrors, even when per-range queries reject its identity.
            && self.ledger.subscribed_ranges().all(|(first, end)| {
                self.range_identity(first * self.granule, ((end - first) * self.granule) as usize)
            })
            && !self.live_dirty())
        .then_some(self.ledger.clock)
    }
    fn changes_since(&self, rev: u64) -> Option<Vec<(u32, u64, u64)>> {
        let clock = self.revision()?;
        if rev > clock
            || self
                .ledger
                .changes
                .first()
                .is_some_and(|&(v, _, _)| rev < v.saturating_sub(1))
        {
            return None;
        }
        Some(
            self.ledger.changes[self.ledger.changes.partition_point(|&(v, _, _)| v <= rev)..]
                .iter()
                .map(|&(_, first, end)| (0, first * self.granule, end * self.granule))
                .collect(),
        )
    }
}

thread_local! {
    static PROFILE: std::cell::Cell<Profile> = std::cell::Cell::new(Profile::default());
    static SUBMIT_STATS: std::cell::Cell<(u64, u64, u64)> = const { std::cell::Cell::new((0, 0, 0)) };
}
/// Harvest count, QEMU microseconds, and socket/ledger microseconds for this lane's submit.
pub fn submit_stats() -> (u64, u64, u64) {
    SUBMIT_STATS.with(|s| s.get())
}

/// Physical GPU destination leases, owned until an ordered Vulkan completion.
/// Dropping without completion deliberately leaves the ranges unknown: an error
/// must not certify stores whose device completion has not been established.
pub struct GpuWriteGuard {
    extents: Vec<(u64, u64)>,
}
pub fn begin_gpu_write(spans: &[(u32, u64, usize)]) -> Option<GpuWriteGuard> {
    let source = client()?;
    let _profile = ProfileScope::new(Cost::Lease);
    let mut c = source.lock().unwrap();
    let mut extents = Vec::new();
    for &(id, off, len) in spans {
        let extent = (id == 0).then(|| c.extent(off, len)).flatten();
        let Some((first, end)) = extent else {
            c.failed = true;
            c.ledger.invalidate();
            return None;
        };
        extents.push((first, end));
    }
    extents.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (first, end) in extents {
        if let Some(last) = merged.last_mut().filter(|p| first <= p.1) {
            last.1 = last.1.max(end);
        } else {
            merged.push((first, end));
        }
    }
    for &(first, end) in &merged {
        c.ledger.begin_gpu_write(first, end);
    }
    Some(GpuWriteGuard { extents: merged })
}
impl GpuWriteGuard {
    pub fn complete(self) {
        if let Some(c) = client() {
            let _profile = ProfileScope::new(Cost::Lease);
            let mut c = c.lock().unwrap();
            for (first, end) in self.extents {
                c.ledger.complete_gpu_write(first, end);
                GPU_COMPLETION_GRANULES.fetch_add(end - first, Ordering::Relaxed);
                if profile_enabled() {
                    PROFILE.with(|p| {
                        let mut v = p.get();
                        v.completed_granules += end - first;
                        v.version_runs = c.ledger.run_count();
                        p.set(v);
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom};
    use std::os::fd::IntoRawFd;

    #[test]
    fn shared_bitmap_doorbell_tracks_changes_and_revokes_on_failure() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("s34-{}-{unique}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("track");
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.set_len(SIZE as u64).unwrap();
        for word in [MAGIC, 4096, PAGES as u64, 1] {
            file.write_all(&word.to_ne_bytes()).unwrap();
        }
        file.seek(SeekFrom::Start(88)).unwrap();
        file.write_all(&1u64.to_ne_bytes()).unwrap();
        let (socket, mut server_socket) = UnixStream::pair().unwrap();
        let mut client = Client::from_file(file.try_clone().unwrap(), socket).unwrap();
        let ram_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join("ram"))
            .unwrap();
        ram_file.set_len(8192).unwrap();
        let mut ram = crate::mem::GuestRam::default();
        ram.add(ram_file.into_raw_fd(), 0, 8192, 0, 0).unwrap();
        // Pure ingress and no subscriptions never send a request.
        client.ingress(&ram).unwrap();
        let (_, size, dev, ino, offset) = client.table[0];
        for (i, value) in [0, size, dev, ino, offset, 1].into_iter().enumerate() {
            client.word(64 + i).store(value, Ordering::Release);
        }
        client.word(16).store(1, Ordering::Release);
        client.ensure_harvest();
        assert!(client.sync_serial > client.harvested_serial);
        assert_eq!(submit_stats(), (0, 0, 0));
        assert_eq!(client.generation(0, 16), None);
        let server = std::thread::spawn(move || {
            let s = &mut server_socket;
            let mut request = [0];
            for n in 0..3 {
                s.read_exact(&mut request).unwrap();
                assert_eq!(request, [1]);
                if n == 1 {
                    file.seek(SeekFrom::Start((4096 + WORDS * 8) as u64))
                        .unwrap();
                    file.write_all(&1u64.to_ne_bytes()).unwrap();
                } else if n == 2 {
                    file.seek(SeekFrom::Start(24)).unwrap();
                    file.write_all(&0u64.to_ne_bytes()).unwrap();
                }
                file.seek(SeekFrom::Start(32)).unwrap();
                file.write_all(&(n as u64 + 1).to_ne_bytes()).unwrap();
                s.write_all(&request).unwrap();
            }
        });
        client.ingress(&ram).unwrap();
        client.ledger.begin_gpu_write(0, 1);
        assert!(!client.ensure_range_harvest(0, 16));
        assert_eq!(
            submit_stats().0,
            0,
            "GPU-unknown query cannot benefit from CPU harvest"
        );
        client.ledger.complete_gpu_write(0, 1);
        assert!(client.ensure_range_harvest(0, 16));
        let first = client.generation(0, 16).unwrap();
        client.ensure_harvest(); // a second consumer does not send another request
        assert_eq!(submit_stats().0, 1);
        assert_eq!(client.revision(), Some(first));
        assert_eq!(client.changes_since(first), Some(vec![]));
        client.ledger.begin_gpu_write(0, 1);
        assert_eq!(client.generation(0, 16), None);
        assert_eq!(client.revision(), None);
        assert_eq!(client.changes_since(first), None);
        client.ledger.complete_gpu_write(0, 1);
        assert!(client.generation(0, 16).unwrap() > first);
        assert_eq!(client.generation(4096, 16), None); // a new subscription
        assert_eq!(
            client.revision(),
            None,
            "new subscription revokes aggregate proof"
        );
        assert_eq!(client.changes_since(first), None);
        assert!(
            client.generation(0, 16).is_some(),
            "disjoint harvested range stays usable"
        );
        let before_host_write = client.ledger.clock;
        client.ledger.host_write(1, 2); // CP WRITE_DATA to the new copied page
        assert!(client.ledger.clock > before_host_write);
        assert!(client
            .ledger
            .changes
            .iter()
            .any(|&(v, p, _)| v > before_host_write && p == 1));
        assert_eq!(
            client.generation(4096, 16),
            None,
            "host write cannot harvest CPU stores"
        );
        assert_eq!(client.revision(), None);
        for _ in 0..3 {
            client.ingress(&ram).unwrap();
            assert_eq!(submit_stats().0, 0, "no consumer, no harvest");
            assert!(client.sync_serial > client.harvested_serial);
        }
        client.advance_sync(); // a completed memory wait must also stay pending
        assert!(client.ensure_range_harvest(0, 16));
        assert_eq!(client.harvested_serial, client.sync_serial);
        assert_eq!(
            submit_stats().0,
            1,
            "one harvest covers skipped submits/wait"
        );
        assert!(client.generation(0, 16).unwrap() > first);
        assert!(client.revision().is_some());
        assert!(client
            .changes_since(first)
            .unwrap()
            .contains(&(0, 4096, 8192)));
        // A live first-write bit revokes reuse even before the next harvest.
        client.word(512 + 2 * WORDS).store(1, Ordering::Release);
        assert_eq!(client.generation(0, 16), None);
        assert_eq!(client.revision(), None);
        assert_eq!(client.changes_since(first), None);
        client.ingress(&ram).unwrap();
        client.ensure_harvest();
        assert!(client.failed);
        assert_eq!(client.generation(0, 16), None);
        assert_eq!(client.generation(u64::MAX, 16), None);
        server.join().unwrap();
        drop(client);
        drop(ram);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn legacy_replies_invalidate_only_their_physical_cache_granule() {
        const NAME: &str =
            "write_tracking::tests::legacy_replies_invalidate_only_their_physical_cache_granule";
        if std::env::var_os("S34_REPLY_CHILD").is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--nocapture"])
                .env("S34_REPLY_CHILD", "1")
                .env("OPGPU_WRITE_TRACKING", "on")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let path = std::env::temp_dir().join(format!("s34-replies-{}", std::process::id()));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.set_len(SIZE as u64).unwrap();
        for word in [MAGIC, 4096, PAGES as u64, 1] {
            file.write_all(&word.to_ne_bytes()).unwrap();
        }
        file.seek(SeekFrom::Start(88)).unwrap();
        file.write_all(&1u64.to_ne_bytes()).unwrap();
        let (socket, _server) = UnixStream::pair().unwrap();
        let mut c = Client::from_file(file, socket).unwrap();
        c.generation(0, 16);
        c.generation(0x3000, 32);
        c.ledger.harvest(|_| false);
        assert!(CLIENT.set(Some(Mutex::new(c))).is_ok());
        let mut bytes = vec![0u8; 0x4000];
        let mut ram = crate::mem::GuestRam::default();
        ram.add_raw(0, 0, bytes.as_mut_ptr(), bytes.len() as u64);
        let dedup = Mutex::new(crate::proto::Dedup::default());
        // Request and reply are on distinct physical granules; no used-ring
        // write can accidentally account for a raw reply store.
        let unrelated = generation(0, 16).unwrap();
        for (seq, version, ty) in [
            (1, 1, crate::ping::PING),
            (2, 99, crate::ping::PING),
            (3, 1, 0x77),
        ] {
            let mut request = crate::proto::Header {
                version,
                ty,
                length: 16,
                seq,
            }
            .encode()
            .to_vec();
            request.extend_from_slice(&[0x5a; 16]);
            bytes[0x1000..0x1020].copy_from_slice(&request);
            let before = generation(0x3000, 32).unwrap();
            let bufs = [
                crate::virtq::Buf {
                    gpa: 0x1000,
                    len: 32,
                    write: false,
                },
                crate::virtq::Buf {
                    gpa: 0x3000,
                    len: 32,
                    write: true,
                },
            ];
            assert_eq!(crate::ping::handle(&ram, None, &dedup, &bufs), 32);
            assert!(generation(0x3000, 32).unwrap() > before);
            assert_eq!(generation(0, 16), Some(unrelated));
            let h = crate::proto::Header::parse(&bytes[0x3000..0x3020]).unwrap();
            assert_eq!(
                h.ty,
                if seq == 1 {
                    crate::ping::PING + 1
                } else {
                    crate::proto::ERROR
                }
            );
        }
        std::fs::remove_file(path).unwrap();
    }
}

/// Connection/table lifecycle events occur with queue workers stopped. A private
/// tracker session cannot be reused after a transport reconnect, even if the new
/// RAM table happens to have the same GPA numbers or file identity.
pub fn disconnect() {
    if let Some(Some(c)) = CLIENT.get() {
        let mut c = c.lock().unwrap();
        c.failed = true;
        c.ledger.invalidate();
        c.oracle.clear();
        c.oracle_bytes = 0;
    }
}
pub fn memory_changed() {
    disconnect();
}

/// Install an authored socket-pair source for cross-crate host tests. This API
/// is absent from ordinary builds and still validates the complete bitmap ABI.
#[cfg(feature = "tracker-test-source")]
pub fn attach_test_source(file: std::fs::File, stream: UnixStream) -> Result<(), String> {
    let client = Client::from_file(file, stream)?;
    CLIENT
        .set(Some(Mutex::new(client)))
        .map_err(|_| "tracker already initialized".into())
}

#[cfg(test)]
mod qualification_tests {
    use super::*;
    use std::{
        io::{Seek, SeekFrom},
        os::fd::IntoRawFd,
    };

    #[test]
    fn load_epoch_capture_skips_harvest_and_stale_proofs_never_restore() {
        let dir = std::env::temp_dir().join(format!("wt-load-epoch-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut bitmap = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join("bitmap"))
            .unwrap();
        bitmap.set_len(SIZE as u64).unwrap();
        for word in [MAGIC, 4096, PAGES as u64, 1] {
            bitmap.write_all(&word.to_ne_bytes()).unwrap();
        }
        bitmap.seek(SeekFrom::Start(88)).unwrap();
        bitmap.write_all(&1u64.to_ne_bytes()).unwrap();
        let (socket, mut peer) = UnixStream::pair().unwrap();
        let mut c = Client::from_file(bitmap, socket).unwrap();
        // Bound failure time if LOAD accidentally sends a harvest again.
        c.stream
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        peer.set_nonblocking(true).unwrap();
        c.table = vec![(0, 16384, 5, 6, 0)];
        for (i, value) in [0, 16384, 5, 6, 0, 1].into_iter().enumerate() {
            c.word(64 + i).store(value, Ordering::Release);
        }
        c.word(16).store(1, Ordering::Release);
        let spans = [(0, 0, 4096)];
        c.advance_sync();
        for _ in 0..3 {
            assert_eq!(c.capture_gpu_input_epoch(&spans), None);
            let mut request = [0];
            assert_eq!(
                peer.read(&mut request).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            assert!(!c.failed);
            assert_ne!(c.harvested_serial, c.sync_serial);
        }
        // A genuine consumer's completed harvest makes the optional proof usable.
        c.ledger.harvest(|_| false);
        c.harvested_serial = c.sync_serial;
        let epoch = c.capture_gpu_input_epoch(&spans).unwrap();
        c.ledger.begin_gpu_write(0, 1);
        assert_eq!(c.gpu_input_unchanged(epoch, &spans), Some(true));
        c.note_host_write(0, 1); // Equal-value guest/host writes still revoke reuse.
        assert_eq!(c.gpu_input_unchanged(epoch, &spans), Some(false));
        let epoch = c.capture_gpu_input_epoch(&spans).unwrap();
        c.word(512 + 2 * WORDS).store(1, Ordering::Release);
        assert_eq!(c.gpu_input_unchanged(epoch, &spans), None, "live CPU write");
        c.word(512 + 2 * WORDS).store(0, Ordering::Release);
        c.advance_sync();
        assert_eq!(c.capture_gpu_input_epoch(&spans), None);
        assert_eq!(
            c.gpu_input_unchanged(epoch, &spans),
            None,
            "no restore across unharvested ingress"
        );
        assert_eq!(
            peer.read(&mut [0]).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        drop(c);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn native_input_provenance_survives_own_leases_but_never_certifies_pending_ram() {
        let dir = std::env::temp_dir().join(format!("wt-native-input-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut bitmap = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join("bitmap"))
            .unwrap();
        bitmap.set_len(SIZE as u64).unwrap();
        for word in [MAGIC, 4096, PAGES as u64, 1] {
            bitmap.write_all(&word.to_ne_bytes()).unwrap();
        }
        bitmap.seek(SeekFrom::Start(88)).unwrap();
        bitmap.write_all(&1u64.to_ne_bytes()).unwrap();
        let (socket, _peer) = UnixStream::pair().unwrap();
        let mut c = Client::from_file(bitmap, socket).unwrap();
        c.table = vec![(0, 16384, 5, 6, 0)];
        for (i, value) in [0, 16384, 5, 6, 0, 1].into_iter().enumerate() {
            c.word(64 + i).store(value, Ordering::Release);
        }
        c.word(16).store(1, Ordering::Release);
        c.subscribe(0, 8192);
        let spans = [(0, 0, 8192)];
        assert_eq!(c.gpu_input_epoch(&spans), None, "unharvested input");
        c.ledger.harvest(|_| false);
        let epoch = c.gpu_input_epoch(&spans).unwrap();
        c.ledger.begin_gpu_write(0, 2);
        assert_eq!(c.generation(0, 8192), None);
        assert_eq!(c.revision(), None);
        assert_eq!(c.gpu_input_epoch(&spans), Some(epoch));
        // Multiple seals/acquire_mem/attachment_switch publications are GPU
        // ordering, not a new CPU dependency. Their leases may overlap.
        c.ledger.begin_gpu_write(0, 2);
        c.ledger.complete_gpu_write(0, 2);
        assert_eq!(c.gpu_input_epoch(&spans), Some(epoch));
        c.ledger.complete_gpu_write(0, 2);
        assert_eq!(c.gpu_input_epoch(&spans), Some(epoch));
        c.note_host_write(3, 4); // disjoint virtqueue/CP bookkeeping
        assert_ne!(c.gpu_input_epoch(&spans), Some(epoch));
        assert_eq!(c.gpu_input_unchanged(epoch, &spans), Some(true));
        c.note_host_write(0, 1); // equal-byte CP/host write revokes the proof
        assert_eq!(c.gpu_input_unchanged(epoch, &spans), Some(false));
        let epoch = c.gpu_input_epoch(&spans).unwrap();
        c.advance_sync(); // CPU memory WAIT / next submit
        assert_eq!(c.gpu_input_epoch(&spans), None);
        c.harvested_serial = c.sync_serial;
        assert_ne!(c.gpu_input_epoch(&spans), Some(epoch));
        let epoch = c.gpu_input_epoch(&spans).unwrap();
        for (word, wrong) in [(66, 99), (67, 99), (68, 4096), (69, 0), (16, 0), (3, 0)] {
            let old = c.word(word).swap(wrong, Ordering::AcqRel);
            assert_eq!(
                c.gpu_input_epoch(&spans),
                None,
                "identity/revocation word={word}"
            );
            c.word(word).store(old, Ordering::Release);
            assert_eq!(c.gpu_input_epoch(&spans), Some(epoch));
        }
        c.alias_pages.push((0, 1));
        assert_eq!(c.gpu_input_epoch(&spans), None);
        c.alias_pages.clear();
        c.word(512 + 2 * WORDS).store(1, Ordering::Release);
        assert_eq!(c.gpu_input_epoch(&spans), None, "live CPU write");
        c.word(512 + 2 * WORDS).store(0, Ordering::Release);
        assert_eq!(c.gpu_input_epoch(&[(0, 8192, 4)]), None, "unknown range");
        for _ in 0..65537 {
            c.note_host_write(3, 4);
        }
        assert!(c.host_changes.len() <= 65536);
        assert_eq!(
            c.gpu_input_unchanged(epoch, &spans),
            None,
            "truncated history"
        );
        let current = c.gpu_input_epoch(&spans).unwrap();
        assert_eq!(c.gpu_input_unchanged(current, &spans), Some(true));
        c.failed = true;
        assert_eq!(c.gpu_input_epoch(&spans), None);
        drop(c);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn identity_alias_and_replayed_reply_cannot_authorize_a_generation() {
        let dir = std::env::temp_dir().join(format!("wt-qualification-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut bitmap = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join("bitmap"))
            .unwrap();
        bitmap.set_len(SIZE as u64).unwrap();
        for word in [MAGIC, 4096, PAGES as u64, 1] {
            bitmap.write_all(&word.to_ne_bytes()).unwrap();
        }
        bitmap.seek(SeekFrom::Start(88)).unwrap();
        bitmap.write_all(&1u64.to_ne_bytes()).unwrap();
        let (socket, mut peer) = UnixStream::pair().unwrap();
        let mut c = Client::from_file(bitmap, socket).unwrap();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join("ram"))
            .unwrap();
        file.set_len(8192).unwrap();
        let mut ram = crate::mem::GuestRam::default();
        ram.add(file.try_clone().unwrap().into_raw_fd(), 0, 4096, 0, 0)
            .unwrap();
        c.ingress(&ram).unwrap();
        let (_, _, dev, ino, _) = c.table[0];
        for (i, value) in [0, 4096, dev, ino, 0, 1].into_iter().enumerate() {
            c.word(64 + i).store(value, Ordering::Release);
        }
        c.word(16).store(1, Ordering::Release);
        assert!(c.range_identity(0, 4096));
        assert!(!c.range_identity(0, 4097));
        c.subscribe(0, 4);
        c.ledger.harvest(|_| false);
        let revision = c.revision().unwrap();
        assert_eq!(c.changes_since(revision), Some(vec![]));
        // All other tracker qualification remains valid. Each identity field
        // alone must revoke BOTH aggregate shortcuts, including empty history.
        for (word, wrong) in [(66, dev ^ 1), (67, ino ^ 1), (68, 4096), (69, 0), (16, 0)] {
            let old = c.word(word).swap(wrong, Ordering::AcqRel);
            assert!(!c.range_identity(0, 4), "word={word}");
            assert_eq!(c.revision(), None, "word={word}");
            assert_eq!(c.changes_since(revision), None, "word={word}");
            c.word(word).store(old, Ordering::Release);
            assert_eq!(c.revision(), Some(revision));
        }
        // A matching first range must not hide an unqualified later range.
        c.subscribe(8192, 4);
        c.ledger.harvest(|_| false);
        assert!(c.range_identity(0, 4));
        assert_eq!(c.revision(), None);
        assert_eq!(c.changes_since(revision), None);
        c.word(68).store(4096, Ordering::Release);
        assert!(
            !c.range_identity(0, 4),
            "same GPA with different file bytes is unknown"
        );
        c.word(68).store(0, Ordering::Release);
        ram.add(file.try_clone().unwrap().into_raw_fd(), 4096, 4096, 4096, 0)
            .unwrap();
        ram.add(
            file.try_clone().unwrap().into_raw_fd(),
            8192,
            4096,
            8192,
            4096,
        )
        .unwrap();
        c.ingress(&ram).unwrap();
        assert_eq!(c.generation(0, 4), None);
        assert_eq!(c.generation(4096, 4), None);
        assert_eq!(c.generation(8192, 4), None); // new safe subscription
        c.ledger.harvest(|_| false); // even a lying source cannot bless aliases
        assert!(
            c.generation(8192, 4).is_some(),
            "disjoint RAM stays trackable"
        );
        assert_eq!(c.generation(0, 4), None);
        assert_eq!(c.generation(4096, 4), None);
        assert_eq!(c.revision(), None, "no aggregate proof skips aliased bytes");
        // A byte ACK without a new epoch cannot bless unharvested subscriptions.
        c.generation(8192, 4);
        let server = std::thread::spawn(move || {
            let mut request = [0];
            peer.read_exact(&mut request).unwrap();
            peer.write_all(&request).unwrap();
        });
        c.ensure_harvest();
        assert!(c.failed);
        assert_eq!(c.generation(0, 4), None);
        server.join().unwrap();
        drop(c);
        drop(ram);
        drop(file);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
#[test]
#[ignore = "CPU-only socket/bitmap frame benchmark; --release --ignored --nocapture; no KVM timing"]
fn tracker_socket_frame_benchmark() {
    use std::{hint::black_box, os::fd::IntoRawFd};
    let path = std::env::temp_dir().join(format!("tracker-bench-{}", std::process::id()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    file.set_len(SIZE as u64).unwrap();
    let (socket, mut peer) = UnixStream::pair().unwrap();
    // Initialize ABI via the file, before creating the validated client mapping.
    use std::os::unix::fs::FileExt;
    for (i, v) in [(0, MAGIC), (1, 4096), (2, PAGES as u64), (3, 1), (11, 1)] {
        file.write_all_at(&v.to_ne_bytes(), i * 8).unwrap();
    }
    let mut c = Client::from_file(file, socket).unwrap();
    let ram_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    ram_file.set_len(128 * 1024 * 1024).unwrap();
    let mut ram = crate::mem::GuestRam::default();
    ram.add(ram_file.into_raw_fd(), 0, 128 * 1024 * 1024, 0, 0)
        .unwrap();
    c.ingress(&ram).unwrap();
    let (_, size, dev, ino, off) = c.table[0];
    for (i, value) in [0, size, dev, ino, off, 1].into_iter().enumerate() {
        c.word(64 + i).store(value, Ordering::Release);
    }
    c.word(16).store(1, Ordering::Release);
    let address = c.map as usize;
    // Authored source only ACKs a clean result: includes real socket scheduling,
    // backend bitmap processing and queries, excludes QEMU's KVM/CPU work.
    let source = std::thread::spawn(move || {
        let epoch = unsafe { &*((address as *const u64).add(4).cast::<AtomicU64>()) };
        let mut byte = [0];
        while peer.read_exact(&mut byte).is_ok() && byte == [1] {
            epoch.fetch_add(1, Ordering::Release);
            peer.write_all(&[1]).unwrap();
        }
    });
    c.subscribe(0, 128 * 1024 * 1024);
    c.ensure_harvest();
    let frames = 1000;
    let start = Instant::now();
    let mut roundtrip_us = 0;
    for frame in 0..frames {
        c.ingress(&ram).unwrap();
        // 22-draw trace demand: 58 queries, GPU-only cache barriers and
        // eager publications with ownership retained throughout preparation.
        // The trace's one memory wait is before the first draw/query, so it
        // coalesces with submission. An empty second submit has no consumers.
        // An abandoned destination survives all frames without amplifying cost.
        c.advance_sync(); // completed WAIT_REG_MEM, before first input query
        if frame == 0 {
            c.ledger.begin_gpu_write(32766, 32767);
        }
        c.ledger.begin_gpu_write(32767, 32768);
        for draw in 0..22 {
            let first = (draw * 193) % (32768 - 1024);
            for _ in 0..if draw < 14 { 3 } else { 2 } {
                c.subscribe(first * 4096, 4 * 1024 * 1024);
                assert!(c.ensure_range_harvest(first * 4096, 4 * 1024 * 1024));
                assert!(c.range_identity(first * 4096, 4 * 1024 * 1024));
                black_box(c.generation(first * 4096, 4 * 1024 * 1024));
            }
        }
        c.ledger.complete_gpu_write(32767, 32768);
        let (n, _, r) = submit_stats();
        assert_eq!(
            n, 1,
            "one harvest for 58 queries, including eager/abandoned leases"
        );
        roundtrip_us += r;
    }
    let us = start.elapsed().as_secs_f64() * 1e6 / frames as f64;
    // Optional packet-order schedule extracted from external capture metadata.
    // The test stores no captured command bytes and executes no Vulkan work.
    if let Ok(path) = std::env::var("OPGPU_TRACKER_TRACE_SCHEDULE") {
        let schedule = std::fs::read_to_string(path).unwrap();
        let (mut submits, mut draws, mut waits, mut harvests) = (0, 0, 0, 0);
        let mut submit_draws = 0;
        for line in schedule.lines() {
            match line {
                "submit" => {
                    c.ingress(&ram).unwrap();
                    submits += 1;
                    submit_draws = 0;
                }
                "wait" => {
                    c.advance_sync();
                    waits += 1;
                }
                "draw" => {
                    c.ensure_range_harvest(0, 4096);
                    black_box(c.generation(0, 4096));
                    draws += 1;
                    submit_draws += 1;
                }
                "end" => {
                    let n = submit_stats().0;
                    assert_eq!(n, u64::from(submit_draws != 0));
                    harvests += n;
                }
                "barrier" | "publication" => {}
                _ => panic!("invalid trace schedule record: {line}"),
            }
        }
        eprintln!("tracker_trace_schedule submits={submits} draws={draws} memory_waits={waits} harvests={harvests}");
    }
    c.stream.write_all(&[0]).unwrap();
    source.join().unwrap(); // mapping stays alive until source stops
    eprintln!("tracker_socket_frame_benchmark frames={frames} draws_per_frame=22 queries_per_frame=58 harvests_per_frame=1 us_per_frame={us:.2} socket_ledger_us_per_frame={:.2} version_runs={}",
        roundtrip_us as f64 / frames as f64, c.ledger.run_count());
}

#[cfg(test)]
#[test]
fn bitmap_edge_masks_match_granule_oracle() {
    for first in 0..130 {
        for end in first + 1..first + 131 {
            let words: Vec<_> = bitmap_words(first, end).collect();
            for p in 0..320 {
                let found = words
                    .iter()
                    .any(|&(w, mask)| w == p / 64 && mask & (1 << (p % 64)) != 0);
                assert_eq!(found, first <= p as u64 && (p as u64) < end);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn harvested_bitmap_changes_only_the_subscribed_dirty_runs() {
    use std::os::unix::fs::FileExt;
    let path = std::env::temp_dir().join(format!("tracker-dirty-runs-{}", std::process::id()));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    file.set_len(SIZE as u64).unwrap();
    for (i, v) in [(0, MAGIC), (1, 4096), (2, PAGES as u64), (3, 1), (11, 1)] {
        file.write_all_at(&v.to_ne_bytes(), i * 8).unwrap();
    }
    let (socket, mut peer) = UnixStream::pair().unwrap();
    let mut c = Client::from_file(file, socket).unwrap();
    c.subscribe(0, 130 * 4096);
    let address = c.map as usize;
    let source = std::thread::spawn(move || {
        let map = address as *mut AtomicU64;
        let mut byte = [0];
        for epoch in 1..=3 {
            peer.read_exact(&mut byte).unwrap();
            for (w, bits) in if epoch == 2 {
                [1u64 << 63, 1, 2 | (1 << 63)]
            } else {
                [0; 3]
            }
            .into_iter()
            .enumerate()
            {
                // The high bit of the last word is outside the subscription.
                unsafe { &*map.add(512 + WORDS + w) }.store(bits, Ordering::Release);
            }
            unsafe { &*map.add(4) }.store(epoch, Ordering::Release);
            peer.write_all(&byte).unwrap();
        }
    });
    c.harvest().unwrap();
    let old = c.generation(0, 130 * 4096).unwrap();
    c.ledger.begin_gpu_write(64, 65);
    c.harvest().unwrap();
    assert_eq!(c.generation(0, 63 * 4096), Some(old));
    assert!(c.generation(63 * 4096, 4096).unwrap() > old);
    assert_eq!(c.generation(64 * 4096, 4096), None);
    assert_eq!(c.generation(65 * 4096, 64 * 4096), Some(old));
    assert!(c.generation(129 * 4096, 4096).unwrap() > old);
    assert_eq!(c.ledger.subscribed_granules, 130);
    c.ledger.complete_gpu_write(64, 65);
    let current = c.generation(0, 130 * 4096).unwrap();
    c.harvest().unwrap();
    assert_eq!(c.generation(0, 130 * 4096), Some(current));
    source.join().unwrap();
}
