//! opgpu-replay (F4): replay an OpenProspero GPU dump (graphics/protocol/SPEC.md) through the GPU
//! runtime, standing in for the kernel. S11 prototype.
//!
//!   opgpu-replay convert-scrape <capture-dir> <out.opgpu> [--first N] [--count N]
//!   opgpu-replay info <dump.opgpu>
//!   opgpu-replay run <dump.opgpu>            decode every submit with unemups4's PM4 decoder,
//!                                            answer as the runtime would (LABEL, SUBMIT_DONE,
//!                                            FLIP_DONE) and print a per-submit summary
//!
//! The PM4 decoder is unemups4's `ps4-gnm` (GPL-3.0-only until relicensed), reached by path through
//! graphics/third_party/unemups4; everything in this crate is OpenProspero's own.

mod guest;
mod protocol;
mod render;
mod run_exec;
mod scrape;
mod synth;

use protocol::{read_dump, Message, Record};
use ps4_gnm::pm4::decode::{decode_bytes, OwnedPacket};
use ps4_gnm::pm4::opcodes::{name, op};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::ExitCode;

struct Mapping {
    va: u64,
    size: u64,
    backing: u32,
    offset: u64,
}

#[derive(Default)]
struct Runtime {
    pages: HashMap<u64, Vec<u8>>,
    maps: Vec<Mapping>,
    replies: Vec<Message>,
}

impl Runtime {
    fn read(&self, va: u64, len: usize) -> Option<&[u8]> {
        let m = self.maps.iter().find(|m| va >= m.va && va + len as u64 <= m.va + m.size)?;
        let page = self.pages.get(&(m.backing as u64))?;
        let off = (m.offset + (va - m.va)) as usize;
        page.get(off..off + len)
    }

    fn submit(&mut self, ctx: u32, submit_id: u64, ibs: &[protocol::Ib]) -> String {
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        let (mut draws, mut eops, mut indirect, mut missing) = (0, 0, 0, 0);
        for ib in ibs {
            let Some(bytes) = self.read(ib.va, ib.dwords as usize * 4) else {
                missing += 1;
                continue;
            };
            for p in decode_bytes(bytes) {
                if let OwnedPacket::Type3 { opcode, body, .. } = &p {
                    *counts.entry(name(*opcode).unwrap_or("?")).or_default() += 1;
                    match *opcode {
                        op::IT_DRAW_INDEX_2 | op::IT_DRAW_INDEX_AUTO | op::IT_DRAW_INDEX_OFFSET_2 => draws += 1,
                        op::IT_INDIRECT_BUFFER => indirect += 1,
                        op::IT_EVENT_WRITE_EOP if body.len() >= 5 => {
                            eops += 1;
                            let va = (body[1] as u64) | (((body[2] & 0xffff) as u64) << 32);
                            let value = (body[3] as u64) | ((body[4] as u64) << 32);
                            self.replies.push(Message::Label { ctx, va, value, width: 8 });
                        }
                        _ => {}
                    }
                }
            }
        }
        self.replies.push(Message::SubmitDone { ctx, submit_id });
        let top: Vec<String> = {
            let mut v: Vec<_> = counts.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            v.iter().take(6).map(|(k, n)| format!("{k}={n}")).collect()
        };
        format!(
            "submit {submit_id}: {} IB(s), draws {draws}, EOP {eops}, INDIRECT_BUFFER {indirect}, unreadable IBs {missing}; top: {}",
            ibs.len(),
            top.join(" ")
        )
    }
}

fn run(path: &Path, verbose: bool) -> Result<(), String> {
    let recs = read_dump(std::fs::File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut rt = Runtime::default();
    let (mut submits, mut flips) = (0, 0);
    for r in recs {
        match r {
            Record::Pages { backing, offset, bytes } => {
                let v = rt.pages.entry(backing).or_default();
                let end = offset as usize + bytes.len();
                if v.len() < end {
                    v.resize(end, 0);
                }
                v[offset as usize..end].copy_from_slice(&bytes);
            }
            Record::Message(Message::Map { va, size, backing, backing_offset, .. }) => {
                rt.maps.push(Mapping { va, size, backing, offset: backing_offset })
            }
            Record::Message(Message::Unmap { va, size, .. }) => rt.maps.retain(|m| !(m.va == va && m.size == size)),
            Record::Message(Message::Submit { ctx, submit_id, ibs, .. }) => {
                submits += 1;
                let line = rt.submit(ctx, submit_id, &ibs);
                if verbose || submits <= 3 {
                    println!("{line}");
                }
            }
            Record::Message(Message::Flip { ctx, videoout, buffer_index, flip_arg, .. }) => {
                flips += 1;
                rt.replies.push(Message::Other { ty: protocol::ty::FLIP_DONE, body: {
                    let mut b = Vec::new();
                    b.extend_from_slice(&ctx.to_le_bytes());
                    b.extend_from_slice(&videoout.to_le_bytes());
                    b.extend_from_slice(&buffer_index.to_le_bytes());
                    b.extend_from_slice(&flip_arg.to_le_bytes());
                    b
                }});
            }
            _ => {}
        }
    }
    let labels = rt.replies.iter().filter(|m| matches!(m, Message::Label { .. })).count();
    println!("replay: {submits} submits, {flips} flips; runtime replies: {} ({labels} LABEL)", rt.replies.len());
    Ok(())
}

fn info(path: &Path) -> Result<(), String> {
    let recs = read_dump(std::fs::File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    let mut page_bytes = 0usize;
    for r in &recs {
        let k = match r {
            Record::Message(m) => format!("message 0x{:02x}", m.ty()),
            Record::Pages { bytes, .. } => {
                page_bytes += bytes.len();
                "pages".into()
            }
            Record::ExpectedReply(_) => "expected reply".into(),
            Record::ExpectedImage { .. } => "expected image".into(),
        };
        *by.entry(k).or_default() += 1;
    }
    println!("{}: {} records, {page_bytes} page bytes", path.display(), recs.len());
    for (k, n) in by {
        println!("  {k}: {n}");
    }
    Ok(())
}

fn main() -> ExitCode {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .try_init();
    let args: Vec<String> = std::env::args().collect();
    let opt = |name: &str, default: u64| -> u64 {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default)
    };
    let res = match args.get(1).map(String::as_str) {
        Some("convert-scrape") if args.len() >= 4 => {
            let caps = scrape::read_dir(Path::new(&args[2]), opt("--first", 0), opt("--count", u64::MAX));
            caps.and_then(|c| {
                let n = scrape::convert(&c, std::io::BufWriter::new(std::fs::File::create(&args[3])?))?;
                println!("converted {n} submits to {}", args[3]);
                Ok(())
            })
            .map_err(|e| e.to_string())
        }
        Some("info") if args.len() >= 3 => info(Path::new(&args[2])),
        Some("make-triangle") if args.len() >= 4 => std::fs::File::create(&args[3])
            .and_then(|f| synth::make_triangle(Path::new(&args[2]), std::io::BufWriter::new(f)))
            .map_err(|e| e.to_string()),
        Some("render") if args.len() >= 4 => render::render(args[2].clone().into(), args[3].clone().into()),
        Some("exec") if args.len() >= 3 => {
            let rec = run_exec::Recorder::default();
            run_exec::exec(Path::new(&args[2]), &rec).map(|n| {
                println!("exec: {n} submit(s) through ps4-gnm's Executor");
                print!("{}", run_exec::summarize(&rec));
            })
        }
        Some("run") if args.len() >= 3 => run(Path::new(&args[2]), args.iter().any(|a| a == "-v")),
        _ => Err("usage: opgpu-replay convert-scrape <dir> <out> [--first N] [--count N] | info <dump> | run <dump> [-v]".into()),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("opgpu-replay: {e}");
            ExitCode::FAILURE
        }
    }
}
