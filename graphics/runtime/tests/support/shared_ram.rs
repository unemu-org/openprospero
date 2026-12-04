// SPDX-License-Identifier: BSD-2-Clause
//! File-backed, importable replay RAM. Only captured spans plus bounded 16 KiB
//! alignment padding are mapped; GPU VA authority still belongs to Mappings.
use opgpu_runtime::Backing;
use opgpu_vhost::mem::GuestRam;
#[cfg(not(target_os = "linux"))]
use std::os::unix::fs::OpenOptionsExt;
use std::{collections::BTreeMap, os::fd::IntoRawFd};

fn replay_file(length: u64, id: u32) -> Result<std::fs::File, String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::{AsRawFd, FromRawFd};
        let name = std::ffi::CString::new(format!("opgpu-shared-replay-{id}")).unwrap();
        let fd = unsafe {
            libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING)
        };
        if fd < 0 {
            return Err(format!(
                "shared replay memfd: {}",
                std::io::Error::last_os_error()
            ));
        }
        let file = unsafe { std::fs::File::from_raw_fd(fd) };
        file.set_len(length)
            .map_err(|e| format!("shared replay length: {e}"))?;
        if unsafe {
            libc::fcntl(
                file.as_raw_fd(),
                libc::F_ADD_SEALS,
                libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL,
            )
        } != 0
        {
            return Err(format!(
                "shared replay seals: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(file)
    }
    #[cfg(not(target_os = "linux"))]
    {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "opgpu-shared-replay-{}-{}-{id}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| format!("shared replay file: {e}"))?;
        std::fs::remove_file(path).map_err(|e| format!("shared replay unlink: {e}"))?;
        file.set_len(length)
            .map_err(|e| format!("shared replay length: {e}"))?;
        Ok(file)
    }
}
pub struct SharedRam {
    ram: BTreeMap<u32, GuestRam>,
    ranges: BTreeMap<u32, Vec<(u64, u64)>>,
}
impl SharedRam {
    pub fn new(pages: &[(u32, u64, Vec<u8>)], budget: u64) -> Result<Self, String> {
        const ALIGN: u64 = 16384;
        let mut ranges: BTreeMap<u32, Vec<(u64, u64)>> = BTreeMap::new();
        for (id, off, bytes) in pages {
            if bytes.is_empty() {
                return Err("empty shared replay span".into());
            }
            ranges.entry(*id).or_default().push((
                *off,
                off.checked_add(bytes.len() as u64)
                    .ok_or("shared replay overflow")?,
            ));
        }
        fn merge(list: &mut Vec<(u64, u64)>) {
            list.sort_unstable();
            let mut merged: Vec<(u64, u64)> = Vec::new();
            for &(lo, hi) in list.iter() {
                if let Some(last) = merged.last_mut().filter(|last| last.1 >= lo) {
                    last.1 = last.1.max(hi);
                } else {
                    merged.push((lo, hi));
                }
            }
            *list = merged;
        }
        // Plan every mapping before opening files. Map captured spans separately,
        // with 16 KiB padding for host import; charge padding and internal holes.
        // Sparse backing offsets never determine the size of a host mapping.
        let mut aligned = BTreeMap::new();
        let mut remaining = budget;
        for (&id, list) in &mut ranges {
            merge(list);
            let mut spans = Vec::new();
            for &(lo, hi) in list.iter() {
                let end = hi
                    .checked_next_multiple_of(ALIGN)
                    .ok_or("shared replay rounding overflow")?;
                spans.push((lo / ALIGN * ALIGN, end));
            }
            merge(&mut spans);
            for &(lo, hi) in &spans {
                let len = hi - lo;
                usize::try_from(len).map_err(|_| "shared replay mapping length")?;
                remaining = remaining
                    .checked_sub(len)
                    .ok_or("shared replay mapping budget")?;
            }
            aligned.insert(id, spans);
        }
        let mut ram = BTreeMap::new();
        for (id, spans) in aligned {
            let mut region = GuestRam::default();
            for (lo, hi) in spans {
                // Linux matches QEMU's sealed memfd; macOS keeps its shared file.
                // GuestRam and SharedRegion retain the fd through GPU completion.
                let length = hi - lo;
                let file = replay_file(length, id)?;
                region.add(file.into_raw_fd(), lo, length, lo, 0)?;
            }
            ram.insert(id, region);
        }
        let mut result = Self { ram, ranges };
        for (id, off, bytes) in pages {
            result.write(*id, *off, bytes)?;
        }
        Ok(result)
    }
}
impl Backing for SharedRam {
    fn shared_regions(&self) -> Option<Vec<(u32, u64, opgpu_vulkan::SharedRegion)>> {
        Some(
            self.ram
                .iter()
                .flat_map(|(&id, ram)| {
                    ram.regions.iter().filter_map(move |r| {
                        let (file, region_offset, region_len) = r.shared_metadata()?;
                        let offset = region_offset;
                        Some((
                            id,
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
                })
                .collect(),
        )
    }

    fn check(&self, id: u32, off: u64, len: usize, _: bool) -> Result<(), String> {
        let end = off
            .checked_add(len as u64)
            .ok_or("shared replay overflow")?;
        if len == 0 {
            return Ok(());
        }
        let list = self.ranges.get(&id).ok_or("shared replay backing")?;
        let i = list.partition_point(|r| r.0 <= off);
        if i.checked_sub(1)
            .and_then(|i| list.get(i))
            .is_some_and(|r| end <= r.1)
        {
            Ok(())
        } else {
            Err("shared replay hole".into())
        }
    }
    fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
        self.check(id, off, out.len(), false)?;
        self.ram
            .get(&id)
            .ok_or("shared replay backing")?
            .read(off, out)
    }
    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        self.check(id, off, out.len(), false)?;
        self.ram
            .get(&id)
            .ok_or("shared replay backing")?
            .read_changed(off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.check(id, off, bytes.len(), true)?;
        self.ram
            .get(&id)
            .ok_or("shared replay backing")?
            .write(off, bytes)
    }
    fn shared_region(&self, id: u32, off: u64, len: usize) -> Option<opgpu_vulkan::SharedRegion> {
        self.check(id, off, len, false).ok()?;
        let (file, region_offset, region_len, offset) = self.ram.get(&id)?.shared_file(off, len)?;
        Some(opgpu_vulkan::SharedRegion {
            file,
            region_offset,
            region_len,
            offset,
            len,
        })
    }
    fn write_release(&mut self, spans: &[(u32, u64, usize)], bytes: &[u8]) -> Result<(), String> {
        self.publish()?;
        let mut at = 0usize;
        let &(id, base, _) = spans.first().ok_or("empty release")?;
        for &(part, off, n) in spans {
            self.check(part, off, n, true)?;
            if part != id || Some(off) != base.checked_add(at as u64) {
                return Err("split release".into());
            }
            at = at.checked_add(n).ok_or("release overflow")?;
        }
        if at != bytes.len() {
            return Err("release extent".into());
        }
        self.ram
            .get(&id)
            .ok_or("shared replay backing")?
            .write_release(base, bytes)
    }
    fn publish(&mut self) -> Result<(), String> {
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        Ok(())
    }
}
#[test]
fn shared_replay_preserves_holes_and_aliases() {
    let mut ram = SharedRam::new(
        &[(9, 16384, vec![17; 16384]), (9, 49152, vec![25; 16384])],
        32768,
    )
    .unwrap();
    assert!(ram.check(9, 32760, 16, false).is_err());
    assert!(ram.shared_region(9, 32760, 16).is_none());
    ram.write(9, 16384, &[41, 42]).unwrap();
    let mut bytes = [0; 2];
    ram.read(9, 16384, &mut bytes).unwrap();
    assert_eq!(bytes, [41, 42]);
    assert!(ram.shared_region(9, 16384, 16384).is_some());
}

#[test]
fn shared_replay_checks_rounding_and_total_mapping_budget() {
    assert!(SharedRam::new(&[(1, u64::MAX - 64, vec![0; 64])], 16384).is_err());
    assert!(SharedRam::new(&[(1, u64::MAX, vec![0; 1])], 16384).is_err());
    assert!(SharedRam::new(&[(1, 1, vec![0; 1])], 16383).is_err());
    assert!(SharedRam::new(&[(1, 0, vec![0; 1]), (2, 0, vec![0; 1])], 32767).is_err());
    // A huge sparse offset costs one aligned span, rather than mapping its hole.
    let ram = SharedRam::new(&[(1, 1 << 48, vec![0; 64])], 16384).unwrap();
    let table = ram.shared_regions().unwrap();
    assert_eq!(table.len(), 1);
    assert_eq!(table[0].1, 1 << 48);
    assert_eq!(table[0].2.region_len, 16384);
    assert!(ram.shared_region(1, 1 << 48, 64).is_some());
    assert!(ram.check(1, (1 << 48) + 64, 1, false).is_err());
}
