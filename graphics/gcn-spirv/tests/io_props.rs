// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! `exp` and `v_interp_*` against `gcn::interp` on random programs and state, on the local
//! Vulkan driver: one to four instructions mixing exports (every target kind, random EN,
//! COMPR, DONE, VM and sources) and interpolation (random ATTR over all 64, ATTRCHAN,
//! sources; M0
//! and LDS random, sometimes too small, which both sides must refuse: the interpreter
//! with an error, the module with the test ABI's fault bit). Exports and interpolation
//! results are compared lane by lane with EXEC partly set. Inputs are normal floats only
//! (see the LDS comment below). Deterministic (fixed seed).

mod support;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Wave, LANES};
use opgpu_gcn_spirv::compile;
use support::state_abi::{StateAbi, FAULTS, OUT_REC};
use support::Regions;

const PROGRAMS: usize = 200;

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

fn exp(rng: &mut Rng) -> [u32; 2] {
    let tgt = [0, 3, 7, 8, 9, 12, 13, 15, 32, 40, 63][rng.below(11) as usize];
    let w0 = 0b11_1110 << 26
        | (rng.below(2) as u32) << 12
        | (rng.below(2) as u32) << 11
        | (rng.below(2) as u32) << 10
        | tgt << 4
        | rng.below(16) as u32;
    let v = |r: &mut Rng| r.below(8) as u32;
    let w1 = v(rng) | v(rng) << 8 | v(rng) << 16 | v(rng) << 24;
    [w0, w1]
}

/// ATTR: 0-32 (the guide's range) most of the time, 33-63 (refused by both) sometimes.
fn attr(rng: &mut Rng) -> u32 {
    if rng.below(8) == 0 {
        33 + rng.below(31) as u32
    } else {
        rng.below(33) as u32
    }
}

fn vintrp(rng: &mut Rng) -> u32 {
    let op = rng.below(3) as u32;
    let vsrc = if op == 2 {
        rng.below(3) as u32
    } else {
        rng.below(8) as u32
    };
    0b11_0010 << 26
        | (rng.below(8) as u32) << 18
        | op << 16
        | attr(rng) << 10
        | (rng.below(4) as u32) << 8
        | vsrc
}

/// A float with a small exponent range, so products and sums stay finite and exact
/// rounding differences would show.
fn float(rng: &mut Rng) -> u32 {
    let m = rng.below(1 << 23) as u32;
    let e = 120 + rng.below(16) as u32;
    let s = (rng.below(2) as u32) << 31;
    s | e << 23 | m
}

#[test]
fn exports_and_interpolation_agree() {
    let vk = support::gpu();
    let mut rng = Rng(0x8a10_0eef_2026_1018);
    let (mut agree, mut faulted, mut refused, mut exports, mut interps) = (0, 0, 0, 0, 0);
    let mut bad = Vec::new();
    for n in 0..PROGRAMS {
        let mut code = Vec::new();
        for _ in 0..1 + rng.below(4) {
            if rng.below(2) == 0 {
                code.extend(exp(&mut rng));
                exports += 1;
            } else {
                code.push(vintrp(&mut rng));
                interps += 1;
            }
        }
        code.push(0xbf81_0000);
        let p = Program::build(&code, Kind::Shader).expect("program");
        let mut w = Wave {
            exec: match rng.below(4) {
                0 => u64::MAX,
                1 => 0,
                _ => rng.next(),
            },
            m0: if rng.below(4) == 0 {
                rng.next() as u32
            } else {
                // Base below 256, a few new-primitive bits.
                (rng.below(256) as u32) | ((rng.next() as u32) & 0x0111) << 16
            },
            ..Wave::default()
        };
        for v in 0..8 {
            for l in 0..LANES {
                w.vgpr[v][l] = float(&mut rng);
            }
        }
        let size = [64, 4096, 16384, 65536][rng.below(4) as usize];
        // Bytes 0x3c-0x41 make every 4-byte window, aligned or not, a normal float of
        // magnitude 2^-7..2^4: denormals and NaNs are left out because the host flushes
        // and canonicalizes them (port-gcn-spirv-8a.md, MEASURED) and the guide's answer
        // is an open question (Q-denorm-ops, Q-nan-bits).
        w.lds = (0..size).map(|_| 0x3c + rng.below(6) as u8).collect();
        let w0 = w.clone();
        let (wf, r) = support::run_interp(w, Regions::default(), &p);
        let mut abi = StateAbi::default();
        let words = match (compile(&p, &mut abi), &r) {
            (Ok(w), _) => w,
            (Err(_), Err(_)) => {
                refused += 1;
                continue;
            }
            (Err(e), Ok(_)) => {
                bad.push(format!("program {n}: refused ({e}), interpreter ran"));
                continue;
            }
        };
        support::spirv_val(&format!("io_{n}"), &words)
            .unwrap_or_else(|e| panic!("program {n}: {e}"));
        let (inp, lds) = support::inputs(&w0);
        let out = vk
            .run(&words, &[&inp, &lds], OUT_REC as usize * 64)
            .unwrap_or_else(|e| panic!("program {n}: {e}"));
        match &r {
            Ok(o) => match support::compare(&out, &wf, o) {
                Ok(()) => agree += 1,
                Err(e) => bad.push(format!("program {n} {code:x?}: {e}")),
            },
            Err(e) => {
                let f = (0..LANES).any(|l| out[l * OUT_REC as usize + FAULTS as usize] != 0);
                if f {
                    faulted += 1;
                } else {
                    bad.push(format!(
                        "program {n}: interpreter {e:?}, module did not fault"
                    ));
                }
            }
        }
    }
    eprintln!(
        "{PROGRAMS} programs ({exports} exp, {interps} v_interp) on {}: {agree} agree, \
         {faulted} interpreter errors seen as faults, {refused} refused by both (ATTR > 32, \
         VSRC = VDST)",
        vk.name
    );
    for b in &bad {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
}

/// The LDS parameter layout read off the ISA guide (Sea Islands, 10.3.2, table 10.1 and
/// figure 10.3), computed here by hand, against both the interpreter and the module:
/// M0 = { 1'b0, new_prim_mask[15:1], lds_param_offset[15:0] }; per attribute, one 48-byte
/// record per primitive of the wave (P0, P10, P20, four channels each), all primitives of
/// attribute 0 first; quad q belongs to primitive popcount(new_prim_mask & ((1 << q) - 1)).
/// The guide gives no worked numeric example; this case is derived from the figure.
#[test]
fn interp_layout_from_figure_10_3() {
    let vk = support::gpu();
    let base = 0x40u32;
    // Quads 2 and 9 start new primitives: three primitives.
    let new_prim: u32 = 1 << 1 | 1 << 8;
    let prims = 3usize;
    let (attr, chan) = (2u32, 3u32);
    let mut w = Wave {
        exec: u64::MAX,
        m0: base | new_prim << 16,
        ..Wave::default()
    };
    w.lds = vec![0; 4096];
    // Every parameter dword holds a distinct exact float: 1000*attr + 100*prim + 10*p + chan.
    for a in 0..4usize {
        for prim in 0..prims {
            for p in 0..3usize {
                for ch in 0..4usize {
                    let at = base as usize + (a * prims + prim) * 48 + p * 16 + ch * 4;
                    let v = (1000 * a + 100 * prim + 10 * p + ch) as f32;
                    w.lds[at..at + 4].copy_from_slice(&v.to_bits().to_le_bytes());
                }
            }
        }
    }
    for l in 0..LANES {
        w.vgpr[0][l] = 2.0f32.to_bits();
    }
    // v_interp_mov_f32 v1, P0 (selector 2); v_interp_p1_f32 v2, v0 (P10 * 2 + P0)
    let mov = 0b11_0010u32 << 26 | 1 << 18 | 2 << 16 | attr << 10 | chan << 8 | 2;
    let p1 = 0b11_0010u32 << 26 | 2 << 18 | attr << 10 | chan << 8;
    let code = [mov, p1, 0xbf81_0000];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let w0 = w.clone();
    let (wf, r) = support::run_interp(w, Regions::default(), &p);
    let o = r.expect("interpreter");
    for l in 0..LANES {
        let quad = l / 4;
        let prim = (new_prim & ((1 << quad) - 1)).count_ones() as usize;
        let p0 = (1000 * attr as usize + 100 * prim + chan as usize) as f32;
        let p10 = p0 + 10.0;
        assert_eq!(
            f32::from_bits(wf.vgpr[1][l]),
            p0,
            "interpreter mov, lane {l}"
        );
        assert_eq!(
            f32::from_bits(wf.vgpr[2][l]),
            p10 * 2.0 + p0,
            "interpreter p1, lane {l}"
        );
    }
    let words = compile(&p, &mut StateAbi::default()).unwrap();
    support::spirv_val("interp_layout", &words).unwrap();
    let (inp, lds) = support::inputs(&w0);
    let out = vk
        .run(&words, &[&inp, &lds], OUT_REC as usize * 64)
        .unwrap();
    support::compare(&out, &wf, &o).unwrap();
}
