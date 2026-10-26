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
