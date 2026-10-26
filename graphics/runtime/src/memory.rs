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
    fn check(&self, id: u32, offset: u64, len: usize, write: bool) -> Result<(), String>;
    fn read(&self, id: u32, offset: u64, out: &mut [u8]) -> Result<(), String>;
    fn write(&mut self, id: u32, offset: u64, data: &[u8]) -> Result<(), String>;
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

#[derive(Default)]
pub struct Mappings {
    contexts: BTreeMap<u32, Arc<Vec<Map>>>,
}

fn end(va: u64, size: u64) -> Result<u64, Fault> {
    va.checked_add(size)
        .filter(|&e| size != 0 && e <= VA_END)
        .ok_or_else(|| Fault::address(va, size, "empty, overflowing or non-40-bit GPU range"))
}

impl Mappings {
    /// Immutable MAPs for constructing an executor-owned device-address mirror.
    pub fn entries(&self, ctx: u32) -> Result<&[Map], Fault> {
        self.contexts
            .get(&ctx)
            .map(|v| v.as_slice())
            .ok_or(Fault::NoContext(ctx))
    }

    /// Owned per-context MAP snapshot for a cancellable, read-only scanout job.
    pub fn snapshot(&self, ctx: u32) -> Self {
        Self {
            contexts: self
                .contexts
                .get(&ctx)
                .map(|maps| (ctx, maps.clone()))
                .into_iter()
                .collect(),
        }
    }
    pub fn create(&mut self, ctx: u32) -> Result<(), Fault> {
        if self.contexts.contains_key(&ctx) {
            return Err(Fault::BadMessage("context already exists".into()));
        }
        self.contexts.insert(ctx, Arc::new(Vec::new()));
        Ok(())
    }
    pub fn destroy(&mut self, ctx: u32) -> Result<(), Fault> {
        self.contexts.remove(&ctx).ok_or(Fault::NoContext(ctx))?;
        Ok(())
    }
    pub fn map(&mut self, ctx: u32, map: Map) -> Result<(), Fault> {
        let maps = self.contexts.get_mut(&ctx).ok_or(Fault::NoContext(ctx))?;
        let stop = end(map.va, map.size)?;
        map.backing_offset
            .checked_add(map.size)
            .ok_or_else(|| Fault::address(map.va, map.size, "backing offset overflow"))?;
        if maps.iter().any(|m| map.va < m.va + m.size && m.va < stop) {
            return Err(Fault::address(map.va, map.size, "overlapping MAP"));
        }
        let maps = Arc::make_mut(maps);
        maps.push(map);
        maps.sort_by_key(|m| m.va);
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
        let maps = self.contexts.get(&ctx).ok_or(Fault::NoContext(ctx))?;
        let stop = end(va, len)?;
        let mut pos = va;
        let mut spans = Vec::new();
        while pos < stop {
            let m = maps
                .iter()
                .find(|m| m.va <= pos && pos < m.va + m.size)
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
        Ok(spans)
    }

    fn change(&mut self, ctx: u32, va: u64, size: u64, attr: Option<u32>) -> Result<(), Fault> {
        self.spans(ctx, va, size, 0)?;
        let stop = end(va, size)?;
        let maps = self.contexts.get_mut(&ctx).unwrap();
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
        Ok(())
    }
    pub fn attr(&mut self, ctx: u32, va: u64, size: u64, attr: u32) -> Result<(), Fault> {
        self.change(ctx, va, size, Some(attr))
    }
    pub fn unmap(&mut self, ctx: u32, va: u64, size: u64) -> Result<(), Fault> {
        self.change(ctx, va, size, None)
    }

    pub fn read(
        &self,
        backing: &impl Backing,
        ctx: u32,
        va: u64,
        out: &mut [u8],
    ) -> Result<(), Fault> {
        let spans = self.spans(ctx, va, out.len() as u64, GPU_READ)?;
        for &(id, off, n) in &spans {
            backing
                .check(id, off, n, false)
                .map_err(|s| Fault::address(va, out.len() as u64, s))?;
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
pub struct PageImages(BTreeMap<u32, BTreeMap<u64, Vec<u8>>>);
impl PageImages {
    pub fn insert(&mut self, id: u32, offset: u64, bytes: Vec<u8>) -> Result<(), Fault> {
        let stop = offset
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| Fault::address(offset, bytes.len() as u64, "page image overflow"))?;
        let pages = self.0.entry(id).or_default();
        if bytes.is_empty()
            || pages
                .iter()
                .any(|(&a, b)| offset < a + b.len() as u64 && a < stop)
        {
            return Err(Fault::BadMessage("empty or overlapping page image".into()));
        }
        pages.insert(offset, bytes);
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
    fn write(&mut self, id: u32, offset: u64, data: &[u8]) -> Result<(), String> {
        let pieces = self.pieces(id, offset, data.len())?;
        let pages = self.0.get_mut(&id).ok_or("unknown backing")?;
        let mut at = 0;
        for (base, off, n) in pieces {
            pages.get_mut(&base).unwrap()[off..off + n].copy_from_slice(&data[at..at + n]);
            at += n;
        }
        Ok(())
    }
}
