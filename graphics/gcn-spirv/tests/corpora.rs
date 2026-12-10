// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The shader corpora (design note, section 3, oracle 3): every program the recompiler
//! translates passes `spirv-val`, and runs, from random initial state, to the same final
//! state and exports as `gcn::interp`. Programs outside the pieces done so far are refused
//! with a named error; the refusals are counted by reason.
//!
//! * LLVM: the pixel shaders of `graphics/gcn/tests/data/cfg_corpus.txt` compiled by LLVM 21
//!   for gfx701 (150 random structured programs and the hand-written IR; the hand-written
//!   assembly of `tests/data/cfg/*.s` is not LLVM output and is left out).
//! * unemups4: its self-authored GFX7 corpus (`crates/gcn/tests/corpus`), read in place
//!   from a checkout named by `UNEMUPS4`; `#[ignore]`d like `graphics/gcn`'s corpus tests.
//!
//! MODE is the games' (0xC0, S21) and the interpreter's default (0); waves start with
//! random SGPRs and VGPRs and a random EXEC. `CORPORA_ONLY=<name>` runs one program,
//! `CORPORA_TRACE=1` names each program and refusal.

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Memory, Wave, LANES};
use opgpu_gcn_spirv::compile_with;
use support::state_abi::StateAbi;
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
}

fn wave(rng: &mut Rng, mode: u32) -> Wave {
    let mut w = Wave::default();
    // SGPRs: random bits, or small integers (loop bounds in user data).
    for r in w.sgpr.iter_mut() {
        *r = if !rng.next().is_multiple_of(4) {
            (rng.next() % 12) as u32
        } else {
            rng.next() as u32
        };
    }
    // VGPRs: per register, floats of moderate size (as shader inputs are), small
    // integers (loop bounds, indices) or random bits.
    for v in w.vgpr.iter_mut().take(64) {
        let kind = rng.next() % 6;
        for x in v.iter_mut() {
            *x = match kind {
                0 => rng.next() as u32,
                1..=3 => (rng.next() % 12) as u32,
                _ => ((rng.next() % 2000) as f32 / 16.0 - 60.0).to_bits(),
            };
        }
    }
    w.exec = if rng.next().is_multiple_of(2) {
        u64::MAX
    } else {
        rng.next()
    };
    w.vcc = rng.next();
    w.mode = mode;
    // Interpolation parameters for the pixel shaders' v_interp_* (M0 = 0: LDS base 0,
    // one primitive).
    w.m0 = 0;
    w.lds = (0..8192)
        .flat_map(|_| ((rng.next() % 2000) as f32 / 64.0 - 15.0).to_le_bytes())
        .collect();
    w
}

#[derive(Default)]
struct Tally {
    programs: usize,
    validated: usize,
    agree: usize,
    /// Runs where the interpreter stopped with an error and the module faulted.
    faults: usize,
    /// Runs not made: the interpreter's step limit, in MODE 0xC0 and in MODE 0.
    step_limit: [usize; 2],
    /// The same runs by program name and MODE (review round 3: asserted by name).
    step_names: Vec<(String, u32)>,
    /// Programs translated but never run (every run hit the step limit).
    not_run: usize,
    refused: BTreeMap<&'static str, usize>,
    /// Programs translated for one wave and refused for a later one (review S5).
    refused_later: Vec<String>,
    /// Runs in which two lanes wrote one byte (model boundary R-M5): not compared.
    boundary: Vec<String>,
    bad: Vec<String>,
}

/// The waves of program `name` come from a generator seeded by the corpus seed and the
/// name (FNV-1a), so that they do not depend on the programs before it (review round 3).
fn run(vk: &Vk, t: &mut Tally, name: &str, code: &[u32], seed: u64) {
    if std::env::var("CORPORA_ONLY").is_ok_and(|o| o != name) {
        return;
    }
    let h = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    let rng = &mut Rng((seed ^ h) | 1);
    if std::env::var_os("CORPORA_TRACE").is_some() {
        eprintln!("program {name}");
    }
    let Ok(p) = Program::build(code, Kind::Shader) else {
        return;
    };
    t.programs += 1;
    let mut first = true;
    let mut compared = false;
    // Two compared runs (MODE 0xC0 and 0), trying up to eight waves: a wave that does not
    // end within the interpreter's step limit is not run.
    let mut runs = 0;
    for k in 0..8 {
        if runs == 2 {
            break;
        }
        let mode = if runs == 0 { 0xc0 } else { 0x00 };
        let _ = k;
        let w = wave(rng, mode);
        let mut abi = StateAbi::for_wave(&w);
        let words = match compile_with(&p, &mut abi, &support::options()) {
            Ok(w) => w,
            Err(e) => {
                if first {
                    *t.refused.entry(e.reason()).or_default() += 1;
                    if std::env::var_os("CORPORA_TRACE").is_some() {
                        eprintln!("  {name}: {e}");
                    }
                } else {
                    t.refused_later.push(format!("{name}: {e}"));
                }
                return;
            }
        };
        if let Err(e) = support::spirv_val(name, &words) {
            t.bad.push(format!("{name}: spirv-val: {e}"));
            return;
        }
        if first {
            t.validated += 1;
        }
        first = false;
        // Guest memory (port 8d): the first four pages with random words (the random SGPRs
        // are mostly small, so pointers land there) and the program at its code VA (a
        // constant pool through `s_getpc_b64`).
        let mut mem0 = Regions::default();
        mem0.map(0, 4 * support::PAGE);
        // Its own generator: the waves stay those of the program's name.
        let mr = &mut Rng((seed ^ h ^ 0x6d65_6d6f_7279_0000) | 1);
        for a in (0..4 * support::PAGE).step_by(4) {
            mem0.write(a, &(mr.next() as u32).to_le_bytes())
                .expect("mapped");
        }
        support::map_code(&mut mem0, code);
        let mut mem = mem0.clone();
        let (wf, r) = support::run_interp_mem(w.clone(), &mut mem, &p, &BTreeMap::new(), steps());
        // A wave that does not end within the interpreter's step limit (a loop bound
        // from random input) is not run on the GPU, where nothing stops it.
        if r == Err(opgpu_gcn::interp::InterpError::StepLimit) {
            t.step_limit[runs] += 1;
            t.step_names.push((name.to_string(), mode));
            if std::env::var_os("CORPORA_TRACE").is_some() {
                eprintln!("  {name}: step limit (MODE {mode:#x})");
            }
            continue;
        }
        let run = match support::run_mem(vk, &words, &w, &mem0) {
            Ok(o) => o,
            Err(e) => {
                t.bad.push(format!("{name}: run: {e}"));
                return;
            }
        };
        if run.boundary {
            t.boundary.push(name.to_string());
            return;
        }
        let out = run.out;
        compared = true;
        runs += 1;
        match &r {
            Ok(o) => {
                if let Err(e) = support::compare(&out, &abi.spread, &wf, o, support::nan_mode())
                    .and_then(|()| support::compare_memory(&run.mem, &mem))
                {
                    t.bad.push(format!("{name} mode {mode:#x}: {e}"));
                    return;
                }
            }
            Err(e) => {
                // An interpreter error the module meets at run time is a fault there, in
                // the same lanes and of the same class.
                if let Err(f) = support::check_faults(&out, &p, &w, &mem0) {
                    t.bad.push(format!("{name}: interpreter {e:?}: {f}"));
                    return;
                }
                t.faults += 1;
            }
        }
    }
    if compared {
        t.agree += 1;
    } else {
        t.not_run += 1;
    }
}

/// The interpreter's step limit: `support::STEP_LIMIT`, or CORPORA_STEPS (review T5: a
/// higher limit runs no further program, see the 8c research note).
fn steps() -> u64 {
    std::env::var("CORPORA_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(support::STEP_LIMIT)
}

fn report(t: &Tally, what: &str, vk: &Vk) {
    eprintln!(
        "{what}: {} programs, {} translated and pass spirv-val, {} agree with the \
         interpreter in MODE 0xC0 and 0 on {} ({} runs: interpreter error = module fault; \
         runs not made at the step limit of {}: {} in MODE 0xC0, {} in MODE 0; {} programs \
         never run)",
        t.programs,
        t.validated,
        t.agree,
        vk.name,
        t.faults,
        steps(),
        t.step_limit[0],
        t.step_limit[1],
        t.not_run
    );
    for (why, n) in &t.refused {
        eprintln!("  refused ({n}): {why}");
    }
    for b in &t.boundary {
        eprintln!("  MODEL BOUNDARY (two lanes wrote one byte, R-M5) {b}");
    }
    for r in &t.refused_later {
        eprintln!("  REFUSED FOR A LATER WAVE {r}");
    }
    for b in &t.bad {
        eprintln!("  MISMATCH {b}");
    }
}

#[test]
fn llvm_programs_agree() {
    let vk = support::gpu();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../gcn/tests/data");
    let hand: Vec<String> = std::fs::read_dir(data.join("cfg"))
        .unwrap()
        .filter_map(|e| {
            let n = e.ok()?.file_name().to_string_lossy().to_string();
            n.strip_suffix(".s").map(String::from)
        })
        .collect();
    let text = std::fs::read_to_string(data.join("cfg_corpus.txt")).unwrap();
    let mut t = Tally::default();
    let seed = 0x11b4_c0a5_2026_1018;
    for l in text.lines().filter(|l| !l.starts_with('#')) {
        let mut f = l.split('\t');
        let name = f.next().unwrap();
        if hand.iter().any(|h| h == name) {
            continue;
        }
        let code: Vec<u32> = f
            .nth(1)
            .unwrap()
            .split(' ')
            .map(|h| u32::from_str_radix(h, 16).unwrap())
            .collect();
        run(&vk, &mut t, name, &code, seed);
    }
    report(&t, "LLVM", &vk);
    assert!(t.bad.is_empty(), "{} mismatches", t.bad.len());
    assert!(t.boundary.is_empty(), "{:?}", t.boundary);
    assert!(t.refused_later.is_empty(), "{:?}", t.refused_later);
    assert_eq!(t.programs, 159);
    // 60 before op-3yj.3; the W3 kill rule admits 9 more (`tests/scc_mask.rs`), and the
    // kill fact through a `*_saveexec_b64` copy 1 more (`s35-ps-ancillary.md`; a second
    // program it passes stops at a later W3 refusal).
    assert_eq!(t.validated, 70);
    assert_eq!(t.validated, t.agree + t.not_run);
    // Reviews T5 and round 3: the runs not made at the step limit, by name (a loop bound
    // from random input; the waves of a program depend on its name only).
    if steps() == support::STEP_LIMIT {
        assert_eq!(t.step_names, llvm_step_limit());
    }
}

/// MEASURED: the LLVM runs not made at the step limit, by program and MODE.
fn llvm_step_limit() -> Vec<(String, u32)> {
    // random_003 is translated since op-3yj.3 (W3 kill rule); its MODE 0 run reaches the
    // limit in the interpreter.
    let l = [("random_003", 0), ("random_106", 0xc0)];
    l.iter().map(|(n, m)| (n.to_string(), *m)).collect()
}

fn unemups4() -> PathBuf {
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

#[test]
#[ignore = "needs UNEMUPS4 (local shader corpus)"]
fn unemups4_programs_agree() {
    let vk = support::gpu();
    let mut files: Vec<PathBuf> = std::fs::read_dir(unemups4())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p.to_string_lossy();
            n.ends_with(".code.bin") || n.ends_with(".sb")
        })
        .collect();
    files.sort();
    let mut t = Tally::default();
    let seed = 0x0e9c_5a45_2026_1018;
    for f in &files {
        let b = std::fs::read(f).unwrap();
        let code = if f.to_string_lossy().ends_with(".sb") {
            // OrbShdr: the code precedes a 28-byte header whose length field is bits
            // [31:8] of the word after the magic and version.
            let h = &b[b.len() - 28..];
            let len = (u32::from_le_bytes([h[8], h[9], h[10], h[11]]) >> 8) as usize;
            words(&b[..len])
        } else {
            words(&b)
        };
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        run(&vk, &mut t, &name, &code, seed);
    }
    report(&t, "unemups4", &vk);
    assert!(t.bad.is_empty(), "{} mismatches", t.bad.len());
    assert!(t.boundary.is_empty(), "{:?}", t.boundary);
    assert!(t.refused_later.is_empty(), "{:?}", t.refused_later);
    assert_eq!(t.validated, t.agree + t.not_run);
    assert_eq!((t.programs, t.validated), (201, 157));
    assert!(t.step_names.is_empty());
}

/// Guest memory and descriptors for the LLVM buffer shaders (port 8d): the input buffer
/// at 0x10000 (four pages of random words), the output at 0x40000 (one zeroed page);
/// s[0:3] a random input V# (stride, records, swizzle, ADD_TID, formats; sometimes
/// unbound, packed or short), s[4:7] the output V# (stride 16, 64 records, 32_32_32_32
/// float), s8 SOFFSET, v0 the lane (each lane's 16-byte output slot), v1 an offset, v2 0.0
/// or 1.0 (the divergent condition).
fn buffer_wave(rng: &mut Rng, mode: u32) -> (Wave, Regions) {
    let mut w = wave(rng, mode);
    let mut mem = Regions::default();
    mem.map(0x1_0000, 4 * support::PAGE);
    for a in (0x1_0000..0x1_0000 + 4 * support::PAGE).step_by(4) {
        let v = match rng.next() % 4 {
            0 => (rng.next() % 2000) as f32 / 8.0,
            1 => -((rng.next() % 2000) as f32) / 8.0,
            _ => f32::from_bits(rng.next() as u32 & 0x3fff_ffff),
        };
        mem.write(a, &v.to_bits().to_le_bytes()).expect("mapped");
    }
    mem.map(0x4_0000, support::PAGE);
    let pick = |rng: &mut Rng, xs: &[u32]| xs[(rng.next() % xs.len() as u64) as usize];
    let stride = pick(rng, &[0, 4, 8, 16, 32]);
    let records = match rng.next() % 4 {
        0 => (rng.next() % 64) as u32,
        _ => 0x8000,
    };
    let (dfmt, nfmt) = match rng.next() % 8 {
        0 => (pick(rng, &[6, 7, 8, 9, 15]), 0),
        1 => (0, 0),
        _ => {
            let d = pick(rng, &[1, 2, 3, 4, 5, 10, 11, 12, 13, 14]);
            let nf = if matches!(d, 4 | 11 | 13 | 14) {
                pick(rng, &[4, 5, 7])
            } else if matches!(d, 2 | 5 | 12) {
                (rng.next() % 8) as u32
            } else {
                (rng.next() % 7) as u32
            };
            (d, nf)
        }
    };
    let swizzle = rng.next().is_multiple_of(5);
    let add_tid = rng.next().is_multiple_of(6);
    let sel = if rng.next().is_multiple_of(4) {
        (0..4).fold(0, |a, k| a | ((rng.next() % 8) as u32) << (3 * k))
    } else {
        4 | 5 << 3 | 6 << 6 | 7 << 9
    };
    let w3 = sel
        | nfmt << 12
        | dfmt << 15
        | ((rng.next() % 4) as u32) << 19
        | ((rng.next() % 4) as u32) << 21
        | u32::from(add_tid) << 23;
    let v = [
        0x1_0000,
        stride << 16 | u32::from(swizzle) << 31,
        records,
        w3,
    ];
    let v = if dfmt == 0 && rng.next().is_multiple_of(2) {
        [0; 4]
    } else {
        v
    };
    w.sgpr[..4].copy_from_slice(&v);
    w.sgpr[4..8].copy_from_slice(&[
        0x4_0000,
        16 << 16,
        64,
        4 | 5 << 3 | 6 << 6 | 7 << 9 | 7 << 12 | 14 << 15,
    ]);
    w.sgpr[8] = 4 * (rng.next() % 4) as u32;
    let odd = rng.next().is_multiple_of(4);
    for l in 0..LANES {
        w.vgpr[0][l] = l as u32;
        w.vgpr[1][l] = if odd {
            (rng.next() % 256) as u32
        } else {
            4 * (rng.next() % 64) as u32
        };
        w.vgpr[2][l] = if rng.next().is_multiple_of(2) {
            0
        } else {
            0x3f80_0000
        };
    }
    (w, mem)
}

/// The LLVM buffer shaders (`oracle/cfg_corpus.py`, `tests/data/buffer_corpus.txt`) against
/// the interpreter, with guest memory in the state (port 8d). Before 8d: every one refused
/// ("scalar memory and buffers (port 8d)").
#[test]
fn llvm_buffer_programs_agree() {
    let vk = support::gpu();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../gcn/tests/data");
    let text = std::fs::read_to_string(data.join("buffer_corpus.txt")).unwrap();
    let (mut programs, mut agree, mut faults, mut runs, mut host_nan) = (0, 0, 0, 0, 0);
    let mut refused: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut bad, mut boundary) = (Vec::new(), Vec::new());
    for l in text.lines().filter(|l| !l.starts_with('#')) {
        let mut f = l.split('\t');
        let name = f.next().unwrap();
        let code: Vec<u32> = f
            .nth(1)
            .unwrap()
            .split(' ')
            .map(|h| u32::from_str_radix(h, 16).unwrap())
            .collect();
        let p = Program::build(&code, Kind::Shader).unwrap();
        programs += 1;
        let h = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
        let rng = &mut Rng(h | 1);
        let mut ok = true;
        for k in 0..BUFFER_WAVES {
            let (w, mem0) = buffer_wave(rng, if k % 2 == 0 { 0xc0 } else { 0 });
            let mut abi = StateAbi::for_wave(&w);
            let words = match compile_with(&p, &mut abi, &support::options()) {
                Ok(x) => x,
                Err(e) => {
                    *refused.entry(e.reason()).or_default() += 1;
                    if std::env::var_os("CORPORA_TRACE").is_some() {
                        eprintln!("  {name}: {e}");
                    }
                    ok = false;
                    break;
                }
            };
            if let Err(e) = support::spirv_val(name, &words) {
                bad.push(format!("{name}: spirv-val: {e}"));
                ok = false;
                break;
            }
            let mut mem = mem0.clone();
            let (wf, r) =
                support::run_interp_mem(w.clone(), &mut mem, &p, &BTreeMap::new(), steps());
            let run = match support::run_mem(&vk, &words, &w, &mem0) {
                Ok(o) => o,
                Err(e) => {
                    bad.push(format!("{name}: run: {e}"));
                    ok = false;
                    break;
                }
            };
            runs += 1;
            if run.boundary {
                boundary.push(name.to_string());
                continue;
            }
            match &r {
                Ok(o) => {
                    if let Err(e) =
                        support::compare(&run.out, &abi.spread, &wf, o, support::nan_mode())
                            .and_then(|()| support::compare_memory(&run.mem, &mem))
                    {
                        // The host NaN mode is a named deviation in NaN bits (S21), and a
                        // NaN's bits stored as bytes cannot be told from data. The same wave
                        // translated in the GCN mode must then agree exactly.
                        if support::nan_mode() == opgpu_gcn_spirv::NanMode::Host {
                            let gcn = opgpu_gcn_spirv::Options {
                                nan: opgpu_gcn_spirv::NanMode::Gcn,
                                ..Default::default()
                            };
                            let mut abi = StateAbi::for_wave(&w);
                            let exact = compile_with(&p, &mut abi, &gcn)
                                .map_err(|e| e.to_string())
                                .and_then(|words| support::run_mem(&vk, &words, &w, &mem0))
                                .and_then(|g| {
                                    support::compare(
                                        &g.out,
                                        &abi.spread,
                                        &wf,
                                        o,
                                        opgpu_gcn_spirv::NanMode::Gcn,
                                    )
                                    .and_then(|()| support::compare_memory(&g.mem, &mem))
                                });
                            if exact.is_ok() {
                                host_nan += 1;
                                continue;
                            }
                        }
                        bad.push(format!("{name} wave {k}: {e}"));
                        ok = false;
                        break;
                    }
                }
                Err(e) => match support::check_faults(&run.out, &p, &w, &mem0) {
                    Ok(_) => faults += 1,
                    Err(f) => {
                        bad.push(format!("{name} wave {k}: interpreter {e:?}: {f}"));
                        ok = false;
                        break;
                    }
                },
            }
        }
        agree += usize::from(ok);
    }
    eprintln!(
        "LLVM buffers: {programs} programs, {agree} agree with the interpreter on {} \
         ({runs} runs, {faults} of them interpreter error = module fault; {host_nan} differ \
         only in stored NaN bits in the host NaN mode and agree in the GCN mode)",
        vk.name
    );
    for (why, n) in &refused {
        eprintln!("  refused ({n}): {why}");
    }
    for b in &boundary {
        eprintln!("  MODEL BOUNDARY (two lanes wrote one byte, R-M5) {b}");
    }
    for b in &bad {
        eprintln!("  MISMATCH {b}");
    }
    assert!(bad.is_empty(), "{} mismatches", bad.len());
    assert!(boundary.is_empty(), "{boundary:?}");
    assert_eq!((programs, agree), (60, LLVM_BUFFERS_AGREE));
    // Refused (MEASURED): rule R-M7 (a scalar load before a vector store: after an
    // instruction that may stop some lanes, or under per-lane control flow), and before it
    // a scalar buffer load under a divergent condition read by VALU after it (8c, R-f).
    let got: Vec<(&str, usize)> = refused.iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(
        got,
        [
            (
                "a scalar load after an instruction that may stop some lanes, in a program \
                 with a vector store (the barrier would not be met by every invocation; port \
                 8d, rule R-M7)",
                16
            ),
            (
                "a scalar load under per-lane control flow in a program with a vector store \
                 (port 8d, rule R-M7)",
                11
            ),
        ]
    );
}

/// Waves per LLVM buffer shader (alternating MODE 0xC0 and 0).
const BUFFER_WAVES: usize = 8;
/// MEASURED (59 before rule R-M7 of review round 1).
const LLVM_BUFFERS_AGREE: usize = 33;
