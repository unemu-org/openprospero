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

/// Memory made of 16 KiB pages (page VA -> bytes); an access outside every page faults.
#[derive(Debug, Clone, Default)]
pub struct Regions(pub BTreeMap<u64, Vec<u8>>);

/// The page size of the page table the recompiler reads guest memory through (port 8d):
/// the test memory maps whole pages, so that an access faults here exactly when the
/// table has no entry for it.
pub const PAGE: u64 = 16 * 1024;

impl Regions {
    /// Map the pages covering `[va, va + size)` (zero-filled; pages already mapped keep
    /// their bytes).
    pub fn map(&mut self, va: u64, size: u64) {
        let mut p = va & !(PAGE - 1);
        while p < va.saturating_add(size.max(1)) {
            self.0.entry(p).or_insert_with(|| vec![0; PAGE as usize]);
            p += PAGE;
        }
    }

    fn byte(&mut self, va: u64) -> Option<&mut u8> {
        let page = self.0.get_mut(&(va & !(PAGE - 1)))?;
        page.get_mut((va & (PAGE - 1)) as usize)
    }
}

impl Memory for Regions {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        for (k, o) in out.iter_mut().enumerate() {
            *o = *self.byte(va.wrapping_add(k as u64)).ok_or(MemFault)?;
        }
        Ok(())
    }
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), MemFault> {
        // All bytes or none: check first.
        for k in 0..data.len() {
            self.byte(va.wrapping_add(k as u64)).ok_or(MemFault)?;
        }
        for (k, d) in data.iter().enumerate() {
            if let Some(b) = self.byte(va.wrapping_add(k as u64)) {
                *b = *d;
            }
        }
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
                mem.map(num(&v[0]), num(&v[1]));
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
    Options {
        nan,
        ..Options::default()
    }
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
        InterpError::Memory { .. } => Some(Fault::Memory.bit()),
        _ => None,
    }
    .or(match e {
        InterpError::Unsupported { why, .. } => match *why {
            "resource TYPE is not a buffer" => Some(Fault::Resource.bit()),
            "packed or invalid data format"
            | "number format not readable"
            | "number format not writable" => Some(Fault::Format.bit()),
            _ => None,
        },
        _ => None,
    })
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

pub fn check_faults_with(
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
    // Otherwise (port 8d review round 3, C2; round 4, M2): a lane in EXEC runs its own
    // path, which the interpreter gives for the lane alone (EXEC = its bit). It reports the
    // error its lane meets alone, or stops with Fault::Wave once another invocation has
    // faulted (the interpreter stops the whole wave; the state after the fault is not
    // specified, review S2). A lane outside EXEC runs only the wave's scalar path, past the
    // point where the interpreter stopped the wave, and the interpreter has no run for that
    // path (EXEC = 0 changes the wave's EXEC tests: MEASURED, research note 8d, round 3): it
    // reports nothing, Fault::Wave, or a fault the scalar path can raise in this program:
    // Memory only if the program has a scalar memory load, NoSubroutine or BadReturn only
    // if it has a call. At least one lane in EXEC reports its own error (the dispatch's
    // result is a fault), unless the whole wave's error is itself at a scalar load or a
    // call: then a lane outside EXEC reporting it counts too.
    use opgpu_gcn_spirv::abi::Fault;
    let wave = Fault::Wave.bit();
    let progs = || std::iter::once(p).chain(subs.values());
    let smrd = |i: &opgpu_gcn::decode::Instruction| {
        i.format == opgpu_gcn::Format::Smrd
            && i.name() != "s_memtime"
            && !i.name().starts_with("s_dcache")
    };
    let has_smrd = progs().any(|q| q.insts.iter().any(|(_, i)| smrd(i)));
    let has_call = progs().any(|q| {
        q.insts
            .iter()
            .any(|(_, i)| matches!(i.name(), "s_swappc_b64" | "s_setpc_b64"))
    });
    let mut outside_ok = vec![0, wave];
    if has_smrd {
        outside_ok.push(Fault::Memory.bit());
    }
    if has_call {
        outside_ok.extend([Fault::NoSubroutine.bit(), Fault::BadReturn.bit()]);
    }
    // The whole wave's error at a scalar load (an SMRD at its offset in the program or a
    // subroutine; offsets of different programs may coincide, which only widens this).
    let whole = run_interp_subs(w0.clone(), mem.clone(), p, subs).1;
    let whole_scalar = match &whole {
        Err(InterpError::Memory { offset, .. }) => {
            progs().any(|q| q.insts.iter().any(|(o, i)| *o == *offset && smrd(i)))
        }
        _ => false,
    };
    // A lane whose path does not end alone (the step limit) can only stop with the mark.
    let class = |exec: u64| -> Result<u32, String> {
        let mut w = w0.clone();
        w.exec = exec;
        match run_interp_subs(w, mem.clone(), p, subs).1 {
            Ok(_) => Ok(0),
            Err(InterpError::StepLimit) => Ok(wave),
            Err(e) => {
                fault_bit(&e).ok_or_else(|| format!("interpreter {e:?} is not a runtime fault"))
            }
        }
    };
    let mut n = 0;
    for l in 0..LANES {
        let got = out[l * OUT_REC as usize + FAULTS as usize];
        if w0.exec >> l & 1 == 0 {
            if !outside_ok.contains(&got) {
                return Err(format!(
                    "lane {l} (outside EXEC): fault word {got:#x}, not a fault of the wave's \
                     scalar path in this program"
                ));
            }
            n += usize::from(whole_scalar && got == Fault::Memory.bit());
            continue;
        }
        let want = class(1 << l).map_err(|e| format!("lane {l}: {e}"))?;
        if got != want && got != wave {
            return Err(format!(
                "lane {l}: fault word {got:#x}, interpreter class {want:#x} (alone) or {wave:#x} \
                 (stopped by the wave's mark)"
            ));
        }
        n += usize::from(want != 0 && want != wave && got == want);
    }
    if n == 0 {
        return Err("the interpreter stopped, but no lane in EXEC reports its own error".into());
    }
    Ok(n)
}

/// Port 8d review round 3, C2: when the interpreter's whole-wave run of `p` ends in an
/// error, whether the run with EXEC = 0 and the run of every lane in EXEC alone end within
/// the step limit. An invocation of the module runs its lane's path until it faults, ends
/// or sees the wave's mark; a path that does not end in the interpreter could run on the
/// GPU until the mark is visible, so such programs are not run there.
pub fn lanes_end(p: &Program, w0: &Wave, mem: &Regions, subs: &BTreeMap<u64, Program>) -> bool {
    if run_interp_subs(w0.clone(), mem.clone(), p, subs).1.is_ok() {
        return true;
    }
    let lanes = (0..LANES)
        .filter(|l| w0.exec >> l & 1 == 1)
        .map(|l| 1u64 << l);
    for exec in std::iter::once(0).chain(lanes) {
        let mut w = w0.clone();
        w.exec = exec;
        if let Err(InterpError::StepLimit) = run_interp_subs(w, mem.clone(), p, subs).1 {
            return false;
        }
    }
    true
}

/// Guest memory for the module (port 8d): the pages of `mem` behind the page table of
/// `opgpu_gcn_spirv::mem`, in the `MEM` buffer of the test ABI (header, level 1, level-2
/// tables, pages, owner map; `state_abi.rs`).
pub struct MemImage {
    /// The buffer's words (absolute addresses patched by [`MemImage::fix`]).
    pub words: Vec<u32>,
    pages: Vec<u64>,
    l2: Vec<(u64, usize)>,
    l1: usize,
    heap: usize,
    /// Words the pages are moved up by in [`MemImage::fix`], so that each page's device
    /// address is 16 KiB aligned (the contract of `map_walk`, review round 3, C3).
    shift: std::cell::Cell<usize>,
    owner: usize,
    /// Pages the GPU may only read (the table gives them no write permission).
    pub readonly: Vec<u64>,
    /// Bits set in the low 3 bits of every level-1 entry (review A5: the contract says
    /// they are zero; the walk masks them).
    pub l1_flags: u64,
}

const PAGE_WORDS: usize = (PAGE / 4) as usize;

impl MemImage {
    pub fn new(mem: &Regions) -> MemImage {
        use opgpu_gcn_spirv::mem::{L1_ENTRIES, L2_ENTRIES};
        let pages: Vec<u64> = mem.0.keys().copied().collect();
        let mut l2: Vec<(u64, usize)> = Vec::new();
        let l1 = 8;
        let mut at = l1 + 2 * L1_ENTRIES as usize;
        for &p in &pages {
            let i1 = p >> 26 & (L1_ENTRIES - 1);
            if !l2.iter().any(|(k, _)| *k == i1) {
                l2.push((i1, at));
                at += 2 * L2_ENTRIES as usize;
            }
        }
        let heap = at;
        // One page of slack: the pages move up to 16 KiB alignment when the buffer's device
        // address is known.
        let owner = heap + (pages.len() + 1) * PAGE_WORDS;
        // The owner map: three words per byte (state_abi.rs, `mem_witness`).
        let mut words = vec![0u32; owner + pages.len() * PAGE_WORDS * 4 * 3];
        for (k, p) in pages.iter().enumerate() {
            let bytes = &mem.0[p];
            for (w, c) in words[heap + k * PAGE_WORDS..heap + (k + 1) * PAGE_WORDS]
                .iter_mut()
                .zip(bytes.chunks(4))
            {
                *w = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            }
        }
        MemImage {
            words,
            pages,
            l2,
            l1,
            heap,
            shift: std::cell::Cell::new(0),
            owner,
            readonly: Vec::new(),
            l1_flags: 0,
        }
    }

    /// Patch the absolute addresses for the buffer at device address `base`.
    pub fn fix(&self) -> impl Fn(u64, &mut [u32]) + '_ {
        move |base, w| {
            use opgpu_gcn_spirv::mem::{L2_ENTRIES, PAGE_READ, PAGE_WRITE};
            let put = |w: &mut [u32], at: usize, v: u64| {
                w[at] = v as u32;
                w[at + 1] = (v >> 32) as u32;
            };
            let at = base + 4 * self.heap as u64;
            let shift = ((PAGE - at % PAGE) % PAGE / 4) as usize;
            let n = self.pages.len() * PAGE_WORDS;
            w.copy_within(self.heap..self.heap + n, self.heap + shift);
            w[self.heap..self.heap + shift].fill(0);
            self.shift.set(shift);
            let heap = self.heap + shift;
            put(w, 0, base + 4 * self.l1 as u64);
            put(w, 2, base + 4 * heap as u64);
            w[4] = self.owner as u32;
            for &(i1, at) in &self.l2 {
                put(
                    w,
                    self.l1 + 2 * i1 as usize,
                    (base + 4 * at as u64) | self.l1_flags,
                );
            }
            for (k, &p) in self.pages.iter().enumerate() {
                let i1 = p >> 26 & ((1 << 14) - 1);
                let at = self.l2.iter().find(|(x, _)| *x == i1).expect("level 2").1;
                let i2 = (p >> 14 & (L2_ENTRIES - 1)) as usize;
                let page = base + 4 * (heap + k * PAGE_WORDS) as u64;
                debug_assert_eq!(page % PAGE, 0);
                let perm = if self.readonly.contains(&p) {
                    PAGE_READ
                } else {
                    PAGE_READ | PAGE_WRITE
                };
                put(w, at + 2 * i2, page | perm);
            }
        }
    }

    /// The pages after the run, as [`Regions`].
    pub fn regions(&self) -> Regions {
        let mut r = Regions::default();
        let heap = self.heap + self.shift.get();
        for (k, &p) in self.pages.iter().enumerate() {
            let bytes: Vec<u8> = self.words[heap + k * PAGE_WORDS..heap + (k + 1) * PAGE_WORDS]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect();
            r.0.insert(p, bytes);
        }
        r
    }
}

/// What a run with guest memory gives: the output records (the boundary bit cleared), the
/// memory after it, and whether two lanes wrote one byte (model boundary R-M5: the run is
/// then not compared).
pub struct MemRun {
    pub out: Vec<u32>,
    pub mem: Regions,
    pub boundary: bool,
}

/// Run `words` for wave `w` with guest memory `mem`.
pub fn run_mem(vk: &vk::Vk, words: &[u32], w: &Wave, mem: &Regions) -> Result<MemRun, String> {
    run_mem_ro(vk, words, w, mem, &[])
}

/// [`run_mem`] with the pages `readonly` mapped without write permission.
pub fn run_mem_ro(
    vk: &vk::Vk,
    words: &[u32],
    w: &Wave,
    mem: &Regions,
    readonly: &[u64],
) -> Result<MemRun, String> {
    run_mem_with(vk, words, w, mem, readonly, 0)
}

/// [`run_mem_ro`] with `l1_flags` in the level-1 entries.
pub fn run_mem_with(
    vk: &vk::Vk,
    words: &[u32],
    w: &Wave,
    mem: &Regions,
    readonly: &[u64],
    l1_flags: u64,
) -> Result<MemRun, String> {
    let (inp, lds) = inputs(w);
    let mut img = MemImage::new(mem);
    img.readonly = readonly.to_vec();
    img.l1_flags = l1_flags;
    let mut buf = std::mem::take(&mut img.words);
    let fix = img.fix();
    let mut out = vk.run_mem(
        words,
        &[&inp, &lds],
        OUT_REC as usize * LANES,
        Some((&mut buf, &fix)),
    )?;
    drop(fix);
    img.words = buf;
    let mut boundary = false;
    for l in 0..LANES {
        let f = &mut out[l * OUT_REC as usize + FAULTS as usize];
        boundary |= *f & state_abi::FAULT_BOUNDARY != 0;
        *f &= !state_abi::FAULT_BOUNDARY;
    }
    Ok(MemRun {
        out,
        mem: img.regions(),
        boundary,
    })
}

/// The interpreter's run that keeps the memory (port 8d).
pub fn run_interp_mem(
    mut w: Wave,
    mem: &mut Regions,
    p: &Program,
    subs: &BTreeMap<u64, Program>,
    steps: u64,
) -> (Wave, Result<Outcome, InterpError>) {
    let mut env = Env {
        code_va: CODE_VA,
        subroutines: subs,
        memory: mem,
        images: None,
        max_instructions: steps,
        memtime: 0,
    };
    let r = interp::run(&mut w, p, &mut env);
    (w, r)
}

/// The module's memory against the interpreter's, byte by byte.
pub fn compare_memory(got: &Regions, want: &Regions) -> Result<(), String> {
    for (p, w) in &want.0 {
        let g = got.0.get(p).ok_or_else(|| format!("page {p:#x} missing"))?;
        if let Some(k) = (0..w.len()).find(|&k| w[k] != g[k]) {
            return Err(format!(
                "memory at {:#x} = {:#04x}, interpreter {:#04x}",
                p + k as u64,
                g[k],
                w[k]
            ));
        }
    }
    Ok(())
}

/// Map the program `code` at [`CODE_VA`] (a constant pool read through `s_getpc_b64`).
pub fn map_code(mem: &mut Regions, code: &[u32]) {
    mem.map(CODE_VA, 4 * code.len() as u64);
    for (k, w) in code.iter().enumerate() {
        mem.write(CODE_VA + 4 * k as u64, &w.to_le_bytes())
            .expect("code mapped");
    }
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
