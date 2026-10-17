// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Decode command buffers captured from games. The captures are game data and are not
//! in this repository; the tests read them in place from an unemups4 checkout. They are
//! `#[ignore]`d, so a plain `cargo test` lists them as ignored instead of passing without
//! data. Run them with
//!
//! ```text
//! UNEMUPS4=~/src/unemu-org/unemups4 cargo test --test captures -- --ignored
//! ```
//!
//! A missing `UNEMUPS4`, or a path without the expected capture files, fails the test.
//!
//! * under `$UNEMUPS4`:
//!   `data/celeste-real-dcb/*.bin`: 600 DCBs from Celeste on a real PS4.
//!   `dumps/ln-rings/*_[dc]cb.bin` and `dumps/ln/*_[dc]cb.bin`: Little Nightmares DCBs and
//!   CCBs captured by unemups4.
//!   `dumps/scrape2/*_dcb.bin`, `dumps/yellow-sky-scrape/*_dcb.bin`: further unemups4 DCB
//!   captures (game not recorded next to them).
//!
//! The captures carry no GPU VA, so items are labelled from VA 0.
//!
//! Add `--nocapture` to see the opcode census.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use opgpu_pm4::{opcode, Item, Op, ShadowRegs, Walker};

#[derive(Default, Debug)]
struct Census {
    files: usize,
    packets: u64,
    by_opcode: BTreeMap<u8, u64>,
    compute_bit: u64,
    predicated: u64,
    reserved_bits: u64,
    unknown: BTreeMap<u8, u64>,
    short: BTreeMap<u8, u64>,
    type0: u64,
    type1: u64,
    type2: u64,
    nop_pad: u64,
    jumps: u64,
    truncated: Vec<String>,
    trailing: Vec<String>,
    reg_errors: Vec<String>,
}

fn root() -> PathBuf {
    let root = PathBuf::from(
        std::env::var_os("UNEMUPS4")
            .expect("set UNEMUPS4 to an unemups4 checkout to run the capture tests"),
    );
    assert!(
        root.is_dir(),
        "UNEMUPS4={} is not a directory",
        root.display()
    );
    root
}

fn files(dir: &Path, suffixes: &[&str]) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy();
            suffixes.iter().any(|s| n.ends_with(s))
        })
        .collect();
    v.sort();
    v
}

fn census(paths: &[PathBuf]) -> Census {
    let mut c = Census::default();
    for p in paths {
        let bytes = std::fs::read(p).unwrap();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let mut regs = ShadowRegs::new();
        c.files += 1;
        for item in Walker::new(&bytes, 0) {
            if let Err(e) = regs.apply(&item) {
                c.reg_errors.push(format!("{name} @{:#x}: {e}", item.va()));
            }
            match item {
                Item::Type3 { header, op, .. } => {
                    c.packets += 1;
                    *c.by_opcode.entry(header.opcode()).or_default() += 1;
                    c.compute_bit +=
                        (header.shader_type() == opgpu_pm4::ShaderType::Compute) as u64;
                    c.predicated += header.predicate() as u64;
                    c.reserved_bits +=
                        (header.reserved_bits() != 0 || header.reset_filter_cam()) as u64;
                    match op {
                        Op::Unknown { opcode, .. } => *c.unknown.entry(opcode).or_default() += 1,
                        Op::Short { opcode, .. } => *c.short.entry(opcode).or_default() += 1,
                        Op::Jump(_) => c.jumps += 1,
                        _ => {}
                    }
                }
                Item::Type0 { .. } => c.type0 += 1,
                Item::Type1 { .. } => c.type1 += 1,
                Item::Type2 { .. } => c.type2 += 1,
                Item::NopPad { .. } => c.nop_pad += 1,
                Item::Truncated { va, need, have, .. } => c
                    .truncated
                    .push(format!("{name} @{va:#x}: need {need}, have {have}")),
                Item::TrailingBytes { va, len } => {
                    c.trailing.push(format!("{name} @{va:#x}: {len} bytes"))
                }
            }
        }
    }
    c
}

fn report(label: &str, c: &Census) {
    eprintln!(
        "== {label}: {} files, {} Type-3 packets",
        c.files, c.packets
    );
    for (op, n) in &c.by_opcode {
        eprintln!("   {op:#04x} {:<24} {n}", opcode::name(*op).unwrap_or("?"));
    }
    eprintln!(
        "   compute-bit {}  predicated {}  reserved-bits {}  type0 {}  type1 {}  type2 {}  nop-pad {}  jumps {}",
        c.compute_bit, c.predicated, c.reserved_bits, c.type0, c.type1, c.type2, c.nop_pad, c.jumps
    );
    eprintln!(
        "   unknown {:?}  short {:?}  truncated {}  trailing {}  register errors {}",
        c.unknown,
        c.short,
        c.truncated.len(),
        c.trailing.len(),
        c.reg_errors.len()
    );
    for l in c
        .truncated
        .iter()
        .chain(&c.trailing)
        .chain(&c.reg_errors)
        .take(10)
    {
        eprintln!("   {l}");
    }
}

#[test]
#[ignore = "needs UNEMUPS4 (local captures)"]
fn celeste_real_console_dcbs() {
    let dir = root().join("data/celeste-real-dcb");
    let paths = files(&dir, &[".bin"]);
    assert!(!paths.is_empty(), "no captures in {}", dir.display());
    let c = census(&paths);
    report("Celeste (real PS4)", &c);
    assert_eq!(c.files, 600);
    assert_eq!(c.packets, 122_612);
    assert!(c.unknown.is_empty() && c.short.is_empty(), "{c:?}");
    assert!(c.truncated.is_empty() && c.trailing.is_empty());
    assert!(c.reg_errors.is_empty(), "{:?}", c.reg_errors);
    assert_eq!(
        (c.type0, c.type1, c.type2, c.nop_pad, c.jumps),
        (0, 0, 0, 0, 0)
    );
    assert_eq!(c.by_opcode.len(), 16);
    assert_eq!(c.by_opcode[&opcode::SET_CONTEXT_REG], 73_086);
    assert_eq!(c.by_opcode[&opcode::SET_SH_REG], 20_196);
    assert_eq!(c.by_opcode[&opcode::NOP], 15_902);
}

#[test]
#[ignore = "needs UNEMUPS4 (local captures)"]
fn little_nightmares_captures() {
    let r = root();
    let mut paths = files(&r.join("dumps/ln-rings"), &["_dcb.bin", "_ccb.bin"]);
    paths.extend(files(&r.join("dumps/ln"), &["_dcb.bin", "_ccb.bin"]));
    assert!(
        !paths.is_empty(),
        "no captures under {}",
        r.join("dumps").display()
    );
    let c = census(&paths);
    report("Little Nightmares (unemups4 captures)", &c);
    assert!(c.unknown.is_empty() && c.short.is_empty(), "{c:?}");
}

#[test]
#[ignore = "needs UNEMUPS4 (local captures)"]
fn other_unemups4_captures() {
    let r = root();
    let mut paths = files(&r.join("dumps/scrape2"), &["_dcb.bin", "_ccb.bin"]);
    paths.extend(files(
        &r.join("dumps/yellow-sky-scrape"),
        &["_dcb.bin", "_ccb.bin"],
    ));
    assert!(
        !paths.is_empty(),
        "no captures under {}",
        r.join("dumps").display()
    );
    let c = census(&paths);
    report("dumps/scrape2 + dumps/yellow-sky-scrape", &c);
    assert!(c.unknown.is_empty() && c.short.is_empty(), "{c:?}");
}
