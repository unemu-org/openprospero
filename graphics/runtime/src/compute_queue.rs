// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Compute-queue rings (S35 batch 9): queue identity, doorbell write pointers,
//! modulo ring acquisition into immutable snapshots and read-pointer publication.
//!
//! A compute queue is a user ring (`QUEUE_MAP`, SPEC.md). The process announces
//! work by storing the dword offset of its next free ring slot in its doorbell
//! word (READ libSceGnmDriver 11.00 sceGnmDingDong +0x3c70/+0x3f60); the runtime
//! receives the kernel-acquired pointer in DOORBELL after mapping synchronization.
//! It never widens that announcement by reading the live word. Packets
//! between the published read pointer and the doorbell are copied once, with the
//! seam joined, before any of them executes. The read pointer is published only
//! after the packets before it have executed and their stores were released.
//! Execution of the acquired packets is the shared executor's (executor.rs);
//! nothing here decodes PM4. See docs/research/s35-compute-queues.md.
use crate::{Backing, Fault, Mappings};
use std::collections::BTreeMap;

/// Largest ring (log2 bytes) one acquisition may snapshot: 16 MiB, the same
/// order as one submit's dword budget. Larger rings are refused at QUEUE_MAP.
pub const MAX_RING_LOG2: u32 = 24;
/// Acquisitions one queue may make per service call. A producer that keeps
/// ringing its doorbell cannot starve the graphics queue that serviced it.
pub const MAX_ACQUISITIONS: u32 = 64;
const GPU_VA_LIMIT: u64 = 1 << 40;

/// One QUEUE_MAP, already split from its context. `ring_log2` counts bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueMap {
    /// Protocol queue identity (1..63); the kernel uses Gnm's virtual queue id.
    pub queue: u32,
    /// Hardware identity of the queue: global compute pipe and slot in it.
    pub pipe: u32,
    pub slot: u32,
    /// Recorded only; this runtime has one serial lane and no priorities.
    pub priority: u32,
    pub ring_log2: u32,
    pub ring_va: u64,
    /// Where the runtime publishes its 32-bit read pointer (dwords into the ring).
    pub rptr_va: u64,
    /// The 32-bit doorbell word the process stores its write pointer into.
    pub doorbell_va: u64,
}

impl QueueMap {
    pub fn ring_dwords(&self) -> u32 {
        1 << (self.ring_log2 - 2)
    }

    /// Runtime admission. Memory is NOT checked here: the kernel exports ring,
    /// read-pointer and doorbell pages with the next submit, so authority is
    /// checked at each use, exactly like every other guest address.
    pub fn validate(&self) -> Result<(), Fault> {
        let bad = |what: &str| Err(Fault::BadMessage(format!("QUEUE_MAP {what}: {self:?}")));
        if !(1..=63).contains(&self.queue) {
            return bad("queue outside 1..63");
        }
        // CIK MEC: up to 8 pipes of 8 hardware queues each (amdgpu gfx_v7_0.c
        // gfx_v7_0_mec_init; Gnm exposes global pipes 0..6 and queues 0..7).
        if self.pipe > 7 || self.slot > 7 {
            return bad("pipe/slot outside the MEC queue space");
        }
        if !(4..=MAX_RING_LOG2).contains(&self.ring_log2) {
            return bad("ring size outside the runtime acquisition budget");
        }
        // CP_HQD_PQ_BASE holds the ring address >> 8 (cikd.h); Gnm checks the
        // same 256-byte alignment before its ioctl (READ +0x3d4f).
        let size = 1u64 << self.ring_log2;
        if self.ring_va & 0xff != 0
            || self.ring_va == 0
            || self
                .ring_va
                .checked_add(size)
                .is_none_or(|end| end > GPU_VA_LIMIT)
        {
            return bad("ring address unaligned or outside the GPU address space");
        }
        for va in [self.rptr_va, self.doorbell_va] {
            if va == 0 || va & 3 != 0 || va > GPU_VA_LIMIT - 4 {
                return bad("read pointer/doorbell address");
            }
        }
        // The read pointer is a GPU store target; it may not alias the ring
        // bytes the runtime is still allowed to fetch.
        if self.rptr_va + 4 > self.ring_va && self.rptr_va < self.ring_va + size {
            return bad("read pointer inside its ring");
        }
        Ok(())
    }

    /// The ring VA of dword `offset` (modulo the ring), for logs and faults.
    pub fn ring_address(&self, offset: u64) -> u64 {
        self.ring_va + (offset & u64::from(self.ring_dwords() - 1)) * 4
    }
}

/// Bytes between a read pointer and the doorbell, joined across the ring seam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acquired {
    /// Read pointer (dwords) the snapshot starts at.
    pub start: u32,
    /// Write pointer (dwords) the doorbell held; the snapshot ends there.
    pub end: u32,
    pub bytes: Vec<u8>,
}

/// Read the doorbell and snapshot `[rptr, wptr)` modulo the ring. `None` when
/// the queue is idle. A write pointer outside the ring is a fault, never masked:
/// Gnm stores an in-ring dword offset (amdgpu likewise keeps wptr & ptr_mask).
pub fn acquire(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    map: &QueueMap,
    rptr: u32,
) -> Result<Option<Acquired>, Fault> {
    let mut word = [0; 4];
    maps.read_doorbell(backing, ctx, map.doorbell_va, &mut word)?;
    // The ordered scalar accessor pairs with the producer's sfence/store:
    // snapshot only ring bytes published by this complete write pointer.
    let wptr = u32::from_le_bytes(word);
    acquire_to(maps, backing, ctx, map, rptr, wptr)
}

/// Acquire only work announced before the kernel's mapping synchronization.
/// Re-reading the live word here could outrun that immutable MAP plan.
pub(crate) fn acquire_to(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    map: &QueueMap,
    rptr: u32,
    wptr: u32,
) -> Result<Option<Acquired>, Fault> {
    let size = map.ring_dwords();
    if wptr >= size {
        return Err(Fault::packet(
            map.doorbell_va,
            format!(
                "compute queue {} doorbell write pointer {wptr:#x} outside its {size:#x}-dword ring",
                map.queue
            ),
        ));
    }
    if wptr == rptr {
        return Ok(None);
    }
    backing.cpu_memory_wait();
    let count = wptr.wrapping_sub(rptr) & (size - 1);
    let first = count.min(size - rptr);
    let mut bytes = vec![0; count as usize * 4];
    let (head, tail) = bytes.split_at_mut(first as usize * 4);
    maps.read(backing, ctx, map.ring_address(u64::from(rptr)), head)?;
    if !tail.is_empty() {
        maps.read(backing, ctx, map.ring_va, tail)?;
    }
    Ok(Some(Acquired {
        start: rptr,
        end: wptr,
        bytes,
    }))
}

/// Publish the read pointer with release semantics, after the work before it.
pub fn publish_rptr(
    maps: &Mappings,
    backing: &mut impl Backing,
    ctx: u32,
    map: &QueueMap,
    rptr: u32,
) -> Result<(), Fault> {
    maps.write_release(backing, ctx, map.rptr_va, &rptr.to_le_bytes())
}

/// Observable queue state for diagnostics and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueStatus {
    pub map: QueueMap,
    /// Next ring dword to execute; equals the last published read pointer.
    pub rptr: u32,
    /// Stopped at an unsatisfied WAIT_REG_MEM (ring VA of the packet's dword
    /// or of the indirect-buffer packet that leads to it).
    pub blocked: bool,
    pub fault: Option<Fault>,
    pub packets: u64,
    pub acquisitions: u64,
    pub dispatches: u64,
    pub labels: u64,
}

pub(crate) struct Queue {
    pub(crate) map: QueueMap,
    pub(crate) wptr: u32,
    pub(crate) rptr: u32,
    pub(crate) published: Option<u32>,
    /// Compute-pipe register state; never the graphics context's state.
    pub(crate) state: crate::executor::State,
    pub(crate) pending: Option<crate::executor::RingResume>,
    pub(crate) fault: Option<Fault>,
    pub(crate) packets: u64,
    pub(crate) acquisitions: u64,
    pub(crate) dispatches: u64,
    pub(crate) labels: u64,
}

impl Queue {
    fn status(&self) -> QueueStatus {
        QueueStatus {
            map: self.map,
            rptr: self.rptr,
            blocked: self.pending.is_some(),
            fault: self.fault.clone(),
            packets: self.packets,
            acquisitions: self.acquisitions,
            dispatches: self.dispatches,
            labels: self.labels,
        }
    }
}

/// Every mapped queue of the connection, keyed by (context, queue). Empty for
/// titles without compute queues: graphics submits then pay one emptiness test.
#[derive(Default)]
pub struct Queues {
    queues: BTreeMap<(u32, u32), Queue>,
}

impl Queues {
    pub fn is_empty(&self) -> bool {
        self.queues.is_empty()
    }

    pub fn has(&self, ctx: u32) -> bool {
        self.queues
            .range((ctx, 0)..=(ctx, u32::MAX))
            .next()
            .is_some()
    }

    /// A queue's identity is unique per context, by both its protocol id and
    /// its hardware (pipe, slot). No later lookup falls back to another queue.
    pub fn map(&mut self, ctx: u32, map: QueueMap) -> Result<(), Fault> {
        map.validate()?;
        if self.queues.contains_key(&(ctx, map.queue)) {
            return Err(Fault::BadMessage(format!(
                "QUEUE_MAP ctx={ctx} queue={} is already mapped",
                map.queue
            )));
        }
        if let Some(((_, other), _)) = self
            .queues
            .range((ctx, 0)..=(ctx, u32::MAX))
            .find(|(_, q)| q.map.pipe == map.pipe && q.map.slot == map.slot)
        {
            return Err(Fault::BadMessage(format!(
                "QUEUE_MAP ctx={ctx} pipe={} slot={} already backs queue {other}",
                map.pipe, map.slot
            )));
        }
        // A fresh hardware queue starts with read and write pointers at zero.
        self.queues.insert(
            (ctx, map.queue),
            Queue {
                map,
                wptr: 0,
                rptr: 0,
                published: None,
                state: crate::executor::State::default(),
                pending: None,
                fault: None,
                packets: 0,
                acquisitions: 0,
                dispatches: 0,
                labels: 0,
            },
        );
        Ok(())
    }

    /// MAP synchronization and this announcement precede the servicing SUBMIT.
    pub fn doorbell(&mut self, ctx: u32, queue: u32, wptr: u32) -> Result<(), Fault> {
        let q = self.queues.get_mut(&(ctx, queue)).ok_or_else(|| {
            Fault::BadMessage(format!("DOORBELL ctx={ctx} queue={queue} is not mapped"))
        })?;
        q.wptr = wptr;
        Ok(())
    }

    /// SPEC: the runtime stops watching the ring and abandons work in it,
    /// including a packet stream blocked at a wait.
    pub fn unmap(&mut self, ctx: u32, queue: u32) -> Result<(), Fault> {
        self.queues
            .remove(&(ctx, queue))
            .map(|_| ())
            .ok_or_else(|| {
                Fault::BadMessage(format!("QUEUE_UNMAP ctx={ctx} queue={queue} is not mapped"))
            })
    }

    pub fn destroy(&mut self, ctx: u32) {
        self.queues.retain(|&(c, _), _| c != ctx);
    }

    pub fn status(&self, ctx: u32, queue: u32) -> Option<QueueStatus> {
        self.queues.get(&(ctx, queue)).map(Queue::status)
    }

    pub(crate) fn ids(&self, ctx: u32) -> Vec<u32> {
        self.queues
            .range((ctx, 0)..=(ctx, u32::MAX))
            .map(|(&(_, q), _)| q)
            .collect()
    }

    pub(crate) fn get_mut(&mut self, ctx: u32, queue: u32) -> Option<&mut Queue> {
        self.queues.get_mut(&(ctx, queue))
    }

    /// One line per queue of `ctx`, for an unsatisfied-wait report.
    pub fn describe(&self, ctx: u32) -> String {
        let mut out = Vec::new();
        for ((_, id), q) in self.queues.range((ctx, 0)..=(ctx, u32::MAX)) {
            let what = match (&q.fault, &q.pending) {
                (Some(f), _) => format!("faulted: {f}"),
                (None, Some(_)) => "blocked at a wait".to_string(),
                (None, None) => "idle (doorbell equals read pointer)".to_string(),
            };
            out.push(format!(
                "queue {id} pipe={} slot={} rptr={:#x} {what}",
                q.map.pipe, q.map.slot, q.rptr
            ));
        }
        out.join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ, GPU_WRITE};

    const RING: u64 = 0x10_0000;
    const RPTR: u64 = 0x20_0000;
    const BELL: u64 = 0x20_0040;

    fn qmap(log2: u32) -> QueueMap {
        QueueMap {
            queue: 3,
            pipe: 0,
            slot: 2,
            priority: 0,
            ring_log2: log2,
            ring_va: RING,
            rptr_va: RPTR,
            doorbell_va: BELL,
        }
    }

    fn setup(log2: u32) -> (Mappings, PageImages) {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        let mut pages = PageImages::default();
        let size = 1u64 << log2;
        let ring: Vec<u8> = (0..size).map(|i| (i / 4) as u8).collect();
        pages.insert(9, 0, ring).unwrap();
        pages.insert(9, 0x10_0000, vec![0; 0x100]).unwrap();
        for (va, len, attr, off) in [
            (RING, size, GPU_READ | GPU_WRITE, 0),
            (RPTR, 0x100, GPU_READ | GPU_WRITE, 0x10_0000),
        ] {
            maps.map(
                1,
                Map {
                    va,
                    size: len,
                    attr,
                    backing: 9,
                    backing_offset: off,
                },
            )
            .unwrap();
        }
        (maps, pages)
    }

    fn bell(maps: &Mappings, pages: &mut PageImages, wptr: u32) {
        maps.write(pages, 1, BELL, &wptr.to_le_bytes()).unwrap();
    }

    #[test]
    fn validation_names_every_refused_identity_and_address() {
        assert!(qmap(12).validate().is_ok());
        let cases: [(&str, fn(&mut QueueMap)); 9] = [
            ("queue", |m| m.queue = 0),
            ("queue", |m| m.queue = 64),
            ("pipe", |m| m.pipe = 8),
            ("ring size", |m| m.ring_log2 = 3),
            ("ring size", |m| m.ring_log2 = MAX_RING_LOG2 + 1),
            ("ring address", |m| m.ring_va += 4),
            ("read pointer/doorbell", |m| m.rptr_va = 2),
            ("read pointer/doorbell", |m| m.doorbell_va = 0),
            ("read pointer inside", |m| m.rptr_va = RING + 8),
        ];
        for (what, change) in cases {
            let mut m = qmap(12);
            change(&mut m);
            let Err(Fault::BadMessage(reason)) = m.validate() else {
                panic!("{what} accepted: {m:?}");
            };
            assert!(reason.contains(what), "{reason}");
        }
    }

    #[test]
    fn identity_is_unique_per_context_with_no_fallback() {
        let mut q = Queues::default();
        assert!(q.is_empty() && !q.has(1));
        q.map(1, qmap(12)).unwrap();
        assert!(q.map(1, qmap(12)).is_err(), "same queue id");
        let mut other = qmap(12);
        other.queue = 4;
        assert!(q.map(1, other).is_err(), "same pipe/slot");
        other.slot = 3;
        q.map(1, other).unwrap();
        q.map(2, qmap(12)).unwrap();
        assert_eq!(q.ids(1), [3, 4]);
        assert!(q.unmap(1, 5).is_err());
        q.unmap(1, 3).unwrap();
        assert!(q.status(1, 3).is_none() && q.status(1, 4).is_some());
        q.destroy(1);
        assert!(!q.has(1) && q.has(2));
    }

    #[test]
    fn acquisition_joins_the_seam_and_refuses_an_outside_write_pointer() {
        let log2 = 6; // 16 dwords
        let (maps, mut pages) = setup(log2);
        let m = qmap(log2);
        bell(&maps, &mut pages, 0);
        assert_eq!(acquire(&maps, &pages, 1, &m, 0).unwrap(), None);
        bell(&maps, &mut pages, 5);
        let a = acquire(&maps, &pages, 1, &m, 0).unwrap().unwrap();
        assert_eq!((a.start, a.end), (0, 5));
        assert_eq!(a.bytes.len(), 20);
        assert_eq!(a.bytes[16], 4);
        // rptr 14, wptr 3: dwords 14, 15, 0, 1, 2 in one contiguous snapshot.
        bell(&maps, &mut pages, 3);
        let a = acquire(&maps, &pages, 1, &m, 14).unwrap().unwrap();
        let dwords: Vec<u8> = a.bytes.chunks(4).map(|c| c[0]).collect();
        assert_eq!(dwords, [14, 15, 0, 1, 2]);
        // Mutation after acquisition cannot change the snapshot.
        maps.write(&mut pages, 1, RING, &[0xee; 4]).unwrap();
        assert_eq!(a.bytes[8], 0);
        bell(&maps, &mut pages, 16);
        let Err(Fault::BadPacket { va, reason }) = acquire(&maps, &pages, 1, &m, 0) else {
            panic!()
        };
        assert_eq!(va, BELL);
        assert!(reason.contains("outside its 0x10-dword ring"), "{reason}");
    }

    #[test]
    fn unmapped_doorbell_or_ring_is_an_address_fault() {
        let (mut maps, pages) = setup(6);
        let mut m = qmap(6);
        m.doorbell_va = 0x30_0000;
        assert!(matches!(
            acquire(&maps, &pages, 1, &m, 0),
            Err(Fault::BadAddress { .. })
        ));
        // A doorbell needs GPU-W authority (the doorbell page's only GPU right).
        maps.attr(1, RPTR, 0x100, GPU_READ).unwrap();
        let Err(Fault::BadAddress { reason, .. }) = acquire(&maps, &pages, 1, &qmap(6), 0) else {
            panic!()
        };
        assert!(reason.contains("permission"), "{reason}");
    }

    #[test]
    fn read_pointer_publication_is_one_released_dword() {
        let (maps, mut pages) = setup(6);
        let m = qmap(6);
        publish_rptr(&maps, &mut pages, 1, &m, 7).unwrap();
        let mut out = [0; 8];
        maps.read(&pages, 1, RPTR, &mut out).unwrap();
        assert_eq!(out, [7, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(m.ring_address(17), RING + 4);
    }
}
