// SPDX-License-Identifier: BSD-2-Clause
//! Checked v1 MAP translation with adjacent ranges, aliases and partial ATTR/UNMAP.
use crate::Fault;
use std::collections::BTreeMap;
use std::sync::Arc;

pub const GPU_READ: u32 = 0x10;
pub const GPU_WRITE: u32 = 0x20;
const VA_END: u64 = 1 << 40;

/// Injected transport backing. Check must validate the entire backing extent before
/// access; writes are synchronous and visible through aliases when they return.
/// The transport must serialize region replacement against this borrowed service.
pub trait Backing {
    /// A submit boundary, before any input freshness query.
    fn submit_ingress(&mut self) -> Result<(), crate::Fault> {
        Ok(())
    }
    /// Completed memory acquire/control dependency, including a GPU producer
    /// that transitively acquired CPU writes through its own submission/wait.
    /// Notify after the successful memory observation, before later input queries.
    /// GPU publications, cache barriers and CE/DE counters are not CPU acquires.
    fn cpu_memory_wait(&self) {}
    /// Retain destination ownership until observed device completion.
    fn begin_gpu_write(
        &self,
        _spans: &[(u32, u64, usize)],
    ) -> Option<opgpu_vhost::write_tracking::GpuWriteGuard> {
        None
    }

    /// Validate all physical fragments before a CPU snapshot reads any bytes.
    /// DrawBacking implements the single pending-output barrier here.
    fn guard_read(&self, _id: u32, _offset: u64, _len: usize) -> Result<(), String> {
        Ok(())
    }

    fn gpu_publication(&self) -> bool {
        false
    }

    /// Complete current shared-file table, for exact import rebinding. None
    /// means this backing has no import capability. Metadata is a cache key,
    /// never an alternative to checked MAP translation.
    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        None
    }

    /// Optional owned shared-file range. This is a physical capability only;
    /// callers must still resolve the complete VA range through Mappings.
    fn shared_region(
        &self,
        _id: u32,
        _offset: u64,
        _len: usize,
    ) -> Option<opgpu_vulkan::SharedRegion> {
        None
    }

    /// Optional direct-store capability. Wrappers that maintain CPU-side
    /// write bookkeeping must refuse ranges whose stores cannot bypass it.
    fn shared_write_region(
        &self,
        id: u32,
        offset: u64,
        len: usize,
    ) -> Result<opgpu_vulkan::SharedRegion, &'static str> {
        self.shared_region(id, offset, len)
            .ok_or("backing_range_unavailable")
    }

    /// Submit-local producer provenance, independent of pending GPU RAM writes.
    /// Revalidation proves no CPU acquire or overlapping host mutation since LOAD.
    /// Never certifies RAM contents; unknown/off/check sources return None.
    /// Capturing an optional retention proof must not force a tracker harvest.
    fn gpu_input_epoch(&self, _spans: &[(u32, u64, usize)]) -> Option<(u64, u64)> {
        None
    }

    /// Revalidate producer provenance against overlapping external mutations.
    /// A backing may conservatively revoke on any mutation; None is unknown.
    fn gpu_input_unchanged(&self, epoch: (u64, u64), spans: &[(u32, u64, usize)]) -> Option<bool> {
        self.gpu_input_epoch(spans).map(|current| current == epoch)
    }

    fn revision(&self) -> Option<u64> {
        None
    }
    /// Complete physical changes since a revision; None requires a fresh scan.
    fn changes_since(&self, _revision: u64) -> Option<Vec<(u32, u64, u64)>> {
        None
    }

    /// Monotonically changing generation covering ordered writes to every byte.
    /// External CPU writes require submit_ingress / cpu_memory_wait ordering;
    /// writes racing GPU execution need not change the token within that interval.
    /// None means no proof is available: callers must read again.
    fn generation(&self, _id: u32, _offset: u64, _len: usize) -> Result<Option<u64>, String> {
        Ok(None)
    }
    /// Refresh cached bytes without replacing equal bytes. Backings with direct
    /// access can avoid both a temporary allocation and unchanged-page copies.
    fn read_changed(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<bool, String> {
        let mut bytes = vec![0; out.len()];
        self.read(id, offset, &mut bytes)?;
        let changed = bytes != out;
        if changed {
            out.copy_from_slice(&bytes);
        }
        Ok(changed)
    }

    fn check(&self, id: u32, offset: u64, len: usize, write: bool) -> Result<(), String>;
    fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String>;
    fn write(&mut self, id: u32, offset: u64, data: &[u8]) -> Result<(), String>;
    /// Observe one complete fence/queue-pointer scalar with acquire semantics.
    /// Concurrent shared-memory backings must override this serialized default.
    fn read_acquire(&self, spans: &[(u32, u64, usize)], out: &mut [u8]) -> Result<(), String> {
        let mut at = 0;
        for &(id, off, n) in spans {
            self.read(id, off, &mut out[at..at + n])?;
            at += n;
        }
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
        Ok(())
    }
    /// Publish a fence scalar after all preceding writes. Shared-memory transports
    /// must store the complete aligned scalar with release semantics: publishing
    /// its low bytes early lets a polling producer recycle the destination while
    /// the remaining bytes are still being written. The default is for serialized
    /// backings (such as replay's PageImages), without concurrent readers.
    fn write_release(&mut self, spans: &[(u32, u64, usize)], data: &[u8]) -> Result<(), String> {
        self.publish()?;
        let mut at = 0;
        for &(id, off, n) in spans {
            self.write(id, off, &data[at..at + n])?;
            at += n;
        }
        Ok(())
    }
    /// Flush any transport-specific caches before a LABEL can be published.
    fn publish(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Map {
    pub va: u64,
    pub size: u64,
    pub attr: u32,
    pub backing: u32,
    pub backing_offset: u64,
}

type AliasEntry = ((u32, u64, usize), Vec<(u64, u64)>);
const ALIAS_CACHE_ENTRIES: usize = 16;
const ALIAS_CACHE_RANGES: usize = 4096;
type PhysicalAliasEntry = (u32, Vec<(u32, u64, u64)>, Vec<(u64, u64)>);
type SpanKey = (u32, u64, u64, u32);
#[derive(Default)]
struct SpanCache {
    entries: std::collections::VecDeque<(SpanKey, Vec<(u32, u64, usize)>)>,
    bytes: usize,
}
impl SpanCache {
    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
    fn insert(&mut self, key: SpanKey, spans: &[(u32, u64, usize)]) {
        let bytes = std::mem::size_of_val(spans);
        const BUDGET: usize = 8 * 1024 * 1024;
        if bytes > BUDGET {
            return;
        }
        while self.entries.len() >= 128 || self.bytes + bytes > BUDGET {
            let (_, old) = self.entries.pop_front().unwrap();
            self.bytes -= std::mem::size_of_val(old.as_slice());
        }
        self.bytes += bytes;
        self.entries.push_back((key, spans.to_vec()));
    }
}
#[derive(Default)]
pub struct Mappings {
    // Concurrent lane readers retain immutable Arc tables, not lock guards.
    // MAP controls still require exclusive &mut access after all lanes drain;
    // this also serializes alias-cache invalidation with table mutation. The
    // metadata read lock never encloses guest backing access or Vulkan work.
    contexts: std::sync::RwLock<BTreeMap<u32, Arc<Vec<Map>>>>,
    // Pure MAP metadata, never backing contents or generations. At most 1 MiB
    // of ranges; every successful table mutation invalidates the whole cache.
    alias_cache: std::sync::Mutex<std::collections::VecDeque<AliasEntry>>,
    physical_alias_cache: std::sync::Mutex<std::collections::VecDeque<PhysicalAliasEntry>>,
    span_cache: std::sync::Mutex<SpanCache>,
}

fn end(va: u64, size: u64) -> Result<u64, Fault> {
    va.checked_add(size)
        .filter(|&e| size != 0 && e <= VA_END)
        .ok_or_else(|| Fault::address(va, size, "empty, overflowing or non-40-bit GPU range"))
}

fn merge_ranges(ranges: &mut Vec<(u64, u64)>) {
    ranges.sort_unstable();
    let mut output: Vec<(u64, u64)> = Vec::new();
    for &(lo, hi) in ranges.iter() {
        if let Some(last) = output.last_mut().filter(|last| lo <= last.1) {
            last.1 = last.1.max(hi);
        } else {
            output.push((lo, hi));
        }
    }
    *ranges = output;
}
impl Mappings {
    /// Checked physical read layout for IB diagnostics. Uses exactly the same
    /// translation and fragment boundaries as `read`; contains no host pointers.
    pub fn read_segments(
        &self,
        ctx: u32,
        va: u64,
        len: usize,
    ) -> Result<Vec<(u32, u64, usize)>, Fault> {
        self.spans(ctx, va, len as u64, GPU_READ)
    }
    pub(crate) fn write_segments(
        &self,
        ctx: u32,
        va: u64,
        len: usize,
    ) -> Result<Vec<(u32, u64, usize)>, Fault> {
        self.spans(ctx, va, len as u64, GPU_WRITE)
    }
    /// Immutable MAPs for constructing an executor-owned device-address mirror.
    pub fn entries(&self, ctx: u32) -> Result<Arc<Vec<Map>>, Fault> {
        self.contexts
            .read()
            .unwrap()
            .get(&ctx)
            .cloned()
            .ok_or(Fault::NoContext(ctx))
    }

    /// Retaining the immutable table also makes MAP cache validation constant
    /// time until the next mutation (which then uses Arc's copy-on-write path).
    pub(crate) fn shared_entries(&self, ctx: u32) -> Result<Arc<Vec<Map>>, Fault> {
        self.contexts
            .read()
            .unwrap()
            .get(&ctx)
            .cloned()
            .ok_or(Fault::NoContext(ctx))
    }

    /// Owned per-context MAP snapshot for a cancellable, read-only scanout job.
    pub fn snapshot(&self, ctx: u32) -> Self {
        Self {
            alias_cache: Default::default(),
            physical_alias_cache: Default::default(),
            span_cache: Default::default(),
            contexts: self
                .contexts
                .read()
                .unwrap()
                .get(&ctx)
                .map(|maps| (ctx, maps.clone()))
                .into_iter()
                .collect::<BTreeMap<_, _>>()
                .into(),
        }
    }
    pub fn create(&mut self, ctx: u32) -> Result<(), Fault> {
        if self.contexts.get_mut().unwrap().contains_key(&ctx) {
            return Err(Fault::BadMessage("context already exists".into()));
        }
        self.alias_cache.get_mut().unwrap().clear();
        self.physical_alias_cache.get_mut().unwrap().clear();
        self.span_cache.get_mut().unwrap().clear();
        self.contexts
            .get_mut()
            .unwrap()
            .insert(ctx, Arc::new(Vec::new()));
        Ok(())
    }
    pub fn destroy(&mut self, ctx: u32) -> Result<(), Fault> {
        self.contexts
            .get_mut()
            .unwrap()
            .remove(&ctx)
            .ok_or(Fault::NoContext(ctx))?;
        self.alias_cache.get_mut().unwrap().clear();
        self.physical_alias_cache.get_mut().unwrap().clear();
        self.span_cache.get_mut().unwrap().clear();
        Ok(())
    }
    pub fn map(&mut self, ctx: u32, map: Map) -> Result<(), Fault> {
        let maps = self
            .contexts
            .get_mut()
            .unwrap()
            .get_mut(&ctx)
            .ok_or(Fault::NoContext(ctx))?;
        let stop = end(map.va, map.size)?;
        map.backing_offset
            .checked_add(map.size)
            .ok_or_else(|| Fault::address(map.va, map.size, "backing offset overflow"))?;
        let index = maps.partition_point(|m| m.va < map.va);
        if index
            .checked_sub(1)
            .is_some_and(|i| maps[i].va + maps[i].size > map.va)
            || maps.get(index).is_some_and(|m| m.va < stop)
        {
            return Err(Fault::address(map.va, map.size, "overlapping MAP"));
        }
        Arc::make_mut(maps).insert(index, map);
        self.alias_cache.get_mut().unwrap().clear();
        self.physical_alias_cache.get_mut().unwrap().clear();
        self.span_cache.get_mut().unwrap().clear();
        Ok(())
    }

    // Resolve the complete access before touching any bytes. In particular, a
    // missing/protected second MAP must not leave half of an eight-byte label.
    fn spans(
        &self,
        ctx: u32,
        va: u64,
        len: u64,
        permission: u32,
    ) -> Result<Vec<(u32, u64, usize)>, Fault> {
        // Repeated large attachment/import/dependency ranges otherwise walk
        // thousands of unchanged MAPs per draw. This caches authority/layout
        // only; every caller still checks backing extents, guards and contents.
        // Tiny dynamic shader reads keep their direct binary-search path.
        let cacheable = len >= 64 * 1024;
        let key = (ctx, va, len, permission);
        if cacheable {
            if let Some((_, spans)) = self
                .span_cache
                .lock()
                .unwrap()
                .entries
                .iter()
                .find(|(k, _)| *k == key)
            {
                return Ok(spans.clone());
            }
        }
        let contexts = self.contexts.read().unwrap();
        let maps = contexts.get(&ctx).ok_or(Fault::NoContext(ctx))?;
        let stop = end(va, len)?;
        let mut pos = va;
        let mut spans = Vec::new();
        while pos < stop {
            // MAPs are sorted and non-overlapping. A binary search avoids
            // quadratic scans for the compositor's tens of thousands of 4-KiB
            // fragments; every adjacent span is still checked before access.
            let index = maps.partition_point(|m| m.va <= pos);
            let m = index
                .checked_sub(1)
                .and_then(|i| maps.get(i))
                .filter(|m| pos < m.va + m.size)
                .ok_or_else(|| Fault::address(pos, stop - pos, "unmapped"))?;
            if m.attr & permission != permission {
                return Err(Fault::address(pos, stop - pos, "GPU permission denied"));
            }
            let n = (m.va + m.size).min(stop) - pos;
            let n =
                usize::try_from(n).map_err(|_| Fault::address(pos, n, "host extent overflow"))?;
            spans.push((m.backing, m.backing_offset + (pos - m.va), n));
            pos += n as u64;
        }
        if cacheable {
            self.span_cache.lock().unwrap().insert(key, &spans);
        }
        Ok(spans)
    }

    fn change(&mut self, ctx: u32, va: u64, size: u64, attr: Option<u32>) -> Result<(), Fault> {
        self.spans(ctx, va, size, 0)?;
        let stop = end(va, size)?;
        let maps = self.contexts.get_mut().unwrap().get_mut(&ctx).unwrap();
        let mut changed = Vec::new();
        for m in maps.iter() {
            let lo = va.max(m.va);
            let hi = stop.min(m.va + m.size);
            if lo >= hi {
                changed.push(m.clone());
                continue;
            }
            let slice = |a, b, prot| Map {
                va: a,
                size: b - a,
                attr: prot,
                backing: m.backing,
                backing_offset: m.backing_offset + (a - m.va),
            };
            if m.va < lo {
                changed.push(slice(m.va, lo, m.attr));
            }
            if let Some(prot) = attr {
                changed.push(slice(lo, hi, prot));
            }
            if hi < m.va + m.size {
                changed.push(slice(hi, m.va + m.size, m.attr));
            }
        }
        *maps = Arc::new(changed);
        self.alias_cache.get_mut().unwrap().clear();
        self.physical_alias_cache.get_mut().unwrap().clear();
        self.span_cache.get_mut().unwrap().clear();
        Ok(())
    }
    pub fn attr(&mut self, ctx: u32, va: u64, size: u64, attr: u32) -> Result<(), Fault> {
        self.change(ctx, va, size, Some(attr))
    }
    pub fn unmap(&mut self, ctx: u32, va: u64, size: u64) -> Result<(), Fault> {
        self.change(ctx, va, size, None)
    }

    /// Address metadata only. Every MAP/ATTR/UNMAP/context mutation clears this
    /// cache; physical pending ranges name the exact publication dependencies.
    /// CPU/CP writes do not change aliases and cannot certify cached contents.
    pub(crate) fn physical_aliases(
        &self,
        ctx: u32,
        pending: &[(u32, u64, u64)],
    ) -> Result<Vec<(u64, u64)>, Fault> {
        let entries = self.entries(ctx)?;
        if pending.is_empty() {
            return Ok(Vec::new());
        }
        let mut pending = pending.to_vec();
        pending.sort_unstable();
        let mut physical: Vec<(u32, u64, u64)> = Vec::new();
        for (id, lo, hi) in pending {
            if lo >= hi {
                continue;
            }
            if let Some(last) = physical.last_mut().filter(|r| r.0 == id && lo <= r.2) {
                last.2 = last.2.max(hi);
            } else {
                physical.push((id, lo, hi));
            }
        }
        let mut cache = self.physical_alias_cache.lock().unwrap();
        if let Some((_, _, result)) = cache.iter().find(|(c, p, _)| *c == ctx && *p == physical) {
            return Ok(result.clone());
        }
        let mut result = Vec::new();
        for m in entries.iter().filter(|m| m.attr & GPU_READ != 0) {
            let end = m.backing_offset + m.size;
            let first = physical.partition_point(|&(id, _, hi)| {
                id < m.backing || id == m.backing && hi <= m.backing_offset
            });
            for &(id, lo, hi) in physical[first..]
                .iter()
                .take_while(|&&(id, lo, _)| id == m.backing && lo < end)
            {
                debug_assert_eq!(id, m.backing);
                result.push((
                    m.va + lo.max(m.backing_offset) - m.backing_offset,
                    m.va + hi.min(end) - m.backing_offset,
                ));
            }
        }
        merge_ranges(&mut result);
        // At most 32 * 4096 physical/virtual ranges, independent of guest MAP
        // size. Oversized inventories still use the checked uncached path.
        if physical.len() + result.len() <= ALIAS_CACHE_RANGES {
            if cache.len() >= 32 {
                cache.pop_front();
            }
            cache.push_back((ctx, physical, result.clone()));
        }
        Ok(result)
    }

    /// All readable VA intervals aliasing any backing byte in this range.
    /// Used to detect shader feedback from a resident colour target, including
    /// aliases at another VA and partially overlapping MAP fragments.
    pub(crate) fn read_aliases(
        &self,
        ctx: u32,
        va: u64,
        len: usize,
    ) -> Result<Vec<(u64, u64)>, Fault> {
        let key = (ctx, va, len);
        if let Some((_, aliases)) = self
            .alias_cache
            .lock()
            .unwrap()
            .iter()
            .find(|(k, _)| *k == key)
        {
            return Ok(aliases.clone());
        }
        let mut by_backing: BTreeMap<u32, Vec<(u64, u64)>> = BTreeMap::new();
        for (id, off, n) in self.spans(ctx, va, len as u64, 0)? {
            by_backing
                .entry(id)
                .or_default()
                .push((off, off + n as u64));
        }
        for ranges in by_backing.values_mut() {
            merge_ranges(ranges);
        }
        let mut result = Vec::new();
        for m in self.entries(ctx)?.iter().filter(|m| m.attr & GPU_READ != 0) {
            if let Some(ranges) = by_backing.get(&m.backing) {
                let end = m.backing_offset + m.size;
                for &(lo, hi) in ranges
                    .iter()
                    .skip(ranges.partition_point(|r| r.1 <= m.backing_offset))
                    .take_while(|r| r.0 < end)
                {
                    let lo = lo.max(m.backing_offset);
                    let hi = hi.min(end);
                    result.push((m.va + lo - m.backing_offset, m.va + hi - m.backing_offset));
                }
            }
        }
        merge_ranges(&mut result);
        if result.len() <= ALIAS_CACHE_RANGES {
            let mut cache = self.alias_cache.lock().unwrap();
            if cache.len() == ALIAS_CACHE_ENTRIES {
                cache.pop_front();
            }
            cache.push_back((key, result.clone()));
        }
        Ok(result)
    }
    pub fn read(
        &self,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        out: &mut [u8],
    ) -> Result<(), Fault> {
        self.read_as(backing, ctx, va, out, GPU_READ)
    }
    /// A compute queue's doorbell word, read by the command processor rather
    /// than by a shader: the process maps the /dev/gc doorbell page GPU-W only
    /// (Sony prot 0x22, S01), so the authority checked is GPU write.
    pub(crate) fn read_doorbell(
        &self,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        out: &mut [u8; 4],
    ) -> Result<(), Fault> {
        self.read_acquire_as(backing, ctx, va, out, GPU_WRITE)
    }
    /// Ordered scalar observation for polling labels and queue pointers.
    pub fn read_acquire(
        &self,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        out: &mut [u8],
    ) -> Result<(), Fault> {
        self.read_acquire_as(backing, ctx, va, out, GPU_READ)
    }
    fn read_acquire_as(
        &self,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        out: &mut [u8],
        permission: u32,
    ) -> Result<(), Fault> {
        if !matches!(out.len(), 4 | 8) || va & (out.len() as u64 - 1) != 0 {
            return Err(Fault::address(
                va,
                out.len() as u64,
                "unaligned or non-scalar acquire",
            ));
        }
        let spans = self.spans(ctx, va, out.len() as u64, permission)?;
        for &(id, off, n) in &spans {
            backing
                .check(id, off, n, false)
                .map_err(|s| Fault::address(va, out.len() as u64, s))?;
        }
        for &(id, off, n) in &spans {
            backing
                .guard_read(id, off, n)
                .map_err(|s| Fault::address(va, out.len() as u64, s))?;
        }
        backing
            .read_acquire(&spans, out)
            .map_err(|s| Fault::address(va, out.len() as u64, s))
    }
    fn read_as(
        &self,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        out: &mut [u8],
        permission: u32,
    ) -> Result<(), Fault> {
        let spans = self.spans(ctx, va, out.len() as u64, permission)?;
        for &(id, off, n) in &spans {
            backing
                .check(id, off, n, false)
                .map_err(|s| Fault::address(va, out.len() as u64, s))?;
        }
        for &(id, off, n) in &spans {
            backing
                .guard_read(id, off, n)
                .map_err(|e| Fault::address(va, out.len() as u64, e))?;
        }
        let len = out.len() as u64;
        let mut at = 0;
        for (id, off, n) in spans {
            backing
                .read(id, off, &mut out[at..at + n])
                .map_err(|s| Fault::address(va, len, s))?;
            at += n;
        }
        Ok(())
    }
    /// Freshly compare readable MAP spans against cached bytes. Permissions and
    /// every backing fragment are checked before updating the cache.
    pub fn read_changed(
        &self,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        out: &mut [u8],
    ) -> Result<bool, Fault> {
        let spans = self.spans(ctx, va, out.len() as u64, GPU_READ)?;
        for &(id, off, n) in &spans {
            backing
                .check(id, off, n, false)
                .map_err(|e| Fault::address(va, out.len() as u64, e))?;
        }
        for &(id, off, n) in &spans {
            backing
                .guard_read(id, off, n)
                .map_err(|e| Fault::address(va, out.len() as u64, e))?;
        }
        let len = out.len() as u64;
        let mut at = 0;
        let mut changed = false;
        for (id, off, n) in spans {
            changed |= backing
                .read_changed(id, off, &mut out[at..at + n])
                .map_err(|e| Fault::address(va, len, e))?;
            at += n;
        }
        Ok(changed)
    }

    /// Validate a complete destination without modifying guest memory.
    pub fn check_write(
        &self,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        len: usize,
    ) -> Result<(), Fault> {
        for (id, off, n) in self.spans(ctx, va, len as u64, GPU_WRITE)? {
            backing
                .check(id, off, n, true)
                .map_err(|s| Fault::address(va, len as u64, s))?;
        }
        Ok(())
    }

    /// Validate every fragment before publishing one label, including aliases and
    /// adjacent MAP entries. The backing receives the entire scalar, not fragments.
    pub fn write_release(
        &self,
        backing: &mut impl Backing,
        ctx: u32,
        va: u64,
        data: &[u8],
    ) -> Result<(), Fault> {
        let spans = self.spans(ctx, va, data.len() as u64, GPU_WRITE)?;
        for &(id, off, n) in &spans {
            backing
                .check(id, off, n, true)
                .map_err(|s| Fault::address(va, data.len() as u64, s))?;
        }
        backing
            .write_release(&spans, data)
            .map_err(|s| Fault::address(va, data.len() as u64, s))
    }

    pub fn write(
        &self,
        backing: &mut impl Backing,
        ctx: u32,
        va: u64,
        data: &[u8],
    ) -> Result<(), Fault> {
        let spans = self.spans(ctx, va, data.len() as u64, GPU_WRITE)?;
        for &(id, off, n) in &spans {
            backing
                .check(id, off, n, true)
                .map_err(|s| Fault::address(va, data.len() as u64, s))?;
        }
        let mut at = 0;
        for (id, off, n) in spans {
            backing
                .write(id, off, &data[at..at + n])
                .map_err(|s| Fault::address(va, data.len() as u64, s))?;
            at += n;
        }
        Ok(())
    }
}

/// Sparse dump page images. Offsets and backing IDs have no relation to host VAs.
#[derive(Default, Debug)]
pub struct PageImages(
    BTreeMap<u32, BTreeMap<u64, Vec<u8>>>,
    BTreeMap<(u32, u64), u64>,
    u64,
    Vec<(u64, u32, u64, u64)>,
);
static NEXT_PAGE_VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
impl PageImages {
    fn changed(&mut self, id: u32, offset: u64, stop: u64) {
        let version = NEXT_PAGE_VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.2 = version;
        self.3.push((version, id, offset, stop));
        if self.3.len() > 4096 {
            self.3.drain(..2048);
        }
        for page in offset / 16384..stop.div_ceil(16384) {
            self.1.insert((id, page), version);
        }
    }

    pub fn insert(&mut self, id: u32, offset: u64, bytes: Vec<u8>) -> Result<(), Fault> {
        let stop = offset
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| Fault::address(offset, bytes.len() as u64, "page image overflow"))?;
        let pages = self.0.entry(id).or_default();
        if bytes.is_empty()
            || pages
                .range(..=offset)
                .next_back()
                .is_some_and(|(&a, b)| a + b.len() as u64 > offset)
            || pages.range(offset..).next().is_some_and(|(&a, _)| a < stop)
        {
            return Err(Fault::BadMessage("empty or overlapping page image".into()));
        }
        pages.insert(offset, bytes);
        self.changed(id, offset, stop);
        Ok(())
    }
    fn pieces(&self, id: u32, offset: u64, len: usize) -> Result<Vec<(u64, usize, usize)>, String> {
        let stop = offset.checked_add(len as u64).ok_or("backing overflow")?;
        let pages = self.0.get(&id).ok_or("unknown backing")?;
        let mut pos = offset;
        let mut pieces = Vec::new();
        while pos < stop {
            let (&base, bytes) = pages
                .range(..=pos)
                .next_back()
                .ok_or("missing page image")?;
            let off = usize::try_from(pos - base).map_err(|_| "backing overflow")?;
            if off >= bytes.len() {
                return Err("page image hole".into());
            }
            let n = (bytes.len() - off).min((stop - pos) as usize);
            pieces.push((base, off, n));
            pos += n as u64;
        }
        Ok(pieces)
    }
}
impl Backing for PageImages {
    fn revision(&self) -> Option<u64> {
        Some(self.2)
    }
    fn changes_since(&self, revision: u64) -> Option<Vec<(u32, u64, u64)>> {
        if revision > self.2
            || self
                .3
                .first()
                .is_some_and(|c| revision < c.0 && self.3.len() >= 2048)
        {
            return None;
        }
        Some(
            self.3
                .iter()
                .filter(|c| c.0 > revision)
                .map(|c| (c.1, c.2, c.3))
                .collect(),
        )
    }

    fn generation(&self, id: u32, offset: u64, len: usize) -> Result<Option<u64>, String> {
        self.check(id, offset, len, false)?;
        Ok(self
            .1
            .range((id, offset / 16384)..(id, (offset + len as u64).div_ceil(16384)))
            .map(|(_, &v)| v)
            .max())
    }

    fn check(&self, id: u32, offset: u64, len: usize, _: bool) -> Result<(), String> {
        self.pieces(id, offset, len).map(|_| ())
    }
    fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String> {
        let mut at = 0;
        for (base, off, n) in self.pieces(id, offset, out.len())? {
            out[at..at + n].copy_from_slice(&self.0[&id][&base][off..off + n]);
            at += n;
        }
        Ok(())
    }
    fn read_changed(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<bool, String> {
        // Match the live RAM backing's compare-before-copy operation. Validate
        // every piece first so a hole cannot partially replace the snapshot.
        let pieces = self.pieces(id, offset, out.len())?;
        let mut changed = false;
        let mut at = 0;
        for (base, off, n) in pieces {
            let bytes = &self.0[&id][&base][off..off + n];
            if out[at..at + n] != *bytes {
                out[at..at + n].copy_from_slice(bytes);
                changed = true;
            }
            at += n;
        }
        Ok(changed)
    }
    fn write(&mut self, id: u32, offset: u64, data: &[u8]) -> Result<(), String> {
        let pieces = self.pieces(id, offset, data.len())?;
        let pages = self.0.get_mut(&id).ok_or("unknown backing")?;
        let mut at = 0;
        for (base, off, n) in pieces {
            pages.get_mut(&base).unwrap()[off..off + n].copy_from_slice(&data[at..at + n]);
            at += n;
        }
        self.changed(id, offset, offset + data.len() as u64);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn large_span_cache_reuses_layout_only_and_invalidates_all_authority_changes() {
        use super::*;
        let mut maps = Mappings::default();
        for ctx in [1, 2] {
            maps.create(ctx).unwrap();
            for n in 0..32 {
                maps.map(
                    ctx,
                    Map {
                        va: 4096 + n * 4096,
                        size: 4096,
                        attr: GPU_READ | GPU_WRITE,
                        backing: ctx,
                        backing_offset: n * 4096,
                    },
                )
                .unwrap();
            }
        }
        let first = maps.read_segments(1, 4096, 131072).unwrap();
        assert_eq!(first.len(), 32);
        assert_eq!(maps.read_segments(1, 4096, 131072).unwrap(), first);
        assert_eq!(maps.span_cache.lock().unwrap().entries.len(), 1);
        assert_ne!(maps.read_segments(2, 4096, 131072).unwrap(), first);
        // Cached layout still feeds current bytes, and never replaces backing
        // extent checks. CPU/CP writes require no address-cache invalidation.
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![17; 131072]).unwrap();
        for value in [17, 91] {
            pages.write(1, 0, &vec![value; 131072]).unwrap();
            let mut output = vec![0; 131072];
            maps.read(&pages, 1, 4096, &mut output).unwrap();
            assert_eq!(output, vec![value; 131072]);
        }
        let empty = PageImages::default();
        assert!(maps.read(&empty, 1, 4096, &mut vec![0; 131072]).is_err());
        maps.attr(1, 8192, 4096, GPU_WRITE).unwrap();
        assert!(maps.span_cache.lock().unwrap().entries.is_empty());
        assert!(maps.read_segments(1, 4096, 131072).is_err());
        assert_eq!(maps.write_segments(1, 4096, 131072).unwrap(), first);
        maps.unmap(1, 8192, 4096).unwrap();
        assert!(maps.read_segments(1, 4096, 131072).is_err());
        maps.map(
            1,
            Map {
                va: 8192,
                size: 4096,
                attr: GPU_READ | GPU_WRITE,
                backing: 2,
                backing_offset: 0,
            },
        )
        .unwrap();
        assert_ne!(maps.read_segments(1, 4096, 131072).unwrap(), first);
        maps.attr(1, 4096, 131072, GPU_READ | GPU_WRITE).unwrap();
        assert_ne!(maps.read_segments(1, 4096, 131072).unwrap(), first);
        let snapshot = maps.snapshot(1);
        maps.destroy(1).unwrap();
        assert!(maps.read_segments(1, 4096, 131072).is_err());
        assert!(snapshot.read_segments(1, 4096, 131072).is_ok());
        for offset in 0..256 {
            maps.read_segments(2, 4096 + offset, 65536).unwrap();
        }
        let cache = maps.span_cache.lock().unwrap();
        assert!(cache.entries.len() <= 128 && cache.bytes <= 8 * 1024 * 1024);
    }
    #[test]
    fn physical_alias_cache_exact_unions_mutations_contexts_and_bound() {
        use super::*;
        let mut maps = Mappings::default();
        for ctx in [1, 2] {
            maps.create(ctx).unwrap();
            for n in 0..100 {
                maps.map(
                    ctx,
                    Map {
                        va: 4096 + n * 64,
                        size: 32,
                        attr: GPU_READ | GPU_WRITE,
                        backing: (n % 3) as u32,
                        backing_offset: n % 5 * 32 + u64::from(ctx),
                    },
                )
                .unwrap();
            }
        }
        let pending: Vec<_> = (0..20)
            .map(|n| ((n % 3) as u32, n * 9, n * 9 + 17))
            .collect();
        for ctx in [1, 2] {
            let mut expected = Vec::new();
            for m in maps.entries(ctx).unwrap().iter() {
                for &(id, lo, hi) in &pending {
                    let lo = lo.max(m.backing_offset);
                    let hi = hi.min(m.backing_offset + m.size);
                    if id == m.backing && lo < hi {
                        expected.push((m.va + lo - m.backing_offset, m.va + hi - m.backing_offset));
                    }
                }
            }
            merge_ranges(&mut expected);
            assert_eq!(maps.physical_aliases(ctx, &pending).unwrap(), expected);
            let before = maps.physical_alias_cache.lock().unwrap().len();
            let reversed: Vec<_> = pending
                .iter()
                .rev()
                .copied()
                .chain(pending.iter().copied())
                .collect();
            assert_eq!(maps.physical_aliases(ctx, &reversed).unwrap(), expected);
            assert_eq!(
                maps.physical_alias_cache.lock().unwrap().len(),
                before,
                "exact normalized hit"
            );
        }
        maps.attr(1, 4096, 32, GPU_WRITE).unwrap();
        assert!(maps.physical_alias_cache.lock().unwrap().is_empty());
        assert!(maps
            .physical_aliases(1, &pending)
            .unwrap()
            .iter()
            .all(|r| r.0 >= 4160));
        maps.unmap(1, 4160, 32).unwrap();
        assert!(maps.physical_alias_cache.lock().unwrap().is_empty());
        for n in 0..100 {
            maps.physical_aliases(2, &[(0, n, n + 1)]).unwrap();
        }
        assert!(maps.physical_alias_cache.lock().unwrap().len() <= 32);
        maps.destroy(2).unwrap();
        assert!(maps.physical_aliases(2, &pending).is_err());
        maps.create(2).unwrap();
        assert!(maps.physical_aliases(2, &pending).unwrap().is_empty());
    }
    #[test]
    fn retained_tables_release_metadata_lock_and_keep_their_original_authority() {
        use super::*;
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            Map {
                va: 0x4000,
                size: 16,
                attr: GPU_READ | GPU_WRITE,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        let before = maps.entries(1).unwrap();
        let same = maps.entries(1).unwrap();
        assert!(Arc::ptr_eq(&before, &same));
        // A retained owner must not retain a read guard that blocks revocation.
        maps.attr(1, 0x4000, 16, GPU_READ).unwrap();
        let after = maps.entries(1).unwrap();
        assert!(!Arc::ptr_eq(&before, &after));
        assert_eq!(before[0].attr, GPU_READ | GPU_WRITE);
        assert_eq!(after[0].attr, GPU_READ);
        maps.destroy(1).unwrap();
        assert!(maps.entries(1).is_err());
        assert_eq!(before[0].size, 16);
    }
    #[test]
    fn page_images_changed_read_validates_all_pieces_before_mutation() {
        use super::*;
        let mut p = PageImages::default();
        p.insert(7, 0, vec![1; 8]).unwrap();
        p.insert(7, 8, vec![2; 8]).unwrap();
        let mut bytes = [0; 16];
        assert!(p.read_changed(7, 0, &mut bytes).unwrap());
        assert_eq!(&bytes[..8], &[1; 8]);
        assert_eq!(&bytes[8..], &[2; 8]);
        assert!(!p.read_changed(7, 0, &mut bytes).unwrap());
        let mut larger = [9; 17];
        assert!(p.read_changed(7, 0, &mut larger).is_err());
        assert_eq!(larger, [9; 17]);
    }
    use super::*;
    #[test]
    fn changed_read_validates_all_permissions_before_mutating_cached_bytes() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        let mut pages = PageImages::default();
        pages.insert(1, 0, vec![37; 32]).unwrap();
        for (va, attr, off) in [(0x4000, GPU_READ, 0), (0x4010, GPU_WRITE, 16)] {
            maps.map(
                1,
                Map {
                    va,
                    size: 16,
                    attr,
                    backing: 1,
                    backing_offset: off,
                },
            )
            .unwrap();
        }
        let mut cached = vec![0; 32];
        assert!(maps.read_changed(&pages, 1, 0x4000, &mut cached).is_err());
        assert_eq!(cached, [0; 32]);
        maps.attr(1, 0x4010, 16, GPU_READ).unwrap();
        assert!(maps.read_changed(&pages, 1, 0x4000, &mut cached).unwrap());
        assert_eq!(cached, [37; 32]);
        assert!(!maps.read_changed(&pages, 1, 0x4000, &mut cached).unwrap());
    }
    #[test]
    fn resident_aliases_include_partial_overlap_but_never_unreadable_maps() {
        let mut maps = Mappings::default();
        maps.create(2).unwrap();
        for (va, size, offset, attr) in [
            (0x4000, 32, 100, GPU_READ | GPU_WRITE),
            (0x5003, 16, 110, GPU_READ),
            (0x6000, 16, 90, GPU_READ),
            (0x7000, 32, 100, GPU_WRITE),
        ] {
            maps.map(
                2,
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
        assert_eq!(
            maps.read_aliases(2, 0x4004, 16).unwrap(),
            [(0x4004, 0x4014), (0x5003, 0x500d), (0x600e, 0x6010)]
        );
        maps.attr(2, 0x5003, 16, GPU_WRITE).unwrap();
        assert_eq!(
            maps.read_aliases(2, 0x4004, 16).unwrap(),
            [(0x4004, 0x4014), (0x600e, 0x6010)]
        );
    }
}

#[cfg(test)]
mod alias_cache_tests {
    use super::*;
    fn setup() -> Mappings {
        let mut m = Mappings::default();
        m.create(1).unwrap();
        m.map(
            1,
            Map {
                va: 4096,
                size: 8192,
                attr: GPU_READ,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        m
    }
    #[test]
    fn alias_cache_invalidates_for_maps_permissions_unmap_and_context_recreation() {
        let mut m = setup();
        assert_eq!(m.read_aliases(1, 4096, 4).unwrap(), [(4096, 4100)]);
        assert_eq!(m.read_aliases(1, 4096, 4).unwrap(), [(4096, 4100)]);
        assert_eq!(m.alias_cache.lock().unwrap().len(), 1);
        let snapshot = m.snapshot(1);
        m.map(
            1,
            Map {
                va: 16384,
                size: 4,
                attr: GPU_READ,
                backing: 1,
                backing_offset: 0,
            },
        )
        .unwrap();
        assert_eq!(
            m.read_aliases(1, 4096, 4).unwrap(),
            [(4096, 4100), (16384, 16388)]
        );
        assert_eq!(snapshot.read_aliases(1, 4096, 4).unwrap(), [(4096, 4100)]);
        m.attr(1, 16384, 4, GPU_WRITE).unwrap();
        assert_eq!(m.read_aliases(1, 4096, 4).unwrap(), [(4096, 4100)]);
        m.unmap(1, 4096, 4).unwrap();
        assert!(m.read_aliases(1, 4096, 4).is_err());
        m.destroy(1).unwrap();
        assert!(m.read_aliases(1, 4096, 4).is_err());
        m.create(1).unwrap();
        assert!(m.read_aliases(1, 4096, 4).is_err());
    }
    #[test]
    fn alias_cache_bounds_and_failed_queries_preserve_exact_results() {
        let mut m = setup();
        for i in 0..32 {
            assert_eq!(
                m.read_aliases(1, 4096 + i, 4).unwrap(),
                [(4096 + i, 4100 + i)]
            );
        }
        assert_eq!(m.alias_cache.lock().unwrap().len(), ALIAS_CACHE_ENTRIES);
        assert!(m.read_aliases(1, 0, 4).is_err());
        assert_eq!(m.alias_cache.lock().unwrap().len(), ALIAS_CACHE_ENTRIES);
        assert_eq!(m.read_aliases(1, 4096, 4).unwrap(), [(4096, 4100)]);
        // A failed MAP does not change either the table or its cached result.
        assert!(m
            .map(
                1,
                Map {
                    va: 4096,
                    size: 4,
                    attr: GPU_READ,
                    backing: 2,
                    backing_offset: 0
                }
            )
            .is_err());
        assert_eq!(m.read_aliases(1, 4096, 4).unwrap(), [(4096, 4100)]);
    }
    #[test]
    fn alias_cache_does_not_retain_oversized_results() {
        let mut m = setup();
        for i in 0..ALIAS_CACHE_RANGES {
            m.map(
                1,
                Map {
                    va: 32768 + i as u64 * 8,
                    size: 4,
                    attr: GPU_READ,
                    backing: 1,
                    backing_offset: 0,
                },
            )
            .unwrap();
        }
        assert_eq!(
            m.read_aliases(1, 4096, 4).unwrap().len(),
            ALIAS_CACHE_RANGES + 1
        );
        assert!(m.alias_cache.lock().unwrap().is_empty());
    }
}
