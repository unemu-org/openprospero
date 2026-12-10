// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Random structured programs against `gcn::interp`, compared on the whole final state and
//! the exports, on the local Vulkan driver (port 8c).
//!
//! A program is a tree of the shapes compilers emit for GFX7: straight-line scalar and
//! vector ALU code, uniform selections on SCC (`s_cmp` + `s_cbranch_scc*`, with an
//! `s_endpgm` in an arm now and then), uniform counted loops (`s_cbranch_scc1` back),
//! LLVM-style divergent selections (`v_cmp`; `s_and_saveexec_b64`; `s_cbranch_execz`
//! over the arm; `s_or_b64 exec` after), divergent loops whose lanes leave one by one
//! (`s_and_b64 exec, exec, vcc`; `s_cbranch_execnz` back; EXEC restored after), and
//! uniform VCC branches (`v_cmp` of a VGPR copied from an SGPR; `s_cbranch_vccz`, the
//! O-3 analysis). Code under per-lane control flow is vector only, as compilers keep
//! divergent values in VGPRs (hypothesis H-pas). Encoded here from the decoder's tables;
//! deterministic (fixed seed).

mod support;

use std::collections::{BTreeMap, BTreeSet};

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{InterpError, Wave, LANES};
use opgpu_gcn::Format;
use opgpu_gcn_spirv::abi::{Half, StateReg};
use opgpu_gcn_spirv::compile_with;
use support::state_abi::{StateAbi, OUT_REC};
use support::Regions;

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

fn op(f: Format, name: &str) -> u32 {
    u32::from(
        f.table()
            .iter()
            .find(|(_, n)| *n == name)
            .unwrap_or_else(|| panic!("{name}"))
            .0,
    )
}

fn sop2(name: &str, d: u32, a: u32, b: u32) -> u32 {
    0b10 << 30 | op(Format::Sop2, name) << 23 | d << 16 | b << 8 | a
}
fn sop1(name: &str, d: u32, a: u32) -> u32 {
    0b1_0111_1101 << 23 | d << 16 | op(Format::Sop1, name) << 8 | a
}
fn sopc(name: &str, a: u32, b: u32) -> u32 {
    0b1_0111_1110 << 23 | op(Format::Sopc, name) << 16 | b << 8 | a
}
fn sopp(name: &str, simm: i32) -> u32 {
    0b1_0111_1111 << 23 | op(Format::Sopp, name) << 16 | (simm as u32 & 0xffff)
}
fn vop2(name: &str, d: u32, a: u32, b: u32) -> u32 {
    op(Format::Vop2, name) << 25 | d << 17 | b << 9 | a
}
fn vop1(name: &str, d: u32, a: u32) -> u32 {
    0x7e00_0000 | d << 17 | op(Format::Vop1, name) << 9 | a
}
fn vopc(name: &str, a: u32, b: u32) -> u32 {
    0x7c00_0000 | op(Format::Vopc, name) << 17 | b << 9 | a
}

const V: u32 = 256; // VGPR operand base
const VCC: u32 = 106;
const EXEC: u32 = 126;

/// Program text under construction, with branch fix-ups.
struct Asm {
    w: Vec<u32>,
}

impl Asm {
    fn here(&self) -> usize {
        self.w.len()
    }
    /// A branch whose target is set later.
    fn branch(&mut self, name: &str) -> usize {
        self.w.push(sopp(name, 0));
        self.w.len() - 1
    }
    fn patch(&mut self, at: usize, target: usize) {
        let simm = target as i64 - at as i64 - 1;
        let base = self.w[at] & 0xffff_0000;
        self.w[at] = base | (simm as u32 & 0xffff);
    }
    fn back(&mut self, name: &str, target: usize) {
        let at = self.branch(name);
        self.patch(at, target);
    }
}

struct Gen<'r> {
    rng: &'r mut Rng,
    budget: usize,
}

impl Gen<'_> {
    /// A data VGPR (v6 and v7 are a divergent loop's counter and bound).
    fn v(&mut self) -> u32 {
        self.rng.below(6) as u32
    }
    fn s(&mut self) -> u32 {
        self.rng.below(12) as u32
    }

    /// Straight-line code; scalar only when `scalar_ok` (not under per-lane control flow).
    fn straight(&mut self, a: &mut Asm, scalar_ok: bool) {
        for _ in 0..1 + self.rng.below(4) {
            let (d, x, y) = (self.v(), self.v(), self.v());
            let k = if scalar_ok { 10 } else { 7 };
            let ins = match self.rng.below(k) {
                0 => vop2("v_add_f32", d, V + x, y),
                1 => vop2("v_mul_f32", d, V + x, y),
                2 => vop2("v_sub_f32", d, V + x, y),
                3 => vop1("v_mov_b32", d, self.s()),
                4 => vop2("v_cndmask_b32", d, V + x, y),
                5 => vopc("v_cmp_lt_f32", V + x, y),
                6 => vop2("v_max_f32", d, V + x, y),
                7 => sop2("s_add_u32", self.s(), self.s(), self.s()),
                8 => sop1("s_mov_b32", self.s(), self.s()),
                _ => sop2("s_xor_b32", self.s(), self.s(), self.s()),
            };
            a.w.push(ins);
        }
    }

    fn block(&mut self, a: &mut Asm, depth: usize, divergent: bool, sv: u32) {
        let n = 1 + self.rng.below(3);
        for _ in 0..n {
            // Under per-lane control flow scalar code is generated too (review T1): the
            // rules then refuse what is not proven, by name.
            let scalar_ok = !divergent || self.rng.below(2) == 0;
            if self.budget == 0 || depth > 3 {
                self.straight(a, scalar_ok);
                continue;
            }
            self.budget -= 1;
            match self.rng.below(8) {
                0 => self.straight(a, scalar_ok),
                1 => {
                    // divergent selection
                    let (x, y) = (self.v(), self.v());
                    a.w.push(vopc("v_cmp_lt_f32", V + x, y));
                    a.w.push(sop1("s_and_saveexec_b64", sv, VCC));
                    let skip = a.branch("s_cbranch_execz");
                    self.block(a, depth + 1, true, sv + 2);
                    let t = a.here();
                    a.patch(skip, t);
                    a.w.push(sop2("s_or_b64", EXEC, EXEC, sv));
                }
                2 => {
                    // divergent loop: lanes leave as their counter reaches their bound
                    let (i, b) = (6, 7);
                    a.w.push(sop1("s_mov_b64", sv, EXEC));
                    a.w.push(vop1("v_mov_b32", i, 128)); // 0
                    let top = a.here();
                    self.straight(a, false);
                    a.w.push(vop2("v_add_f32", i, 242, i)); // 1.0 + v_i
                    a.w.push(vopc("v_cmp_lt_f32", V + i, b));
                    a.w.push(sop2("s_and_b64", EXEC, EXEC, VCC));
                    a.back("s_cbranch_execnz", top);
                    a.w.push(sop1("s_mov_b64", EXEC, sv));
                }
                3 => {
                    // uniform selection on SCC, sometimes ending the program in an arm
                    let (x, y) = (self.s(), self.s());
                    a.w.push(sopc("s_cmp_lt_u32", x, y));
                    let br = a.branch(if self.rng.below(2) == 0 {
                        "s_cbranch_scc0"
                    } else {
                        "s_cbranch_scc1"
                    });
                    self.block(a, depth + 1, false, sv);
                    if self.rng.below(5) == 0 {
                        a.w.push(sopp("s_endpgm", 0));
                    }
                    let skip = a.branch("s_branch");
                    let t = a.here();
                    a.patch(br, t);
                    self.block(a, depth + 1, false, sv);
                    let e = a.here();
                    a.patch(skip, e);
                }
                4 => {
                    // uniform counted loop
                    let c = 20 + depth as u32;
                    a.w.push(0b1011 << 28 | op(Format::Sopk, "s_movk_i32") << 23 | c << 16);
                    let top = a.here();
                    self.block(a, depth + 1, false, sv);
                    a.w.push(sop2("s_add_i32", c, c, 129)); // + 1
                    a.w.push(sopc("s_cmp_lt_u32", c, 128 + 1 + self.rng.below(3) as u32));
                    a.back("s_cbranch_scc1", top);
                }
                5 => {
                    // uniform VCC branch (O-3): a VGPR copied from an SGPR, compared
                    let (u, x) = (self.v(), self.s());
                    a.w.push(vop1("v_mov_b32", u, self.s()));
                    a.w.push(vopc("v_cmp_eq_u32", x, u));
                    let br = a.branch(if self.rng.below(2) == 0 {
                        "s_cbranch_vccz"
                    } else {
                        "s_cbranch_vccnz"
                    });
                    self.block(a, depth + 1, false, sv);
                    let t = a.here();
                    a.patch(br, t);
                }
                6 => {
                    // EXEC AND a 0/-1 value, LLVM's uniform branch inside divergent code
                    // (review T2), inside or outside a per-lane region.
                    let k = 24 + 2 * depth as u32;
                    let u = if self.rng.below(2) == 0 { 193 } else { 128 }; // -1 or 0
                    a.w.push(sop1("s_mov_b64", k, u));
                    a.w.push(if self.rng.below(2) == 0 {
                        sop2("s_and_b64", VCC, EXEC, k)
                    } else {
                        sop2("s_andn2_b64", VCC, EXEC, k)
                    });
                    let br = a.branch(if self.rng.below(2) == 0 {
                        "s_cbranch_vccz"
                    } else {
                        "s_cbranch_vccnz"
                    });
                    self.block(a, depth + 1, divergent, sv);
                    let t = a.here();
                    a.patch(br, t);
                }
                _ => self.straight(a, scalar_ok),
            }
        }
    }
}

fn program(rng: &mut Rng) -> Vec<u32> {
    let mut a = Asm { w: Vec::new() };
    let mut g = Gen { rng, budget: 6 };
    g.block(&mut a, 0, false, 30);
    a.w.extend([0xf800_180f, 0x0302_0100]); // exp mrt0 v0, v1, v2, v3 done vm
    a.w.push(sopp("s_endpgm", 0));
    a.w
}

fn wave(rng: &mut Rng) -> Wave {
    let mut w = Wave::default();
    for r in w.sgpr.iter_mut() {
        *r = rng.below(6) as u32;
    }
    for v in w.vgpr.iter_mut().take(8) {
        for x in v.iter_mut() {
            *x = (rng.below(16) as f32 / 2.0).to_bits();
        }
    }
    // EXEC: full, random, sparse, one lane, or none (review T2).
    w.exec = match rng.below(6) {
        0 | 1 => u64::MAX,
        2 => rng.next(),
        3 => rng.next() & rng.next() & rng.next(),
        4 => 1 << rng.below(64),
        _ => 0,
    };
    w.vcc = rng.next();
    w
}

const PROGRAMS: usize = 300;

#[test]
fn random_structured_programs_agree() {
    let vk = support::gpu();
    let mut rng = Rng(0x8c_f10e_2026_1018);
    let (mut agree, mut skipped) = (0, 0);
    let (mut diverged_total, mut diverged_max) = (0, 0);
    // The scalar registers the generator writes (review S4, derived from `Gen`): s0-s11
    // (`Gen::s`), the counters s20-s23 (`20 + depth`, depth 0-3), the masks s24-s31
    // (`24 + 2 * depth`) and the saves s30-s37 (`sv` from 30, + 2 per nested selection,
    // depth 0-3), VCC, EXEC and SCC: no other register can be diverged.
    let mut can: BTreeSet<StateReg> = (0..12).chain(20..38).map(StateReg::Sgpr).collect();
    can.extend([
        StateReg::Vcc(Half::Lo),
        StateReg::Vcc(Half::Hi),
        StateReg::Exec(Half::Lo),
        StateReg::Exec(Half::Hi),
        StateReg::Scc,
    ]);
    let bound = can.len();
    assert_eq!(bound, 35);
    let mut refused: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut bad = Vec::new();
    for k in 0..PROGRAMS {
        let code = program(&mut rng);
        let p = match Program::build(&code, Kind::Shader) {
            Ok(p) => p,
            Err(e) => {
                bad.push(format!("program {k}: does not build: {e:?}"));
                continue;
            }
        };
        let w0 = wave(&mut rng);
        let (wf, r) = support::run_interp(w0.clone(), Regions::default(), &p);
        if r == Err(InterpError::StepLimit) {
            skipped += 1;
            continue;
        }
        let mut abi = StateAbi::for_wave(&w0);
        let words = match compile_with(&p, &mut abi, &support::options()) {
            Ok(w) => w,
            Err(e) => {
                *refused.entry(e.reason()).or_default() += 1;
                continue;
            }
        };
        if let Err(e) = support::spirv_val(&format!("flow_{k}"), &words) {
            bad.push(format!("program {k}: spirv-val: {e}"));
            continue;
        }
        let (inp, lds) = support::inputs(&w0);
        let out = match vk.run(&words, &[&inp, &lds], OUT_REC as usize * LANES) {
            Ok(o) => o,
            Err(e) => {
                bad.push(format!("program {k}: run: {e}"));
                break; // a hung dispatch would fail every later one
            }
        };
        // Registers written under per-lane control flow are not compared (H-pas); how
        // many, at most, is bounded below (review T3).
        let skipped_regs = abi
            .spread
            .iter()
            .filter(|(_, sp)| *sp == opgpu_gcn_spirv::Spread::Diverged)
            .count();
        for (r, sp) in &abi.spread {
            if *sp == opgpu_gcn_spirv::Spread::Diverged && !can.contains(r) {
                bad.push(format!(
                    "program {k}: {r:?} diverged, not written by the generator"
                ));
            }
        }
        diverged_total += skipped_regs;
        diverged_max = diverged_max.max(skipped_regs);
        match &r {
            Ok(o) => match support::compare(&out, &abi.spread, &wf, o, support::nan_mode()) {
                Ok(()) => agree += 1,
                Err(e) => bad.push(format!("program {k} {code:08x?}: {e}")),
            },
            Err(e) => bad.push(format!("program {k}: interpreter {e:?}")),
        }
    }
    eprintln!(
        "{PROGRAMS} random structured programs on {}: {agree} agree, {skipped} not run (step \
         limit); {diverged_total} diverged registers skipped in the comparison (at most \
         {diverged_max} in one program)",
        vk.name
    );
    for (why, n) in &refused {
        eprintln!("  refused ({n}): {why}");
    }
    for b in bad.iter().take(10) {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    assert!(
        diverged_max <= bound,
        "{diverged_max} diverged registers in one program"
    );
    // Exact counts (review T4), visible in the assertion.
    let counts = (
        agree,
        skipped,
        refused.clone(),
        diverged_total,
        diverged_max,
    );
    assert_eq!(
        counts,
        EXPECTED_COUNTS(),
        "agree, step limit, refusals, diverged registers"
    );
}

/// Decision O-3, exactly: `s_cbranch_vccz` after a `v_cmp` whose sources are proven the
/// same in every lane (an SGPR and a VGPR copied from an SGPR) is translated and agrees with
/// the interpreter whichever way it goes and whatever EXEC is; the same branch after a
/// compare of a per-lane VGPR, or under a per-lane EXEC, is a named error.
#[test]
fn vcc_branch_is_translated_only_when_proven_uniform() {
    let vk = support::gpu();
    let o3 = "s_cbranch_vcc* on a VCC not proven uniform (decision O-3)";
    let end = sopp("s_endpgm", 0);
    let mov_v2_s1 = vop1("v_mov_b32", 2, 1);
    let cmp = vopc("v_cmp_eq_u32", 0, 2); // vcc = s0 == v2
    let vccz = sopp("s_cbranch_vccz", 1);
    let mov_v3 = vop1("v_mov_b32", 3, 242); // v3 = 1.0
    let uniform = [mov_v2_s1, cmp, vccz, mov_v3, end];
    let mut rng = Rng(0x0003_0c3c_2026_1018);
    let mut n = 0;
    for k in 0..24 {
        let mut w = wave(&mut rng);
        w.sgpr[0] = (k % 2) as u32;
        w.sgpr[1] = 1;
        // Review R1: EXEC full, random, a single lane and 0 (VCC = EXEC & 0 / EXEC is 0 then).
        w.exec = match k / 4 {
            0 | 1 => u64::MAX,
            2 | 3 => rng.next() | 1,
            4 => 1 << (k % 4 * 13),
            _ => 0,
        };
        let p = Program::build(&uniform, Kind::Shader).unwrap();
        let (wf, r) = support::run_interp(w.clone(), Regions::default(), &p);
        let o = r.unwrap();
        let mut abi = StateAbi::for_wave(&w);
        let words = compile_with(&p, &mut abi, &support::options()).unwrap();
        support::spirv_val("o3_uniform", &words).unwrap();
        let (inp, lds) = support::inputs(&w);
        let out = vk
            .run(&words, &[&inp, &lds], OUT_REC as usize * LANES)
            .unwrap();
        support::compare(&out, &abi.spread, &wf, &o, support::nan_mode()).unwrap();
        n += 1;
    }
    let refused = |code: &[u32]| {
        let p = Program::build(code, Kind::Shader).unwrap();
        match compile_with(&p, &mut StateAbi::default(), &support::options()) {
            Err(opgpu_gcn_spirv::CompileError::Unsupported { why, .. }) => why,
            r => panic!("{r:?}"),
        }
    };
    // v2 per lane: not proven uniform.
    assert_eq!(refused(&[cmp, vccz, mov_v3, end]), o3);
    // EXEC per lane (v_cmpx_lt_f32 v0, v1 first): the mask is not EXEC-or-0 of a wave value.
    let cmpx = vopc("v_cmpx_lt_f32", V, 1);
    assert_eq!(refused(&[cmpx, mov_v2_s1, cmp, vccz, mov_v3, end]), o3);
    assert_eq!(n, 24);
    eprintln!("{n} uniform VCC branches agree (EXEC = 0 included); two per-lane ones refused");
}

/// Decision O-3 after an EXEC save and restore (the LN ln30 material VS shape, research
/// note `s35-ps-ancillary.md`): `s_and_saveexec_b64 vcc, vcc` saves the wave-wide EXEC,
/// a straight-line `if`/`else` runs under per-lane EXECs, and `s_mov_b64 exec, vcc`
/// restores it. The restored EXEC is the wave value again, so a uniform compare after it
/// (also through an SGPR pair and `s_and_b64 vcc, exec, s[4:5]`) branches exactly; also
/// with the `if` arm behind `s_cbranch_execz`. A save or restore inside a per-lane arm,
/// or a saved pair written before the restore, keeps the named error.
#[test]
fn vcc_branch_after_an_exec_save_and_restore_is_wave_wide() {
    let vk = support::gpu();
    let o3 = "s_cbranch_vcc* on a VCC not proven uniform (decision O-3)";
    let cmp_lane = 0x7c08_0080; // v_cmp_gt_f32 vcc, 0, v0
    let save_vcc = 0xbeea_246a; // s_and_saveexec_b64 vcc, vcc
    let save_s6 = 0xbe86_246a; // s_and_saveexec_b64 s[6:7], vcc
    let execz = 0xbf88_0001; // s_cbranch_execz +1
    let then_ = 0x0802_04f2; // v_sub_f32 v1, 1.0, v2
    let else_ = 0x8afe_7e6a; // s_andn2_b64 exec, vcc, exec
    let other = 0x7e02_0302; // v_mov_b32 v1, v2
    let restore_vcc = 0xbefe_046a; // s_mov_b64 exec, vcc
    let restore_s6 = 0xbefe_0406; // s_mov_b64 exec, s[6:7]
    let tail = [
        0xd002_006a,
        0x0001_e000, // v_cmp_lt_f32_e64 vcc, s0, 0.5
        0x7e06_02ff,
        0x3fc0_0000, // v_mov_b32 v3, 1.5
        0xd002_0004,
        0x0002_0600, // v_cmp_lt_f32_e64 s[4:5], s0, v3
        0xbf86_0001, // s_cbranch_vccz +1
        0x7e08_02f2, // v_mov_b32 v4, 1.0
        0x87ea_047e, // s_and_b64 vcc, exec, s[4:5]
        0xbf86_0001, // s_cbranch_vccz +1
        0x7e0a_02f0, // v_mov_b32 v5, 0.5
        0xbf81_0000, // s_endpgm
    ];
    let with = |head: &[u32]| [head, &tail[..]].concat();
    let straight = with(&[cmp_lane, save_vcc, then_, else_, other, restore_vcc]);
    let branched = with(&[cmp_lane, save_s6, execz, then_, restore_s6]);
    let mut rng = Rng(0x0003_5a9c_2026_1209);
    let mut n = 0;
    for code in [&straight, &branched] {
        let p = Program::build(code, Kind::Shader).unwrap();
        for k in 0..12 {
            let mut w = wave(&mut rng);
            // s0 = 0.0, 1.0 and 0.25: each test either way.
            w.sgpr[0] = [0.0f32, 1.0, 0.25][k % 3].to_bits();
            w.exec = match k / 3 {
                0 => u64::MAX,
                1 => rng.next() | 1,
                2 => 1 << (k % 64),
                _ => 0,
            };
            let (wf, r) = support::run_interp(w.clone(), Regions::default(), &p);
            let o = r.unwrap();
            let mut abi = StateAbi::for_wave(&w);
            let words = compile_with(&p, &mut abi, &support::options()).unwrap();
            support::spirv_val("o3_saveexec", &words).unwrap();
            let (inp, lds) = support::inputs(&w);
            let out = vk
                .run(&words, &[&inp, &lds], OUT_REC as usize * LANES)
                .unwrap();
            support::compare(&out, &abi.spread, &wf, &o, support::nan_mode()).unwrap();
            n += 1;
        }
    }
    assert_eq!(n, 24);
    let refused = |code: &[u32]| {
        let p = Program::build(code, Kind::Shader).unwrap();
        match compile_with(&p, &mut StateAbi::default(), &support::options()) {
            Err(opgpu_gcn_spirv::CompileError::Unsupported { why, .. }) => why,
            r => panic!("{r:?}"),
        }
    };
    // The saved pair written in between (`s_or_b64 s[6:7], s[6:7], vcc`): per lane.
    assert_eq!(
        refused(&with(&[cmp_lane, save_s6, 0x8886_6a06, restore_s6])),
        o3
    );
    // Save and restore inside a per-lane arm: the compare is still under its EXEC.
    let nested = [
        cmp_lane,
        save_s6,
        0xbf88_0008, // s_cbranch_execz over the arm
        cmp_lane,
        save_vcc,
        then_,
        restore_vcc,
        0xd002_006a,
        0x0001_e000,
        0xbf86_0001,
        0x7e08_02f2,
        restore_s6,
        0xbf81_0000,
    ];
    assert_eq!(refused(&nested), o3);
}

/// The control-flow graph generator of `graphics/gcn/tests/cfg_props.rs` (random branch
/// graphs of `s_nop`, `s_endpgm`, `s_branch`, the six `s_cbranch_*`, a literal move, a call
/// and mask operations): every program the CFG structures is translated or refused with a
/// named error, never a panic (review R5); the first ones translated also run against the
/// interpreter from a random wave.
fn cfg_program(r: &mut Rng, len: usize) -> Vec<u32> {
    let mut w = Vec::new();
    for _ in 0..len {
        let rel = |r: &mut Rng, at: usize| -> u32 {
            let t = r.below(len as u64 + 2) as i64 - 1;
            u32::from((t - at as i64 - 1) as i16 as u16)
        };
        let at = w.len();
        match r.below(20) {
            0..=7 => w.push(0xbf80_0000),
            8 => w.push(0xbf81_0000),
            9 | 10 => w.push(0xbf82_0000 | rel(r, at)),
            11..=15 => {
                let op = 4 + r.below(6) as u32;
                w.push(0xbf80_0000 | op << 16 | rel(r, at));
            }
            16 => {
                w.push(0xbe80_03ff);
                w.push(r.next() as u32);
            }
            17 => w.push(0xbe80_2100),
            18 => w.push(0x8a82_6a02),
            _ => w.push(0xbe82_047e),
        }
    }
    w.push(0xbf81_0000);
    w
}

const CFG_PROGRAMS: usize = 20_000;
const CFG_RUNS: usize = 150;

#[test]
fn cfg_shapes_translate_or_name_the_reason() {
    let vk = support::gpu();
    let mut r = Rng(0x0dd5_eed5_1234_5678);
    let mut outcome: BTreeMap<String, usize> = BTreeMap::new();
    let (mut runs, mut agree, mut skipped) = (0, 0, 0);
    let mut bad = Vec::new();
    for k in 0..CFG_PROGRAMS {
        let code = cfg_program(&mut r, 4 + (k % 40));
        let Ok(p) = Program::build(&code, Kind::Shader) else {
            *outcome.entry("cfg refuses".into()).or_default() += 1;
            continue;
        };
        let w0 = wave(&mut r);
        let mut abi = StateAbi::for_wave(&w0);
        let words = match compile_with(&p, &mut abi, &support::options()) {
            Ok(w) => w,
            Err(e) => {
                *outcome.entry(e.reason().to_string()).or_default() += 1;
                continue;
            }
        };
        *outcome.entry("translated".into()).or_default() += 1;
        if runs >= CFG_RUNS {
            continue;
        }
        runs += 1;
        let (wf, res) = support::run_interp(w0.clone(), Regions::default(), &p);
        if res == Err(InterpError::StepLimit) {
            skipped += 1;
            continue;
        }
        // Review 8d round 3, C2: not on the GPU when a lane's path does not end alone.
        if res.is_err() && !support::lanes_end(&p, &w0, &Regions::default(), &BTreeMap::new()) {
            skipped += 1;
            continue;
        }
        if let Err(e) = support::spirv_val(&format!("cfg_{k}"), &words) {
            bad.push(format!("{k}: spirv-val: {e}"));
            continue;
        }
        let (inp, lds) = support::inputs(&w0);
        let out = match vk.run(&words, &[&inp, &lds], OUT_REC as usize * LANES) {
            Ok(o) => o,
            Err(e) => {
                bad.push(format!("{k} {code:08x?} exec {:#x}: run: {e}", w0.exec));
                break;
            }
        };
        let ok = match &res {
            Ok(o) => support::compare(&out, &abi.spread, &wf, o, support::nan_mode()),
            Err(_) => support::check_faults(&out, &p, &w0, &Regions::default()).map(|_| ()),
        };
        match ok {
            Ok(()) => agree += 1,
            Err(e) => bad.push(format!("{k} {code:08x?}: {e}")),
        }
    }
    eprintln!(
        "{CFG_PROGRAMS} CFG shapes: {outcome:?}; {runs} run, {agree} agree, {skipped} step limit"
    );
    for b in bad.iter().take(10) {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    // Exact counts (review T4): translated, run, agree, step limit.
    let translated = outcome.get("translated").copied().unwrap_or(0);
    assert_eq!((translated, runs, agree, skipped), (8126, 150, 136, 14));
}

/// The counts of `random_structured_programs_agree` (MEASURED; the generator is
/// deterministic). The `*_saveexec_b64` saved word keeping a wave-wide EXEC's spread
/// (`s35-ps-ancillary.md`) moved 8 programs from the O-3 refusal to agreement (58 to 50,
/// 177 to 185; 9 more diverged registers skipped).
/// S35 loops: a per-lane selection whose arms all go on to a loop's continue
/// block merges there (`gcn::cfg::structure`); 11 programs refused by rule R-c before are
/// now translated (4 agree, 5 refused later by H-pas, 2 by O-3; 14 more diverged
/// registers skipped).
#[allow(non_snake_case)]
fn EXPECTED_COUNTS() -> (usize, usize, BTreeMap<&'static str, usize>, usize, usize) {
    let r: BTreeMap<&'static str, usize> = [
        (
            "a scalar value written under per-lane control flow is read by a vector \
             instruction outside that region (H-pas, not proven)",
            48,
        ),
        (
            "a vector instruction under an EXEC written under per-lane control flow, outside \
             that region (H-pas, not proven)",
            2,
        ),
        (
            "s_cbranch_vcc* on a VCC not proven uniform (decision O-3)",
            52,
        ),
        (
            "the arm lanes in EXEC take leaves the selection other than at its merge (model \
             v2, rule R-h)",
            6,
        ),
        (
            "the arm lanes outside EXEC take is not empty (model v2, rule R-c)",
            3,
        ),
    ]
    .into_iter()
    .collect();
    (189, 0, r, 240, 10)
}

/// Review T2: the EXEC-AND-0/-1 branch inside a per-lane region, with every kind of EXEC
/// (full, sparse, one lane, none) and both values of the 0/-1 mask, agrees with the
/// interpreter. `s_mov_b64 s[24:25], U; v_cmp_lt_f32 vcc, v0, v1; s_and_saveexec_b64
/// s[16:17], vcc; s_cbranch_execz +3; s_and_b64 vcc, exec, s[24:25];
/// s_cbranch_vccz +1; v_mov_b32 v3, 1.0; s_or_b64 exec, exec, s[16:17]; s_endpgm`.
#[test]
fn exec_and_branch_in_a_region_agrees_for_every_exec() {
    let vk = support::gpu();
    let mut rng = Rng(0x7e2a_0b0a_2026_1018);
    let mut n = 0;
    for u in [193u32, 128] {
        // The 0/-1 value is set before the region: one written inside it is diverged.
        let code = [
            sop1("s_mov_b64", 24, u),
            vopc("v_cmp_lt_f32", V, 1),
            sop1("s_and_saveexec_b64", 16, VCC),
            sopp("s_cbranch_execz", 3),
            sop2("s_and_b64", VCC, EXEC, 24),
            sopp("s_cbranch_vccz", 1),
            vop1("v_mov_b32", 3, 242),
            sop2("s_or_b64", EXEC, EXEC, 16),
            sopp("s_endpgm", 0),
        ];
        let p = Program::build(&code, Kind::Shader).unwrap();
        for exec in [u64::MAX, 0x0101_0000_8000_0010, 1 << 41, 1, 0] {
            let mut w = wave(&mut rng);
            w.exec = exec;
            let (wf, r) = support::run_interp(w.clone(), Regions::default(), &p);
            let o = r.unwrap();
            let mut abi = StateAbi::for_wave(&w);
            let words = compile_with(&p, &mut abi, &support::options()).unwrap();
            let (inp, lds) = support::inputs(&w);
            let out = vk
                .run(&words, &[&inp, &lds], OUT_REC as usize * LANES)
                .unwrap();
            support::compare(&out, &abi.spread, &wf, &o, support::nan_mode())
                .unwrap_or_else(|e| panic!("U {u} EXEC {exec:#x}: {e}"));
            n += 1;
        }
    }
    assert_eq!(n, 10);
}

/// Port 8d review round 2, B1: instructions that may end an invocation early (a fault's
/// return) or emit their own selections: `s_buffer_load_dword s12, s[4:7], 0x27`,
/// `s_load_dword s12, s[4:5], 0`, `buffer_load_dword v3, v6, s[4:7], 0 offen`,
/// `buffer_store_dword v4, v0, s[4:7], 0 offen`, `v_div_scale_f32 v8, vcc, v5, v5, v5`,
/// `v_div_fmas_f32 v8, v5, v5, v5` and `s_barrier`.
const FAULTING: [&[u32]; 7] = [
    &[0xc206_0527],
    &[0xc006_0500],
    &[0xe030_1000, 0x8001_0306],
    &[0xe070_1000, 0x8001_0400],
    &[0xd2da_6a08, 0x0416_0b05],
    &[0xd2de_0008, 0x0416_0b05],
    &[0xbf8a_0000],
];

/// `cfg_program` with the instructions of [`FAULTING`] put in random blocks (without the
/// store when `store` is false: rule R-M7 refuses a scalar load in a program with one).
fn cfg_fault_program(r: &mut Rng, len: usize, store: bool) -> Vec<u32> {
    let mut w = Vec::new();
    for _ in 0..len {
        let rel = |r: &mut Rng, at: usize| -> u32 {
            let t = r.below(len as u64 + 2) as i64 - 1;
            u32::from((t - at as i64 - 1) as i16 as u16)
        };
        let at = w.len();
        match r.below(24) {
            0..=5 => w.push(0xbf80_0000),
            6 => w.push(0xbf81_0000),
            7 | 8 => w.push(0xbf82_0000 | rel(r, at)),
            9..=13 => {
                let op = 4 + r.below(6) as u32;
                w.push(0xbf80_0000 | op << 16 | rel(r, at));
            }
            14 => {
                w.push(0xbe80_03ff);
                w.push(r.next() as u32);
            }
            15 => w.push(0xbe80_2100),
            16 => w.push(0x8a82_6a02),
            17 => w.push(0xbe82_047e),
            _ => {
                let k = r.below(FAULTING.len() as u64) as usize;
                if k != 3 || store {
                    w.extend(FAULTING[k]);
                }
            }
        }
    }
    w.push(0xbf81_0000);
    w
}

const FAULT_PROGRAMS: usize = 12_000;

/// B1 audit: every module `compile_full` returns `Ok` for passes spirv-val, over random
/// branch graphs with instructions that may end an invocation early in random blocks
/// (latches, arms, loop bodies, before an `s_endpgm`), and a subroutine with such an
/// instruction and a return in each arm registered for the calls.
#[test]
fn every_module_returned_is_valid_spirv() {
    // `v_div_scale_f32 v8, vcc, v5, v5, v5; s_cmp_eq_u32 s5, 0; s_cbranch_scc1 +2;
    // buffer_load_dword v3, v6, s[4:7], 0 offen; s_setpc_b64 s[2:3]; s_setpc_b64 s[2:3]`
    let sub = [
        0xd2da_6a08,
        0x0416_0b05,
        0xbf06_8005,
        0xbf85_0003,
        0xe030_1000,
        0x8001_0306,
        0xbe80_2002,
        0xbe80_2002,
    ];
    let mut subs = BTreeMap::new();
    subs.insert(0x2000, Program::build(&sub, Kind::Subroutine).unwrap());
    let mut r = Rng(0xb1b1_2026_1018_0001);
    let mut outcome: BTreeMap<String, usize> = BTreeMap::new();
    let mut modules = Vec::new();
    for k in 0..FAULT_PROGRAMS {
        let code = cfg_fault_program(&mut r, 4 + (k % 40), k % 2 == 0);
        let Ok(p) = Program::build(&code, Kind::Shader) else {
            *outcome.entry("cfg refuses".into()).or_default() += 1;
            continue;
        };
        let mut abi = StateAbi::default();
        match opgpu_gcn_spirv::compile_full(&p, &subs, &mut abi, &support::options()) {
            Ok(w) => {
                *outcome.entry("translated".into()).or_default() += 1;
                modules.push((k, code, w));
            }
            Err(e) => *outcome.entry(e.reason().to_string()).or_default() += 1,
        }
    }
    let bad: Vec<String> = std::thread::scope(|s| {
        let per = modules.len().div_ceil(8).max(1);
        let hs: Vec<_> = modules
            .chunks(per)
            .map(|ch| {
                s.spawn(move || {
                    ch.iter()
                        .filter_map(|(k, code, w)| {
                            support::spirv_val(&format!("fault_cfg_{k}"), w)
                                .err()
                                .map(|e| format!("{k} {code:08x?}: {e}"))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    eprintln!("{FAULT_PROGRAMS} CFG shapes with faults: {outcome:#?}");
    for b in bad.iter().take(5) {
        eprintln!("  INVALID {b}");
    }
    assert!(
        bad.is_empty(),
        "{} of {} modules invalid",
        bad.len(),
        modules.len()
    );
    let translated = outcome.get("translated").copied().unwrap_or(0);
    // S35 review 1: the W3 kill rule refuses downstream cycles and scalar memory.
    // S35 LN25 (docs/research/s35-w3-quads.md): one more program passes the W3 kill rule
    // (killed-quad reads, ADR-019 amendment 2026-12-09).
    assert_eq!(translated, 3325);
}
