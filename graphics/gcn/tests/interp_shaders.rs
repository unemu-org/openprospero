// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The interpreter on unemups4's shader corpus (read in place; `#[ignore]`d):
//!
//! ```text
//! UNEMUPS4=~/src/unemu-org/unemups4 cargo test --release --test interp_shaders -- --ignored --nocapture
//! ```
//!
//! 1. Opcode coverage: every distinct opcode (format and name) of the corpus runs alone in a
//!    permissive environment; the test reports how many are implemented and fails if one is
//!    not.
//! 2. Whole programs: every program runs from its entry with zero inputs (zero memory, zero
//!    texels, EXEC all ones), and the outcomes are counted by reason. Zero inputs are not
//!    the inputs the shaders were written for; this shows that execution reaches
//!    `s_endpgm`, not that results are right.
//!
//! A missing `UNEMUPS4`, or a path without the corpus, fails the test.

mod interp_support;

use std::collections::BTreeMap;
use std::path::PathBuf;

use interp_support::{alone, probe, unimplemented, ZeroImages, Zeros};
use opgpu_gcn::cfg::{CfgError, Kind, Program, Unsupported};
use opgpu_gcn::interp::{self, Env, InterpError, Wave};

fn corpus() -> PathBuf {
    let root =
        PathBuf::from(std::env::var_os("UNEMUPS4").expect("set UNEMUPS4 to an unemups4 checkout"));
    let dir = root.join("crates/gcn/tests/corpus");
    assert!(dir.is_dir(), "{} is not a directory", dir.display());
    dir
}

fn words(b: &[u8]) -> Vec<u32> {
    b.chunks(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn programs() -> Vec<(String, Vec<u32>)> {
    let mut v: Vec<(String, Vec<u32>)> = std::fs::read_dir(corpus())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.to_string_lossy().ends_with(".code.bin") || p.to_string_lossy().ends_with(".sb")
        })
        .map(|p| {
            let b = std::fs::read(&p).unwrap();
            let code = if p.to_string_lossy().ends_with(".sb") {
                let h = &b[b.len() - 28..];
                let len = (u32::from_le_bytes([h[8], h[9], h[10], h[11]]) >> 8) as usize;
                b[..len].to_vec()
            } else {
                b
            };
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                words(&code),
            )
        })
        .collect();
    v.sort();
    v
}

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
fn unemups4_corpus_runs() {
    let progs = programs();
    assert!(progs.len() >= 200);
    // 1. opcode coverage
    let mut ops: BTreeMap<String, bool> = BTreeMap::new();
    for (_, code) in &progs {
        let p = build(code).unwrap();
        for (o, i) in &p.insts {
            let key = format!("{:?} {}", i.format, i.name());
            let Some(one) = alone(i, &code[*o..]) else {
                ops.entry(key).or_insert(true);
                continue;
            };
            let ok = !unimplemented(&probe(&one));
            *ops.entry(key).or_insert(true) &= ok;
        }
    }
    let missing: Vec<&String> = ops.iter().filter(|(_, ok)| !**ok).map(|(k, _)| k).collect();
    println!(
        "opcodes: {} of {} used by the corpus implemented (control flow counted as implemented)",
        ops.len() - missing.len(),
        ops.len()
    );
    for m in &missing {
        println!("  not implemented: {m}");
    }
    // 2. whole programs
    let fetch = progs
        .iter()
        .find(|(n, _)| n == "fetch_pos_vs.code.bin")
        .map(|(_, c)| Program::build(c, Kind::Subroutine).unwrap())
        .unwrap();
    let mut subs = BTreeMap::new();
    subs.insert(0u64, fetch);
    let mut outcome: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, code) in &progs {
        let p = build(code).unwrap();
        if p.kind == Kind::Subroutine {
            outcome
                .entry("subroutine (not run alone)".into())
                .or_default()
                .push(name.clone());
            continue;
        }
        let mut w = Wave {
            exec: u64::MAX,
            m0: u32::MAX,
            lds: vec![0; 65536],
            ..Wave::default()
        };
        let mut mem = Zeros;
        let mut img = ZeroImages;
        let mut env = Env {
            code_va: 0x1000_0000,
            subroutines: &subs,
            memory: &mut mem,
            images: Some(&mut img),
            max_instructions: 1_000_000,
            memtime: 0,
        };
        let key = match interp::run(&mut w, &p, &mut env) {
            Ok(_) => "ran to s_endpgm".to_string(),
            Err(InterpError::Unimplemented { name, .. }) => format!("unimplemented {name}"),
            Err(InterpError::Unsupported { name, why, .. }) => format!("unsupported {name}: {why}"),
            Err(e) => format!("{e:?}").split(" {").next().unwrap().to_string(),
        };
        outcome.entry(key).or_default().push(name.clone());
    }
    for (k, v) in &outcome {
        println!("{k}: {} {:?}", v.len(), &v[..v.len().min(4)]);
    }
    assert!(missing.is_empty());
}
