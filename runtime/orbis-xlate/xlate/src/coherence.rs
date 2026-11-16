// SPDX-License-Identifier: BSD-2-Clause
//! Returning Orbis VM calls: derive ranges from the personality, not host flags.
use crate::run::Forwarder;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use x86jit_core::Vm;

pub(crate) static COUNTERS: Counters = Counters::new();

/// One primary reason per full mapping fallback, in XI_REPORT_MEM ID order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum FullReason {
    DynlibLoad,
    DynlibUnload,
    DynlibRelocate,
    Batch,
    Truncate,
    Ftruncate,
    OpenTrunc,
    DmemRelease,
    SharedMapping,
    UnknownMapping,
    FixedShared,
    FixedUnknown,
    BadArgsOrPartial,
    StackLimit,
}
/// Avoided full calls, in appended XI_REPORT_MEM order (one per completion).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Avoided {
    DynlibLoad,
    DynlibUnload,
    Truncate,
    Ftruncate,
    OpenTrunc,
    SharedMapping,
    UnknownMapping,
    FixedShared,
    FixedUnknown,
}
const AVOIDED: usize = Avoided::FixedUnknown as usize + 1;

const REASONS: usize = FullReason::StackLimit as usize + 1;

/// Sub-reasons supplement the primary full counters; one per rejected completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Fallback {
    ReleaseFailed,
    ReleaseConcurrent,
    ReleaseHistoryIncomplete,
    ReleaseMissingRange,
    ReleaseBlockingInterval,
    DynlibErrorWithoutRecord,
    DynlibRestart,
    DynlibOverflow,
    DynlibMismatch,
    DynlibMissingRecord,
    DynlibConcurrent,
    DynlibBacking,
}
const FALLBACKS: usize = Fallback::DynlibBacking as usize + 1;

fn fallback(reason: FullReason, detail: Fallback) -> Invalidation {
    COUNTERS.fallback(detail);
    Invalidation::Full(reason)
}

pub(crate) struct Counters {
    full: AtomicU64,
    range: AtomicU64,
    bytes: AtomicU64,
    reasons: [AtomicU64; REASONS],
    dynlib_used: AtomicU64,
    fallbacks: [AtomicU64; FALLBACKS],
    avoided: [AtomicU64; AVOIDED],
}

impl Counters {
    const fn new() -> Self {
        Self {
            full: AtomicU64::new(0),
            range: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            reasons: [const { AtomicU64::new(0) }; REASONS],
            dynlib_used: AtomicU64::new(0),
            fallbacks: [const { AtomicU64::new(0) }; FALLBACKS],
            avoided: [const { AtomicU64::new(0) }; AVOIDED],
        }
    }
    pub(crate) fn record(&self, start: u64, end: u64) {
        if start == 0 && end == u64::MAX {
            self.full.fetch_add(1, Ordering::Relaxed);
        } else {
            self.range.fetch_add(1, Ordering::Relaxed);
            self.bytes.fetch_add(end - start, Ordering::Relaxed);
        }
    }
    fn reason(&self, reason: FullReason) {
        self.reasons[reason as usize].fetch_add(1, Ordering::Relaxed);
    }
    pub(crate) fn reason_snapshot(&self) -> [u64; REASONS] {
        std::array::from_fn(|i| self.reasons[i].load(Ordering::Relaxed))
    }
    pub(crate) fn snapshot(&self) -> [u64; 3] {
        [&self.full, &self.range, &self.bytes].map(|counter| counter.load(Ordering::Relaxed))
    }
    pub(crate) fn dynlib_snapshot(&self) -> u64 {
        self.dynlib_used.load(Ordering::Relaxed)
    }
    fn fallback(&self, reason: Fallback) {
        self.fallbacks[reason as usize].fetch_add(1, Ordering::Relaxed);
    }
    pub(crate) fn fallback_snapshot(&self) -> [u64; FALLBACKS] {
        std::array::from_fn(|i| self.fallbacks[i].load(Ordering::Relaxed))
    }
    fn avoid(&self, reason: Avoided) {
        self.avoided[reason as usize].fetch_add(1, Ordering::Relaxed);
    }
    pub(crate) fn avoided_snapshot(&self) -> [u64; AVOIDED] {
        std::array::from_fn(|i| self.avoided[i].load(Ordering::Relaxed))
    }
    pub(crate) fn reset(&self) {
        self.dynlib_used.store(0, Ordering::Relaxed);
        for counter in [&self.full, &self.range, &self.bytes]
            .into_iter()
            .chain(&self.reasons)
            .chain(&self.fallbacks)
            .chain(&self.avoided)
        {
            counter.store(0, Ordering::Relaxed);
        }
    }
}

const GUEST_PAGE: u64 = 0x4000;

/// Whole pages touched by a range, rejecting empty, wrapped or non-user ranges.
fn pages(addr: u64, len: u64, page: u64) -> Option<(u64, u64)> {
    if len == 0 {
        return None;
    }
    let end = addr.checked_add(len)?.checked_add(page - 1)? & !(page - 1);
    (end <= 1 << 47).then_some((addr & !(page - 1), end))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backing {
    Private,
    /// Shared anonymous storage, independent of every dmem pool object.
    SharedShm,
    /// Proven non-dmem (guard, private fd, or blockpool), still possibly aliased.
    SharedNonDmem,
    /// Shared backing for which no dmem exclusion or offset is proved.
    SharedUnknown,
    Unknown,
    /// Token corresponding to the first byte of this VA interval.
    Dmem(u64),
    /// A raw shared fd map, or a possibly surviving ordinary release alias.
    /// Keep its offset as a possible alias; changes through it still flush.
    SharedFd(u64),
}
impl Backing {
    fn shifted(self, bytes: u64) -> Self {
        match self {
            Self::Dmem(offset) => Self::Dmem(offset + bytes),
            Self::SharedFd(offset) => Self::SharedFd(offset + bytes),
            other => other,
        }
    }
    fn offset(self) -> Option<u64> {
        match self {
            Self::Dmem(offset) | Self::SharedFd(offset) => Some(offset),
            _ => None,
        }
    }
}

/// Process-owned interval map: each dmem record maps a token interval to a VA
/// interval. Alias overlap queries use those same records, avoiding a second
/// independently mutable index. Split records retain their backing offset.
pub(crate) struct Mappings {
    ranges: BTreeMap<u64, (u64, Backing)>,
    startup_private: bool,
    // Monotone for the image lifetime, independent of cache invalidation.
    shared_exec_ever: bool,
    // Offset-free possible-dmem writers can alias known executable dmem even
    // when shared_exec_ever is clear. Offset-bearing writers expand aliases.
    dmem_exec_ever: bool,
    dmem_complete: bool,
    active: usize,
    serial: u64,
}

impl Default for Mappings {
    fn default() -> Self {
        Self {
            ranges: BTreeMap::new(),
            startup_private: false,
            shared_exec_ever: true,
            dmem_exec_ever: true,
            dmem_complete: false,
            active: 0,
            serial: 0,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Invalidation {
    None,
    Full(FullReason),
    Range(u64, u64, bool),
    Ranges(Vec<(u64, u64, bool)>),
}

pub(crate) fn release_ioctl(code: u64, args: [u64; 6]) -> bool {
    // sce_dmem.h; ioctl request is an unsigned 32-bit argument.
    code == 54 && matches!(args[1] as u32, 0x80108002 | 0x80108015)
}

/// Owned ioctl input. Forward this copy, rather than the mutable guest pointer:
/// pre/post equality alone cannot exclude ABA during the kernel's copyin.
pub struct ReleaseSnapshot {
    words: [u64; 2],
}

impl ReleaseSnapshot {
    pub(crate) fn read(vm: &Vm, pointer: u64) -> Option<Self> {
        let mut bytes = [0; 16];
        vm.read_bytes(pointer, &mut bytes).ok()?;
        Some(Self {
            words: [
                u64::from_le_bytes(bytes[..8].try_into().unwrap()),
                u64::from_le_bytes(bytes[8..].try_into().unwrap()),
            ],
        })
    }

    pub(crate) fn forward_args(&self, mut args: [u64; 6]) -> [u64; 6] {
        // Both supported hosts are little endian. Orbis ioctl uses ordinary
        // copyin on this user pointer; XI does not require it to be a guest VA.
        args[2] = self.words.as_ptr() as u64;
        args
    }

    fn unchanged(&self, vm: &Vm, pointer: u64) -> bool {
        Self::read(vm, pointer).is_some_and(|after| after.words == self.words)
    }

    fn range(&self) -> Option<(u64, u64)> {
        let [start, len] = self.words;
        let end = start.checked_add(len)?;
        (len != 0 && (start | len) & (GUEST_PAGE - 1) == 0 && end <= i64::MAX as u64)
            .then_some((start, end))
    }
}

fn truncates(code: u64, args: [u64; 6]) -> bool {
    // Orbis O_TRUNC is 0x400 (orbis_freebsd_class_layout.h), not a host flag.
    match code {
        479 | 480 => true,
        5 | 482 => args[1] as u32 & 0x400 != 0,
        499 => args[2] as u32 & 0x400 != 0,
        _ => false,
    }
}

fn stack_limit(code: u64, args: [u64; 6]) -> bool {
    // Orbis 195 uses sys_setrlimit and FreeBSD sys/sys/resource.h: RLIMIT_STACK=3.
    // The resource argument is an int; match the kernel's low 32 bits.
    code == 195 && args[0] as u32 == 3
}

pub(crate) fn changes(code: u64, args: [u64; 6]) -> bool {
    matches!(
        code,
        73 | 74 | 75 | 379 | 477 | 548 | 594 | 595 | 599 | 628 | 654 | 655
    ) || release_ioctl(code, args)
        || truncates(code, args)
        || stack_limit(code, args)
}

impl Mappings {
    /// Only at initial exec, before any guest dispatch. sce_dynlib_load reserves
    /// NULL-object anonymous spans and copies image bytes into them; imgact_sce
    /// inserts a NULL-object stack. Neither can be mapped again via an fd.
    /// ARM's sysvec disables the shared page; XI's signal page is anonymous too.
    /// Lost history must instead use Default (unknown).
    pub(crate) fn startup() -> Self {
        Self {
            startup_private: true,
            shared_exec_ever: false,
            dmem_exec_ever: false,
            dmem_complete: true,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn unknown_fetch_fixture() -> Self {
        let mut maps = Self::startup();
        maps.replace(0x1000, 0x2000, Backing::Unknown);
        maps
    }

    /// Native amd64 retains an executable shared signal/time page at exec.
    /// ARM64 replaces it with XI's private anonymous x86 signal page.
    pub(crate) fn startup_shared_code(&mut self) {
        self.shared_exec_ever = true;
    }

    pub(crate) fn shared_exec_ever(&self) -> bool {
        self.shared_exec_ever
    }

    pub(crate) fn copying_child(&mut self) {
        // Copied private mappings remain private (COW); shared/dmem coordinates
        // remain conservative. Do not lose the parent's executable history.
        if self.active != 0 {
            self.forget();
        }
        self.active = 0;
        self.serial = 0;
    }

    /// Called with the provenance lock held across the native fetch query.
    /// An active mutation may have changed backing before its completion was
    /// imported, so an approval during that window must fail closed.
    pub(crate) fn fetch_approved(&mut self, page: u64) {
        if self.active != 0 {
            self.shared_exec_ever = true;
        }
        self.observe_execution(page, page.saturating_add(4096));
    }

    fn observe_execution(&mut self, start: u64, end: u64) {
        let mut cursor = start;
        let first = self
            .ranges
            .range(..=start)
            .next_back()
            .map_or(start, |(&lo, _)| lo);
        for (&lo, &(hi, backing)) in self.ranges.range(first..end) {
            if hi <= start {
                continue;
            }
            if lo > cursor && !self.startup_private {
                self.shared_exec_ever = true;
            }
            match backing {
                Backing::Private => {}
                Backing::Dmem(_) => self.dmem_exec_ever = true,
                _ => self.shared_exec_ever = true,
            }
            cursor = hi.min(end);
        }
        if cursor < end && !self.startup_private {
            self.shared_exec_ever = true;
        }
    }

    fn forget(&mut self) {
        // Provenance loss can hide old executable aliases. A full cache clear
        // cannot reset the process-lifetime proof.
        self.shared_exec_ever = true;
        self.dmem_exec_ever = true;
        self.ranges.clear();
        self.startup_private = false;
        self.dmem_complete = false;
    }

    fn remove(&mut self, start: u64, end: u64) {
        for boundary in [start, end] {
            if let Some((&lo, &(hi, backing))) = self.ranges.range(..boundary).next_back() {
                if hi > boundary {
                    self.ranges.insert(lo, (boundary, backing));
                    self.ranges
                        .insert(boundary, (hi, backing.shifted(boundary - lo)));
                }
            }
        }
        while let Some((&lo, _)) = self.ranges.range(start..end).next() {
            self.ranges.remove(&lo);
        }
    }

    fn replace(&mut self, start: u64, end: u64, backing: Backing) {
        self.remove(start, end);
        self.ranges.insert(start, (end, backing));
        // Offset-bearing neighbours coalesce only when tokens are contiguous.
        if let Some((&lo, &(hi, prev))) = self.ranges.range(..start).next_back() {
            if hi == start && prev.shifted(start - lo) == backing {
                self.ranges.remove(&start);
                self.ranges.insert(lo, (end, prev));
            }
        }
        let (&lo, &(hi, prev)) = self.ranges.range(..end).next_back().unwrap();
        if let Some(&(next, next_backing)) = self.ranges.get(&hi) {
            if prev.shifted(hi - lo) == next_backing {
                self.ranges.remove(&hi);
                self.ranges.insert(lo, (next, prev));
            }
        }
    }

    #[cfg(test)]
    fn shared(&self, start: u64, end: u64) -> bool {
        !matches!(
            self.affected(start, end, false),
            Invalidation::Range(_, _, _)
        ) || self
            .ranges
            .range(..end)
            .any(|(&lo, &(hi, b))| hi > start && lo < end && b != Backing::Private)
    }

    /// Capture all aliases before a removal/replacement changes the inventory.
    fn affected(&self, start: u64, end: u64, fixed: bool) -> Invalidation {
        self.affected_policy(start, end, fixed, self.shared_exec_ever)
    }

    fn affected_policy(
        &self,
        start: u64,
        end: u64,
        fixed: bool,
        shared_exec: bool,
    ) -> Invalidation {
        let mut cursor = start;
        let mut unknown = false;
        let mut shared = false;
        let mut offset_free_dmem = false;
        let mut tokens = Vec::new();
        let first = self
            .ranges
            .range(..=start)
            .next_back()
            .map_or(start, |(&lo, _)| lo);
        for (&lo, &(hi, backing)) in self.ranges.range(first..end) {
            if hi <= start {
                continue;
            }
            if lo > cursor && !self.startup_private {
                unknown = true;
                offset_free_dmem = true;
            }
            let lo_clip = lo.max(start);
            let hi_clip = hi.min(end);
            match backing {
                Backing::Private => {}
                Backing::Unknown => {
                    unknown = true;
                    offset_free_dmem = true;
                }
                Backing::SharedShm | Backing::SharedNonDmem => shared = true,
                Backing::SharedUnknown => {
                    shared = true;
                    offset_free_dmem = true;
                }
                Backing::SharedFd(offset) => {
                    shared = true;
                    // Even non-executable raw fd storage can be a W alias of
                    // known executable dmem. Preserve token expansion below.
                    if !self.dmem_complete {
                        offset_free_dmem = true;
                    }
                    tokens.push((offset + lo_clip - lo, offset + hi_clip - lo));
                }
                Backing::Dmem(offset) => {
                    if !self.dmem_complete {
                        unknown = true;
                        offset_free_dmem = true;
                    }
                    tokens.push((offset + lo_clip - lo, offset + hi_clip - lo));
                }
            }
            cursor = hi_clip;
        }
        if cursor < end && !self.startup_private {
            unknown = true;
            offset_free_dmem = true;
        }
        // Known dmem execution is exempt from the shared flag, but must never
        // disappear behind an offset-free possible alias or lost alias history.
        let blocked = shared_exec || (self.dmem_exec_ever && offset_free_dmem);
        if unknown && blocked {
            return Invalidation::Full(if fixed {
                FullReason::FixedUnknown
            } else {
                FullReason::UnknownMapping
            });
        }
        if shared && blocked {
            return Invalidation::Full(if fixed {
                FullReason::FixedShared
            } else {
                FullReason::SharedMapping
            });
        }
        if tokens.is_empty() {
            return Invalidation::Range(start, end, false);
        }
        let mut ranges = vec![(start, end, false)];
        for (token, token_end) in tokens {
            for (&va, &(vend, backing)) in &self.ranges {
                let Some(offset) = backing.offset() else {
                    continue;
                };
                let lo = token.max(offset);
                let hi = token_end.min(offset + vend - va);
                if lo < hi {
                    // madvise uses 4 KiB; aliases preserve that exact granule.
                    ranges.push((va + lo - offset, va + hi - offset, false));
                }
            }
        }
        ranges.sort_unstable();
        let mut merged: Vec<(u64, u64, bool)> = Vec::new();
        for (lo, hi, _) in ranges {
            if let Some(last) = merged.last_mut() {
                if lo <= last.1 {
                    last.1 = last.1.max(hi);
                    continue;
                }
            }
            merged.push((lo, hi, false));
        }
        if merged.len() == 1 {
            let (lo, hi, fresh) = merged[0];
            Invalidation::Range(lo, hi, fresh)
        } else {
            Invalidation::Ranges(merged)
        }
    }

    fn mapping_affected(&self, start: u64, end: u64, fixed: bool) -> Invalidation {
        let result = self.affected(start, end, fixed);
        if !self.shared_exec_ever && !matches!(result, Invalidation::Full(_)) {
            if let Invalidation::Full(reason) = self.affected_policy(start, end, fixed, true) {
                COUNTERS.avoid(match reason {
                    FullReason::SharedMapping => Avoided::SharedMapping,
                    FullReason::UnknownMapping => Avoided::UnknownMapping,
                    FullReason::FixedShared => Avoided::FixedShared,
                    FullReason::FixedUnknown => Avoided::FixedUnknown,
                    _ => unreachable!(),
                });
            }
        }
        result
    }

    pub(crate) fn begin(&mut self, code: u64, args: [u64; 6]) -> Option<u64> {
        if !changes(code, args) {
            return None;
        }
        match code {
            74 | 379 if args[if code == 74 { 2 } else { 3 }] as u32 & 4 != 0 => {
                if let Some((lo, hi)) = pages(args[0], args[1], GUEST_PAGE) {
                    self.observe_execution(lo, hi);
                } else {
                    self.shared_exec_ever = true;
                }
            }
            477 | 628 if args[if code == 477 { 2 } else { 3 }] as u32 & 4 != 0 => {
                let flags = args[if code == 477 { 3 } else { 4 }] as u32;
                let private = code == 477
                    && args[4] as i32 == -1
                    && flags & (0x1000 | 0x400) != 0
                    && flags & (1 | 0x100 | 0x800000) == 0;
                let dmem = code == 628
                    || (args[4] as i32 >= 0
                        && flags & 0x800000 != 0
                        && flags & 3 == 1
                        && flags & (0x1000 | 0x400 | 0x100) == 0);
                if dmem {
                    self.dmem_exec_ever = true;
                } else if !private {
                    self.shared_exec_ever = true;
                }
            }
            654 | 655 if args[3] as u32 & 4 != 0 => self.shared_exec_ever = true,
            548 | 195 => self.shared_exec_ever = true,
            _ => {}
        }
        self.serial = self.serial.checked_add(1).expect("mapping serial overflow");
        let exclusive = self.active == 0;
        self.active += 1;
        if !exclusive {
            // Kernel completion order need not match dispatcher return order.
            // Missing aliases must also prevent future dmem-only precision.
            self.forget();
        }
        Some(if exclusive { self.serial } else { 0 })
    }

    pub(crate) fn complete(
        &mut self,
        code: u64,
        args: [u64; 6],
        result: u64,
        failed: bool,
        call: Option<u64>,
    ) -> Invalidation {
        let exclusive = call.is_some_and(|id| id != 0 && id == self.serial && self.active == 1);
        if call.is_some() {
            self.active -= 1;
        }
        match code {
            73 | 74 | 75 | 379 => {
                if let Some((start, end)) =
                    pages(args[0], args[1], if code == 75 { 4096 } else { GUEST_PAGE })
                {
                    let invalidation = self.mapping_affected(start, end, false);
                    // A partial failed unmap only removes bytes. Retain possible
                    // survivors as conservative aliases rather than losing them.
                    if code == 73 && !failed {
                        self.remove(start, end);
                    }
                    return invalidation;
                }
                Invalidation::Full(FullReason::BadArgsOrPartial)
            }
            477 | 628 => {
                // 477: addr,len,prot,flags,fd,pos; 628: addr,len,type,prot,flags,pos.
                let flags = args[if code == 477 { 3 } else { 4 }] as u32;
                let replaces = flags & 0x10 != 0 && flags & (0x80 | 0x4000) == 0;
                if failed && !replaces {
                    return Invalidation::None;
                }
                let addr = if failed { args[0] } else { result };
                let pageoff = if flags & 0x400 != 0 {
                    0
                } else {
                    args[5] & (GUEST_PAGE - 1)
                };
                let range = addr
                    .checked_sub(pageoff)
                    .filter(|base| base & (GUEST_PAGE - 1) == 0)
                    .and_then(|base| pages(base, args[1].checked_add(pageoff)?, GUEST_PAGE));
                if let Some((start, end)) = range {
                    let invalidation = if replaces {
                        self.mapping_affected(start, end, true)
                    } else {
                        Invalidation::Range(start, end, true)
                    };
                    let private = code == 477
                        && args[4] as i32 == -1
                        && flags & (0x1000 | 0x400) != 0
                        && flags & (1 | 0x100 | 0x800000) == 0;
                    // 0x800000 forces sce_dmem_mmap_check on the held file,
                    // so fd reuse cannot admit a non-dmem file under this tag.
                    let dmem = code == 628
                        || (args[4] as i32 >= 0
                            && flags & 0x800000 != 0
                            && flags & 3 == 1
                            && flags & (0x1000 | 0x400 | 0x100) == 0);
                    let offset = args[5] - pageoff;
                    let valid_offset = offset
                        .checked_add(end - start)
                        .is_some_and(|hi| hi <= i64::MAX as u64);
                    let backing = if failed || !exclusive {
                        Backing::Unknown
                    } else if private {
                        Backing::Private
                    } else if dmem && valid_offset {
                        Backing::Dmem(offset)
                    } else if code == 477
                        && args[4] as i32 >= 0
                        && flags & 3 == 1
                        && flags & (0x1000 | 0x400 | 0x100) == 0
                        && valid_offset
                    {
                        Backing::SharedFd(offset)
                    } else if code == 477 && flags & 0x100 != 0 {
                        Backing::SharedNonDmem // RESERVE strips sharing/ANON bits.
                    } else if code == 477 && flags & (0x1000 | 0x400) != 0 && flags & 3 == 1 {
                        Backing::SharedShm
                    } else if code == 477 && flags & 2 != 0 {
                        // sce_dmem_mmap_single rejects every MAP_PRIVATE fd.
                        Backing::SharedNonDmem
                    } else {
                        Backing::SharedUnknown
                    };
                    if failed || (dmem && !valid_offset) {
                        self.dmem_complete = false;
                    }
                    self.replace(start, end, backing);
                    if matches!(backing, Backing::Unknown) {
                        self.shared_exec_ever = true;
                    }
                    if args[if code == 477 { 2 } else { 3 }] as u32 & 4 != 0 {
                        self.observe_execution(start, end);
                    }
                    return invalidation;
                }
                self.forget();
                Invalidation::Full(FullReason::BadArgsOrPartial)
            }
            654 | 655 => {
                let range = ((args[0] | args[1]) & 0xffff == 0)
                    .then(|| pages(args[0], args[1], 0x10000))
                    .flatten();
                if let Some((start, end)) = range {
                    if !failed {
                        self.replace(
                            start,
                            end,
                            if exclusive {
                                Backing::SharedNonDmem
                            } else {
                                Backing::Unknown
                            },
                        );
                        return Invalidation::Range(start, end, false);
                    }
                    // Failure can target a non-pool mapping. Preserve any
                    // dmem identity there: the kernel does not convert it.
                } else {
                    self.forget();
                }
                Invalidation::Full(FullReason::BadArgsOrPartial)
            }
            548 => {
                // Per-entry copyin permits ABA: scalar args/snapshots cannot
                // bound consumed entries. Forget aliases as well as privacy.
                self.forget();
                Invalidation::Full(FullReason::Batch)
            }
            594 | 595 | 599 => {
                // Loader-created spans are anonymous and nonaliasing. Keep
                // observed dmem identities: these calls create no shared views.
                // Stale records after rollback removal only over-invalidate.
                Invalidation::Full(match code {
                    594 => FullReason::DynlibLoad,
                    595 => FullReason::DynlibUnload,
                    _ => FullReason::DynlibRelocate,
                })
            }
            _ if truncates(code, args) => {
                if !self.shared_exec_ever {
                    COUNTERS.avoid(match code {
                        479 => Avoided::Truncate,
                        480 => Avoided::Ftruncate,
                        _ => Avoided::OpenTrunc,
                    });
                    Invalidation::None
                } else {
                    Invalidation::Full(match code {
                        479 => FullReason::Truncate,
                        480 => FullReason::Ftruncate,
                        _ => FullReason::OpenTrunc,
                    })
                }
            }
            // kern_proc_setrlimit can change stack protections via vm_map_protect.
            // No bounded range can be derived from the scalar dispatcher args.
            195 if stack_limit(code, args) => Invalidation::Full(FullReason::StackLimit),
            54 if release_ioctl(code, args) => Invalidation::Full(FullReason::DmemRelease),
            _ => Invalidation::None,
        }
    }

    /// Expand all effects against the pre-completion inventory before fresh
    /// reservations replace any stale backing. Incomplete/unknown records keep the
    /// established dynlib full reason and retain conservative alias survivors.
    pub(crate) fn dynlib_complete(
        &mut self,
        code: u64,
        record: Option<&xi_abi::XiDynlibRecord>,
        sequence: u64,
        failed: bool,
        restarted: bool,
        call: Option<u64>,
    ) -> Invalidation {
        let exclusive = call.is_some_and(|id| id != 0 && id == self.serial && self.active == 1);
        if call.is_some() {
            self.active -= 1;
        }
        let reason = if code == 594 {
            FullReason::DynlibLoad
        } else {
            FullReason::DynlibUnload
        };
        let record =
            match checked_dynlib_record(record, code, sequence, failed, restarted, exclusive) {
                Ok(record) => record,
                Err(detail) => return fallback(reason, detail),
            };
        let mut ranges = Vec::new();
        let mut full = false;
        let mut avoided = false;
        for r in &record.ranges[..record.count as usize] {
            // Even a fresh reservation may reuse VA with stale alias records.
            // Unknown old backing requests full, but fresh privacy is still
            // established after capturing every old range's alias inventory.
            avoided |= !self.shared_exec_ever
                && matches!(
                    self.affected_policy(r.start, r.end, false, true),
                    Invalidation::Full(_)
                );
            match self.affected(r.start, r.end, false) {
                Invalidation::Range(lo, hi, _) => ranges.push((lo, hi, false)),
                Invalidation::Ranges(v) => ranges.extend(v),
                Invalidation::Full(_) => full = true,
                Invalidation::None => {}
            }
        }
        for r in &record.ranges[..record.count as usize] {
            if r.flags == xi_abi::XI_DYNLIB_FRESH {
                self.replace(r.start, r.end, Backing::Private);
            }
        }
        if full {
            return fallback(reason, Fallback::DynlibBacking);
        }
        if avoided {
            COUNTERS.avoid(if code == 594 {
                Avoided::DynlibLoad
            } else {
                Avoided::DynlibUnload
            });
        }
        COUNTERS.dynlib_used.fetch_add(1, Ordering::Relaxed);
        ranges.sort_unstable();
        let mut merged: Vec<(u64, u64, bool)> = Vec::new();
        for (lo, hi, _) in ranges {
            if let Some(last) = merged.last_mut() {
                if lo <= last.1 {
                    last.1 = last.1.max(hi);
                    continue;
                }
            }
            merged.push((lo, hi, false));
        }
        match merged.as_slice() {
            [] => Invalidation::None,
            &[(lo, hi, fresh)] => Invalidation::Range(lo, hi, fresh),
            _ => Invalidation::Ranges(merged),
        }
    }

    fn release_rejection(
        &self,
        range: Option<(u64, u64)>,
        failed: bool,
        exclusive: bool,
    ) -> Option<Fallback> {
        // Only offset-free possible dmem mappings block precision globally.
        // Known offsets are intersected below; shm/guard/private-fd/blockpool
        // objects cannot be the pool objects used by sce_mmap_revoke.
        if failed {
            Some(Fallback::ReleaseFailed)
        } else if !exclusive {
            Some(Fallback::ReleaseConcurrent)
        } else if !self.dmem_complete {
            Some(Fallback::ReleaseHistoryIncomplete)
        } else if range.is_none() {
            Some(Fallback::ReleaseMissingRange)
        } else if self
            .ranges
            .values()
            .any(|(_, b)| matches!(b, Backing::Unknown | Backing::SharedUnknown))
        {
            Some(Fallback::ReleaseBlockingInterval)
        } else {
            None
        }
    }

    pub(crate) fn release_complete(
        &mut self,
        range: Option<(u64, u64)>,
        checked: bool,
        failed: bool,
        call: Option<u64>,
    ) -> Invalidation {
        let exclusive = call.is_some_and(|id| id != 0 && id == self.serial && self.active == 1);
        if call.is_some() {
            self.active -= 1;
        }
        if let Some(detail) = self.release_rejection(range, failed, exclusive) {
            return fallback(FullReason::DmemRelease, detail);
        }
        let (start, end) = range.unwrap();
        let mut ranges = Vec::new();
        for (&va, &(vend, backing)) in &self.ranges {
            let Some(offset) = backing.offset() else {
                continue;
            };
            let lo = start.max(offset);
            let hi = end.min(offset + vend - va);
            if lo < hi {
                ranges.push((
                    va + lo - offset,
                    va + hi - offset,
                    backing.shifted(lo - offset),
                ));
            }
        }
        // Ordinary release can succeed for a hole in the selected pool while
        // another pool owns the token (sce_dmem_release_hole). Without fd/pool
        // identity, success does not prove removal: drop definitive provenance
        // but retain possible-alias coordinates. Checked success proves revoke.
        for &(lo, hi, backing) in &ranges {
            let offset = backing.offset().unwrap();
            if checked {
                if matches!(backing, Backing::Dmem(_)) {
                    self.remove(lo, hi);
                } else {
                    // A raw non-dmem file could survive. Its offset is still
                    // valid; retaining it cannot miss a future dmem alias.
                    self.replace(lo, hi, Backing::SharedFd(offset));
                }
            } else {
                if self.dmem_exec_ever && matches!(backing, Backing::Dmem(_)) {
                    self.shared_exec_ever = true;
                }
                self.replace(lo, hi, Backing::SharedFd(offset));
            }
        }
        let mut merged: Vec<(u64, u64, bool)> = Vec::new();
        for (lo, hi, _) in ranges {
            if let Some(last) = merged.last_mut() {
                if lo <= last.1 {
                    last.1 = last.1.max(hi);
                    continue;
                }
            }
            merged.push((lo, hi, false));
        }
        match merged.as_slice() {
            [] => Invalidation::None,
            &[(lo, hi, fresh)] => Invalidation::Range(lo, hi, fresh),
            _ => Invalidation::Ranges(merged),
        }
    }
}

pub(crate) fn apply(
    vm: &Vm,
    code: u64,
    args: [u64; 6],
    result: u64,
    failed: bool,
    call: Option<u64>,
    forwarder: &mut (impl Forwarder + ?Sized),
) {
    if !changes(code, args) {
        return;
    }
    invalidate(
        vm,
        forwarder.mapping_complete(code, args, result, failed, call),
        forwarder,
    );
}

fn checked_dynlib_record(
    record: Option<&xi_abi::XiDynlibRecord>,
    code: u64,
    sequence: u64,
    failed: bool,
    restarted: bool,
    exclusive: bool,
) -> Result<&xi_abi::XiDynlibRecord, Fallback> {
    if restarted {
        return Err(Fallback::DynlibRestart);
    }
    let Some(record) = record else {
        return Err(if failed {
            Fallback::DynlibErrorWithoutRecord
        } else {
            Fallback::DynlibMissingRecord
        });
    };
    if record.flags & xi_abi::XI_DYNLIB_FULL != 0
        || record.count as usize > xi_abi::XI_DYNLIB_CAPACITY
    {
        return Err(Fallback::DynlibOverflow);
    }
    if !dynlib_valid(record, code, sequence) {
        return Err(Fallback::DynlibMismatch);
    }
    if !exclusive {
        return Err(Fallback::DynlibConcurrent);
    }
    Ok(record)
}

fn dynlib_valid(r: &xi_abi::XiDynlibRecord, code: u64, sequence: u64) -> bool {
    r.size as usize == core::mem::size_of::<xi_abi::XiDynlibRecord>()
        && r.version == xi_abi::XI_DYNLIB_VERSION
        && r.generation != 0
        && sequence != 0
        && r.sequence == sequence
        && matches!(code, 594 | 595)
        && u64::from(r.syscall) == code
        && r.flags == xi_abi::XI_DYNLIB_SEALED
        && r.reserved == 0
        && r.count as usize <= xi_abi::XI_DYNLIB_CAPACITY
        && r.ranges[..r.count as usize].iter().all(|v| {
            v.reserved == 0
                && v.flags & !xi_abi::XI_DYNLIB_FRESH == 0
                && v.start < v.end
                && v.end <= 1 << 47
                && (v.start | v.end) & 4095 == 0
        })
}

pub(crate) fn apply_dynlib(
    vm: &Vm,
    code: u64,
    record: Option<&xi_abi::XiDynlibRecord>,
    sequence: u64,
    failed: bool,
    restarted: bool,
    call: Option<u64>,
    forwarder: &mut (impl Forwarder + ?Sized),
) {
    invalidate(
        vm,
        forwarder.mapping_dynlib_complete(code, record, sequence, failed, restarted, call),
        forwarder,
    );
}

pub(crate) fn apply_release(
    vm: &Vm,
    args: [u64; 6],
    snapshot: Option<&ReleaseSnapshot>,
    failed: bool,
    call: Option<u64>,
    forwarder: &mut (impl Forwarder + ?Sized),
) {
    let range = snapshot
        .filter(|s| s.unchanged(vm, args[2]))
        .and_then(ReleaseSnapshot::range);
    invalidate(
        vm,
        forwarder.mapping_release_complete(range, args[1] as u32 == 0x80108015, failed, call),
        forwarder,
    );
}

fn invalidate(vm: &Vm, invalidation: Invalidation, forwarder: &mut (impl Forwarder + ?Sized)) {
    match invalidation {
        Invalidation::None => {}
        Invalidation::Full(reason) => {
            COUNTERS.reason(reason);
            forwarder.invalidate_code(vm);
        }
        Invalidation::Range(start, end, fresh) => {
            forwarder.invalidate_code_range(vm, start, end, fresh)
        }
        Invalidation::Ranges(ranges) => {
            for (start, end, fresh) in ranges {
                forwarder.invalidate_code_range(vm, start, end, fresh);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::FetchPages;
    use std::sync::{Arc, Mutex};
    use x86jit_core::{
        cache::BlockKey, CachedBlock, CpuMode, Exit, FetchVerdict, Prot, Reg, RegionKind, Vcpu,
        VmConfig,
    };

    struct Policy {
        pages: Arc<FetchPages>,
        mappings: Arc<Mutex<Mappings>>,
        calls: Arc<AtomicU64>,
        full: u64,
        ranges: Vec<(u64, u64, bool)>,
    }
    impl Forwarder for Policy {
        fn mapping_dynlib_complete(
            &mut self,
            code: u64,
            record: Option<&xi_abi::XiDynlibRecord>,
            sequence: u64,
            failed: bool,
            restarted: bool,
            call: Option<u64>,
        ) -> Invalidation {
            self.mappings
                .lock()
                .unwrap()
                .dynlib_complete(code, record, sequence, failed, restarted, call)
        }
        fn mapping_release_complete(
            &mut self,
            range: Option<(u64, u64)>,
            checked: bool,
            failed: bool,
            call: Option<u64>,
        ) -> Invalidation {
            self.mappings
                .lock()
                .unwrap()
                .release_complete(range, checked, failed, call)
        }
        fn mapping_begin(&mut self, code: u64, args: [u64; 6]) -> Option<u64> {
            self.mappings.lock().unwrap().begin(code, args)
        }
        fn mapping_complete(
            &mut self,
            code: u64,
            args: [u64; 6],
            result: u64,
            failed: bool,
            call: Option<u64>,
        ) -> Invalidation {
            self.mappings
                .lock()
                .unwrap()
                .complete(code, args, result, failed, call)
        }
        fn invalidate_code(&mut self, vm: &Vm) {
            self.full += 1;
            self.pages.invalidate(vm);
        }
        fn invalidate_code_range(&mut self, vm: &Vm, start: u64, end: u64, mapping: bool) {
            self.ranges.push((start, end, mapping));
            self.pages.invalidate_range(vm, start, end, mapping);
        }
        fn native_exit(&mut self, _: u64) -> ! {
            unreachable!()
        }
        fn forward(&mut self, _: u64, _: [u64; 6], _: *mut xi_abi::XiCtx) -> (u64, u64, bool) {
            unreachable!()
        }
        fn raise_trap(&mut self, _: u32, _: u32, _: u64, _: *mut xi_abi::XiCtx) -> Result<(), u64> {
            unreachable!()
        }
        fn report(&mut self, _: u32, _: u64, _: u64, _: u64) {
            unreachable!()
        }
    }

    // Model the same before-forward / imported-completion protocol as dispatch.
    fn apply(
        vm: &Vm,
        code: u64,
        args: [u64; 6],
        result: u64,
        failed: bool,
        _: Option<u64>,
        policy: &mut Policy,
    ) {
        let call = policy.mapping_begin(code, args);
        super::apply(vm, code, args, result, failed, call, policy);
    }

    fn private_args(addr: u64, len: u64) -> [u64; 6] {
        [addr, len, 7, 0x1012, u64::MAX, 0]
    }

    fn run(vm: &Vm, cpu: &mut Vcpu, addr: u64) {
        cpu.set_reg(Reg::Rip, addr);
        assert!(matches!(cpu.run(vm, None), Exit::Hlt));
    }
    fn cached(vm: &Vm, addr: u64) -> bool {
        matches!(
            vm.cache.get(BlockKey::new(addr, CpuMode::Long64)),
            Some(CachedBlock::Compiled { .. })
        )
    }
    fn warm() -> (Vm, Vcpu, Policy) {
        let mut vm = Vm::with_backend(
            VmConfig::flat(0x30000),
            Box::new(x86jit_cranelift::JitBackend::new()),
        );
        vm.map(0, 0x30000, Prot::RWX, RegionKind::Ram).unwrap();
        for addr in [0x4000, 0x8000] {
            vm.write_bytes(addr, &[0xb8, 1, 0, 0, 0, 0xf4]).unwrap();
        }
        // A separate, surviving compiled source chains into the first target.
        vm.write_bytes(0xc000, &[0xe9, 0xfb, 0x7f, 0xff, 0xff])
            .unwrap();
        let calls = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&calls);
        let pages = FetchPages::install(&mut vm, move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            FetchVerdict::Allow
        });
        // The fixture's initial memory is explicitly private anonymous.
        let args = private_args(0, 0x30000);
        let mut mappings = Mappings::default();
        let call = mappings.begin(477, args);
        mappings.complete(477, args, 0, false, call);
        let mut cpu = vm.new_vcpu();
        for addr in [0x4000, 0x8000, 0xc000, 0xc000] {
            run(&vm, &mut cpu, addr);
            assert!(cached(&vm, addr));
        }
        (
            vm,
            cpu,
            Policy {
                pages,
                mappings: Arc::new(Mutex::new(mappings)),
                calls,
                full: 0,
                ranges: Vec::new(),
            },
        )
    }

    #[test]
    fn clear_shared_exec_history_bounds_mapping_changes_and_skips_all_truncations() {
        for backing in [
            Backing::SharedShm,
            Backing::SharedNonDmem,
            Backing::SharedUnknown,
            Backing::SharedFd(0),
            Backing::Unknown,
        ] {
            for code in [73, 74, 75, 379, 477] {
                for failed in [false, true] {
                    let mut maps = Mappings::startup();
                    maps.replace(0x20000, 0x24000, backing);
                    let args = if code == 477 {
                        // No execution request: isolate replacement of data.
                        [0x20000, 0x4000, 3, 0x1012, u64::MAX, 0]
                    } else {
                        [0x20000, 0x4000, 0, 0, 0, 0]
                    };
                    assert_eq!(
                        complete(&mut maps, code, args, 0x20000, failed),
                        Invalidation::Range(0x20000, 0x24000, false),
                        "{backing:?} {code} {failed}"
                    );
                }
            }
        }
        let (vm, _, mut policy) = warm();
        *policy.mappings.lock().unwrap() = Mappings::startup();
        apply(
            &vm,
            477,
            [0, 0x4000, 3, 1, 9, 0],
            0x20000,
            false,
            None,
            &mut policy,
        );
        policy.ranges.clear();
        for code in [479, 480, 5, 482, 499] {
            for failed in [false, true] {
                let mut args = [0; 6];
                args[if code == 499 { 2 } else { 1 }] = 0x400;
                apply(&vm, code, args, 22, failed, None, &mut policy);
                assert_eq!(policy.full, 0);
                assert!(policy.ranges.is_empty());
                assert!(cached(&vm, 0x4000) && cached(&vm, 0x8000) && cached(&vm, 0xc000));
                assert_eq!(policy.pages.child_code_pages(), [0x4000, 0x8000, 0xc000]);
            }
        }
    }

    #[test]
    fn executable_requests_latch_shared_history_before_forward_and_never_clear_it() {
        for (code, args) in [
            (477, [0, 0x4000, 5, 1, 9, 0]), // raw fd might be dmem
            (477, [0, 0x4000, 5, 0x1011, u64::MAX, 0]),
            (477, [0, 0x4000, 5, 2, 9, 0]), // private fd still possibly aliased
            (74, [0x20000, 0x4000, 5, 0, 0, 0]),
            (379, [0x20000, 0x4000, 0, 5, 0, 0]),
        ] {
            for failed in [false, true] {
                let mut maps = Mappings::startup();
                maps.replace(0x20000, 0x24000, Backing::SharedFd(0));
                let call = maps.begin(code, args);
                assert!(maps.shared_exec_ever()); // before native forwarding
                maps.complete(code, args, 0x20000, failed, call);
                assert_eq!(
                    complete(&mut maps, 480, [0; 6], 0, false),
                    Invalidation::Full(FullReason::Ftruncate)
                );
                assert_eq!(
                    complete(&mut maps, 74, [0x20000, 1, 0, 0, 0, 0], 0, false),
                    Invalidation::Full(FullReason::SharedMapping)
                );
                complete(&mut maps, 73, [0x20000, 0x4000, 0, 0, 0, 0], 0, false);
                assert!(maps.shared_exec_ever());
                maps.copying_child();
                assert!(maps.shared_exec_ever());
            }
        }
    }

    #[test]
    fn executable_dmem_keeps_precise_raw_fd_writer_aliases_and_offset_free_fallbacks() {
        let mut maps = Mappings::startup();
        complete(&mut maps, 628, [0, 0x4000, 0, 5, 1, 0x80000], 0x4000, false);
        maps.fetch_approved(0x4000);
        assert!(!maps.shared_exec_ever());
        assert!(maps.dmem_exec_ever);
        for code in [74, 379] {
            let args = if code == 74 {
                [0x4000, 0x4000, 5, 0, 0, 0]
            } else {
                [0x4000, 0x4000, 0, 5, 0, 0]
            };
            complete(&mut maps, code, args, 0, false);
            assert!(!maps.shared_exec_ever());
        }
        complete(
            &mut maps,
            477,
            [0, 0x4000, 3, 1, 9, 0x80000],
            0x20000,
            false,
        );
        assert!(!maps.shared_exec_ever());
        assert_eq!(
            complete(&mut maps, 74, [0x20000, 1, 1, 0, 0, 0], 0, false),
            Invalidation::Ranges(vec![(0x4000, 0x8000, false), (0x20000, 0x24000, false)])
        );
        maps.replace(0x24000, 0x28000, Backing::SharedUnknown);
        assert_eq!(
            complete(&mut maps, 74, [0x24000, 1, 1, 0, 0, 0], 0, false),
            Invalidation::Full(FullReason::SharedMapping)
        );
        maps.replace(0x24000, 0x28000, Backing::Unknown);
        assert_eq!(
            complete(&mut maps, 74, [0x24000, 1, 1, 0, 0, 0], 0, false),
            Invalidation::Full(FullReason::UnknownMapping)
        );
        // Non-dmem shared storage cannot alias the executable pool object.
        maps.replace(0x24000, 0x28000, Backing::SharedShm);
        assert_eq!(
            complete(&mut maps, 74, [0x24000, 1, 1, 0, 0, 0], 0, false),
            Invalidation::Range(0x24000, 0x28000, false)
        );
        assert_eq!(
            complete(&mut maps, 480, [0; 6], 0, false),
            Invalidation::None
        );
        let call = maps.begin(54, [3, 0x80108002, 0, 0, 0, 0]);
        maps.release_complete(Some((0x80000, 0x84000)), false, false, call);
        assert!(maps.shared_exec_ever()); // historical dmem X now has raw-fd provenance
    }

    #[test]
    fn clear_history_raw_fd_writer_revokes_compiled_dmem_alias_and_incoming_link() {
        let (vm, mut cpu, mut policy) = dmem_fixture();
        {
            let mut maps = policy.mappings.lock().unwrap();
            maps.shared_exec_ever = false;
            maps.dmem_exec_ever = true;
        }
        // Replace the W view with an untagged fd of the same possible token.
        apply(
            &vm,
            477,
            [0x24000, 0x4000, 3, 0x11, 9, 0x80000],
            0x24000,
            false,
            None,
            &mut policy,
        );
        policy.ranges.clear();
        unsafe {
            *vm.mem.host_base().add(0x4001).cast_mut() = 2;
        }
        apply(
            &vm,
            74,
            [0x24000, 1, 1, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 0);
        assert_eq!(
            policy.ranges,
            [(0x4000, 0x8000, false), (0x24000, 0x28000, false)]
        );
        assert!(!cached(&vm, 0x4000));
        assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
        assert_eq!(policy.pages.child_code_pages(), [0x8000, 0xc000]);
        run(&vm, &mut cpu, 0xc000);
        assert_eq!(cpu.reg(Reg::Rax), 2);
        assert!(!policy.mappings.lock().unwrap().shared_exec_ever());
    }

    #[test]
    fn startup_private_and_tagged_dmem_exec_do_not_latch_but_history_loss_does() {
        let mut maps = Mappings::startup();
        maps.fetch_approved(0x10000); // startup image/stack/signal page classification
        complete(&mut maps, 74, [0x10000, 0x4000, 5, 0, 0, 0], 0, false);
        complete(
            &mut maps,
            477,
            private_args(0x20000, 0x4000),
            0x20000,
            false,
        );
        complete(
            &mut maps,
            477,
            [0, 0x4000, 5, 0x800001, 9, 0x80000],
            0x4000,
            false,
        );
        maps.fetch_approved(0x4000);
        assert!(!maps.shared_exec_ever());
        maps.copying_child();
        assert!(!maps.shared_exec_ever());
        assert!(maps.dmem_complete);
        assert_eq!(maps.ranges[&0x4000], (0x8000, Backing::Dmem(0x80000)));
        complete(&mut maps, 548, [0; 6], 0, false);
        assert!(maps.shared_exec_ever());
        // Successful exec creates a new translator and its startup inventory.
        maps = Mappings::startup();
        assert!(!maps.shared_exec_ever());
        assert!(!maps.dmem_exec_ever);
    }

    #[test]
    fn loader_data_records_obey_shared_history_without_relaxing_record_validation() {
        for code in [594, 595] {
            for failed in [false, true] {
                let mut maps = Mappings::startup();
                maps.replace(0x20000, 0x24000, Backing::SharedFd(0));
                let record = loader_record(code as u32, &[(0x20000, 0x21000, 0)]);
                let call = maps.begin(code, [0; 6]);
                assert_eq!(
                    maps.dynlib_complete(code, Some(&record), record.sequence, failed, false, call),
                    Invalidation::Range(0x20000, 0x21000, false)
                );
                assert!(!maps.shared_exec_ever());
                maps.fetch_approved(0x20000);
                let call = maps.begin(code, [0; 6]);
                assert_eq!(
                    maps.dynlib_complete(code, Some(&record), record.sequence, failed, false, call),
                    Invalidation::Full(if code == 594 {
                        FullReason::DynlibLoad
                    } else {
                        FullReason::DynlibUnload
                    })
                );
            }
        }
    }

    #[test]
    fn avoided_full_counter_ids_and_reset_are_independent_of_full_totals() {
        let counters = Counters::new();
        for (i, reason) in [
            Avoided::DynlibLoad,
            Avoided::DynlibUnload,
            Avoided::Truncate,
            Avoided::Ftruncate,
            Avoided::OpenTrunc,
            Avoided::SharedMapping,
            Avoided::UnknownMapping,
            Avoided::FixedShared,
            Avoided::FixedUnknown,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                xi_abi::XI_MEM_AVOIDED_FULL_DYNLIB_LOAD + i as u64,
                61 + reason as u64
            );
            counters.avoid(reason);
        }
        assert_eq!(counters.avoided_snapshot(), [1; AVOIDED]);
        assert_eq!(counters.snapshot(), [0; 3]);
        assert_eq!(counters.reason_snapshot(), [0; REASONS]);
        counters.reset();
        assert_eq!(counters.avoided_snapshot(), [0; AVOIDED]);
    }

    #[test]
    fn unrelated_unmap_protect_advice_and_mtype_keep_compiled_blocks_and_approvals() {
        for code in [73, 74, 75, 379] {
            let (vm, mut cpu, mut policy) = warm();
            let approvals = policy.pages.child_code_pages();
            let calls = policy.calls.load(Ordering::Relaxed);
            let compiled = vm.memory_stats().backend.compiled_units_total;
            apply(
                &vm,
                code,
                [0x20001, 1, 0, 0, 0, 0],
                0,
                false,
                None,
                &mut policy,
            );
            for addr in [0x4000, 0x8000, 0xc000] {
                assert!(cached(&vm, addr));
                run(&vm, &mut cpu, addr);
            }
            assert_eq!(policy.pages.child_code_pages(), approvals);
            assert_eq!(
                policy.ranges,
                [(0x20000, if code == 75 { 0x21000 } else { 0x24000 }, false)]
            );
            assert_eq!(policy.calls.load(Ordering::Relaxed), calls);
            assert_eq!(vm.memory_stats().backend.compiled_units_total, compiled);
            assert_eq!(policy.full, 0);
        }
    }

    #[test]
    fn overlapping_protect_or_unmap_drops_only_touched_guest_pages_and_relinks_source() {
        for code in [73, 74, 75, 379] {
            let (vm, mut cpu, mut policy) = warm();
            // Kernel-style content change, deliberately bypass Memory's SMC path.
            unsafe {
                *(vm.mem.host_base().add(0x4001) as *mut u8) = 2;
            }
            apply(
                &vm,
                code,
                [0x4001, 1, 0, 0, 0, 0],
                0,
                false,
                None,
                &mut policy,
            );
            assert!(!cached(&vm, 0x4000));
            assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
            assert_eq!(policy.pages.child_code_pages(), [0x8000, 0xc000]);
            assert!(!vm.mem.is_code_page(4));
            run(&vm, &mut cpu, 0xc000);
            assert_eq!(cpu.reg(Reg::Rax), 2); // no old linked target
        }
    }

    #[test]
    fn mmap_and_dmem_use_returned_ranges_and_skip_fresh_nonfixed_placements() {
        for code in [477, 628] {
            for fixed in [false, true] {
                let (vm, _, mut policy) = warm();
                let mut args = [if fixed { 0x4000 } else { 0x20000 }, 0x4000, 0, 0, 0, 0];
                args[if code == 477 { 3 } else { 4 }] = if fixed { 0x10 } else { 0 };
                let before = vm.cache.publication_generation();
                // Fresh nonfixed placement does not even advance cache generation.
                if !fixed {
                    apply(&vm, code, args, 0x20000, false, None, &mut policy);
                    assert_eq!(vm.cache.publication_generation(), before);
                }
                // Result, not hint, describes the successful replacement.
                apply(&vm, code, args, 0x4000, false, None, &mut policy);
                assert!(!cached(&vm, 0x4000));
                assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
                assert_eq!(policy.pages.child_code_pages(), [0x8000, 0xc000]);
                assert_eq!(policy.full, 0);
            }
        }
    }

    #[test]
    fn mmap_file_offset_widens_length_and_failed_fixed_uses_input_range() {
        let (vm, _, mut policy) = warm();
        apply(
            &vm,
            477,
            [0x4001, 0x4000, 5, 0x10, 3, 1],
            12,
            true,
            None,
            &mut policy,
        );
        assert_eq!(policy.ranges, [(0x4000, 0xc000, false)]);
        assert!(!cached(&vm, 0x4000) && !cached(&vm, 0x8000));
        assert!(cached(&vm, 0xc000));
    }

    #[test]
    fn fixed_replacement_checks_shared_or_unknown_old_backing_before_provenance_update() {
        for unknown in [false, true] {
            for code in [477, 628] {
                for failed in [false, true] {
                    let (vm, mut cpu, mut policy) = warm();
                    // Only the tail of W has shared/unknown provenance. The
                    // prefix remains private, so the whole interval must be checked.
                    if unknown {
                        apply(
                            &vm,
                            73,
                            [0x24000, 0x4000, 0, 0, 0, 0],
                            0,
                            false,
                            None,
                            &mut policy,
                        );
                    } else {
                        apply(
                            &vm,
                            477,
                            [0x24000, 0x4000, 3, 0x11, 3, 0],
                            0x24000,
                            false,
                            None,
                            &mut policy,
                        );
                    }
                    assert_eq!(policy.full, 0);
                    policy.ranges.clear();
                    // W aliases X at 0x4000 without an x86jit alias registration.
                    // A write through W must be seen when X next executes.
                    unsafe {
                        *(vm.mem.host_base().add(0x4001) as *mut u8) = 2;
                    }
                    let args = if code == 477 {
                        private_args(0x20000, 0x8000)
                    } else {
                        [0x20000, 0x8000, 0, 3, 0x10, 0]
                    };
                    apply(
                        &vm,
                        code,
                        args,
                        if failed { 12 } else { 0x20000 },
                        failed,
                        None,
                        &mut policy,
                    );
                    assert_eq!(
                        policy.full, 1,
                        "unknown {unknown}, map {code}, failed {failed}"
                    );
                    assert!(policy.ranges.is_empty());
                    assert!(policy.pages.child_code_pages().is_empty());
                    for addr in [0x4000, 0x8000, 0xc000] {
                        assert!(!cached(&vm, addr));
                    }
                    run(&vm, &mut cpu, 0xc000);
                    assert_eq!(cpu.reg(Reg::Rax), 2); // linked X was also revoked
                    assert_eq!(
                        policy.mappings.lock().unwrap().shared(0x20000, 0x28000),
                        failed || code == 628
                    );
                }
            }
        }
    }

    #[test]
    fn fixed_replacement_of_private_backing_keeps_range_invalidation_for_any_new_backing() {
        for (code, args) in [
            (477, private_args(0x4000, 0x4000)),
            (477, [0x4000, 0x4000, 3, 0x1011, u64::MAX, 0]),
            (477, [0x4000, 0x4000, 3, 0x12, 3, 0]),
            (477, [0x4000, 0x4000, 3, 0x111, u64::MAX, 0]),
            (477, [0x4000, 0x4000, 3, 0x800011, 3, 0]),
            (628, [0x4000, 0x4000, 0, 3, 0x10, 0]),
        ] {
            for failed in [false, true] {
                let (vm, _, mut policy) = warm();
                apply(
                    &vm,
                    code,
                    args,
                    if failed { 12 } else { 0x4000 },
                    failed,
                    None,
                    &mut policy,
                );
                assert_eq!(policy.full, 0);
                assert_eq!(policy.ranges, [(0x4000, 0x8000, false)]);
                assert!(!cached(&vm, 0x4000));
                assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
                assert_eq!(policy.pages.child_code_pages(), [0x8000, 0xc000]);
            }
        }
    }

    #[test]
    fn mmap_success_accounts_for_file_offset_and_stack_offset_reset() {
        for stack in [false, true] {
            let (vm, _, mut policy) = warm();
            let flags = if stack { 0x410 } else { 0x10 };
            let result = if stack { 0x4000 } else { 0x4001 };
            apply(
                &vm,
                477,
                [result, 0x4000, 3, flags, u64::MAX, 1],
                result,
                false,
                None,
                &mut policy,
            );
            assert_eq!(
                policy.ranges,
                [(0x4000, if stack { 0x8000 } else { 0xc000 }, false)]
            );
            assert!(!cached(&vm, 0x4000));
            assert_eq!(cached(&vm, 0x8000), stack);
            assert_eq!(policy.full, 0);
        }
    }

    #[test]
    fn failed_nonfixed_or_exclusive_mapping_keeps_code_and_approvals() {
        for code in [477, 628] {
            for flags in [0, 0x90, 0x4010] {
                let (vm, _, mut policy) = warm();
                let mut args = [0x4000, 0x4000, 0, 0, 0, 0];
                args[if code == 477 { 3 } else { 4 }] = flags;
                let before = vm.cache.publication_generation();
                apply(&vm, code, args, 12, true, None, &mut policy);
                assert_eq!(vm.cache.publication_generation(), before);
                assert!(cached(&vm, 0x4000));
                assert_eq!(policy.pages.child_code_pages(), [0x4000, 0x8000, 0xc000]);
                assert_eq!(policy.full, 0);
            }
        }
    }

    fn batch(vm: &Vm, operations: &[u32]) -> [u64; 6] {
        for (i, operation) in operations.iter().enumerate() {
            let mut entry = [0; 32];
            entry[..8].copy_from_slice(&(0x4000u64 + i as u64 * 0x8000).to_le_bytes());
            entry[16..24].copy_from_slice(&0x4000u64.to_le_bytes());
            entry[24] = 3;
            entry[28..].copy_from_slice(&operation.to_le_bytes());
            vm.write_bytes(0x20000 + i as u64 * 32, &entry).unwrap();
        }
        [3, 0x10, 0x20000, operations.len() as u64, 0x21000, 0]
    }

    #[test]
    fn batch_aba_and_every_other_completion_always_use_full_fallback() {
        for case in 0..8 {
            let (vm, _, mut policy) = warm();
            let mut args = batch(&vm, &[0, 0]);
            let mut before = [0; 64];
            vm.read_bytes(args[2], &mut before).unwrap();
            // Model an entry replacing its own input page while the kernel
            // consumes a different next entry, then restoring the original.
            vm.write_bytes(args[2] + 32, &0x18000u64.to_le_bytes())
                .unwrap();
            vm.write_bytes(args[2], &before).unwrap();
            let mut after = [0; 64];
            vm.read_bytes(args[2], &mut after).unwrap();
            assert_eq!(before, after); // ABA defeats pre/post equality
            match case {
                2 => args[1] = 0,
                3 => args[2] = 0x40000, // unreadable
                4 => args[3] = 1025,
                5 => args[3] = 0,
                6 => args[2] = u64::MAX,
                7 => {
                    vm.write_bytes(args[2] + 28, &9u32.to_le_bytes()).unwrap();
                }
                _ => {}
            }
            apply(&vm, 548, args, 0xc000, case == 1, None, &mut policy);
            assert_eq!(policy.full, 1, "case {case}");
            assert!(policy.ranges.is_empty());
            assert!(policy.pages.child_code_pages().is_empty());
            for addr in [0x4000, 0x8000, 0xc000] {
                assert!(!cached(&vm, addr));
            }
            // Unobserved batch entries can also replace proven private ranges.
            apply(
                &vm,
                74,
                [0x20000, 1, 0, 0, 0, 0],
                0,
                false,
                None,
                &mut policy,
            );
            assert_eq!(policy.full, 2);
        }
    }

    #[test]
    fn empty_wrapped_and_outside_user_ranges_use_full_fallback() {
        for (code, args) in [
            (74, [u64::MAX, 2, 0, 0, 0, 0]),
            (73, [0; 6]),
            (477, [0x4000, u64::MAX, 0, 0x10, 0, 0]),
            (75, [1 << 47, 1, 0, 0, 0, 0]),
        ] {
            let (vm, _, mut policy) = warm();
            apply(&vm, code, args, 22, true, None, &mut policy);
            assert_eq!(policy.full, 1);
            assert!(policy.ranges.is_empty());
            assert!(policy.pages.child_code_pages().is_empty());
        }
    }

    #[test]
    fn shared_writable_alias_protection_revokes_executable_alias_and_links() {
        // Shared anonymous, file/shm, direct-memory fd, mmap_dmem and blockpool.
        for (code, args) in [
            (477, [0x20000, 0x4000, 3, 0x1011, u64::MAX, 0]),
            (477, [0x20000, 0x4000, 3, 0x11, 3, 0]),
            (477, [0x20000, 0x4000, 3, 0x12, 3, 0]), // fd, even PRIVATE
            (477, [0x20000, 0x4000, 3, 0x800011, 3, 0]),
            (628, [0x20000, 0x4000, 0, 3, 0x10, 0]),
            (654, [0x20000, 0x10000, 0, 3, 0, 0]),
        ] {
            for protect in [73, 74, 75, 379] {
                let (vm, mut cpu, mut policy) = warm();
                // W is at 0x20000, X at 0x4000. No alias is registered with
                // x86jit: model the kernel-visible write through W at X's host
                // address, bypassing Memory's ordinary SMC notification.
                apply(&vm, code, args, 0x20000, false, None, &mut policy);
                unsafe {
                    *(vm.mem.host_base().add(0x4001) as *mut u8) = 2;
                }
                apply(
                    &vm,
                    protect,
                    [0x20000, 1, 1, 0, 0, 0],
                    0,
                    false,
                    None,
                    &mut policy,
                );
                assert_eq!(policy.full, 1, "map {code}, protect {protect}");
                assert!(policy.pages.child_code_pages().is_empty());
                for addr in [0x4000, 0x8000, 0xc000] {
                    assert!(!cached(&vm, addr));
                }
                run(&vm, &mut cpu, 0xc000);
                assert_eq!(cpu.reg(Reg::Rax), 2);
            }
        }
    }

    #[test]
    fn private_anonymous_mprotect_stays_precise_and_unknown_is_shared() {
        let (vm, _, mut policy) = warm();
        for flags in [0x1012, 0x1010, 0x410] {
            // explicit/implicit private and STACK
            let mut args = private_args(0x20000, 0x4000);
            args[3] = flags;
            apply(&vm, 477, args, 0x20000, false, None, &mut policy);
            policy.ranges.clear();
            apply(
                &vm,
                74,
                [0x20001, 1, 1, 0, 0, 0],
                0,
                false,
                None,
                &mut policy,
            );
            assert_eq!(policy.ranges, [(0x20000, 0x24000, false)]);
            assert_eq!(policy.full, 0);
            assert!(cached(&vm, 0x4000) && cached(&vm, 0x8000));
        }
        apply(
            &vm,
            74,
            [0x40000, 1, 0, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 1);
    }

    #[test]
    fn blockpool_exact_ranges_and_errors() {
        for code in [654, 655] {
            for (addr, len, failed, full) in [
                (0, 0x10000, false, false),
                (0x10000, 0x20000, false, false),
                (0x10000, 0x10000, true, true),
                (0x10001, 0x10000, false, true),
                (0x10000, 0x4000, false, true),
                (0x10000, 0, false, true),
                (u64::MAX & !0xffff, 0x10000, true, true),
                (1 << 47, 0x10000, false, true),
            ] {
                let (vm, _, mut policy) = warm();
                apply(
                    &vm,
                    code,
                    [addr, len, 0, 3, 0, 0],
                    22,
                    failed,
                    None,
                    &mut policy,
                );
                assert_eq!(policy.full, u64::from(full));
                if full {
                    assert!(policy.ranges.is_empty());
                    assert!(policy.pages.child_code_pages().is_empty());
                } else {
                    assert_eq!(policy.ranges, [(addr, addr + len, false)]);
                    assert_eq!(cached(&vm, 0x4000), addr != 0);
                    apply(&vm, 74, [addr, 1, 0, 0, 0, 0], 0, false, None, &mut policy);
                    assert_eq!(policy.full, 1); // blockpool stays shared
                }
            }
        }
    }

    #[test]
    fn release_ioctls_and_ftruncate_flush_even_on_error_but_other_ioctls_do_nothing() {
        for failed in [false, true] {
            for (code, request, full) in [
                (54, 0x80108002, true),
                (54, 0x80108015, true),
                (54, 0x12345678, false),
                (54, 0, false),
                (480, 0, true),
            ] {
                let (vm, _, mut policy) = warm();
                apply(
                    &vm,
                    code,
                    [3, request, 0, 0, 0, 0],
                    22,
                    failed,
                    None,
                    &mut policy,
                );
                assert_eq!(policy.full, u64::from(full));
                assert!(policy.ranges.is_empty());
                assert_eq!(cached(&vm, 0x4000), !full);
                assert_eq!(policy.pages.child_code_pages().is_empty(), full);
            }
        }
    }

    #[test]
    fn every_truncation_path_flushes_code_and_approvals_even_on_error() {
        for code in [5, 479, 480, 482, 499] {
            for failed in [false, true] {
                let (vm, _, mut policy) = warm();
                // Unreadable path arguments: classify using scalar flags only.
                let mut args = [u64::MAX; 6];
                if matches!(code, 5 | 482 | 499) {
                    args[if code == 499 { 2 } else { 1 }] = 0x602;
                }
                apply(&vm, code, args, 22, failed, None, &mut policy);
                assert_eq!(policy.full, 1, "syscall {code}, failed {failed}");
                assert!(policy.ranges.is_empty());
                assert!(policy.pages.child_code_pages().is_empty());
                for addr in [0x4000, 0x8000, 0xc000] {
                    assert!(!cached(&vm, addr));
                }
            }
        }
    }

    #[test]
    fn open_without_trunc_does_nothing_on_success_or_error() {
        for code in [5, 482, 499] {
            for flags in [0, 0x202, 0x200202, 0x400_0000_0000] {
                for failed in [false, true] {
                    let (vm, _, mut policy) = warm();
                    // Other arguments have the O_TRUNC bit; only flags count.
                    let mut args = [u64::MAX; 6];
                    args[if code == 499 { 2 } else { 1 }] = flags;
                    let before = vm.cache.publication_generation();
                    apply(&vm, code, args, 22, failed, None, &mut policy);
                    assert_eq!(vm.cache.publication_generation(), before);
                    assert_eq!(policy.full, 0);
                    assert!(policy.ranges.is_empty());
                    assert_eq!(policy.pages.child_code_pages(), [0x4000, 0x8000, 0xc000]);
                    for addr in [0x4000, 0x8000, 0xc000] {
                        assert!(cached(&vm, addr));
                    }
                }
            }
        }
    }

    #[test]
    fn provenance_splits_removes_replaces_and_preserves_unrelated_ranges() {
        let mut maps = Mappings::default();
        assert!(maps.shared(0x4000, 0x8000));
        maps.replace(0x4000, 0x10000, Backing::Private);
        maps.replace(0x8000, 0xc000, Backing::SharedUnknown);
        assert!(!maps.shared(0x4000, 0x8000));
        assert!(maps.shared(0x4000, 0x10000));
        assert!(!maps.shared(0xc000, 0x10000));
        maps.replace(0x8000, 0xc000, Backing::Private);
        assert_eq!(
            maps.ranges,
            BTreeMap::from([(0x4000, (0x10000, Backing::Private))])
        );
        let (vm, _, mut policy) = warm();
        apply(
            &vm,
            73,
            [0x20000, 0x4000, 0, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 0);
        apply(
            &vm,
            74,
            [0x20000, 1, 0, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 1); // unmapped provenance is unknown
        let args = private_args(0x20000, 0x4000);
        apply(&vm, 477, args, 0x20000, false, None, &mut policy);
        apply(
            &vm,
            74,
            [0x20000, 1, 0, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 2); // old unknown backing flushes; new private map restores precision
        apply(&vm, 477, args, 22, true, None, &mut policy);
        apply(
            &vm,
            74,
            [0x20000, 1, 0, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 3); // failed FIXED replacement cannot prove privacy
    }

    #[test]
    fn concurrent_mapping_completions_never_prove_private_provenance() {
        for reverse in [false, true] {
            let mut maps = Mappings::default();
            let private = private_args(0x20000, 0x4000);
            let shared = [0x20000, 0x4000, 3, 0x11, 3, 0];
            let a = maps.begin(477, private);
            let b = maps.begin(477, shared);
            let mut calls = [(private, a), (shared, b)];
            if reverse {
                calls.reverse();
            }
            for (args, call) in calls {
                maps.complete(477, args, 0x20000, false, call);
            }
            assert!(maps.shared(0x20000, 0x24000));
            assert_eq!(maps.active, 0);
        }
    }

    #[test]
    fn dynlib_range_unknown_falls_back_but_copy_relocations_is_noop() {
        for code in [594, 595, 596, 599] {
            let (vm, _, mut policy) = warm();
            apply(&vm, code, [0; 6], 0, false, None, &mut policy);
            assert_eq!(policy.full, u64::from(code != 596));
            assert_eq!(cached(&vm, 0x4000), code == 596);
        }
    }

    fn complete(
        maps: &mut Mappings,
        code: u64,
        args: [u64; 6],
        result: u64,
        failed: bool,
    ) -> Invalidation {
        let call = maps.begin(code, args);
        maps.complete(code, args, result, failed, call)
    }

    fn dmem_fixture() -> (Vm, Vcpu, Policy) {
        let (vm, mut cpu, mut policy) = warm();
        *policy.mappings.lock().unwrap() = Mappings::startup();
        // Both entry points share the token namespace, regardless of fd/unit.
        apply(
            &vm,
            628,
            [0, 0x4000, 0, 5, 0, 0x80000],
            0x4000,
            false,
            None,
            &mut policy,
        );
        apply(
            &vm,
            477,
            [0, 0xc000, 3, 0x800001, 9, 0x7c000],
            0x20000,
            false,
            None,
            &mut policy,
        );
        for addr in [0x4000, 0x8000, 0xc000] {
            run(&vm, &mut cpu, addr);
        }
        policy.ranges.clear();
        assert_eq!(policy.full, 0);
        (vm, cpu, policy)
    }

    fn release_args(vm: &Vm, checked: bool, token: u64, len: u64) -> [u64; 6] {
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&token.to_le_bytes());
        bytes[8..].copy_from_slice(&len.to_le_bytes());
        vm.write_bytes(0x18000, &bytes).unwrap();
        [
            3,
            if checked { 0x80108015 } else { 0x80108002 },
            0x18000,
            0,
            0,
            0,
        ]
    }

    fn loader_record(code: u32, spans: &[(u64, u64, u32)]) -> xi_abi::XiDynlibRecord {
        let mut r = xi_abi::XiDynlibRecord {
            size: core::mem::size_of::<xi_abi::XiDynlibRecord>() as u32,
            version: xi_abi::XI_DYNLIB_VERSION,
            generation: 7,
            sequence: 9,
            syscall: code,
            flags: xi_abi::XI_DYNLIB_SEALED,
            count: spans.len() as u32,
            ..Default::default()
        };
        for (v, &(start, end, flags)) in r.ranges.iter_mut().zip(spans) {
            *v = xi_abi::XiDynlibRange {
                start,
                end,
                flags,
                reserved: 0,
            };
        }
        r
    }

    #[test]
    fn loader_old_slots_handle_aliases_and_fresh_thunks_revoke_only_affected_code() {
        for (code, failed) in [(594, false), (595, false), (594, true), (595, true)] {
            let (vm, mut cpu, mut policy) = dmem_fixture();
            // Model binder/handle publication through a dmem W, plus fresh
            // resolver/thunk publication on unload. No original ELF EXEC filter.
            let r = loader_record(
                code,
                &[
                    (0x24000, 0x25000, 0),
                    (0x10000, 0x14000, xi_abi::XI_DYNLIB_FRESH),
                ],
            );
            let call = policy.mapping_begin(code as u64, [0; 6]);
            unsafe {
                *vm.mem.host_base().add(0x4001).cast_mut() = 2;
            }
            super::apply_dynlib(
                &vm,
                code as u64,
                Some(&r),
                9,
                failed,
                false,
                call,
                &mut policy,
            );
            assert_eq!(policy.full, 0);
            assert_eq!(
                policy.ranges,
                [
                    (0x4000, 0x5000, false),
                    (0x10000, 0x14000, false),
                    (0x24000, 0x25000, false)
                ]
            );
            assert!(!cached(&vm, 0x4000));
            assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
            assert_eq!(policy.pages.child_code_pages(), [0x8000, 0xc000]);
            run(&vm, &mut cpu, 0xc000);
            assert_eq!(cpu.reg(Reg::Rax), 2); // stale incoming link revoked
            assert_eq!(
                policy.mappings.lock().unwrap().ranges[&0x10000],
                (0x14000, Backing::Private)
            );
        }
    }

    #[test]
    fn loader_expands_every_old_alias_before_establishing_fresh_private_provenance() {
        let mut maps = Mappings::startup();
        complete(&mut maps, 628, [0, 0x4000, 0, 3, 1, 0x80000], 0x4000, false);
        complete(
            &mut maps,
            628,
            [0, 0x4000, 0, 3, 1, 0x80000],
            0x20000,
            false,
        );
        // A fresh reserve reuses a removed VA with stale dmem history. Its old
        // alias and an overlapping old write must both expand before replace.
        let r = loader_record(
            594,
            &[
                (0x4000, 0x8000, xi_abi::XI_DYNLIB_FRESH),
                (0x4000, 0x5000, 0),
            ],
        );
        let call = maps.begin(594, [0; 6]);
        assert_eq!(
            maps.dynlib_complete(594, Some(&r), 9, false, false, call),
            Invalidation::Ranges(vec![(0x4000, 0x8000, false), (0x20000, 0x24000, false)])
        );
        assert_eq!(maps.ranges[&0x4000], (0x8000, Backing::Private));
        let empty = loader_record(595, &[]);
        let call = maps.begin(595, [0; 6]);
        assert_eq!(
            maps.dynlib_complete(595, Some(&empty), 9, false, false, call),
            Invalidation::None
        );
    }

    #[test]
    fn loader_unaligned_cross_page_writes_merge_without_touching_unrelated_pages() {
        let mut maps = Mappings::startup();
        // Kernel rounds an eight-byte target at 0x4fff to both fetch pages;
        // another attempted write on the second page coalesces at apply.
        let r = loader_record(594, &[(0x4000, 0x6000, 0), (0x5000, 0x6000, 0)]);
        let call = maps.begin(594, [0; 6]);
        assert_eq!(
            maps.dynlib_complete(594, Some(&r), 9, false, false, call),
            Invalidation::Range(0x4000, 0x6000, false)
        );
    }

    #[test]
    fn loader_overflow_incomplete_mismatch_read_failure_error_and_concurrency_stay_full() {
        for (code, failed) in [(594, false), (595, false), (594, true), (595, true)] {
            for case in 0..18 {
                let mut maps = Mappings::startup();
                let mut r = loader_record(code, &[(0x4000, 0x5000, 0)]);
                match case {
                    0 => r.flags |= xi_abi::XI_DYNLIB_FULL,
                    1 => r.flags = 0,
                    2 => r.sequence += 1,
                    3 => r.generation = 0,
                    4 => r.syscall = 599,
                    5 => r.version += 1,
                    6 => r.size -= 1,
                    7 => r.count = 65,
                    8 => r.ranges[0].end = u64::MAX,
                    9 => r.ranges[0].start += 1,
                    10 => r.ranges[0].flags = 2,
                    11 => r.reserved = 1,
                    12 => r.ranges[0].reserved = 1,
                    16 => {
                        maps.replace(0x4000, 0x8000, Backing::SharedUnknown);
                        maps.fetch_approved(0x4000);
                    }
                    17 => maps.forget(),
                    _ => {}
                }
                let call = maps.begin(code as u64, [0; 6]);
                if case == 15 {
                    let sibling = maps.begin(74, [0; 6]);
                    maps.complete(74, [0; 6], 0, false, sibling);
                }
                let plan = maps.dynlib_complete(
                    code as u64,
                    if case == 13 { None } else { Some(&r) },
                    9,
                    failed,
                    case == 14,
                    call,
                );
                assert_eq!(
                    plan,
                    Invalidation::Full(if code == 594 {
                        FullReason::DynlibLoad
                    } else {
                        FullReason::DynlibUnload
                    }),
                    "case {case}"
                );
            }
        }
    }

    #[test]
    fn complete_error_records_cover_partial_effects_and_empty_errors() {
        for code in [594, 595] {
            for empty in [false, true] {
                let mut maps = Mappings::startup();
                let r = loader_record(code, if empty { &[] } else { &[(0x4000, 0x5000, 0)] });
                let call = maps.begin(code as u64, [0; 6]);
                assert_eq!(
                    maps.dynlib_complete(code as u64, Some(&r), 9, true, false, call),
                    if empty {
                        Invalidation::None
                    } else {
                        Invalidation::Range(0x4000, 0x5000, false)
                    }
                );
                let call = maps.begin(code as u64, [0; 6]);
                assert_eq!(
                    maps.dynlib_complete(code as u64, None, 9, true, false, call),
                    Invalidation::Full(if code == 594 {
                        FullReason::DynlibLoad
                    } else {
                        FullReason::DynlibUnload
                    })
                );
            }
        }
    }

    #[test]
    fn release_excludes_proven_non_dmem_and_disjoint_fd_offsets() {
        // Successful syscall arguments prove the held object cannot be dmem;
        // no cached fd number or mutable guest path participates in this proof.
        for (code, args, expected) in [
            (477, [0, 0x4000, 3, 0x1001, u64::MAX, 0], Backing::SharedShm),
            (477, [0, 0x4000, 3, 0x401, u64::MAX, 0], Backing::SharedShm),
            (
                477,
                [0, 0x4000, 0, 0x1101, u64::MAX, 0],
                Backing::SharedNonDmem,
            ),
            (477, [0, 0x4000, 3, 2, 9, 0], Backing::SharedNonDmem),
            (654, [0x10000, 0x10000, 0, 0, 0, 0], Backing::SharedNonDmem),
            (
                477,
                [0, 0x4000, 3, 1, 9, 0x100000],
                Backing::SharedFd(0x100000),
            ),
        ] {
            for checked in [false, true] {
                let mut maps = Mappings::startup();
                complete(&mut maps, code, args, 0x10000, false);
                assert_eq!(maps.ranges.get(&0x10000).unwrap().1, expected);
                maps.replace(0x4000, 0x8000, Backing::Dmem(0x80000));
                let call = maps.begin(54, [3, 0x80108015, 0, 0, 0, 0]);
                assert_eq!(
                    maps.release_complete(Some((0x80000, 0x84000)), checked, false, call),
                    Invalidation::Range(0x4000, 0x8000, false)
                );
                assert_eq!(maps.ranges.get(&0x10000).unwrap().1, expected);
                // Data-only shared storage is precise until execution is seen.
                assert!(matches!(
                    maps.affected(0x10000, 0x14000, false),
                    Invalidation::Range(..)
                ));
                maps.fetch_approved(0x10000);
                assert!(matches!(
                    maps.affected(0x10000, 0x14000, false),
                    Invalidation::Full(FullReason::SharedMapping)
                ));
            }
        }
        for backing in [Backing::Unknown, Backing::SharedUnknown] {
            let mut maps = Mappings::startup();
            maps.replace(0x10000, 0x14000, backing);
            let call = maps.begin(54, [3, 0x80108015, 0, 0, 0, 0]);
            assert_eq!(
                maps.release_complete(Some((0x80000, 0x84000)), true, false, call),
                Invalidation::Full(FullReason::DmemRelease)
            );
        }
    }

    #[test]
    fn concurrent_blockpool_completion_keeps_release_history_unknown() {
        for code in [654, 655] {
            let mut maps = Mappings::startup();
            let args = [0x10000, 0x10000, 0, 3, 0, 0];
            let pool = maps.begin(code, args);
            let sibling = maps.begin(628, [0; 6]);
            maps.complete(628, [0, 0x4000, 0, 3, 0, 0x80000], 0x10000, false, sibling);
            maps.complete(code, args, 0, false, pool);
            assert_eq!(maps.ranges[&0x10000].1, Backing::Unknown);
            assert_eq!(
                maps.release_rejection(Some((0x80000, 0x84000)), false, true),
                Some(Fallback::ReleaseHistoryIncomplete)
            );
        }
    }

    #[test]
    fn repeated_checked_releases_keep_raw_fd_candidate_offsets_and_survivors() {
        let mut maps = Mappings::startup();
        maps.replace(0x10000, 0x1c000, Backing::SharedFd(0x7c000));
        for _ in 0..2 {
            let call = maps.begin(54, [3, 0x80108015, 0, 0, 0, 0]);
            assert_eq!(
                maps.release_complete(Some((0x80000, 0x84000)), true, false, call),
                Invalidation::Range(0x14000, 0x18000, false)
            );
            assert_eq!(
                maps.ranges.get(&0x10000),
                Some(&(0x1c000, Backing::SharedFd(0x7c000)))
            );
        }
    }

    #[test]
    fn fallback_subreasons_classify_every_release_and_loader_rejection() {
        let range = Some((0x80000, 0x84000));
        let mut maps = Mappings::startup();
        assert_eq!(maps.release_rejection(range, false, true), None);
        assert_eq!(
            maps.release_rejection(range, true, true),
            Some(Fallback::ReleaseFailed)
        );
        assert_eq!(
            maps.release_rejection(range, false, false),
            Some(Fallback::ReleaseConcurrent)
        );
        assert_eq!(
            maps.release_rejection(None, false, true),
            Some(Fallback::ReleaseMissingRange)
        );
        maps.replace(0x10000, 0x14000, Backing::SharedUnknown);
        assert_eq!(
            maps.release_rejection(range, false, true),
            Some(Fallback::ReleaseBlockingInterval)
        );
        maps.forget();
        assert_eq!(
            maps.release_rejection(range, false, true),
            Some(Fallback::ReleaseHistoryIncomplete)
        );
        for code in [594, 595] {
            for failed in [false, true] {
                for case in 0..6 {
                    let mut r = loader_record(code, &[]);
                    if case == 2 {
                        r.flags |= xi_abi::XI_DYNLIB_FULL;
                    }
                    if case == 3 {
                        r.sequence += 1;
                    }
                    let expected = match case {
                        0 if failed => Some(Fallback::DynlibErrorWithoutRecord),
                        0 => Some(Fallback::DynlibMissingRecord),
                        1 => Some(Fallback::DynlibRestart),
                        2 => Some(Fallback::DynlibOverflow),
                        3 => Some(Fallback::DynlibMismatch),
                        4 => Some(Fallback::DynlibConcurrent),
                        _ => None,
                    };
                    assert_eq!(
                        checked_dynlib_record(
                            if case == 0 { None } else { Some(&r) },
                            code as u64,
                            9,
                            failed,
                            case == 1,
                            case != 4
                        )
                        .err(),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn fallback_subreason_counters_have_stable_ids_and_reset() {
        let counters = Counters::new();
        for (i, detail) in [
            Fallback::ReleaseFailed,
            Fallback::ReleaseConcurrent,
            Fallback::ReleaseHistoryIncomplete,
            Fallback::ReleaseMissingRange,
            Fallback::ReleaseBlockingInterval,
            Fallback::DynlibErrorWithoutRecord,
            Fallback::DynlibRestart,
            Fallback::DynlibOverflow,
            Fallback::DynlibMismatch,
            Fallback::DynlibMissingRecord,
            Fallback::DynlibConcurrent,
            Fallback::DynlibBacking,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(xi_abi::XI_MEM_RELEASE_FAILED + i as u64, 48 + detail as u64);
            counters.fallback(detail);
        }
        assert_eq!(counters.fallback_snapshot(), [1; FALLBACKS]);
        assert_eq!(counters.snapshot(), [0; 3]); // detail counters never inflate totals
        counters.reset();
        assert_eq!(counters.fallback_snapshot(), [0; FALLBACKS]);
    }

    #[test]
    fn release_invalidates_only_token_aliases_splits_provenance_and_revokes_links() {
        for checked in [false, true] {
            let (vm, mut cpu, mut policy) = dmem_fixture();
            let args = release_args(&vm, checked, 0x80000, 0x4000);
            let call = policy.mapping_begin(54, args);
            let snapshot = ReleaseSnapshot::read(&vm, args[2]).unwrap();
            // Model the native kernel's write/revoke without x86jit SMC hooks.
            unsafe {
                *vm.mem.host_base().add(0x4001).cast_mut() = 2;
            }
            super::apply_release(&vm, args, Some(&snapshot), false, call, &mut policy);
            assert_eq!(policy.full, 0);
            assert_eq!(
                policy.ranges,
                [(0x4000, 0x8000, false), (0x24000, 0x28000, false)]
            );
            assert!(!cached(&vm, 0x4000));
            assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
            assert_eq!(policy.pages.child_code_pages(), [0x8000, 0xc000]);
            run(&vm, &mut cpu, 0xc000);
            assert_eq!(cpu.reg(Reg::Rax), 2); // stale incoming link was revoked
            let maps = policy.mappings.lock().unwrap();
            assert_eq!(
                maps.ranges.get(&0x20000),
                Some(&(0x24000, Backing::Dmem(0x7c000)))
            );
            assert_eq!(
                maps.ranges.get(&0x28000),
                Some(&(0x2c000, Backing::Dmem(0x84000)))
            );
            assert_eq!(
                maps.ranges.get(&0x4000),
                if checked {
                    None
                } else {
                    Some(&(0x8000, Backing::SharedFd(0x80000)))
                }
            );
        }
    }

    #[test]
    fn release_falls_back_for_lost_history_errors_bad_reads_races_and_unknown_offsets() {
        for checked in [false, true] {
            for case in 0..10 {
                let (vm, _, mut policy) = dmem_fixture();
                let mut args = release_args(&vm, checked, 0x80000, 0x4000);
                if case == 0 {
                    let mut maps = policy.mappings.lock().unwrap();
                    complete(&mut maps, 548, [0; 6], 0, false);
                }
                if case == 2 {
                    args[2] = 0x40000;
                }
                if case == 6 {
                    args = release_args(&vm, checked, u64::MAX - 0x3fff, 0x8000);
                }
                if case == 7 {
                    args = release_args(&vm, checked, 0x80001, 0x4000);
                }
                if case == 9 {
                    args = release_args(&vm, checked, 0x80000, 0);
                }
                if case == 8 {
                    // A successful shared fd map without a usable offset.
                    policy.mappings.lock().unwrap().replace(
                        0x10000,
                        0x14000,
                        Backing::SharedUnknown,
                    );
                }
                let call = policy.mapping_begin(54, args);
                let snapshot = ReleaseSnapshot::read(&vm, args[2]);
                if case == 3 {
                    vm.write_bytes(args[2], &0x84000u64.to_le_bytes()).unwrap();
                }
                if case == 4 {
                    args[2] = 0x40000;
                } // failed post-read
                if case == 5 {
                    let mut maps = policy.mappings.lock().unwrap();
                    let sibling = maps.begin(74, [0; 6]);
                    maps.complete(74, [0; 6], 22, true, sibling);
                }
                super::apply_release(&vm, args, snapshot.as_ref(), case == 1, call, &mut policy);
                assert_eq!(policy.full, 1, "checked={checked}, case={case}");
                assert!(policy.ranges.is_empty());
                assert!(!cached(&vm, 0x4000) && !cached(&vm, 0x8000));
            }
        }
    }

    #[test]
    fn ordinary_release_noop_cannot_hide_a_surviving_other_pool_alias() {
        let (vm, _, mut policy) = dmem_fixture();
        let args = release_args(&vm, false, 0x80000, 0x4000);
        let snapshot = ReleaseSnapshot::read(&vm, args[2]);
        let call = policy.mapping_begin(54, args);
        super::apply_release(&vm, args, snapshot.as_ref(), false, call, &mut policy);
        policy.ranges.clear();
        // A wrong-pool ordinary release was a no-op. Observe a new W mapping
        // of those bytes and change W: the surviving X must still be included.
        apply(
            &vm,
            628,
            [0, 0x4000, 0, 3, 0, 0x80000],
            0x10000,
            false,
            None,
            &mut policy,
        );
        policy.ranges.clear();
        apply(
            &vm,
            74,
            [0x10000, 0x4000, 1, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 0);
        assert_eq!(
            policy.ranges,
            [
                (0x4000, 0x8000, false),
                (0x10000, 0x14000, false),
                (0x24000, 0x28000, false)
            ]
        );
    }

    #[test]
    fn release_includes_raw_fd_candidates_and_handles_empty_and_adjacent_alias_sets() {
        for checked in [false, true] {
            let mut maps = Mappings::startup();
            complete(
                &mut maps,
                477,
                [0, 0xc000, 3, 1, 9, 0x7c000],
                0x10000,
                false,
            );
            complete(
                &mut maps,
                628,
                [0, 0x4000, 0, 3, 0, 0x80000],
                0x18000,
                false,
            );
            let args = [3, if checked { 0x80108015 } else { 0x80108002 }, 0, 0, 0, 0];
            let call = maps.begin(54, args);
            assert_eq!(
                maps.release_complete(Some((0x80000, 0x84000)), checked, false, call),
                Invalidation::Range(0x14000, 0x1c000, false)
            );
        }
        let mut maps = Mappings::startup();
        let args = [3, 0x80108002, 0, 0, 0, 0];
        let call = maps.begin(54, args);
        assert_eq!(
            maps.release_complete(Some((0x80000, 0x84000)), false, false, call),
            Invalidation::None
        );
    }

    #[test]
    fn dmem_writable_view_changes_revoke_only_overlapping_executable_alias_bytes_and_links() {
        for code in [73, 74, 75, 379, 477, 628] {
            for failed in [false, true] {
                let (vm, mut cpu, mut policy) = dmem_fixture();
                // Model a kernel-visible write through W, bypassing x86jit's SMC
                // callback and alias registrations, just as native guest aliases do.
                unsafe {
                    *(vm.mem.host_base().add(0x4001) as *mut u8) = 2;
                }
                let args = match code {
                    477 => private_args(0x24000, 1),
                    628 => [0x24000, 0x4000, 0, 3, 0x11, 0xa0000],
                    _ => [0x24001, 1, 1, 0, 0, 0],
                };
                apply(
                    &vm,
                    code,
                    args,
                    if failed { 12 } else { 0x24000 },
                    failed,
                    None,
                    &mut policy,
                );
                assert_eq!(policy.full, 0, "code {code}, failed {failed}");
                let size = if code == 75 { 0x1000 } else { 0x4000 };
                assert_eq!(
                    policy.ranges,
                    [
                        (0x4000, 0x4000 + size, false),
                        (0x24000, 0x24000 + size, false)
                    ]
                );
                assert!(!cached(&vm, 0x4000));
                assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
                assert_eq!(policy.pages.child_code_pages(), [0x8000, 0xc000]);
                run(&vm, &mut cpu, 0xc000);
                assert_eq!(cpu.reg(Reg::Rax), 2);
            }
        }
    }

    #[test]
    fn dmem_splits_replacements_and_unmaps_keep_token_coordinates_and_live_aliases() {
        let mut maps = Mappings::startup();
        complete(&mut maps, 628, [0, 0xc000, 0, 3, 1, 0x80000], 0x4000, false);
        complete(
            &mut maps,
            628,
            [0, 0xc000, 0, 3, 1, 0x80000],
            0x20000,
            false,
        );
        assert_eq!(
            complete(&mut maps, 73, [0x8000, 1, 0, 0, 0, 0], 0, false),
            Invalidation::Ranges(vec![(0x8000, 0xc000, false), (0x24000, 0x28000, false)])
        );
        assert_eq!(maps.ranges[&0xc000], (0x10000, Backing::Dmem(0x88000)));
        assert_eq!(
            complete(&mut maps, 74, [0x2a000, 1, 0, 0, 0, 0], 0, false),
            Invalidation::Ranges(vec![(0xc000, 0x10000, false), (0x28000, 0x2c000, false)])
        );
        // The removed X page is no longer an alias of W's middle page.
        assert_eq!(
            complete(&mut maps, 74, [0x24000, 1, 0, 0, 0, 0], 0, false),
            Invalidation::Range(0x24000, 0x28000, false)
        );
        // A failed unmap might leave survivors; their alias identity is retained.
        complete(&mut maps, 73, [0xc000, 1, 0, 0, 0, 0], 12, true);
        assert!(matches!(
            complete(&mut maps, 74, [0x28000, 1, 0, 0, 0, 0], 0, false),
            Invalidation::Ranges(_)
        ));
        complete(&mut maps, 477, private_args(0xc000, 0x4000), 0xc000, false);
        assert_eq!(
            complete(&mut maps, 74, [0x28000, 1, 0, 0, 0, 0], 0, false),
            Invalidation::Range(0x28000, 0x2c000, false)
        );
    }

    #[test]
    fn raw_shared_fd_maps_are_possible_dmem_aliases_without_fd_identity_assumptions() {
        let (vm, mut cpu, mut policy) = dmem_fixture();
        // Reuse the same fd with different contents/offsets. Ordinary shared fd
        // maps may be dmem even without 0x800000; unrelated offsets stay cached.
        for (va, offset) in [(0x4000, 0x80000), (0x8000, 0xa0000)] {
            apply(
                &vm,
                477,
                [0, 0x4000, 5, 1, 9, offset],
                va,
                false,
                None,
                &mut policy,
            );
            run(&vm, &mut cpu, va);
        }
        policy.ranges.clear();
        apply(
            &vm,
            74,
            [0x24000, 1, 1, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 0);
        assert!(!cached(&vm, 0x4000));
        assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
        assert_eq!(
            policy.ranges,
            [(0x4000, 0x8000, false), (0x24000, 0x28000, false)]
        );
        // A change through the unidentified file still uses the shared fallback.
        apply(
            &vm,
            74,
            [0x4000, 1, 1, 0, 0, 0],
            0,
            false,
            None,
            &mut policy,
        );
        assert_eq!(policy.full, 1);
    }

    #[test]
    fn startup_images_stack_and_private_flexible_are_private_but_lost_history_is_unknown() {
        let mut maps = Mappings::startup();
        for code in [73, 74, 75, 379] {
            assert!(matches!(
                complete(&mut maps, code, [0x10000, 0x4000, 1, 0, 0, 0], 0, false),
                Invalidation::Range(..)
            ));
        }
        for code in [594, 595, 599] {
            assert!(matches!(
                complete(&mut maps, code, [0; 6], 0, false),
                Invalidation::Full(_)
            ));
            assert_eq!(
                complete(&mut maps, 74, [0x10000, 1, 1, 0, 0, 0], 0, false),
                Invalidation::Range(0x10000, 0x14000, false)
            );
        }
        complete(&mut maps, 548, [0; 6], 0, false);
        assert_eq!(
            complete(&mut maps, 74, [0x10000, 1, 1, 0, 0, 0], 0, false),
            Invalidation::Full(FullReason::UnknownMapping)
        );
        // Reobserved private flexible memory restores local precision.
        complete(
            &mut maps,
            477,
            private_args(0x10000, 0x4000),
            0x10000,
            false,
        );
        assert_eq!(
            complete(&mut maps, 74, [0x10000, 1, 1, 0, 0, 0], 0, false),
            Invalidation::Range(0x10000, 0x14000, false)
        );
        // Reobserving W alone cannot account for unknown X created by batch.
        complete(
            &mut maps,
            628,
            [0, 0x4000, 0, 3, 1, 0x80000],
            0x20000,
            false,
        );
        assert_eq!(
            complete(&mut maps, 74, [0x20000, 1, 1, 0, 0, 0], 0, false),
            Invalidation::Full(FullReason::UnknownMapping)
        );
    }

    #[test]
    fn concurrent_calls_and_failed_fixed_maps_cannot_restore_an_incomplete_alias_inventory() {
        for reverse in [false, true] {
            let mut maps = Mappings::startup();
            let args = [0, 0x4000, 0, 3, 1, 0x80000];
            let a = maps.begin(628, args);
            let b = maps.begin(628, args);
            let mut calls = [(0x4000, a), (0x20000, b)];
            if reverse {
                calls.reverse();
            }
            for (va, call) in calls {
                maps.complete(628, args, va, false, call);
            }
            complete(&mut maps, 628, args, 0x28000, false);
            assert_eq!(
                complete(&mut maps, 74, [0x28000, 1, 1, 0, 0, 0], 0, false),
                Invalidation::Full(FullReason::UnknownMapping)
            );
        }
        let mut maps = Mappings::startup();
        complete(&mut maps, 628, [0, 0x4000, 0, 3, 1, 0x80000], 0x4000, false);
        complete(&mut maps, 477, private_args(0x4000, 1), 12, true);
        complete(
            &mut maps,
            628,
            [0, 0x4000, 0, 3, 1, 0x80000],
            0x20000,
            false,
        );
        assert_eq!(
            complete(&mut maps, 74, [0x20000, 1, 1, 0, 0, 0], 0, false),
            Invalidation::Full(FullReason::UnknownMapping)
        );
    }

    #[test]
    fn failed_blockpool_calls_do_not_erase_dmem_aliases_at_the_rejected_address() {
        for code in [654, 655] {
            let (vm, mut cpu, mut policy) = dmem_fixture();
            // Valid block geometry, wrong backing: the kernel refuses this
            // request without turning the direct mapping into a pool mapping.
            apply(
                &vm,
                code,
                [0, 0x10000, 0, 3, 0, 0],
                22,
                true,
                None,
                &mut policy,
            );
            assert_eq!(policy.full, 1);
            for addr in [0x4000, 0x8000, 0xc000] {
                run(&vm, &mut cpu, addr);
            }
            policy.ranges.clear();
            apply(
                &vm,
                74,
                [0x24000, 1, 1, 0, 0, 0],
                0,
                false,
                None,
                &mut policy,
            );
            assert_eq!(policy.full, 1);
            assert_eq!(
                policy.ranges,
                [(0x4000, 0x8000, false), (0x24000, 0x28000, false)]
            );
            assert!(!cached(&vm, 0x4000));
            assert!(cached(&vm, 0x8000) && cached(&vm, 0xc000));
        }
    }

    #[test]
    fn every_full_fallback_has_one_stable_report_reason() {
        let counters = Counters::new();
        for (i, (code, args, reason)) in [
            (594, [0; 6], FullReason::DynlibLoad),
            (595, [0; 6], FullReason::DynlibUnload),
            (599, [0; 6], FullReason::DynlibRelocate),
            (548, [0; 6], FullReason::Batch),
            (479, [0; 6], FullReason::Truncate),
            (480, [0; 6], FullReason::Ftruncate),
            (5, [0, 0x400, 0, 0, 0, 0], FullReason::OpenTrunc),
            (54, [3, 0x80108002, 0, 0, 0, 0], FullReason::DmemRelease),
            (74, [0x8000, 1, 0, 0, 0, 0], FullReason::SharedMapping),
            (74, [0x10000, 1, 0, 0, 0, 0], FullReason::UnknownMapping),
            (477, private_args(0x8000, 1), FullReason::FixedShared),
            (477, private_args(0x10000, 1), FullReason::FixedUnknown),
            (74, [u64::MAX, 1, 0, 0, 0, 0], FullReason::BadArgsOrPartial),
            (195, [3, 0, 0, 0, 0, 0], FullReason::StackLimit),
        ]
        .into_iter()
        .enumerate()
        {
            for failed in [false, true] {
                let mut maps = Mappings::default();
                maps.replace(0x8000, 0xc000, Backing::SharedUnknown);
                let invalidation = complete(&mut maps, code, args, args[0], failed);
                assert_eq!(invalidation, Invalidation::Full(reason));
                assert_eq!(
                    xi_abi::XI_MEM_LOCAL_FULL_DYNLIB_LOAD + i as u64,
                    33 + reason as u64
                );
                counters.reason(reason);
                counters.record(0, u64::MAX);
            }
        }
        assert_eq!(counters.reason_snapshot(), [2; REASONS]);
        assert_eq!(counters.snapshot(), [2 * REASONS as u64, 0, 0]);
        counters.reset();
        assert_eq!(counters.reason_snapshot(), [0; REASONS]);
        assert_eq!(counters.snapshot(), [0; 3]);
    }

    #[test]
    fn setrlimit_other_resources_do_not_change_mappings() {
        for resource in [0, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, u64::MAX] {
            let args = [resource, 0, 0, 0, 0, 0];
            assert!(!changes(195, args));
            for failed in [false, true] {
                assert_eq!(
                    complete(&mut Mappings::startup(), 195, args, 0, failed),
                    Invalidation::None
                );
            }
        }
    }

    #[test]
    fn invalidation_counters_count_calls_and_rounded_range_bytes_only() {
        let counters = Counters::new();
        counters.record(0, u64::MAX);
        counters.record(0x4000, 0x8000);
        counters.record(0xc000, 0x10000);
        assert_eq!(counters.snapshot(), [1, 2, 0x8000]);
        eprintln!("local_full_invalidations=1 local_range_invalidations=2 local_range_bytes_invalidated=32768");
        counters.reset();
        assert_eq!(counters.snapshot(), [0; 3]);
    }
}
