// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Decode every shader binary reachable without game data in this repository: unemups4's
//! self-authored GFX7 corpus (`crates/gcn/tests/corpus/*.code.bin`, assembled by llvm-mc
//! from hand-written `.s`, and the `.sb` OrbShdr wrappers around them). Read in place from
//! an unemups4 checkout; `#[ignore]`d. Run with
//!
//! ```text
//! UNEMUPS4=~/src/unemu-org/unemups4 cargo test --test shaders -- --ignored --nocapture
//! ```
//!
//! A missing `UNEMUPS4`, or a path without the corpus, fails the test. No game shader is
//! available locally (the Celeste and Little Nightmares captures hold command buffers, not
//! shader code).

use std::collections::BTreeMap;
use std::path::PathBuf;

use opgpu_gcn::{decode_all, disasm};

fn corpus() -> PathBuf {
    let root = PathBuf::from(
        std::env::var_os("UNEMUPS4")
            .expect("set UNEMUPS4 to an unemups4 checkout to run the shader test"),
    );
    let dir = root.join("crates/gcn/tests/corpus");
    assert!(dir.is_dir(), "{} is not a directory", dir.display());
    dir
}

fn words(bytes: &[u8]) -> Vec<u32> {
    assert!(bytes.len().is_multiple_of(4));
    bytes
        .chunks(4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

/// The GCN code of an OrbShdr `.sb`: the code precedes a 28-byte `ShaderBinaryInfo` whose
/// 24-bit `m_length` (bits [31:8] of the word after the 8-byte magic+version) is the code
/// size in bytes.
fn sb_code(blob: &[u8]) -> &[u8] {
    let hdr = &blob[blob.len() - 28..];
    assert_eq!(&hdr[..7], b"OrbShdr");
    let bits = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
    let len = (bits >> 8) as usize;
    &blob[..len]
}

#[test]
#[ignore = "needs UNEMUPS4 (local shader corpus)"]
fn unemups4_corpus_decodes() {
    let dir = corpus();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p.to_string_lossy();
            n.ends_with(".code.bin") || n.ends_with(".sb")
        })
        .collect();
    files.sort();
    let (mut programs, mut insts, mut failed) = (0, 0, Vec::new());
    let mut names: BTreeMap<&'static str, u32> = BTreeMap::new();
    for f in &files {
        let bytes = std::fs::read(f).unwrap();
        let code = if f.to_string_lossy().ends_with(".sb") {
            sb_code(&bytes)
        } else {
            &bytes[..]
        };
        programs += 1;
        match decode_all(&words(code)) {
            Ok(prog) => {
                insts += prog.len();
                for (_, i) in &prog {
                    *names.entry(i.name()).or_default() += 1;
                    let _ = disasm(i);
                }
            }
            Err((pc, e)) => failed.push(format!("{}: dword {pc}: {e:?}", f.display())),
        }
    }
    eprintln!(
        "{programs} programs ({} .code.bin + .sb), {insts} instructions, {} distinct opcodes, {} failed",
        files.len(),
        names.len(),
        failed.len()
    );
    for l in &failed {
        eprintln!("  {l}");
    }
    assert!(programs >= 200, "{programs}");
    assert!(failed.is_empty());
}
