// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Every vector ALU opcode of the GFX7 tables (VOP2, VOP1, VOPC, VOP3) against
//! `gcn::interp` on random operands, on the local Vulkan driver, in both NaN modes
//! (chapter 09: the GCN rule, and the host's NaNs as a named deviation, where only NaN
//! bits may differ).
//!
//! Each program is one instruction plus `s_endpgm`, encoded from the decoder's tables:
//! sources `v0`, `v1`, `v2` (pairs `v[0:1]`, `v[2:3]`, `v[4:5]`), the first one sometimes
//! an SGPR, an inline constant or a literal; VOP3 adds random ABS, NEG, CLAMP and OMOD on
//! float opcodes and a random scalar destination (`s[6:7]`, VCC, EXEC). Operand values
//! are drawn from denormals, signed zeros, NaNs with payloads (quiet and signalling),
//! infinities, edge normals and random bits; MODE from the float modes of the corpora and
//! the ones the policy treats specially. `mask_programs` runs short programs in which a
//! compare's per-lane mask feeds `v_cndmask`, carries, `s_and_saveexec` and `v_cmpx`.
//!
//! The transcendental opcodes are compared with a budget (`Q-transcendental-precision`):
//! the interpreter computes correctly rounded values, the host its own approximations.
//! Deterministic (fixed seed).

mod support;

use std::collections::{BTreeMap, BTreeSet};

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Wave, LANES};
use opgpu_gcn::opcodes::VOP3B;
use opgpu_gcn::{decode, Format};
use opgpu_gcn_spirv::{compile_with, NanMode, Options};
use support::state_abi::{StateAbi, OUT_REC};
use support::vk::Vk;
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
    fn sign(&mut self) -> u32 {
        (self.next() as u32) & 0x8000_0000
    }
    /// A float bit pattern from the interesting classes.
    fn f(&mut self) -> u32 {
        let m = self.next() as u32 & 0x007f_ffff;
        match self.below(16) {
            0 => self.sign(),
            1 => self.sign() | (m | 1), // denormal
            2 => self.sign() | 0x7fc0_0000 | m,
            3 => self.sign() | 0x7f80_0000 | (m & 0x003f_ffff | 1), // signalling NaN
            4 => self.sign() | 0x7f80_0000,
            5 => self.sign() | 0x3f80_0000,
            6 => (self.below(40) as f32 - 20.0).to_bits(),
            7 => self.sign() | (1 + self.below(3) as u32) << 23 | m, // just above denormal
            8 => self.sign() | 0x7f00_0000 | m,                      // huge
            9 => self.next() as u32,
            10 => self.sign() | 0x3f00_0000 | m, // [0.5, 1)
            11 => (self.below(1024) as f32 / 8.0 - 64.0).to_bits(),
            _ => {
                let e = 100 + self.below(56) as u32;
                self.sign() | e << 23 | m
            }
        }
    }
    /// An integer from the interesting values.
    fn u(&mut self) -> u32 {
        match self.below(8) {
            0 => 0,
            1 => u32::MAX,
            2 => 0x8000_0000,
            3 => self.below(70) as u32,
            _ => self.next() as u32,
        }
    }
    fn word(&mut self) -> u32 {
        if self.below(2) == 0 {
            self.f()
        } else {
            self.u()
        }
    }
}

/// MODE values: the corpora's (0xC0 everywhere, 0x00 in 64 LN writes, the interpreter's
/// default 0, LLVM's 0xF0), denormal-keeping f32 modes, DX10_CLAMP.
const MODES: &[u32] = &[0x00, 0xc0, 0xf0, 0x30, 0x10, 0x20, 0x1c0, 0x100];

fn random_wave(rng: &mut Rng) -> Wave {
    let mut w = Wave::default();
    for r in w.sgpr.iter_mut() {
        *r = rng.word();
    }
    for v in 0..6 {
        for l in 0..LANES {
            w.vgpr[v][l] = rng.word();
        }
    }
    for l in 0..LANES {
        w.vgpr[10][l] = rng.u();
        w.vgpr[11][l] = rng.u();
    }
    w.exec = match rng.below(3) {
        0 => u64::MAX,
        _ => rng.next(),
    };
    w.vcc = rng.next();
    w.m0 = rng.below(8) as u32;
    w.mode = MODES[rng.below(MODES.len() as u64) as usize];
    w
}

/// The first source of a VOP1/VOP2/VOPC: `v0`, an SGPR, an inline constant or a literal.
fn src0(rng: &mut Rng, literal_ok: bool) -> (u32, Option<u32>) {
    match rng.below(8) {
        0 => (rng.below(8) as u32, None),
        1 => (128 + rng.below(81) as u32, None),
        2 => (240 + rng.below(8) as u32, None),
        3 if literal_ok => (255, Some(rng.word())),
        _ => (256, None),
    }
}

fn is_float(name: &str) -> bool {
    name.contains("_f32") || name.contains("_f16")
}

fn encodings(rng: &mut Rng) -> Vec<(String, Vec<u32>)> {
    let mut v = Vec::new();
    for (op, name) in Format::Vop2.table() {
        let k = matches!(*name, "v_madmk_f32" | "v_madak_f32");
        let (s0, lit) = src0(rng, !k);
        let mut w = vec![u32::from(*op) << 25 | 10 << 17 | 1 << 9 | s0];
        w.extend(lit);
        if k {
            w.push(rng.f());
        }
        v.push((name.to_string(), w));
    }
    for (op, name) in Format::Vop1.table() {
        let (s0, lit) = src0(rng, true);
        let mut w = vec![0x7e00_0000 | 10 << 17 | u32::from(*op) << 9 | s0];
        w.extend(lit);
        v.push((name.to_string(), w));
    }
    for (op, name) in Format::Vopc.table() {
        let (s0, lit) = src0(rng, true);
        let mut w = vec![0x7c00_0000 | u32::from(*op) << 17 | 2 << 9 | s0];
        w.extend(lit);
        v.push((name.to_string(), w));
    }
    for (op, name) in Format::Vop3.table() {
        // The VOP3 forms of compares are the VOPC opcodes again: a sample of them.
        if *op < 256 && rng.below(4) != 0 {
            continue;
        }
        let float = is_float(name);
        let b = VOP3B.contains(op);
        let vdst = if *op < 256 {
            [6, 106, 126][rng.below(3) as usize]
        } else {
            10
        };
        let mut d0 = 0xd000_0000 | u32::from(*op) << 17 | vdst;
        // A third of the float encodings carry no modifiers, so opcodes with integer
        // operands (`v_cvt_pk_u8_f32`, conversions to integers) run too.
        let float = float && rng.below(3) != 0;
        if b {
            d0 |= [6u32, 106][rng.below(2) as usize] << 8;
        } else if float {
            d0 |= ((rng.below(8) as u32) << 8) | (u32::from(rng.below(4) == 0) << 11);
        }
        let s0 = match rng.below(6) {
            0 => rng.below(8) as u32 & !1,
            1 => 128 + rng.below(81) as u32,
            2 => 240 + rng.below(8) as u32,
            _ => 256,
        };
        let s1 = if rng.below(5) == 0 { 2 } else { 258 };
        // src2 of v_cndmask/v_addc (VOP3) is an SGPR pair.
        let s2 = if matches!(
            *name,
            "v_cndmask_b32" | "v_addc_u32" | "v_subb_u32" | "v_subbrev_u32" | "v_div_fmas_f32"
        ) {
            [8, 106][rng.below(2) as usize]
        } else {
            260
        };
        let mut d1 = s0 | s1 << 9 | s2 << 18;
        if float && !b {
            d1 |= (rng.below(4) as u32 * (rng.below(3) == 0) as u32) << 27
                | (rng.below(8) as u32) << 29;
        }
        v.push((name.to_string(), vec![d0, d1]));
    }
    v
}

/// Opcodes whose results the interpreter and the host compute differently by design
/// (`Q-transcendental-precision`): the interpreter's values are correctly rounded (or
/// rounded from f64), the host's division, square root and transcendentals are not
/// (MEASURED here: 1 ULP for `1/x` and `sqrt`). The guide gives no precision for any of
/// them; the hardware's is a question for the console (F1). (ULP budget, absolute
/// budget.)
fn budget(name: &str) -> Option<(u32, f32)> {
    match name {
        "v_sin_f32" | "v_cos_f32" => Some((0, 1.0 / (1 << 20) as f32)),
        "v_rcp_f32" | "v_rcp_iflag_f32" | "v_rcp_clamp_f32" | "v_rcp_legacy_f32" | "v_sqrt_f32" => {
            Some((1, 0.0))
        }
        "v_exp_f32" | "v_exp_legacy_f32" | "v_log_f32" | "v_log_legacy_f32" | "v_log_clamp_f32"
        | "v_rsq_f32" | "v_rsq_clamp_f32" | "v_rsq_legacy_f32" => Some((2, 0.0)),
        _ => None,
    }
}

fn ulps(a: u32, b: u32) -> u32 {
    let k = |x: u32| -> i64 {
        if x & 0x8000_0000 != 0 {
            -i64::from(x & 0x7fff_ffff)
        } else {
            i64::from(x)
        }
    };
    (k(a) - k(b)).unsigned_abs().min(u64::from(u32::MAX)) as u32
}

fn is_nan(x: u32) -> bool {
    x & 0x7fff_ffff > 0x7f80_0000
}

enum Trial {
    Agree,
    RefusedByBoth,
    /// Refused by the recompiler only, with this reason.
    Refused(&'static str),
    Bad(String),
}

/// Run `code` on `w` in NaN mode `nan`; the largest ULP distance seen on a budgeted
/// opcode goes into `worst`.
fn trial(
    vk: &Vk,
    name: &str,
    code: &[u32],
    w: Wave,
    nan: NanMode,
    worst: &mut BTreeMap<String, u32>,
) -> Trial {
    let Ok(p) = Program::build(code, Kind::Shader) else {
        return Trial::Bad(format!("{name} {code:x?}: does not build"));
    };
    let w0 = w.clone();
    let mut abi = StateAbi::for_wave(&w0);
    let (mut wf, r) = support::run_interp(w, Regions::default(), &p);
    let words = match (
        compile_with(
            &p,
            &mut abi,
            &Options {
                nan,
                ..Options::default()
            },
        ),
        &r,
    ) {
        (Err(_), Err(_)) => return Trial::RefusedByBoth,
        (Err(e), Ok(_)) => return Trial::Refused(e.reason()),
        (Ok(words), _) => words,
    };
    if let Err(e) = support::spirv_val(&format!("valu_{name}"), &words) {
        return Trial::Bad(format!("{name}: spirv-val: {e}"));
    }
    let (inp, lds) = support::inputs(&w0);
    let out = match vk.run(&words, &[&inp, &lds], OUT_REC as usize * 64) {
        Ok(o) => o,
        Err(e) => return Trial::Bad(format!("{name} {code:x?}: run: {e}")),
    };
    let o = match &r {
        Ok(o) => o,
        Err(e) => {
            return match support::check_faults(&out, &p, &w0, &Regions::default()) {
                Ok(_) => Trial::Agree,
                Err(f) => Trial::Bad(format!(
                    "{name} {code:x?} mode {:#x}: interpreter {e:?}: {f}",
                    w0.mode
                )),
            };
        }
    };
    // The budget and the NaN deviation: accept the module's word where allowed.
    for l in 0..LANES {
        for v in [10usize, 11] {
            let got = out[l * OUT_REC as usize
                + support::state_abi::slot(opgpu_gcn_spirv::StateReg::Vgpr(v as u8)) as usize];
            let want = wf.vgpr[v][l];
            if got == want {
                continue;
            }
            if nan == NanMode::Host && is_nan(got) && is_nan(want) {
                wf.vgpr[v][l] = got;
                continue;
            }
            if let (Some((u, a)), 10) = (budget(name), v) {
                let d = ulps(got, want);
                // A zero is exact, sign included (sin is odd).
                let zero = |x: u32| x & 0x7fff_ffff == 0;
                let close = !zero(got)
                    && !zero(want)
                    && (f32::from_bits(got) - f32::from_bits(want)).abs() <= a;
                if !is_nan(got) && !is_nan(want) && (d <= u || close) {
                    if d <= u {
                        let e = worst.entry(name.to_string()).or_default();
                        *e = (*e).max(d);
                    }
                    wf.vgpr[v][l] = got;
                }
            }
        }
    }
    match support::compare(&out, &abi.spread, &wf, o, nan) {
        Ok(()) => Trial::Agree,
        Err(e) => Trial::Bad(format!(
            "{name} {code:x?} mode {:#x} nan {nan:?}: {e}",
            w0.mode
        )),
    }
}

/// Opcodes that never agree, besides every `_f64` one (no f64 on the host; the
/// interpreter does not implement them either): the cross-lane ones (W1) and the ones the
/// interpreter does not implement.
const NEVER: &[&str] = &[
    "v_readlane_b32",
    "v_writelane_b32",
    "v_readfirstlane_b32",
    "v_cvt_pkaccum_u8_f32",
    "v_mqsad_pk_u16_u8",
    "v_mqsad_u32_u8",
    "v_msad_u8",
    "v_mullit_f32",
    "v_qsad_pk_u16_u8",
];

/// Recompiler-only refusals the random trials may hit, by reason.
const NAMED: &[&str] = &[
    "MODE keeps f32 denormals and this opcode has no exact lowering for them (soft float \
     covers add, multiply, mad)",
    "a cross-lane operation (needs the whole wave; design note W1)",
    "double precision: the host has no f64 (chapter 09)",
    "LDS direct reads (port 8f)",
];

const TRIALS: usize = 4;

#[test]
fn every_vector_opcode_agrees() {
    let vk = support::gpu();
    let mut rng = Rng(0x0008_b0a1_2026_1018);
    let mut bad = Vec::new();
    let mut agreed = BTreeSet::new();
    let mut tried = BTreeSet::new();
    let mut refused: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut n, mut both) = (0, 0);
    let mut worst = BTreeMap::new();
    for _ in 0..TRIALS {
        for (name, mut code) in encodings(&mut rng) {
            code.push(0xbf81_0000);
            let decodes = matches!(decode(&code), Ok(i) if i.name() == name);
            if !decodes || Program::build(&code, Kind::Shader).is_err() {
                continue;
            }
            tried.insert(name.clone());
            for nan in [NanMode::Gcn, NanMode::Host] {
                if nan == NanMode::Host && !is_float(&name) {
                    continue;
                }
                let w = random_wave(&mut rng);
                match trial(&vk, &name, &code, w, nan, &mut worst) {
                    Trial::Agree => {
                        n += 1;
                        agreed.insert(name.clone());
                    }
                    Trial::RefusedByBoth => both += 1,
                    Trial::Refused(why) => *refused.entry(why).or_default() += 1,
                    Trial::Bad(b) => bad.push(b),
                }
            }
        }
    }
    eprintln!(
        "{} vector opcodes agree on {n} trials on {} (NaN modes Gcn and Host); {both} \
         trials refused by both",
        agreed.len(),
        vk.name
    );
    for (why, k) in &refused {
        eprintln!("  refused by the recompiler ({k}): {why}");
    }
    for (op, u) in &worst {
        eprintln!("  budget: {op} at most {u} ULP from the interpreter");
    }
    for b in bad.iter().take(40) {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    for why in refused.keys() {
        assert!(NAMED.contains(why), "unexpected refusal: {why}");
    }
    let never: BTreeSet<String> = tried
        .difference(&agreed)
        .filter(|n| !n.contains("_f64"))
        .cloned()
        .collect();
    let expected: BTreeSet<String> = NEVER.iter().map(|n| n.to_string()).collect();
    assert_eq!(never, expected, "opcodes that never agreed");
}

/// Short programs (assembled by llvm-mc, gfx701) in which a compare's or a carry's
/// per-lane mask feeds a per-lane consumer, bitwise scalar mask algebra, `s_and_saveexec`
/// (and its per-lane SCC), `v_cmpx`/`v_cmpsx`, the division sequence, `v_mbcnt`,
/// `v_movrel*` with M0 and VSKIP.
const PROGRAMS: &[(&str, &[u32])] = &[
    ("cmp_cndmask", &[0x7c020300, 0x00140702]),
    (
        "cmp_vop3_cndmask",
        &[0xd1880002, 0x00020300, 0xd200000a, 0x000a0702],
    ),
    ("carry_chain", &[0x4a140300, 0x50160702]),
    (
        "saveexec",
        &[0x7c020300, 0xbe84246a, 0x7e140302, 0xbefe0404],
    ),
    ("saveexec_scc", &[0x7c020300, 0xbe84246a, 0x06140702]),
    ("cmpx", &[0x7da20300, 0x7e140302]),
    (
        "mask_algebra",
        &[
            0xd1020002, 0x00020300, 0x7c080702, 0x87ea026a, 0x88827e02, 0x8986026a, 0xd200000a,
            0x001a0300, 0x00160702,
        ],
    ),
    (
        "not_andn2_exec",
        &[0x7d840300, 0xbe82086a, 0x8afe027e, 0x7e140301],
    ),
    (
        "div_sequence",
        &[
            0xd2da6a0a, 0x04020300, 0xd2de000b, 0x040a0300, 0xd2be000b, 0x0402030b,
        ],
    ),
    ("mbcnt", &[0xd246000a, 0x0001007e, 0x4814147f]),
    ("movrel", &[0x7e148701, 0x7e288502, 0x7e3c8903]),
    (
        "vskip",
        &[
            0xba800701, 0x00000001, 0x7e140300, 0xba800701, 0x00000000, 0x7e160301,
        ],
    ),
    ("cmpsx", &[0x7ca20300, 0x7e140302]),
    // v_cmp_le_u32 vcc, 0, v0 (true in every lane in EXEC); s_not_b64 s[2:3], vcc: with a
    // full EXEC the result is 0 and SCC is 0.
    ("not_all_ones", &[0x7d860080, 0xbe82086a]),
    // VOP3 compare to s[8:9], then v_cndmask_b32_e64 and v_addc_u32_e64 with it as src2.
    (
        "src2_lane_masks",
        &[
            0xd0020008, 0x00020300, 0xd200000a, 0x00220300, 0xd2500a0b, 0x00220702,
        ],
    ),
    // An all-ones compare as src2, its complement, and EXEC from it.
    (
        "all_ones_src2",
        &[
            0xd186000c, 0x00020080, 0xd200000c, 0x00320300, 0xbe8e080c, 0xbefe040c, 0x7e1a0301,
        ],
    ),
    // S35 ln30 (research note s35-io-loops.md): a complemented predicate ANDed into EXEC.
    // v_cmp_lt_f32 vcc, v0, v1; v_cmp_lt_f32_e64 s[12:13], v2, v3; s_nor_b64 vcc, vcc,
    // s[12:13]; s_and_saveexec_b64 s[52:53], vcc; v_mov_b32 v10, v4; s_mov_b64 exec,
    // s[52:53].
    (
        "nor_saveexec",
        &[
            0x7c020300, 0xd002000c, 0x00020702, 0x8dea0c6a, 0xbeb4246a, 0x7e140304, 0xbefe0434,
        ],
    ),
    // The same with s_nand_b64 vcc, vcc, s[12:13].
    (
        "nand_saveexec",
        &[
            0x7c020300, 0xd002000c, 0x00020702, 0x8cea0c6a, 0xbeb4246a, 0x7e140304, 0xbefe0434,
        ],
    ),
    // The else arm: v_cmp_lt_f32_e64 s[34:35], v0, v1; s_not_b64 vcc, s[34:35];
    // s_and_saveexec_b64 vcc, vcc; v_mov_b32 v10, v4; s_mov_b64 exec, vcc.
    (
        "not_saveexec",
        &[
            0xd0020022, 0x00020300, 0xbeea0822, 0xbeea246a, 0x7e140304, 0xbefe046a,
        ],
    ),
    // s_and_b64 s[6:7], execz, vcc and s_mov_b64 s[0:1], vccz on wave-wide masks.
    ("execz_vccz_sources", &[0x87866afc, 0xbe8004fb]),
    (
        "mad_chain",
        &[
            0x10140300, 0xd282000a, 0x040e050a, 0x3e140300, 0xd296000b, 0x040e050a,
        ],
    ),
];

#[test]
fn mask_programs() {
    let vk = support::gpu();
    let mut rng = Rng(0x00a5_5c00_2026_1018);
    let mut bad = Vec::new();
    let mut worst = BTreeMap::new();
    let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut reasons: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (name, code) in PROGRAMS {
        let mut code = code.to_vec();
        code.push(0xbf81_0000);
        for t in 0..24 {
            let nan = if t % 2 == 0 {
                NanMode::Gcn
            } else {
                NanMode::Host
            };
            let mut w = random_wave(&mut rng);
            w.m0 = rng.below(40) as u32;
            // A full EXEC every third trial (all-ones masks).
            if t % 3 == 0 {
                w.exec = u64::MAX;
            }
            if *name == "div_sequence" {
                // Normal operands most of the time, so the no-scaling case runs.
                for l in 0..LANES {
                    for v in 0..3 {
                        if rng.below(4) != 0 {
                            w.vgpr[v][l] = rng.sign()
                                | (100 + rng.below(56) as u32) << 23
                                | rng.next() as u32 & 0x007f_ffff;
                        }
                    }
                }
            }
            let e = counts.entry(name).or_default();
            match trial(&vk, name, &code, w, nan, &mut worst) {
                Trial::Agree => e.0 += 1,
                Trial::RefusedByBoth => e.1 += 1,
                Trial::Refused(why) => {
                    e.1 += 1;
                    *reasons.entry(why).or_default() += 1;
                }
                Trial::Bad(b) => bad.push(b),
            }
        }
    }
    for (name, (a, r)) in &counts {
        eprintln!("  {name}: {a} agree, {r} refused");
    }
    for b in bad.iter().take(30) {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    for (name, (a, _)) in &counts {
        assert!(*a > 0, "{name}: no trial agreed");
    }
    for why in reasons.keys() {
        assert!(NAMED.contains(why), "unexpected refusal: {why}");
    }
}

/// Authored `v_mov_b32_e64 v4, m(v0)` with ABS bits `abs` and NEG bits `neg` on src0
/// (VOP3 opcode 385 = 384 + VOP1 1, CI guide 13-30).
fn mov_e64(abs: u32, neg: u32) -> Program {
    Program::build(
        &[
            0xd000_0000 | 385 << 17 | abs << 8 | 4,
            256 | neg << 29,
            0xbf81_0000,
        ],
        Kind::Shader,
    )
    .unwrap()
}

/// Float payloads whose bits a flush or canonicalisation would change.
const MOV_PAYLOADS: [u32; 8] = [
    0xffc1_2345, // negative quiet NaN with payload
    0x7f80_0001, // signalling NaN
    0x8000_0001, // negative denormal
    0x0000_0001, // positive denormal
    0x8000_0000, // -0
    0x0000_0000, // +0
    0xbf80_0000, // -1.0
    0x7f80_0000, // +inf
];

fn mov_wave() -> Wave {
    let mut w = Wave {
        exec: u64::MAX,
        ..Default::default()
    };
    for lane in 0..64 {
        w.vgpr[0][lane] = MOV_PAYLOADS[lane % MOV_PAYLOADS.len()];
        w.vgpr[4][lane] = 0x5a5a_5a5a;
    }
    w
}

/// The sign-bit semantics: ABS clears bit 31, NEG flips it, ABS first.
fn mov_expected(x: u32, abs: bool, neg: bool) -> u32 {
    let x = if abs { x & 0x7fff_ffff } else { x };
    if neg {
        x ^ 0x8000_0000
    } else {
        x
    }
}

#[test]
fn mov_e64_sign_modifiers_are_bit_operations() {
    for (abs, neg) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        for mode in [0, 0xc0, 0x100, 0x200, 0x301] {
            let p = mov_e64(abs, neg);
            let mut w = mov_wave();
            w.mode = mode;
            let (expected, outcome) =
                support::run_interp_subs(w.clone(), Regions::default(), &p, &BTreeMap::new());
            outcome.unwrap();
            for lane in 0..64 {
                assert_eq!(
                    expected.vgpr[4][lane],
                    mov_expected(w.vgpr[0][lane], abs == 1, neg == 1),
                    "abs={abs} neg={neg} mode={mode:#x} lane {lane}"
                );
            }
            let mut a = StateAbi::for_wave(&w);
            let words = compile_with(&p, &mut a, &support::options()).unwrap();
            support::spirv_val("mov_e64_modifiers", &words).unwrap();
        }
    }
}

#[test]
#[ignore = "requires Vulkan/Metal; MOV e64 sign modifiers match the interpreter bit for bit"]
fn mov_e64_sign_modifiers_match_interpreter_on_gpu() {
    let vk = support::gpu();
    for (abs, neg) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        for mode in [0, 0xc0, 0x100, 0x200, 0x301] {
            let p = mov_e64(abs, neg);
            let mut w = mov_wave();
            w.mode = mode;
            let (expected, out) =
                support::run_interp_subs(w.clone(), Regions::default(), &p, &BTreeMap::new());
            let mut a = StateAbi::for_wave(&w);
            let words = compile_with(&p, &mut a, &support::options()).unwrap();
            let (inp, lds) = support::inputs(&w);
            let got = vk
                .run(&words, &[&inp, &lds], OUT_REC as usize * 64)
                .unwrap();
            support::compare(
                &got,
                &a.spread,
                &expected,
                &out.unwrap(),
                opgpu_gcn_spirv::NanMode::Gcn,
            )
            .unwrap();
        }
    }
}

fn setup_cndmask_fixture() -> (Program, Wave) {
    // Authored e64 CNDMASK: abs(src0), -src1, VCC. It copies data bits;
    // source modifiers do not flush denormals or canonicalize NaN payloads.
    let p = Program::build(
        &[
            0xd2000104,
            0x40000000 | 256 | 257 << 9 | 106 << 18,
            0xbf810000,
        ],
        Kind::Shader,
    )
    .unwrap();
    let mut w = Wave {
        exec: u64::MAX,
        vcc: 0xaaaa_aaaa_aaaa_aaaa,
        ..Default::default()
    };
    for lane in 0..64 {
        w.vgpr[0][lane] = [0xffc12345, 0x80000001, 0x80000000, 0xbf800000][lane % 4];
        w.vgpr[1][lane] = [0x7fcabcde, 0x00000001, 0x00000000, 0x3f800000][lane % 4];
    }
    (p, w)
}

#[test]
fn setup_cndmask_modifiers_preserve_payload_bits() {
    for mode in [0, 0xc0, 0x100, 0x200, 0x301] {
        let (p, mut w) = setup_cndmask_fixture();
        w.mode = mode;
        let (expected, outcome) =
            support::run_interp_subs(w.clone(), Regions::default(), &p, &BTreeMap::new());
        outcome.unwrap();
        for lane in 0..64 {
            assert_eq!(
                expected.vgpr[4][lane],
                if lane % 2 == 0 {
                    w.vgpr[0][lane] & 0x7fff_ffff
                } else {
                    w.vgpr[1][lane] ^ 0x8000_0000
                }
            );
        }
        let mut a = StateAbi::for_wave(&w);
        let words = compile_with(&p, &mut a, &support::options()).unwrap();
        support::spirv_val("setup_cndmask_modifiers", &words).unwrap();
    }
}

#[test]
#[ignore = "requires Vulkan/Metal; CNDMASK sign modifiers preserve payloads independently of floating MODE"]
fn setup_cndmask_modifiers_match_interpreter_on_gpu() {
    let vk = support::gpu();
    for mode in [0, 0xc0, 0x100, 0x200, 0x301] {
        let (p, mut w) = setup_cndmask_fixture();
        w.mode = mode;
        let (expected, out) =
            support::run_interp_subs(w.clone(), Regions::default(), &p, &BTreeMap::new());
        let mut a = StateAbi::for_wave(&w);
        let words = compile_with(&p, &mut a, &support::options()).unwrap();
        let (inp, lds) = support::inputs(&w);
        let got = vk
            .run(&words, &[&inp, &lds], OUT_REC as usize * 64)
            .unwrap();
        support::compare(
            &got,
            &a.spread,
            &expected,
            &out.unwrap(),
            opgpu_gcn_spirv::NanMode::Gcn,
        )
        .unwrap();
    }
}
