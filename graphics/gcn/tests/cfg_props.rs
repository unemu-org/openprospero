// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Properties over random code: building and structuring either succeed, with every graph
//! and region-tree property and the same block trace along the tree as along the CFG, or
//! fail with a named error. Never a panic, never a guessed structure.

mod cfg_support;

use std::collections::BTreeMap;

use cfg_support::{check_program, check_structure, check_traces};
use opgpu_gcn::cfg::{exec, structurize, Kind, Program};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A random program of `len` instructions: mostly `s_nop`, with `s_endpgm`, `s_branch`,
/// the six `s_cbranch_*`, a two-dword `s_mov_b32` with a literal, a call and a scalar mask
/// operation; branch targets land anywhere near the code (inside it, inside a literal, or
/// outside it). The program ends with `s_endpgm`.
fn program(r: &mut Rng, len: usize) -> Vec<u32> {
    let mut w = Vec::new();
    for _ in 0..len {
        let rel = |r: &mut Rng, at: usize| -> u32 {
            let t = r.below(len as u64 + 2) as i64 - 1;
            u32::from((t - at as i64 - 1) as i16 as u16)
        };
        let at = w.len();
        match r.below(20) {
            0..=7 => w.push(0xbf80_0000),               // s_nop 0
            8 => w.push(0xbf81_0000),                   // s_endpgm
            9 | 10 => w.push(0xbf82_0000 | rel(r, at)), // s_branch
            11..=15 => {
                let op = 4 + r.below(6) as u32; // s_cbranch_scc0 .. s_cbranch_execnz
                w.push(0xbf80_0000 | op << 16 | rel(r, at));
            }
            16 => {
                w.push(0xbe80_03ff); // s_mov_b32 s0, <literal>
                w.push(r.next() as u32);
            }
            17 => w.push(0xbe80_2100), // s_swappc_b64 s[0:1], s[0:1]
            18 => w.push(0x8a82_6a02), // s_andn2_b64 s[2:3], s[2:3], vcc
            _ => w.push(0xbe82_047e),  // s_mov_b64 s[2:3], exec
        }
    }
    w.push(0xbf81_0000); // s_endpgm
    w
}

#[test]
fn random_programs_structure_or_name_the_reason() {
    let mut r = Rng(0x0dd5_eed5_1234_5678);
    let mut outcome: BTreeMap<&'static str, usize> = BTreeMap::new();
    for k in 0..20_000 {
        let len = 4 + (k % 40);
        let code = program(&mut r, len);
        let res = Program::build(&code, Kind::Shader).and_then(|p| {
            check_program(&p);
            let _ = exec::scc_mask_tests(&p);
            let s = structurize(&p)?;
            check_structure(&p, &s);
            check_traces(&p, &s, 4);
            Ok(())
        });
        *outcome
            .entry(res.map_or_else(|e| e.reason(), |_| "structured"))
            .or_default() += 1;
    }
    println!("{outcome:?}");
    // The generator must exercise both sides.
    assert!(outcome["structured"] > 5_000, "{outcome:?}");
    for reason in [
        "irreducible",
        "overlap",
        "runs off end",
        "target out of range",
    ] {
        assert!(
            outcome.get(reason).is_some_and(|&n| n > 0),
            "{reason}: {outcome:?}"
        );
    }
}
