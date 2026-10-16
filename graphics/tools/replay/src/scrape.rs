//! Converter: ps4-gnm-scrape captures (unemups4 tools/ps4-gnm-scrape, one `.bin` of DCB or CCB bytes
//! plus a `.txt` of metadata per submit) to an OpenProspero GPU dump (SPEC.md).
//!
//! What a scrape capture holds: the command-buffer bytes and the frame / submit / kind / flip facts.
//! What it does NOT hold: the buffer's GPU virtual address, and any memory the PM4 references
//! (shaders, vertex/index buffers, textures, render targets, labels). So the converter places each
//! command buffer at a synthetic VA (recorded as such) and the dump carries no other pages; a
//! replay can decode and walk the stream, not render it.

use crate::protocol::{attr, DumpWriter, Ib, Message};
use std::fs;
use std::io;
use std::path::Path;

pub const SYNTH_BASE: u64 = 0x7e_0000_0000; // synthetic, outside any Orbis range we know
const PAGE: u64 = 0x4000;

pub struct Capture {
    pub frame: u64,
    pub sub: u32,
    pub is_ccb: bool,
    pub flip: bool,
    pub bytes: Vec<u8>,
}

fn field<'a>(txt: &'a str, key: &str) -> Option<&'a str> {
    txt.lines().find_map(|l| {
        let mut it = l.splitn(2, char::is_whitespace);
        (it.next() == Some(key)).then(|| it.next().unwrap_or("").trim())
    })
}

pub fn read_dir(dir: &Path, first: u64, count: u64) -> io::Result<Vec<Capture>> {
    let mut names: Vec<_> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.ends_with(".bin") && n.starts_with("frame"))
        .collect();
    names.sort();
    let mut out = Vec::new();
    for n in names {
        let txt = fs::read_to_string(dir.join(n.replace(".bin", ".txt"))).unwrap_or_default();
        let frame: u64 = field(&txt, "frame").and_then(|v| v.parse().ok())
            .or_else(|| n[5..11].parse().ok()).unwrap_or(0);
        if frame < first || frame >= first + count {
            continue;
        }
        let sub = n.split("_sub").nth(1).and_then(|s| s.split('_').next()).and_then(|s| s.parse().ok()).unwrap_or(0);
        out.push(Capture {
            frame,
            sub,
            is_ccb: field(&txt, "is_ccb") == Some("true") || n.contains("_ccb"),
            flip: field(&txt, "flip") == Some("true"),
            bytes: fs::read(dir.join(&n))?,
        });
    }
    Ok(out)
}

/// Write `caps` as one context's message stream. Returns the number of submits written.
pub fn convert(caps: &[Capture], out: impl io::Write) -> io::Result<usize> {
    let mut w = DumpWriter::new(out)?;
    w.message(&Message::Hello { min: 0, max: 0, features: 0 })?;
    w.message(&Message::ContextCreate { ctx: 1, pid: 0, platform: 0 })?;
    let mut va = SYNTH_BASE;
    for (i, c) in caps.iter().enumerate() {
        let size = (c.bytes.len() as u64).div_ceil(PAGE) * PAGE;
        let backing = i as u32 + 1;
        w.message(&Message::Map { ctx: 1, va, size, attr: attr::CPU_R | attr::GPU_R, backing, backing_offset: 0 })?;
        w.pages(backing as u64, 0, &c.bytes)?;
        let submit_id = i as u64 + 1;
        w.message(&Message::Submit {
            ctx: 1,
            queue: 0,
            submit_id,
            flags: c.flip as u32,
            ibs: vec![Ib { va, dwords: (c.bytes.len() / 4) as u32, kind: c.is_ccb as u32 }],
        })?;
        if c.flip {
            w.message(&Message::Flip { ctx: 1, videoout: 0, buffer_index: (c.frame % 2) as u32, flip_arg: c.frame, submit_id })?;
        }
        va += size;
    }
    w.message(&Message::ContextDestroy { ctx: 1 })?;
    Ok(caps.len())
}
