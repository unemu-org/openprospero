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
//! random SGPRs and VGPRs and a random EXEC.

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{Wave, LANES};
use opgpu_gcn_spirv::compile_with;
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
}

fn wave(rng: &mut Rng, mode: u32) -> Wave {
    let mut w = Wave::default();
    for r in w.sgpr.iter_mut() {
        *r = rng.next() as u32;
    }
    for v in w.vgpr.iter_mut().take(64) {
        for x in v.iter_mut() {
            // Mostly floats of moderate size, as shader inputs are.
            *x = if rng.next().is_multiple_of(4) {
                rng.next() as u32
            } else {
                ((rng.next() % 2000) as f32 / 16.0 - 60.0).to_bits()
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
    refused: BTreeMap<&'static str, usize>,
    bad: Vec<String>,
}

fn run(vk: &Vk, t: &mut Tally, name: &str, code: &[u32], rng: &mut Rng) {
    let Ok(p) = Program::build(code, Kind::Shader) else {
        return;
    };
    t.programs += 1;
    let mut first = true;
    for mode in [0xc0, 0x00] {
        let w = wave(rng, mode);
        let mut abi = StateAbi::for_wave(&w);
        let words = match compile_with(&p, &mut abi, &support::options()) {
            Ok(w) => w,
            Err(e) => {
                if first {
                    *t.refused.entry(e.reason()).or_default() += 1;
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
        let (wf, r) = support::run_interp(w.clone(), Regions::default(), &p);
        let (inp, lds) = support::inputs(&w);
        let out = match vk.run(&words, &[&inp, &lds], OUT_REC as usize * LANES) {
            Ok(o) => o,
            Err(e) => {
                t.bad.push(format!("{name}: run: {e}"));
                return;
            }
        };
        match &r {
            Ok(o) => {
                if let Err(e) = support::compare(&out, &abi.spread, &wf, o, support::nan_mode()) {
                    t.bad.push(format!("{name} mode {mode:#x}: {e}"));
                    return;
                }
            }
            Err(e) => {
                // An interpreter error the module meets at run time is a fault there, in
                // the same lanes and of the same class.
                if let Err(f) = support::check_faults(&out, &p, &w, &Regions::default()) {
                    t.bad.push(format!("{name}: interpreter {e:?}: {f}"));
                    return;
                }
                t.faults += 1;
            }
        }
    }
    t.agree += 1;
}

fn report(t: &Tally, what: &str, vk: &Vk) {
    eprintln!(
        "{what}: {} programs, {} translated and pass spirv-val, {} agree with the \
         interpreter in MODE 0xC0 and 0 on {} ({} runs: interpreter error = module fault)",
        t.programs, t.validated, t.agree, vk.name, t.faults
    );
    for (why, n) in &t.refused {
        eprintln!("  refused ({n}): {why}");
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
    let mut rng = Rng(0x11b4_c0a5_2026_1018);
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
        run(&vk, &mut t, name, &code, &mut rng);
    }
    report(&t, "LLVM", &vk);
    assert!(t.bad.is_empty(), "{} mismatches", t.bad.len());
    assert_eq!(t.programs, 159);
    assert_eq!(t.validated, t.agree);
    assert_eq!(t.agree, 39);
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
    let mut rng = Rng(0x0e9c_5a45_2026_1018);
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
        run(&vk, &mut t, &name, &code, &mut rng);
    }
    report(&t, "unemups4", &vk);
    assert!(t.bad.is_empty(), "{} mismatches", t.bad.len());
    assert_eq!(t.validated, t.agree);
}
