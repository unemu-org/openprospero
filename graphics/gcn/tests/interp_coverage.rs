// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Which opcodes the interpreter implements, measured: every encoding of the LLVM corpus
//! (tests/data/llvm_corpus.txt) runs alone in a permissive environment; an opcode is
//! implemented if no encoding of it returns `InterpError::Unimplemented`. Also every opcode
//! the LLVM-compiled CFG corpus uses must be implemented, and every implemented opcode must
//! have its guide page in tests/data/interp_refs.txt.

mod interp_support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use interp_support::{alone, probe, unimplemented};
use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::decode;

fn data(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name),
    )
    .unwrap()
}

fn hex(s: &str) -> Vec<u32> {
    s.split_whitespace()
        .map(|h| u32::from_str_radix(h, 16).unwrap())
        .collect()
}

/// `(format, name) -> (encodings probed, implemented)`.
pub fn implemented() -> BTreeMap<(String, &'static str), bool> {
    let mut out: BTreeMap<(String, &'static str), bool> = BTreeMap::new();
    for line in data("llvm_corpus.txt").lines() {
        let Some((_, rest)) = line.split_once('\t') else {
            continue;
        };
        let Some((h, _)) = rest.split_once('\t') else {
            continue;
        };
        let w = hex(h);
        let i = decode(&w).unwrap();
        let Some(code) = alone(&i, &w) else { continue };
        let ok = !unimplemented(&probe(&code));
        let e = out
            .entry((format!("{:?}", i.format), i.name()))
            .or_insert(true);
        *e &= ok;
    }
    out
}

#[test]
fn implemented_opcodes_are_counted_and_cited() {
    let imp = implemented();
    let mut by: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for ((f, _), ok) in &imp {
        let e = by.entry(f.as_str()).or_default();
        e.0 += 1;
        e.1 += usize::from(*ok);
    }
    for (f, (n, k)) in &by {
        println!("{f}: {k} of {n}");
    }
    let names: BTreeSet<&str> = imp
        .iter()
        .filter(|(_, ok)| **ok)
        .map(|((_, n), _)| *n)
        .collect();
    println!("{} distinct implemented opcode names", names.len());
    let refs = data("interp_refs.txt");
    let cited: BTreeSet<&str> = refs
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').next())
        .collect();
    let missing: Vec<&&str> = names.iter().filter(|n| !cited.contains(**n)).collect();
    assert!(
        missing.is_empty(),
        "implemented without a guide reference: {missing:?}"
    );
}

#[test]
fn llvm_compiled_programs_use_only_implemented_opcodes() {
    let imp = implemented();
    let mut used: BTreeMap<(String, &'static str), usize> = BTreeMap::new();
    for line in data("cfg_corpus.txt")
        .lines()
        .filter(|l| l.starts_with("llc_") || l.starts_with("random_"))
    {
        let w = hex(line.rsplit('\t').next().unwrap());
        let p = Program::build(&w, Kind::Shader).unwrap();
        for (_, i) in &p.insts {
            *used
                .entry((format!("{:?}", i.format), i.name()))
                .or_default() += 1;
        }
    }
    let missing: Vec<_> = used
        .keys()
        .filter(|k| {
            !imp.get(*k).copied().unwrap_or(false)
                && !k.1.starts_with("s_cbranch")
                && k.1 != "s_branch"
                && k.1 != "s_endpgm"
        })
        .collect();
    println!("{} opcodes used by the LLVM-compiled corpus", used.len());
    assert!(missing.is_empty(), "{missing:?}");
}
