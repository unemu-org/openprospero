//! Guest RAM as the vhost-user front end shares it: the regions of VHOST_USER_SET_MEM_TABLE,
//! each an fd mmap'ed MAP_SHARED into this process. Two address spaces are translated:
//! guest-physical (descriptor addresses) and the front end's own virtual addresses (ring
//! addresses in SET_VRING_ADDR). opgpu's MAP table (graphics/protocol/SPEC.md) sits on top:
//! process VA → guest-physical comes from the kernel, guest-physical → host pointer from here.

use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering},
    Arc,
};

#[derive(Debug)]
pub struct Region {
    pub gpa: u64,
    pub size: u64,
    pub uaddr: u64,
    pub host: *mut u8,
    file: Option<Arc<OwnedFd>>,
    file_offset: u64,
    map_len: usize,
    map_base: *mut libc::c_void,
}

unsafe impl Send for Region {}
unsafe impl Sync for Region {}

impl Region {
    /// Identity metadata for the complete physical table, including regions
    /// shadowed at their beginning by an earlier overlapping region.
    pub fn shared_metadata(&self) -> Option<(Arc<OwnedFd>, u64, u64)> {
        Some((self.file.clone()?, self.file_offset, self.size))
    }
}
impl Drop for Region {
    fn drop(&mut self) {
        if self.map_len != 0 {
            // SAFETY: map_base/map_len are the mapping GuestRam::add created and nothing else
            // unmaps it.
            unsafe { libc::munmap(self.map_base, self.map_len) };
        }
    }
}

#[derive(Default, Clone)]
pub struct GuestRam {
    // A read-only scanout job may outlive the borrowed transport callback.
    // Clones retain the mmap, never a pointer into a replaced memory table.
    pub regions: Vec<Arc<Region>>,
}

#[cfg(feature = "tracker-test-source")]
thread_local! {
    static CHECK_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Per-thread validation work, exposed only to authored transport regressions.
#[cfg(feature = "tracker-test-source")]
pub fn test_check_calls() -> usize {
    CHECK_CALLS.with(|n| n.get())
}

impl GuestRam {
    // Preserve spans()'s first-containing-region precedence, including a
    // fragmented/overlapping table. gpa() instead finds a whole-range region.
    fn single_span(&self, gpa: u64, len: usize) -> Option<*mut u8> {
        let end = gpa.checked_add(len as u64)?;
        let r = self
            .regions
            .iter()
            .find(|r| r.gpa <= gpa && gpa < r.gpa + r.size)?;
        (end <= r.gpa + r.size).then(|| unsafe { r.host.add((gpa - r.gpa) as usize) })
    }
    /// Revalidate the logical GPA aperture on every access, including adjacent
    /// SET_MEM_TABLE regions. No caller can keep an fd index or transient pointer.
    fn spans(&self, gpa: u64, len: usize) -> Result<Vec<(*mut u8, usize)>, String> {
        let end = gpa.checked_add(len as u64).ok_or("GPA overflow")?;
        let mut at = gpa;
        let mut out = Vec::new();
        while at < end {
            let r = self
                .regions
                .iter()
                .find(|r| r.gpa <= at && at < r.gpa + r.size)
                .ok_or("GPA hole")?;
            let n = (end.min(r.gpa + r.size) - at) as usize;
            out.push((unsafe { r.host.add((at - r.gpa) as usize) }, n));
            at += n as u64;
        }
        Ok(out)
    }
    pub fn check(&self, gpa: u64, len: usize) -> Result<(), String> {
        #[cfg(feature = "tracker-test-source")]
        CHECK_CALLS.with(|n| n.set(n.get() + 1));
        if len == 0 || self.single_span(gpa, len).is_some() {
            Ok(())
        } else {
            self.spans(gpa, len).map(|_| ())
        }
    }
    pub fn read(&self, gpa: u64, out: &mut [u8]) -> Result<(), String> {
        if out.is_empty() {
            return Ok(());
        }
        if let Some(p) = self.single_span(gpa, out.len()) {
            // SAFETY: gpa validates the entire retained mapping.
            unsafe {
                copy_shared(p, out);
            }
        } else {
            // Validate every fragment before changing any destination byte.
            let mut at = 0;
            for (p, n) in self.spans(gpa, out.len())? {
                unsafe {
                    copy_shared(p, &mut out[at..at + n]);
                }
                at += n;
            }
        }
        Ok(())
    }
    /// Fresh, exact shared-memory comparison; no hash collision or untracked
    /// generation can certify live RAM clean. Aligned volatile words avoid the
    /// byte loads LLVM emits for volatile byte arrays. Equal cache lines are
    /// neither copied nor uploaded by the mirror.
    pub fn read_changed(&self, gpa: u64, out: &mut [u8]) -> Result<bool, String> {
        if out.is_empty() {
            return Ok(false);
        }
        if let Some(p) = self.single_span(gpa, out.len()) {
            return Ok(unsafe { compare_shared(p, out) });
        }
        let mut at = 0;
        let mut changed = false;
        for (p, n) in self.spans(gpa, out.len())? {
            changed |= unsafe { compare_shared(p, &mut out[at..at + n]) };
            at += n;
        }
        Ok(changed)
    }
    pub fn write(&self, gpa: u64, data: &[u8]) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }
        let _write = crate::write_tracking::begin_host_write(gpa, data.len());
        if let Some(p) = self.single_span(gpa, data.len()) {
            unsafe {
                write_shared(p, data);
            }
        } else {
            let mut at = 0;
            for (p, n) in self.spans(gpa, data.len())? {
                unsafe {
                    write_shared(p, &data[at..at + n]);
                }
                at += n;
            }
        }
        Ok(())
    }
    /// Observe a queue pointer or label as one aligned acquire load. Validation
    /// matches write_release: fragmented metadata is allowed only when it names
    /// a single contiguous, aligned host scalar.
    pub fn read_acquire(&self, gpa: u64, out: &mut [u8]) -> Result<(), String> {
        if !matches!(out.len(), 4 | 8) || gpa & (out.len() as u64 - 1) != 0 {
            return Err("unaligned or non-scalar acquire load".into());
        }
        let spans = self.spans(gpa, out.len())?;
        let p = spans[0].0;
        let mut at = 0;
        for &(q, n) in &spans {
            if q != p.wrapping_add(at) {
                return Err("acquire scalar crosses discontiguous host mappings".into());
            }
            at += n;
        }
        if p as usize & (out.len() - 1) != 0 {
            return Err("acquire scalar has an unaligned host mapping".into());
        }
        // SAFETY: all bytes and native scalar alignment were validated above;
        // the retained memory table prevents replacement during this access.
        unsafe {
            match out.len() {
                4 => out.copy_from_slice(
                    &AtomicU32::from_ptr(p.cast())
                        .load(Ordering::Acquire)
                        .to_ne_bytes(),
                ),
                8 => out.copy_from_slice(
                    &AtomicU64::from_ptr(p.cast())
                        .load(Ordering::Acquire)
                        .to_ne_bytes(),
                ),
                _ => unreachable!(),
            }
        }
        Ok(())
    }
    /// Publish an aligned completion scalar as a single release store. In
    /// particular, never expose its low byte and then overwrite recycled IB bytes
    /// with the high half. The memory table is retained for this entire access.
    pub fn write_release(&self, gpa: u64, data: &[u8]) -> Result<(), String> {
        if !matches!(data.len(), 4 | 8) || gpa & (data.len() as u64 - 1) != 0 {
            return Err("unaligned or non-scalar completion store".into());
        }
        let spans = self.spans(gpa, data.len())?;
        let p = spans[0].0;
        let mut at = 0;
        for &(q, n) in &spans {
            if q != p.wrapping_add(at) {
                return Err("completion scalar crosses discontiguous host mappings".into());
            }
            at += n;
        }
        if p as usize & (data.len() - 1) != 0 {
            return Err("completion scalar has an unaligned host mapping".into());
        }
        let _write = crate::write_tracking::begin_host_write(gpa, data.len());
        // SAFETY: spans validated every byte of this live writable mapping and
        // native scalar alignment. The guest accesses fence scalars atomically;
        // all runtime accesses are serialized on the queue worker. from_ne_bytes
        // preserves the little-endian wire bytes even on a big-endian host.
        unsafe {
            match data.len() {
                4 => AtomicU32::from_ptr(p.cast()).store(
                    u32::from_ne_bytes(data.try_into().unwrap()),
                    Ordering::Release,
                ),
                8 => AtomicU64::from_ptr(p.cast()).store(
                    u64::from_ne_bytes(data.try_into().unwrap()),
                    Ordering::Release,
                ),
                _ => unreachable!(),
            }
        }
        Ok(())
    }
    pub fn add(
        &mut self,
        fd: RawFd,
        gpa: u64,
        size: u64,
        uaddr: u64,
        mmap_offset: u64,
    ) -> Result<(), String> {
        let bad = size == 0
            || gpa.checked_add(size).is_none()
            || uaddr.checked_add(size).is_none()
            || size
                .checked_add(mmap_offset)
                .is_none_or(|l| usize::try_from(l).is_err());
        if bad {
            // SAFETY: the fd is ours (SCM_RIGHTS) and not used again.
            unsafe { libc::close(fd) };
            return Err(format!(
                "region gpa {gpa:#x} size {size:#x} offset {mmap_offset:#x} overflows"
            ));
        }
        let len = (size + mmap_offset) as usize;
        // SAFETY: mapping a region the front end handed us; checked below.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        // Retain the shared backing for device imports and replaced tables.
        let file = Arc::new(unsafe { OwnedFd::from_raw_fd(fd) });
        if p == libc::MAP_FAILED {
            return Err(format!(
                "mmap region gpa {gpa:#x} size {size:#x}: {}",
                std::io::Error::last_os_error()
            ));
        }
        self.regions.push(Arc::new(Region {
            gpa,
            size,
            uaddr,
            host: unsafe { (p as *mut u8).add(mmap_offset as usize) },
            file: Some(file),
            file_offset: mmap_offset,
            map_len: len,
            map_base: p,
        }));
        Ok(())
    }

    /// Host pointer for `[gpa, gpa+len)` if it lies in one region. `gpa` and `len` come from the
    /// guest (descriptors, message fields): the end is computed with checked arithmetic, so a
    /// range that wraps around 2^64 is refused instead of passing the bound check.
    pub fn gpa(&self, gpa: u64, len: u64) -> Option<*mut u8> {
        let end = gpa.checked_add(len)?;
        self.regions
            .iter()
            .find(|r| gpa >= r.gpa && end <= r.gpa + r.size)
            // SAFETY: [gpa, end) lies inside the region's mapping (checked above; add() refused
            // regions whose end overflows).
            .map(|r| unsafe { r.host.add((gpa - r.gpa) as usize) })
    }

    /// Host pointer for a front-end virtual address (ring addresses), checked like gpa().
    pub fn uva(&self, uva: u64, len: u64) -> Option<*mut u8> {
        let end = uva.checked_add(len)?;
        self.regions
            .iter()
            .find(|r| uva >= r.uaddr && end <= r.uaddr + r.size)
            // SAFETY: as in gpa().
            .map(|r| unsafe { r.host.add((uva - r.uaddr) as usize) })
    }

    /// A region over memory the caller owns (tests): no fd, nothing unmapped on drop.
    #[cfg(test)]
    pub fn add_raw(&mut self, gpa: u64, uaddr: u64, host: *mut u8, size: u64) {
        self.regions.push(Arc::new(Region {
            gpa,
            size,
            uaddr,
            host,
            file: None,
            file_offset: 0,
            map_len: 0,
            map_base: std::ptr::null_mut(),
        }));
    }

    /// Shared-file capability for one checked physical span. Preserve the same
    /// first-containing-region precedence as read/write, including overlaps.
    /// The returned fd owns the backing independently of SET_MEM_TABLE lifetime.
    pub fn shared_file(&self, gpa: u64, len: usize) -> Option<(Arc<OwnedFd>, u64, u64, u64)> {
        let end = gpa.checked_add(len as u64)?;
        let r = self
            .regions
            .iter()
            .find(|r| r.gpa <= gpa && gpa < r.gpa + r.size)?;
        if end > r.gpa + r.size {
            return None;
        }
        Some((
            r.file.clone()?,
            r.file_offset,
            r.size,
            r.file_offset + gpa - r.gpa,
        ))
    }

    pub fn total(&self) -> u64 {
        self.regions.iter().map(|r| r.size).sum()
    }
}

// These helpers never expose a Rust reference to concurrently written guest
// RAM. All volatile word accesses are naturally aligned, fully within one
// validated mapping, and preserve native byte order. A data copy is not an
// atomic snapshot; completion scalars still use the separate release-store API.
unsafe fn copy_shared(p: *const u8, out: &mut [u8]) {
    let prefix = ((8 - (p as usize & 7)) & 7).min(out.len());
    for (i, dst) in out[..prefix].iter_mut().enumerate() {
        *dst = unsafe { std::ptr::read_volatile(p.add(i)) };
    }
    let mut i = prefix;
    while i + 8 <= out.len() {
        let v = unsafe { std::ptr::read_volatile(p.add(i).cast::<u64>()) };
        out[i..i + 8].copy_from_slice(&v.to_ne_bytes());
        i += 8;
    }
    while i < out.len() {
        out[i] = unsafe { std::ptr::read_volatile(p.add(i)) };
        i += 1;
    }
}
unsafe fn compare_shared(p: *const u8, out: &mut [u8]) -> bool {
    let prefix = ((8 - (p as usize & 7)) & 7).min(out.len());
    let mut changed = false;
    for (i, dst) in out[..prefix].iter_mut().enumerate() {
        let v = unsafe { std::ptr::read_volatile(p.add(i)) };
        changed |= *dst != v;
        *dst = v;
    }
    let mut i = prefix;
    while i + 64 <= out.len() {
        let mut line = [0; 64];
        // Every source word is aligned. The local array comparison/copy may be
        // vectorized; only the externally mutable source needs volatile reads.
        for (k, word) in line.chunks_exact_mut(8).enumerate() {
            let v = unsafe { std::ptr::read_volatile(p.add(i + k * 8).cast::<u64>()) };
            word.copy_from_slice(&v.to_ne_bytes());
        }
        if out[i..i + 64] != line {
            out[i..i + 64].copy_from_slice(&line);
            changed = true;
        }
        i += 64;
    }
    while i + 8 <= out.len() {
        let v = unsafe { std::ptr::read_volatile(p.add(i).cast::<u64>()) }.to_ne_bytes();
        if out[i..i + 8] != v {
            out[i..i + 8].copy_from_slice(&v);
            changed = true;
        }
        i += 8;
    }
    while i < out.len() {
        let v = unsafe { std::ptr::read_volatile(p.add(i)) };
        if out[i] != v {
            out[i] = v;
            changed = true;
        }
        i += 1;
    }
    changed
}
unsafe fn write_shared(p: *mut u8, data: &[u8]) {
    let prefix = ((8 - (p as usize & 7)) & 7).min(data.len());
    for (i, &v) in data[..prefix].iter().enumerate() {
        unsafe {
            std::ptr::write_volatile(p.add(i), v);
        }
    }
    let mut i = prefix;
    while i + 8 <= data.len() {
        let v = u64::from_ne_bytes(data[i..i + 8].try_into().unwrap());
        unsafe {
            std::ptr::write_volatile(p.add(i).cast::<u64>(), v);
        }
        i += 8;
    }
    while i < data.len() {
        unsafe {
            std::ptr::write_volatile(p.add(i), data[i]);
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_file_capability_retains_ownership_and_fragment_precedence() {
        use std::os::fd::{AsRawFd, IntoRawFd};
        let path = std::env::temp_dir().join(format!("opgpu-region-fd-{}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(49152).unwrap();
        let mut ram = GuestRam::default();
        ram.add(file.into_raw_fd(), 0x1000, 16384, 0, 16384)
            .unwrap();
        let (fd, start, length, offset) = ram.shared_file(0x1008, 8).unwrap();
        assert_eq!((start, length, offset), (16384, 16384, 16392));
        assert!(ram.shared_file(0x4ff8, 16).is_none());
        let mut later = vec![3; 16384];
        ram.add_raw(0x2000, 0, later.as_mut_ptr(), 16384);
        assert!(
            ram.shared_file(0x4ff8, 16).is_none(),
            "must not switch to a later overlapping region"
        );
        drop(ram);
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        assert_eq!(
            unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) },
            0,
            "owned capability survives replaced table"
        );
    }

    #[test]
    fn whole_region_fast_path_preserves_fragment_precedence() {
        let mut a = vec![1u8; 16];
        let mut b = vec![2u8; 16];
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0, a.as_mut_ptr(), 16);
        ram.add_raw(0x1008, 0, b.as_mut_ptr(), 16);
        let mut out = [0; 16];
        ram.read(0x1008, &mut out).unwrap();
        assert_eq!(&out[..8], &[1; 8]);
        assert_eq!(&out[8..], &[2; 8]);
        assert!(!ram.read_changed(0x1008, &mut out).unwrap());
        ram.write(0x1008, &[3; 16]).unwrap();
        assert_eq!(a, [vec![1; 8], vec![3; 8]].concat());
        assert_eq!(b, [vec![2; 8], vec![3; 8]].concat());
    }

    #[test]
    fn word_copies_preserve_unaligned_edges_fragments_and_live_changes() {
        let mut a = vec![0u8; 211];
        let mut b = vec![0u8; 389];
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0, a.as_mut_ptr(), a.len() as u64);
        ram.add_raw(0x10d3, 0, b.as_mut_ptr(), b.len() as u64);
        for offset in 0..16 {
            for len in [0, 1, 7, 8, 9, 63, 64, 65, 127, 128, 129, 257, 511] {
                let mut before = vec![0; 600];
                ram.read(0x1000, &mut before).unwrap();
                let data: Vec<_> = (0..len).map(|i| (i * 137 + offset * 19) as u8).collect();
                ram.write(0x1000 + offset as u64, &data).unwrap();
                let mut after = vec![0; 600];
                ram.read(0x1000, &mut after).unwrap();
                before[offset..offset + len].copy_from_slice(&data);
                assert_eq!(after, before, "offset={offset} len={len}");
                let mut cached = data.clone();
                assert!(!ram
                    .read_changed(0x1000 + offset as u64, &mut cached)
                    .unwrap());
                let changed: Vec<_> = data.iter().map(|v| v ^ 255).collect();
                ram.write(0x1000 + offset as u64, &changed).unwrap();
                assert_eq!(
                    ram.read_changed(0x1000 + offset as u64, &mut cached)
                        .unwrap(),
                    len != 0
                );
                assert_eq!(cached, changed);
            }
        }
        let mut cached = vec![7; 32];
        assert!(ram.read(u64::MAX - 15, &mut cached).is_err());
        assert_eq!(cached, [7; 32]);
        let before = a.clone();
        assert!(ram.write(0x1000, &vec![8; 601]).is_err());
        assert_eq!(a, before, "validate every fragment before any write");
    }

    #[test]
    #[ignore = "CPU-only shared-memory copy benchmark; no Vulkan or private evidence"]
    fn shared_ram_word_copy_benchmark() {
        use std::{hint::black_box, time::Instant};
        let mut source = vec![37u8; 8 * 1024 * 1024];
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0, source.as_mut_ptr(), source.len() as u64);
        let mut out = vec![0; source.len()];
        let started = Instant::now();
        for i in 0..out.len() {
            out[i] = unsafe { std::ptr::read_volatile(source.as_ptr().add(i)) };
        }
        let scalar_read_us = started.elapsed().as_micros();
        let started = Instant::now();
        ram.read(black_box(0x1000), black_box(&mut out)).unwrap();
        let word_read_us = started.elapsed().as_micros();
        assert_eq!(out, source);
        let started = Instant::now();
        assert!(!ram.read_changed(0x1000, black_box(&mut out)).unwrap());
        let clean_us = started.elapsed().as_micros();
        let started = Instant::now();
        ram.write(0x1000, black_box(&out)).unwrap();
        let word_write_us = started.elapsed().as_micros();
        eprintln!("ram bytes={} scalar_read_us={scalar_read_us} word_read_us={word_read_us} clean_compare_us={clean_us} word_write_us={word_write_us}", out.len());
    }

    #[test]
    fn changed_scan_reads_live_unaligned_fragments_and_validates_before_updating() {
        let mut first = vec![1; 79];
        let mut second = vec![2; 137];
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0, first.as_mut_ptr(), 79);
        ram.add_raw(0x104f, 0, second.as_mut_ptr(), 137);
        let mut cached = vec![0; 211];
        assert!(ram.read_changed(0x1003, &mut cached).unwrap());
        assert_eq!(&cached[..76], &[1; 76]);
        assert_eq!(&cached[76..], &[2; 135]);
        assert!(!ram.read_changed(0x1003, &mut cached).unwrap());
        first[4] = 9;
        second[127] = 8;
        assert!(ram.read_changed(0x1003, &mut cached).unwrap());
        assert_eq!(cached[1], 9);
        assert_eq!(cached[76 + 127], 8);
        assert!(!ram.read_changed(0x1003, &mut cached).unwrap());
        let before = cached.clone();
        assert!(ram.read_changed(0x1008, &mut cached).is_err());
        assert_eq!(
            cached, before,
            "a later GPA hole must not partially update the mirror"
        );
    }
    #[test]
    fn acquire_scalars_never_tear_cpu_doorbells_or_64_bit_labels() {
        let doorbell = AtomicU32::new(0x00ff);
        let label = AtomicU64::new(0x0000_0000_ffff_ffff);
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0, doorbell.as_ptr().cast(), 4);
        ram.add_raw(0x2000, 0, label.as_ptr().cast(), 8);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..100_000 {
                    doorbell.store(0x0100, Ordering::Release);
                    label.store(0xffff_ffff_0000_0000, Ordering::Release);
                    doorbell.store(0x00ff, Ordering::Release);
                    label.store(0x0000_0000_ffff_ffff, Ordering::Release);
                }
            });
            for _ in 0..100_000 {
                let mut word = [0; 4];
                ram.read_acquire(0x1000, &mut word).unwrap();
                assert!(matches!(u32::from_le_bytes(word), 0x00ff | 0x0100));
                let mut wide = [0; 8];
                ram.read_acquire(0x2000, &mut wide).unwrap();
                assert!(matches!(
                    u64::from_le_bytes(wide),
                    0x0000_0000_ffff_ffff | 0xffff_ffff_0000_0000
                ));
            }
        });
        let mut out = [0xa5; 8];
        assert!(ram.read_acquire(0x1000, &mut out).is_err());
        assert_eq!(
            out, [0xa5; 8],
            "a missing fragment cannot partly update output"
        );
        assert!(ram.read_acquire(0x1001, &mut [0; 4]).is_err());
        assert!(ram.read_acquire(0x1000, &mut [0; 3]).is_err());
    }

    #[test]
    fn completion_release_never_writes_after_the_producer_recycles_the_scalar() {
        use std::sync::atomic::AtomicU64;
        // The high dword represents the next command header at the same storage
        // offset as the old IB's timestamp. Reading the low dword must never
        // release a producer while an old high-dword store remains outstanding.
        let label = AtomicU64::new(0);
        let ack = AtomicU64::new(0);
        let completed_work = AtomicU64::new(0);
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0, label.as_ptr().cast(), 8);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for n in 1..=100_000u64 {
                    while label.load(Ordering::Acquire) as u32 != n as u32 {
                        std::hint::spin_loop();
                    }
                    assert_eq!(completed_work.load(Ordering::Relaxed), n);
                    label.store(0xc003_7600_0000_0000 | n, Ordering::Release);
                    ack.store(n, Ordering::Release);
                }
            });
            for n in 1..=100_000u64 {
                completed_work.store(n, Ordering::Relaxed);
                ram.write_release(0x1000, &(0x0000_0002_0000_0000 | n).to_le_bytes())
                    .unwrap();
                while ack.load(Ordering::Acquire) != n {
                    std::hint::spin_loop();
                }
                assert_eq!(label.load(Ordering::Acquire) >> 32, 0xc003_7600);
            }
        });
        let old = label.load(Ordering::Relaxed);
        assert!(ram.write_release(0x1001, &[1; 4]).is_err());
        assert!(ram.write_release(0x1000, &[1; 3]).is_err());
        assert_eq!(label.load(Ordering::Relaxed), old);
        ram.write_release(0x1004, &0x12345678u32.to_le_bytes())
            .unwrap();
        assert_eq!(label.load(Ordering::Acquire) >> 32, 0x12345678);
    }

    #[test]
    fn owned_snapshot_keeps_mmap_alive_after_table_replacement() {
        use std::{fs::OpenOptions, os::fd::IntoRawFd};
        let path = std::env::temp_dir().join(format!("opgpu-ram-clone-{}", std::process::id()));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(4096).unwrap();
        let mut table = GuestRam::default();
        table
            .add(file.into_raw_fd(), 0x10000, 4096, 0x7000000000, 0)
            .unwrap();
        table.write(0x10000, &[17, 29, 41]).unwrap();
        let snapshot = table.clone();
        assert_eq!(Arc::strong_count(&snapshot.regions[0]), 2);
        drop(table);
        assert_eq!(Arc::strong_count(&snapshot.regions[0]), 1);
        let mut pixels = [0; 3];
        snapshot.read(0x10000, &mut pixels).unwrap();
        assert_eq!(pixels, [17, 29, 41]);
        assert!(snapshot.read(0x10fff, &mut pixels).is_err());
    }

    #[test]
    fn ranges_that_wrap_are_refused() {
        let mut buf = vec![0u8; 4096];
        let mut ram = GuestRam::default();
        ram.add_raw(0x1000, 0x7000_0000, buf.as_mut_ptr(), 4096);
        assert!(ram.gpa(0x1000, 4096).is_some());
        assert!(ram.gpa(0x1800, 0x800).is_some());
        assert!(ram.gpa(0x1800, 0x801).is_none());
        // 0x1800 + (2^64 - 0x1000) wraps to 0x800: must not pass as "inside".
        assert!(ram.gpa(0x1800, u64::MAX - 0xfff).is_none());
        assert!(ram.gpa(u64::MAX, 2).is_none());
        assert!(ram.uva(0x7000_0000, 4096).is_some());
        assert!(ram.uva(0x7000_0010, u64::MAX).is_none());
    }

    #[test]
    fn regions_whose_end_overflows_are_refused() {
        let mut ram = GuestRam::default();
        // fd -1: add() closes it on refusal; closing -1 is harmless.
        assert!(ram.add(-1, u64::MAX - 10, 4096, 0, 0).is_err());
        assert!(ram.add(-1, 0, 4096, u64::MAX - 10, 0).is_err());
        assert!(ram.add(-1, 0, 0, 0, 0).is_err());
        assert!(ram.regions.is_empty());
    }
}
