// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Shared pieces of the differential test: the interpreter's known-answer cases
//! (`graphics/gcn/tests/data/interp_cases.txt`), the test host ABI, the Vulkan runner,
//! `spirv-val`, and the comparison of a recompiled run with `gcn::interp`.

#![allow(dead_code)]

pub mod state_abi;
pub mod vk;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{self, Env, InterpError, MemFault, Memory, Outcome, Wave, LANES};
use opgpu_gcn_spirv::abi::{Half, Spread};
use opgpu_gcn_spirv::{NanMode, Options, StateReg};

use state_abi::{
    all_regs, slot, target_code, CODE_VA, EXPORTS, FAULTS, LDS_BYTES, MAX_EXPORTS, MAX_MESSAGES,
    MESSAGES, OUT_REC, REC,
};

/// One known-answer case: name, program and initial state (the expectations are the
/// interpreter's business; here the interpreter's run is the oracle).
#[derive(Debug, Default, Clone)]
pub struct Case {
    pub name: String,
    pub code: Vec<u32>,
    pub init: Vec<(String, Vec<String>)>,
}

pub fn cases_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../gcn/tests/data/interp_cases.txt")
}

pub fn cases() -> Vec<Case> {
    let text = std::fs::read_to_string(cases_path()).expect("interp_cases.txt");
    let mut out = Vec::new();
    let mut cur = Case::default();
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let mut it = line.split_whitespace();
        let tag = it.next().unwrap();
        let rest: Vec<String> = it.map(String::from).collect();
        match tag {
            "case" => {
                cur = Case {
                    name: rest[0].clone(),
                    ..Case::default()
                }
            }
            "code" => {
                cur.code = rest
                    .iter()
                    .map(|h| u32::from_str_radix(h, 16).unwrap())
                    .collect()
            }
            "init" => cur.init.push((rest[0].clone(), rest[1..].to_vec())),
            "end" => out.push(std::mem::take(&mut cur)),
            "ref" | "asm" | "expect" => {}
            t => panic!("unknown tag {t}"),
        }
    }
    out
}

fn num(s: &str) -> u64 {
    if let Some(h) = s.strip_prefix("0x") {
        u64::from_str_radix(h, 16).unwrap()
    } else {
        s.parse().unwrap()
    }
}

fn value(s: &str, l: usize) -> u32 {
    match s {
        "lane" => l as u32,
        _ if s.starts_with("lane*") => l as u32 * num(&s[5..]) as u32,
        _ if s.starts_with("pc+") => (CODE_VA + num(&s[3..])) as u32,
        _ => num(s) as u32,
    }
}

/// Memory made of regions; an access outside every region faults.
#[derive(Debug, Clone, Default)]
pub struct Regions(pub BTreeMap<u64, Vec<u8>>);

impl Regions {
    fn find(&mut self, va: u64, len: usize) -> Option<(&mut Vec<u8>, usize)> {
        let (&base, buf) = self.0.range_mut(..=va).next_back()?;
        let off = (va - base) as usize;
        (off + len <= buf.len()).then_some((buf, off))
    }
}

impl Memory for Regions {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        let n = out.len();
        let (buf, off) = self.find(va, n).ok_or(MemFault)?;
        out.copy_from_slice(&buf[off..off + n]);
        Ok(())
    }
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), MemFault> {
        let (buf, off) = self.find(va, data.len()).ok_or(MemFault)?;
        buf[off..off + data.len()].copy_from_slice(data);
        Ok(())
    }
}

/// The case's initial wave (as `gcn`'s `tests/interp_cases.rs`).
pub fn setup(c: &Case) -> (Wave, Regions) {
    let mut w = Wave {
        exec: u64::MAX,
        ..Wave::default()
    };
    let mut mem = Regions::default();
    for (k, v) in &c.init {
        match k.as_str() {
            "exec" => w.exec = num(&v[0]),
            "vcc" => w.vcc = num(&v[0]),
            "scc" => w.scc = num(&v[0]) != 0,
            "m0" => w.m0 = num(&v[0]) as u32,
            "mode" => w.mode = num(&v[0]) as u32,
            "lds_size" => w.lds = vec![0; num(&v[0]) as usize],
            "lds" => {
                let at = num(&v[0]) as usize;
                for (i, x) in v[1..].iter().enumerate() {
                    w.lds[at + 4 * i..at + 4 * i + 4]
                        .copy_from_slice(&(num(x) as u32).to_le_bytes());
                }
            }
            "region" => {
                mem.0.insert(num(&v[0]), vec![0; num(&v[1]) as usize]);
            }
            "mem" => {
                let at = num(&v[0]);
                for (i, x) in v[1..].iter().enumerate() {
                    mem.write(at + 4 * i as u64, &(num(x) as u32).to_le_bytes())
                        .expect("init memory inside a region");
                }
            }
            _ => {
                if let Some(n) = k.strip_prefix('s').and_then(|n| n.parse::<usize>().ok()) {
                    w.sgpr[n] = value(&v[0], 0);
                } else if let Some(r) = k.strip_prefix('v') {
                    match r.split_once('[') {
                        Some((n, l)) => {
                            let (n, l): (usize, usize) =
                                (n.parse().unwrap(), l.trim_end_matches(']').parse().unwrap());
                            w.vgpr[n][l] = value(&v[0], l);
                        }
                        None => {
                            let n: usize = r.parse().unwrap();
                            (0..LANES).for_each(|l| w.vgpr[n][l] = value(&v[0], l));
                        }
                    }
                } else {
                    panic!("{}: init {k}", c.name);
                }
            }
        }
    }
    (w, mem)
}

/// Run the interpreter on the case.
pub fn interpret(c: &Case, p: &Program) -> (Wave, Result<Outcome, InterpError>) {
    let (w, mem) = setup(c);
    run_interp(w, mem, p)
}

/// Run the interpreter from wave `w` and memory `mem`.
pub fn run_interp(w: Wave, mem: Regions, p: &Program) -> (Wave, Result<Outcome, InterpError>) {
    run_interp_subs(w, mem, p, &BTreeMap::new())
}

/// Run the interpreter with subroutines by VA.
pub fn run_interp_subs(
    w: Wave,
    mem: Regions,
    p: &Program,
    subs: &BTreeMap<u64, Program>,
) -> (Wave, Result<Outcome, InterpError>) {
    run_interp_limit(w, mem, p, subs, STEP_LIMIT)
}

/// The interpreter's step limit in these tests (instructions per wave).
pub const STEP_LIMIT: u64 = 100_000;

/// Run the interpreter with subroutines and a step limit of `steps` instructions.
pub fn run_interp_limit(
    mut w: Wave,
    mut mem: Regions,
    p: &Program,
    subs: &BTreeMap<u64, Program>,
    steps: u64,
) -> (Wave, Result<Outcome, InterpError>) {
    let mut env = Env {
        code_va: CODE_VA,
        subroutines: subs,
        memory: &mut mem,
        images: None,
        max_instructions: steps,
        memtime: 0,
    };
    let r = interp::run(&mut w, p, &mut env);
    (w, r)
}

pub fn program(c: &Case) -> Option<Program> {
    Program::build(&c.code, Kind::Shader).ok()
}

/// The value of `r` in `w` for lane `l`.
pub fn reg_value(w: &Wave, r: StateReg, l: usize) -> u32 {
    match r {
        StateReg::Sgpr(n) => w.sgpr[n as usize],
        StateReg::Vgpr(n) => w.vgpr[n as usize][l],
        StateReg::Exec(Half::Lo) => w.exec as u32,
        StateReg::Exec(Half::Hi) => (w.exec >> 32) as u32,
        StateReg::Vcc(Half::Lo) => w.vcc as u32,
        StateReg::Vcc(Half::Hi) => (w.vcc >> 32) as u32,
        StateReg::Scc => u32::from(w.scc),
        StateReg::M0 => w.m0,
        StateReg::Mode => w.mode,
    }
}

/// The test ABI's input buffers for wave `w`: per-lane records and the LDS words.
pub fn inputs(w: &Wave) -> (Vec<u32>, Vec<u32>) {
    let mut rec = vec![0u32; REC as usize * LANES];
    for l in 0..LANES {
        let base = l * REC as usize;
        for r in all_regs() {
            rec[base + slot(r) as usize] = reg_value(w, r, l);
        }
        rec[base + LDS_BYTES as usize] = w.lds.len() as u32;
    }
    let mut lds: Vec<u32> = w
        .lds
        .chunks(4)
        .map(|c| {
            let mut b = [0u8; 4];
            b[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(b)
        })
        .collect();
    if lds.is_empty() {
        lds.push(0);
    }
    (rec, lds)
}

/// The NaN policy the tests run in: `OPGPU_NAN=host` selects the named deviation
/// ([`NanMode::Host`]); anything else, or nothing, the GCN rule.
pub fn nan_mode() -> NanMode {
    match std::env::var("OPGPU_NAN").as_deref() {
        Ok("host") => NanMode::Host,
        _ => NanMode::Gcn,
    }
}

/// The translation options of the tests, announced once per test binary.
pub fn options() -> Options {
    static SAID: std::sync::Once = std::sync::Once::new();
    let nan = nan_mode();
    SAID.call_once(|| eprintln!("NaN mode: {nan:?} (OPGPU_NAN=host selects the host's NaNs)"));
    Options { nan }
}

fn is_nan(x: u32) -> bool {
    x & 0x7fff_ffff > 0x7f80_0000
}

/// Whether a dumped word matches the interpreter's: equal, or, with [`NanMode::Host`],
/// both NaN (the deviation changes NaN bits only).
pub fn same(want: u32, got: u32, nan: NanMode) -> bool {
    want == got || nan == NanMode::Host && is_nan(want) && is_nan(got)
}

/// The fault bit the module raises for an interpreter error, if the error is one the
/// module meets at run time.
pub fn fault_bit(e: &InterpError) -> Option<u32> {
    use opgpu_gcn_spirv::abi::Fault;
    match e {
        InterpError::Unsupported { why, .. } => match *why {
            "v_div_scale_f32 scaling case (semantics not in the guide)" => {
                Some(Fault::DivScale.bit())
            }
            "v_div_fmas_f32 with VCC set (scale not in the guide)" => Some(Fault::DivFmas.bit()),
            "parameter outside the LDS allocation" => Some(state_abi::FAULT_INTERP_LDS),
            _ => None,
        },
        InterpError::NoSubroutine { .. } => Some(Fault::NoSubroutine.bit()),
        InterpError::BadReturn { .. } => Some(Fault::BadReturn.bit()),
        _ => None,
    }
}

/// When the interpreter stopped with an error, the module must have faulted in exactly
/// the lanes that meet an error, with the error's class: each lane in EXEC is run alone
/// on the interpreter, and its error gives the one bit its fault word must hold, exactly.
/// Returns the number of faulting lanes.
pub fn check_faults(out: &[u32], p: &Program, w0: &Wave, mem: &Regions) -> Result<usize, String> {
    check_faults_with(out, p, w0, mem, &BTreeMap::new())
}

/// [`check_faults`] with subroutines.
pub fn check_faults_subs(
    out: &[u32],
    p: &Program,
    w0: &Wave,
    subs: &BTreeMap<u64, Program>,
) -> Result<usize, String> {
    check_faults_with(out, p, w0, &Regions::default(), subs)
}

fn check_faults_with(
    out: &[u32],
    p: &Program,
    w0: &Wave,
    mem: &Regions,
    subs: &BTreeMap<u64, Program>,
) -> Result<usize, String> {
    // A call to no subroutine or a bad return stops the whole wave: every invocation
    // reports it.
    if let Err(e @ (InterpError::NoSubroutine { .. } | InterpError::BadReturn { .. })) =
        run_interp_subs(w0.clone(), mem.clone(), p, subs).1
    {
        let want = fault_bit(&e).expect("a runtime fault");
        for l in 0..LANES {
            let got = out[l * OUT_REC as usize + FAULTS as usize];
            if got != want {
                return Err(format!("lane {l}: fault word {got:#x}, interpreter {e:?}"));
            }
        }
        return Ok(LANES);
    }
    let mut n = 0;
    for l in 0..LANES {
        let got = out[l * OUT_REC as usize + FAULTS as usize];
        let want = if w0.exec >> l & 1 == 0 {
            0
        } else {
            let mut w = w0.clone();
            w.exec = 1 << l;
            match run_interp_subs(w, mem.clone(), p, subs).1 {
                Ok(_) => 0,
                Err(e) => fault_bit(&e)
                    .ok_or_else(|| format!("lane {l}: interpreter {e:?} is not a runtime fault"))?,
            }
        };
        if got != want {
            return Err(format!(
                "lane {l}: fault word {got:#x}, interpreter class {want:#x}"
            ));
        }
        n += usize::from(want != 0);
    }
    if n == 0 {
        return Err("the interpreter stopped, but no lane meets an error alone".into());
    }
    Ok(n)
}

/// The value of a register whose dumped words are spread over the lanes: a per-lane mask
/// is the OR of each lane's own bit; a per-lane SCC the OR of the lanes' words.
pub fn gather(out: &[u32], r: StateReg, sp: Spread) -> u32 {
    let word = |l: usize| out[l * OUT_REC as usize + slot(r) as usize];
    match sp {
        Spread::Wave | Spread::Diverged => word(0),
        Spread::Any => (0..LANES).fold(0, |a, l| a | word(l)),
        Spread::Lane => {
            let hi = matches!(r, StateReg::Exec(Half::Hi) | StateReg::Vcc(Half::Hi))
                || matches!(r, StateReg::Sgpr(n) if n % 2 == 1);
            let lanes = if hi { 32..64 } else { 0..32 };
            lanes.fold(0, |a, l| a | word(l) & 1 << (l % 32))
        }
    }
}

/// Compare the recompiled run's output with the interpreter's final wave and outcome;
/// `spread` lists the registers whose words are spread over the lanes
/// (`StateAbi::spread`).
pub fn compare(
    out: &[u32],
    spread: &[(StateReg, Spread)],
    w: &Wave,
    o: &Outcome,
    nan: NanMode,
) -> Result<(), String> {
    for &(r, sp) in spread {
        // A register written under per-lane control flow holds each lane's own path:
        // not a wave value (H-pas), not compared.
        if sp == Spread::Diverged {
            continue;
        }
        let (want, got) = (reg_value(w, r, 0), gather(out, r, sp));
        if want != got {
            return Err(format!("{r:?} ({sp:?}) = {got:#x}, interpreter {want:#x}"));
        }
    }
    for l in 0..LANES {
        let base = l * OUT_REC as usize;
        let rec = &out[base..base + OUT_REC as usize];
        if rec[FAULTS as usize] != 0 {
            return Err(format!("lane {l}: fault mask {:#x}", rec[FAULTS as usize]));
        }
        for r in all_regs() {
            if spread.iter().any(|(s, _)| *s == r) {
                continue;
            }
            let (want, got) = (reg_value(w, r, l), rec[slot(r) as usize]);
            if !same(want, got, nan) {
                return Err(format!("lane {l}: {r:?} = {got:#x}, interpreter {want:#x}"));
            }
        }
        if o.messages.len() > MAX_MESSAGES {
            return Err("more messages than the test ABI records".into());
        }
        // The exports this lane is in EXEC for, in order.
        let mine: Vec<_> = o.exports.iter().filter(|e| e.exec >> l & 1 == 1).collect();
        if mine.len() > MAX_EXPORTS {
            return Err("more exports than the test ABI records".into());
        }
        for k in 0..MAX_EXPORTS {
            let at = EXPORTS as usize + 8 * k;
            let want: [u32; 8] = match mine.get(k) {
                None => [0; 8],
                Some(e) => {
                    let d = e.data[l];
                    [
                        target_code(e.target),
                        u32::from(e.en),
                        u32::from(e.compr) | u32::from(e.done) << 1 | u32::from(e.vm) << 2,
                        1,
                        d[0],
                        d[1],
                        d[2],
                        d[3],
                    ]
                }
            };
            if !rec[at..at + 8]
                .iter()
                .zip(want)
                .all(|(g, w)| same(w, *g, nan))
            {
                return Err(format!(
                    "lane {l}: export {k} = {:x?}, interpreter {want:x?}",
                    &rec[at..at + 8]
                ));
            }
        }
        for k in 0..MAX_MESSAGES {
            let at = MESSAGES as usize + 4 * k;
            let want: [u32; 4] = match o.messages.get(k) {
                None => [0; 4],
                Some(m) => [
                    u32::from(m.simm16) | 0x8000_0000,
                    m.m0,
                    m.exec as u32,
                    (m.exec >> 32) as u32,
                ],
            };
            if rec[at..at + 4] != want {
                return Err(format!("lane {l}: message {k}"));
            }
        }
    }
    Ok(())
}

fn spirv_val_tool() -> String {
    std::env::var("SPIRV_VAL").unwrap_or_else(|_| "spirv-val".into())
}

/// What the GPU tests need: a Vulkan driver for the runner and `spirv-val`. Without
/// either the test fails here, with one message naming what is missing (the GPU tests are
/// part of the gate; they never skip).
pub fn gpu() -> vk::Vk {
    let mut missing = Vec::new();
    let tool = spirv_val_tool();
    match Command::new(&tool).arg("--version").output() {
        Ok(o) if o.status.success() => {}
        Ok(o) => missing.push(format!("{tool} --version failed: {}", o.status)),
        Err(e) => missing.push(format!(
            "{tool} not found ({e}); install SPIRV-Tools or set SPIRV_VAL"
        )),
    }
    let vk = match vk::Vk::new() {
        Ok(v) => Some(v),
        Err(e) => {
            missing.push(format!(
                "no Vulkan driver for the runner ({e}); install a Vulkan loader and driver \
                 (MoltenVK on macOS) or set OPGPU_VULKAN_LIB"
            ));
            None
        }
    };
    match vk {
        Some(v) if missing.is_empty() => v,
        _ => panic!("GPU test prerequisites missing: {}", missing.join("; ")),
    }
}

/// Run `spirv-val --target-env vulkan1.1` on a module.
pub fn spirv_val(name: &str, words: &[u32]) -> Result<(), String> {
    let tool = spirv_val_tool();
    let dir = std::env::temp_dir().join("opgpu-gcn-spirv-tests");
    std::fs::create_dir_all(&dir).unwrap();
    // Unique per call: tests run in parallel and may validate programs of the same name.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = dir.join(format!("{name}.{}.{seq}.spv", std::process::id()));
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(&path, bytes).unwrap();
    let out = Command::new(&tool)
        .args(["--target-env", "vulkan1.1"])
        .arg(&path)
        .output()
        .unwrap_or_else(|e| {
            panic!("{tool} cannot run ({e}); install SPIRV-Tools or set SPIRV_VAL")
        });
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}
