// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Every scalar ALU opcode of the GFX7 tables (SOP2, SOP1, SOPC, SOPK) against
//! `gcn::interp` on random operands and random initial state, on the local Vulkan driver.
//!
//! Each program is one instruction plus `s_endpgm`, encoded here from the decoder's opcode
//! tables: 32-bit forms read `s0`/`s1` and write `s4`; 64-bit forms read `s[0:1]`/`s[2:3]`
//! and write `s[4:5]`; either source may instead be an inline integer, an inline float or a
//! literal (one per instruction), which exercises the 64-bit zero- and sign-extension of
//! literals. Half the waves allocate fewer than 104 SGPRs (`s_movrel`'s range, guide
//! 3.6.1); `movrel_below_the_allocation` covers that range on purpose. Every opcode must agree with the interpreter on some trial; the ones not run
//! are an explicit list (control flow, port 8c). Deterministic (fixed seed).

mod support;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::Wave;
use opgpu_gcn::{decode, Format};
use opgpu_gcn_spirv::compile_with;
use std::collections::BTreeSet;
use support::state_abi::{StateAbi, OUT_REC};
use support::vk::Vk;
use support::Regions;

const TRIALS: usize = 6;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn u32(&mut self) -> u32 {
        // Mix in small and edge values: carries, signs and shifts live there.
        match self.next() % 8 {
            0 => 0,
            1 => u32::MAX,
            2 => 0x8000_0000,
            3 => (self.next() % 70) as u32,
            _ => self.next() as u32,
        }
    }
}

/// The second scalar source: an SGPR, an inline integer, an inline float or a literal.
fn source(rng: &mut Rng, sgpr: u32) -> (u32, Option<u32>) {
    match rng.next() % 6 {
        0 => (128 + (rng.next() % 81) as u32, None),
        1 => (240 + (rng.next() % 8) as u32, None),
        2 => (255, Some(rng.u32())),
        _ => (sgpr, None),
    }
}

/// Both sources of a two-source instruction; at most one may be the literal (the
/// instruction carries one literal dword).
fn two_sources(rng: &mut Rng) -> ((u32, u32), Option<u32>) {
    let (s0, l0) = source(rng, 0);
    let (mut s1, mut l1) = source(rng, 2);
    while l0.is_some() && l1.is_some() {
        (s1, l1) = source(rng, 2);
    }
    ((s0, s1), l0.or(l1))
}

fn encodings(rng: &mut Rng) -> Vec<(String, Vec<u32>)> {
    let mut v = Vec::new();
    for (op, name) in Format::Sop2.table() {
        let ((s0, s1), lit) = two_sources(rng);
        let mut w = vec![0b10 << 30 | u32::from(*op) << 23 | 4 << 16 | s1 << 8 | s0];
        w.extend(lit);
        v.push((name.to_string(), w));
    }
    for (op, name) in Format::Sop1.table() {
        let (s0, lit) = source(rng, 0);
        let mut w = vec![0b1_0111_1101 << 23 | 4 << 16 | u32::from(*op) << 8 | s0];
        w.extend(lit);
        v.push((name.to_string(), w));
    }
    for (op, name) in Format::Sopc.table() {
        let ((s0, s1), lit) = two_sources(rng);
        let mut w = vec![0b1_0111_1110 << 23 | u32::from(*op) << 16 | s1 << 8 | s0];
        w.extend(lit);
        v.push((name.to_string(), w));
    }
    for (op, name) in Format::Sopk.table() {
        let mut k = rng.next() as u16;
        if name.contains("etreg") && !rng.next().is_multiple_of(4) {
            // HW_REG_MODE (id 1) most of the time; other registers are refused by both.
            k = k & !0x3f | 1;
        }
        let mut w = vec![0b1011 << 28 | u32::from(*op) << 23 | 4 << 16 | u32::from(k)];
        if *name == "s_setreg_imm32_b32" {
            w.push(rng.u32());
        }
        v.push((name.to_string(), w));
    }
    v
}

/// One program on one initial wave.
enum Trial {
    Agree,
    RefusedByBoth,
    Bad(String),
}

fn trial(vk: &Vk, name: &str, code: &[u32], w: Wave) -> Trial {
    let Ok(p) = Program::build(code, Kind::Shader) else {
        return Trial::Bad(format!("{name} {code:x?}: does not build"));
    };
    let w0 = w.clone();
    let mut abi = StateAbi::for_wave(&w);
    let (wf, r) = support::run_interp(w, Regions::default(), &p);
    match (compile_with(&p, &mut abi, &support::options()), &r) {
        (Err(_), Err(_)) => Trial::RefusedByBoth,
        (Err(e), Ok(_)) => Trial::Bad(format!("{name}: refused ({e}), interpreter ran")),
        (Ok(words), Err(e)) => {
            // A runtime error of the interpreter (s_swappc_b64 to no subroutine) must be a
            // fault of the module.
            let (inp, lds) = support::inputs(&w0);
            match vk.run(&words, &[&inp, &lds], OUT_REC as usize * 64) {
                Err(x) => Trial::Bad(format!("{name}: run: {x}")),
                Ok(out) => match support::check_faults(&out, &p, &w0, &Regions::default()) {
                    Ok(_) => Trial::Agree,
                    Err(f) => Trial::Bad(format!("{name}: interpreter {e:?}: {f}")),
                },
            }
        }
        (Ok(words), Ok(o)) => {
            if let Err(e) = support::spirv_val(&format!("prop_{name}"), &words) {
                return Trial::Bad(format!("{name}: spirv-val: {e}"));
            }
            let (inp, lds) = support::inputs(&w0);
            match vk.run(&words, &[&inp, &lds], OUT_REC as usize * 64) {
                Err(e) => Trial::Bad(format!("{name} {code:x?}: run: {e}")),
                Ok(out) => match support::compare(&out, &abi.spread, &wf, o, support::nan_mode()) {
                    Ok(()) => Trial::Agree,
                    Err(e) => Trial::Bad(format!("{name} {code:x?}: {e}")),
                },
            }
        }
    }
}

fn random_wave(rng: &mut Rng) -> Wave {
    let mut w = Wave::default();
    for r in w.sgpr.iter_mut() {
        *r = rng.u32();
    }
    w.exec = rng.next();
    w.vcc = rng.next();
    w.scc = rng.next() & 1 == 1;
    w.m0 = if rng.next().is_multiple_of(2) {
        (rng.next() % 110) as u32
    } else {
        rng.u32()
    };
    // The SGPR allocation (s_movrel's range): all 104 or a smaller multiple of 8.
    w.sgprs = if rng.next().is_multiple_of(2) {
        104
    } else {
        8 * (1 + (rng.next() % 13) as usize)
    };
    w
}

/// Opcodes this test does not run, by name: the program shapes the CFG refuses (an
/// indirect jump, the fork/join stack, traps). `s_swappc_b64` runs as a call to no
/// subroutine, a runtime fault on both sides.
const EXCLUDED: &[&str] = &[
    "s_cbranch_g_fork",
    "s_setpc_b64",
    "s_rfe_b64",
    "s_cbranch_join",
    "s_cbranch_i_fork",
];

#[test]
fn every_scalar_opcode_agrees() {
    let vk = support::gpu();
    let mut rng = Rng(0x0002_0261_0188_a5a1);
    let (mut trials, mut refused_both) = (0, 0);
    let mut bad = Vec::new();
    let mut agreed = BTreeSet::new();
    let mut skipped = BTreeSet::new();
    for _ in 0..TRIALS {
        for (name, mut code) in encodings(&mut rng) {
            code.push(0xbf81_0000);
            let decodes = matches!(decode(&code), Ok(i) if i.name() == name);
            let builds = Program::build(&code, Kind::Shader).is_ok();
            if !decodes || !builds {
                skipped.insert(name);
                continue;
            }
            let w = random_wave(&mut rng);
            match trial(&vk, &name, &code, w) {
                Trial::Agree => {
                    trials += 1;
                    agreed.insert(name);
                }
                Trial::RefusedByBoth => refused_both += 1,
                Trial::Bad(b) => bad.push(b),
            }
        }
    }
    eprintln!(
        "{} scalar opcodes agree on {trials} trials on {}; {refused_both} trials refused by both",
        agreed.len(),
        vk.name
    );
    for b in &bad {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    let excluded: BTreeSet<String> = EXCLUDED.iter().map(|n| n.to_string()).collect();
    // (s_swappc_b64 does not build when the random pair is not a valid SGPR pair.)
    let never: BTreeSet<String> = skipped.difference(&agreed).cloned().collect();
    assert_eq!(never, excluded, "opcodes not run");
    let all: BTreeSet<String> = [Format::Sop2, Format::Sop1, Format::Sopc, Format::Sopk]
        .iter()
        .flat_map(|f| f.table().iter().map(|(_, n)| n.to_string()))
        .collect();
    let expected: BTreeSet<String> = all.difference(&excluded).cloned().collect();
    assert_eq!(agreed, expected, "opcodes that never agreed");
}

/// `s_bfe_i32`/`u32` and `s_bfe_i64`/`u64` at the width edges: 0, 1, the full width, wider
/// than the operand, and the 7-bit maximum, with every offset class.
#[test]
fn bfe_width_edges() {
    let vk = support::gpu();
    let mut rng = Rng(0x0bfe_0bfe_2026_1018);
    let mut bad = Vec::new();
    let mut n = 0;
    for (name, op, wide) in [
        ("s_bfe_u32", 39u32, false),
        ("s_bfe_i32", 40, false),
        ("s_bfe_u64", 41, true),
        ("s_bfe_i64", 42, true),
    ] {
        // s_bfe s4 (s[4:5]), s0 (s[0:1]), s2
        let code = vec![0b10 << 30 | op << 23 | 4 << 16 | 2 << 8, 0xbf81_0000];
        assert!(matches!(decode(&code), Ok(i) if i.name() == name), "{name}");
        for width in [0u32, 1, 31, 32, 33, 63, 64, 65, 127] {
            for off in [0u32, 1, 17, 31, 32, 63] {
                if !wide && off > 31 {
                    continue;
                }
                let mut w = random_wave(&mut rng);
                w.sgpr[0] = 0x8000_0001 | rng.next() as u32;
                w.sgpr[1] = 0x8000_0000 | rng.next() as u32;
                w.sgpr[2] = off | width << 16 | (rng.next() as u32 & 0xff80_ffc0);
                match trial(&vk, name, &code, w) {
                    Trial::Agree => n += 1,
                    Trial::RefusedByBoth => bad.push(format!("{name}: refused")),
                    Trial::Bad(b) => bad.push(format!("{b} (width {width}, offset {off})")),
                }
            }
        }
    }
    for b in &bad {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    eprintln!("{n} s_bfe edge trials agree");
}

/// `s_movrels`/`s_movreld`, 32 and 64 bits, with SGPR allocations below 104 and M0 around
/// the allocation's end (guide 3.6.1: out of range is `sgpr >= sgpr_size`; a 64-bit move
/// partly out of range dword by dword, ASSUMED).
#[test]
fn movrel_below_the_allocation() {
    let vk = support::gpu();
    let mut rng = Rng(0x0e1a_0e1a_2026_1018);
    let mut bad = Vec::new();
    let mut n = 0;
    for (name, op) in [
        ("s_movrels_b32", 0x2eu32),
        ("s_movrels_b64", 0x2f),
        ("s_movreld_b32", 0x30),
        ("s_movreld_b64", 0x31),
    ] {
        // s_movrel* s[4:5], s[2:3]
        let code = vec![0b1_0111_1101 << 23 | 4 << 16 | op << 8 | 2, 0xbf81_0000];
        assert!(matches!(decode(&code), Ok(i) if i.name() == name), "{name}");
        for alloc in [8usize, 16, 24, 48, 96, 104] {
            for m0 in [
                0u32, 1, 2, 3, 4, 5, 6, 13, 14, 20, 21, 22, 44, 45, 92, 93, 99, 100, 101,
            ] {
                let mut w = random_wave(&mut rng);
                w.sgprs = alloc;
                w.m0 = m0;
                match trial(&vk, name, &code, w) {
                    Trial::Agree => n += 1,
                    Trial::RefusedByBoth => bad.push(format!("{name}: refused")),
                    Trial::Bad(b) => bad.push(format!("{b} (allocation {alloc}, m0 {m0})")),
                }
            }
        }
    }
    for b in &bad {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    eprintln!("{n} s_movrel allocation trials agree");
}
