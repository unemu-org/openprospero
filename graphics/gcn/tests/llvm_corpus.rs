// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The LLVM corpus (`tests/data/llvm_corpus.txt`, `oracle/llvm_corpus.py`): every encoding
//! LLVM 21 produced for GFX7 is decoded, must have LLVM's length and must disassemble to
//! LLVM's canonical text.

use std::collections::BTreeMap;

use opgpu_gcn::{decode, disasm};

const DATA: &str = include_str!("data/llvm_corpus.txt");

/// Encodings where LLVM's text is wrong and ours is kept: `ds_swizzle_b32` offset 0x7fff
/// has AND, OR and XOR masks all set, which no `swizzle(BITMASK_PERM, ...)` string can
/// express; LLVM prints `"00000"`, which reassembles to offset 0. We print the raw offset.
const LLVM_LOSSY: &[&str] = &["d8d47fff", "d8d67fff"];

#[test]
fn every_llvm_encoding_decodes_and_disassembles_like_llvm() {
    let mut total = 0;
    let mut lossy = 0;
    let mut by_format: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    let mut bad: Vec<String> = Vec::new();
    for line in DATA.lines().filter(|l| !l.starts_with('#')) {
        let mut p = line.split('\t');
        let (fmt, hex, text) = (p.next().unwrap(), p.next().unwrap(), p.next().unwrap());
        let words: Vec<u32> = hex
            .split(' ')
            .map(|w| u32::from_str_radix(w, 16).unwrap())
            .collect();
        total += 1;
        let e = by_format.entry(fmt).or_default();
        e.0 += 1;
        match decode(&words) {
            Ok(i) if usize::from(i.dwords) == words.len() && disasm(&i) == text => e.1 += 1,
            Ok(i) if LLVM_LOSSY.iter().any(|h| hex.starts_with(h)) => {
                lossy += 1;
                eprintln!("LLVM-lossy, kept ours: `{text}` vs `{}`", disasm(&i));
            }
            Ok(i) => bad.push(format!(
                "{fmt} {hex}: llvm `{text}` ours `{}` ({} dwords)",
                disasm(&i),
                i.dwords
            )),
            Err(err) => bad.push(format!("{fmt} {hex}: llvm `{text}` ours {err:?}")),
        }
    }
    for (f, (n, ok)) in &by_format {
        eprintln!("{f:<7} {ok:>6} / {n:>6}");
    }
    eprintln!(
        "total {} / {total}, {lossy} LLVM-lossy",
        total - bad.len() - lossy
    );
    assert_eq!(lossy, 3);
    if !bad.is_empty() {
        let mut seen = BTreeMap::new();
        for b in &bad {
            let key = b
                .split(':')
                .next()
                .unwrap()
                .split(' ')
                .next()
                .unwrap()
                .to_string()
                + " "
                + b.split('`')
                    .nth(1)
                    .unwrap_or("")
                    .split(' ')
                    .next()
                    .unwrap_or("");
            seen.entry(key).or_insert(b.clone());
        }
        for b in seen.values() {
            eprintln!("{b}");
        }
        panic!(
            "{} of {total} differ ({} distinct mnemonics)",
            bad.len(),
            seen.len()
        );
    }
}
