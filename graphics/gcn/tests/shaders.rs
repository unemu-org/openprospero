// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Decode, and analyse the control flow of, every shader binary reachable without game data
//! in this repository: unemups4's self-authored GFX7 corpus (`crates/gcn/tests/corpus/
//! *.code.bin`, assembled by llvm-mc from hand-written `.s`, and the `.sb` OrbShdr wrappers
//! around them). Read in place from an unemups4 checkout; `#[ignore]`d. Run with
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

use opgpu_gcn::cfg::{check_call, exec, structurize, CfgError, Kind, Program, Unsupported};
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

fn files() -> Vec<PathBuf> {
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
    files
}

/// The code dwords of a corpus file.
fn code_of(f: &PathBuf) -> Vec<u32> {
    let bytes = std::fs::read(f).unwrap();
    if f.to_string_lossy().ends_with(".sb") {
        words(sb_code(&bytes))
    } else {
        words(&bytes)
    }
}

#[test]
#[ignore = "needs UNEMUPS4 (local shader corpus)"]
fn unemups4_corpus_decodes() {
    let files = files();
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

/// Build a corpus program: as a shader, or, when it returns with `s_setpc_b64` (a fetch
/// shader), as a subroutine.
fn build(code: &[u32]) -> Result<Program, CfgError> {
    match Program::build(code, Kind::Shader) {
        Err(CfgError::Unsupported {
            what: Unsupported::IndirectJump,
            ..
        }) => Program::build(code, Kind::Subroutine),
        r => r,
    }
}

#[test]
#[ignore = "needs UNEMUPS4 (local shader corpus)"]
fn unemups4_corpus_control_flow() {
    let files = files();
    let mut outcome: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let (mut branching, mut subroutines, mut loops, mut ifs, mut dup, mut masks) =
        (0, 0, 0, 0, 0, 0);
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let r = build(&code_of(f)).and_then(|p| {
            let s = structurize(&p)?;
            Ok((p, s))
        });
        let key = match &r {
            Ok((p, s)) => {
                branching += usize::from(p.blocks.len() > 1);
                subroutines += usize::from(p.kind == Kind::Subroutine);
                loops += s.loops.len();
                ifs += s.root.describe(p).matches("if@").count();
                dup += usize::from(!s.duplicated.is_empty());
                masks += exec::scc_mask_tests(p).len();
                "structured".to_string()
            }
            Err(e) => {
                eprintln!("  {name}: {e:?}");
                format!("refused: {}", e.reason())
            }
        };
        outcome.entry(key).or_default().push(name);
    }
    for (k, v) in &outcome {
        eprintln!("{k}: {}", v.len());
    }
    eprintln!(
        "{} programs; {branching} with branches, {subroutines} subroutines; {ifs} selections, \
         {loops} loops; {dup} with duplicated tails; {masks} SCC branches testing an EXEC mask",
        files.len()
    );
    // The fetch-shader calls of the corpus fit their fetch shaders.
    let dir = corpus();
    let get = |n: &str| build(&words(&std::fs::read(dir.join(n)).unwrap())).unwrap();
    let fetch = get("fetch_pos_vs.code.bin");
    for caller in ["inline_fetch_vs.code.bin", "inline_multi_fetch_vs.code.bin"] {
        let vs = get(caller);
        let calls: Vec<usize> = vs.calls().collect();
        assert_eq!(calls.len(), 1, "{caller}");
        assert_eq!(check_call(&vs, calls[0], &fetch), Ok(()), "{caller}");
    }
    assert!(files.len() >= 200);
    assert_eq!(outcome.get("structured").map_or(0, Vec::len), files.len());
}
