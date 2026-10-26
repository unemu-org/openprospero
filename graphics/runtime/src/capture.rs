// SPDX-License-Identifier: BSD-2-Clause
//! Optional bounded IB observation through confirmed MAPs, before execution.
//! No guest CPU residency/protection or kernel PM4 reads are required.
use crate::{Backing, Runtime};
use opgpu_vhost::proto::{Header, Message};
use std::{collections::BTreeMap, fs::File, io::Write, path::PathBuf};

pub struct Capture {
    directory: PathBuf,
    manifest: File,
    pids: BTreeMap<u32, u32>,
    reserved: usize,
    records: usize,
    frame_saved: bool,
}
impl Capture {
    pub fn new(directory: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&directory)?;
        let manifest = File::options()
            .write(true)
            .create_new(true)
            .open(directory.join("captures.jsonl"))?;
        Ok(Self {
            directory,
            manifest,
            pids: BTreeMap::new(),
            reserved: 0,
            records: 0,
            frame_saved: false,
        })
    }
    pub fn reset_contexts(&mut self) {
        self.pids.clear();
    }

    pub fn observe(
        &mut self,
        runtime: &Runtime,
        backing: &impl Backing,
        bytes: &[u8],
    ) -> std::io::Result<()> {
        let Ok(header) = Header::parse(bytes) else {
            return Ok(());
        };
        if header.ty == 0x10 && bytes.len() == 28 {
            self.pids.insert(
                u32::from_le_bytes(bytes[16..20].try_into().unwrap()),
                u32::from_le_bytes(bytes[20..24].try_into().unwrap()),
            );
        }
        if header.ty == 0x11 && bytes.len() == 20 {
            self.pids
                .remove(&u32::from_le_bytes(bytes[16..20].try_into().unwrap()));
        }
        let Some(Ok((
            _,
            Message::Submit {
                ctx,
                queue,
                submit_id,
                flip_token,
                packets,
            },
        ))) = Message::parse(bytes)
        else {
            return Ok(());
        };
        if !self.frame_saved {
            let submit = crate::Submit {
                ctx,
                queue,
                submit_id,
                flip_token,
                flags: 0,
                ibs: packets
                    .iter()
                    .map(|ib| crate::Ib {
                        va: ib.va,
                        dwords: ib.dwords,
                        kind: ib.kind,
                    })
                    .collect(),
            };
            if let Some(dump) = draw_frame(runtime, backing, &submit) {
                let mut file = File::options()
                    .write(true)
                    .create_new(true)
                    .open(self.directory.join("draw-frame.opgpdump"))?;
                file.write_all(&dump.encode())?;
                self.frame_saved = true;
            }
        }
        for (index, ib) in packets.iter().enumerate() {
            if self.records == 4096 {
                break;
            }
            let size = ib.dwords as usize * 4;
            let n = size.min(65536).min(524288 - self.reserved);
            self.reserved += n;
            let record = self.records;
            self.records += 1;
            let mut data = vec![0; n];
            let available = n != 0
                && runtime
                    .mappings
                    .read(backing, ctx, ib.va, &mut data)
                    .is_ok();
            let name = format!("ib-{record:04}.bin");
            let file = if available {
                let mut file = File::options()
                    .write(true)
                    .create_new(true)
                    .open(self.directory.join(&name))?;
                file.write_all(&data)?;
                format!("\"{name}\"")
            } else {
                "null".into()
            };
            let pid = self.pids.get(&ctx).copied().unwrap_or(0);
            writeln!(self.manifest,
                "{{\"pid\":{pid},\"ctx\":{ctx},\"request_seq\":{},\"submit_id\":{submit_id},\"queue\":{queue},\"flip_token\":{flip_token},\"index\":{index},\"address\":{},\"kind\":{},\"size\":{size},\"captured\":{n},\"recovered\":{},\"complete\":{},\"truncated\":{},\"file\":{file}}}",
                header.seq, ib.va, ib.kind, if available { n } else { 0 }, available, n < size)?;
        }
        Ok(())
    }
}

/// A bounded private replay of the first direct draw submit. This deliberately captures
/// dependencies, not just IB bytes: code, embedded constants, labels and colour surfaces.
/// It is not a general resource tracker (indirect IBs, image/LDS and fetch calls need one).
fn draw_frame(
    runtime: &Runtime,
    backing: &impl Backing,
    submit: &crate::Submit,
) -> Option<crate::dump::Dump> {
    use crate::{
        dump::{self, Dump, Record},
        Map,
    };
    use opgpu_drawstate::state::{self, DrawPacket, PacketState};
    use opgpu_pm4::{packet::Op, Item, Walker};
    use std::collections::BTreeSet;
    let mut pages = BTreeSet::new();
    let mut add = |va: u64, size: u64| -> Option<()> {
        if size == 0 || size > 48 * 1024 * 1024 {
            return None;
        }
        let end = va.checked_add(size)?;
        if end > 1 << 40 {
            return None;
        }
        for page in (va & !16383..end).step_by(16384) {
            pages.insert(page);
        }
        (pages.len() < 3072).then_some(())
    };
    // Use the same installed CP image and pre-submit shadow as execution.
    let mut regs = runtime.state(submit.ctx)?.regs.clone();
    let mut packets = PacketState::default();
    let mut found = false;
    for ib in &submit.ibs {
        add(ib.va, u64::from(ib.dwords) * 4)?;
        if ib.dwords > 16384 {
            return None;
        }
        let mut bytes = vec![0; ib.dwords as usize * 4];
        runtime
            .mappings
            .read(backing, submit.ctx, ib.va, &mut bytes)
            .ok()?;
        for item in Walker::new(&bytes, ib.va) {
            regs.apply(&item).ok()?;
            if let Item::Type3 { op, .. } = item {
                match op {
                    Op::NumInstances { count } => packets.num_instances = Some(count),
                    Op::IndexType { value } => packets.index_type = Some(value),
                    Op::EndOfPipe(e) => add(e.addr, 8)?,
                    Op::WriteData(w) => add(w.addr(), w.data.len() as u64 * 4)?,
                    Op::Jump(_) => return None,
                    _ => (),
                }
            }
            let draw = match item {
                Item::Type3 { header, ref op, .. } => DrawPacket::from_op(header, op),
                _ => None,
            };
            if let Some(draw) = draw {
                let d = state::derive(&regs, &packets, draw);
                found = true;
                for s in &d.shaders {
                    add(s.addr, 256)?;
                    // User pointer / inline V# base candidates: capture only readable
                    // pages. Absent candidates are not substituted into replay memory.
                    for pair in s.user_data.windows(2) {
                        let va = u64::from(pair[0]) | (u64::from(pair[1] & 0xffff) << 32);
                        if va != 0 && va < 1 << 40 {
                            add(va, 4)?;
                        }
                    }
                }
                for t in &d.targets {
                    let r = opgpu_surface::resolve::color_target(
                        &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                        t,
                    )
                    .ok()?;
                    add(r.base, r.bytes)?;
                }
            }
        }
    }
    if !found {
        return None;
    }
    let mut records = vec![Record::Message(dump::create_message(submit.ctx, 0, 1))];
    for (id, va) in pages.into_iter().enumerate() {
        let mut bytes = vec![0; 16384];
        if runtime
            .mappings
            .read(backing, submit.ctx, va, &mut bytes)
            .is_err()
        {
            continue;
        }
        let original = runtime
            .mappings
            .entries(submit.ctx)
            .ok()?
            .iter()
            .find(|m| m.va <= va && va + 16384 <= m.va + m.size)?;
        let map = Map {
            va,
            size: 16384,
            attr: original.attr,
            backing: id as u32,
            backing_offset: 0,
        };
        records.push(Record::Message(dump::map_message(submit.ctx, &map, 1)));
        records.push(Record::Page {
            id: id as u32,
            offset: 0,
            bytes,
        });
    }
    records.push(Record::Message(dump::submit_message(submit, 2)));
    Some(Dump { records })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dump, Ib, Map, PageImages, Submit, GPU_READ};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn mapped_capture_is_bounded_records_missing_bytes_and_never_writes_empty_files() {
        let directory = std::env::temp_dir().join(format!(
            "opgpu-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut capture = Capture::new(directory.clone()).unwrap();
        let mut runtime = Runtime::default();
        runtime.create(1).unwrap();
        runtime
            .mappings
            .map(
                1,
                Map {
                    va: 0x10000,
                    size: 131072,
                    attr: GPU_READ,
                    backing: 9,
                    backing_offset: 0,
                },
            )
            .unwrap();
        let mut pages = PageImages::default();
        pages.insert(9, 0, vec![0xa5; 131072]).unwrap();
        capture
            .observe(&runtime, &pages, &dump::create_message(1, 456, 1))
            .unwrap();
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![
                Ib {
                    va: 0x10000,
                    dwords: 32768,
                    kind: 0
                };
                128
            ],
        };
        capture
            .observe(&runtime, &pages, &dump::submit_message(&submit, 2))
            .unwrap();
        assert_eq!(capture.reserved, 524288);
        assert_eq!(capture.records, 128);
        let manifest = std::fs::read_to_string(directory.join("captures.jsonl")).unwrap();
        assert_eq!(manifest.lines().count(), 128);
        assert_eq!(manifest.matches("\"file\":null").count(), 120);
        assert!(manifest.lines().all(|line| line.contains("\"pid\":456")));
        let files: Vec<_> = std::fs::read_dir(&directory)
            .unwrap()
            .map(Result::unwrap)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "bin"))
            .collect();
        assert_eq!(files.len(), 8);
        for file in files {
            assert_eq!(std::fs::read(file.path()).unwrap(), vec![0xa5; 65536]);
        }
        drop(capture);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn revoked_mapping_has_metadata_without_a_binary() {
        let directory = std::env::temp_dir().join(format!(
            "opgpu-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut capture = Capture::new(directory.clone()).unwrap();
        let mut runtime = Runtime::default();
        runtime.create(1).unwrap();
        let submit = Submit {
            ctx: 1,
            queue: 0,
            submit_id: 1,
            flip_token: 0,
            flags: 0,
            ibs: vec![Ib {
                va: 0x10000,
                dwords: 4,
                kind: 0,
            }],
        };
        capture
            .observe(
                &runtime,
                &PageImages::default(),
                &dump::submit_message(&submit, 1),
            )
            .unwrap();
        let manifest = std::fs::read_to_string(directory.join("captures.jsonl")).unwrap();
        assert!(manifest.contains("\"recovered\":0,\"complete\":false"));
        assert!(manifest.contains("\"file\":null"));
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
        drop(capture);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
