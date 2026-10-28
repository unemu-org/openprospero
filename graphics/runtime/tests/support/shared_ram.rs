// SPDX-License-Identifier: BSD-2-Clause
//! File-backed replay RAM. Holes remain holes even though each sparse file has
//! a larger physical allocation; GPU VA authority still belongs to Mappings.
use opgpu_runtime::Backing;
use opgpu_vhost::mem::GuestRam;
use std::{collections::BTreeMap, os::fd::IntoRawFd};
pub struct SharedRam {
    ram: BTreeMap<u32, GuestRam>,
    ranges: BTreeMap<u32, Vec<(u64, u64)>>,
}
impl SharedRam {
    pub fn new(pages: &[(u32, u64, Vec<u8>)]) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut ranges: BTreeMap<u32, Vec<(u64, u64)>> = BTreeMap::new();
        for (id, off, bytes) in pages {
            assert!(!bytes.is_empty());
            ranges
                .entry(*id)
                .or_default()
                .push((*off, off.checked_add(bytes.len() as u64).unwrap()));
        }
        let mut ram = BTreeMap::new();
        for (&id, list) in &mut ranges {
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
            // File data and captures stay outside the repository; unlink as
            // soon as the owning fd exists. Sparse offsets preserve GPA values.
            let path = std::env::temp_dir().join(format!(
                "opgpu-shared-replay-{}-{}-{id}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            std::fs::remove_file(path).unwrap();
            let length = list.last().unwrap().1.next_multiple_of(16384);
            file.set_len(length).unwrap();
            let mut region = GuestRam::default();
            region.add(file.into_raw_fd(), 0, length, 0, 0).unwrap();
            ram.insert(id, region);
        }
        let mut result = Self { ram, ranges };
        for (id, off, bytes) in pages {
            result.write(*id, *off, bytes).unwrap();
        }
        result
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
        self.ram[&id].read(off, out)
    }
    fn read_changed(&self, id: u32, off: u64, out: &mut [u8]) -> Result<bool, String> {
        self.check(id, off, out.len(), false)?;
        self.ram[&id].read_changed(off, out)
    }
    fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
        self.check(id, off, bytes.len(), true)?;
        self.ram[&id].write(off, bytes)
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
        let mut at = 0;
        let &(id, base, _) = spans.first().ok_or("empty release")?;
        for &(part, off, n) in spans {
            self.check(part, off, n, true)?;
            if part != id || off != base + at as u64 {
                return Err("split release".into());
            }
            at += n;
        }
        if at != bytes.len() {
            return Err("release extent".into());
        }
        self.ram[&id].write_release(base, bytes)
    }
    fn publish(&mut self) -> Result<(), String> {
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        Ok(())
    }
}
#[test]
fn shared_replay_preserves_holes_and_aliases() {
    let mut ram = SharedRam::new(&[(9, 16384, vec![17; 16384]), (9, 49152, vec![25; 16384])]);
    assert!(ram.check(9, 32760, 16, false).is_err());
    assert!(ram.shared_region(9, 32760, 16).is_none());
    ram.write(9, 16384, &[41, 42]).unwrap();
    let mut bytes = [0; 2];
    ram.read(9, 16384, &mut bytes).unwrap();
    assert_eq!(bytes, [41, 42]);
    assert!(ram.shared_region(9, 16384, 16384).is_some());
}
