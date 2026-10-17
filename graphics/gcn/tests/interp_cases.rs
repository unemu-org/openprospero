// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Known-answer cases (tests/data/interp_cases.txt, written by oracle/interp_cases.py from the
//! ISA guide; the format is the generator's docstring). The same file is meant to be replayed
//! on a PS4: program bytes, initial state, expected state.

mod interp_support;

use std::collections::BTreeMap;
use std::path::Path;

use interp_support::Regions;
use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{self, Env, InterpError, Wave, LANES};

const CODE_VA: u64 = 0x1000_0000;

#[derive(Debug, Default)]
struct Case {
    name: String,
    open: Option<String>,
    code: Vec<u32>,
    init: Vec<(String, Vec<String>)>,
    expect: Vec<(String, Vec<String>)>,
}

fn cases() -> Vec<Case> {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/interp_cases.txt"),
    )
    .unwrap();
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
            "ref" => {
                if let Some(k) = rest.iter().position(|x| x == "open") {
                    cur.open = Some(rest[k + 1].clone());
                }
            }
            "asm" => {}
            "code" => {
                cur.code = rest
                    .iter()
                    .map(|h| u32::from_str_radix(h, 16).unwrap())
                    .collect()
            }
            "init" => cur.init.push((rest[0].clone(), rest[1..].to_vec())),
            "expect" => cur.expect.push((rest[0].clone(), rest[1..].to_vec())),
            "end" => out.push(std::mem::take(&mut cur)),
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

/// A value for lane `l`, or None for "any NaN".
fn value(s: &str, l: usize) -> Option<u32> {
    Some(match s {
        "nan" => return None,
        "lane" => l as u32,
        _ if s.starts_with("lane*") => l as u32 * num(&s[5..]) as u32,
        _ if s.starts_with("pc+") => (CODE_VA + num(&s[3..])) as u32,
        _ => num(s) as u32,
    })
}

/// `vN` or `vN[l]`.
fn vreg(k: &str) -> Option<(usize, Option<usize>)> {
    let r = k.strip_prefix('v')?;
    Some(match r.split_once('[') {
        Some((n, l)) => (n.parse().ok()?, Some(l.trim_end_matches(']').parse().ok()?)),
        None => (r.parse().ok()?, None),
    })
}

fn sreg(k: &str) -> Option<usize> {
    k.strip_prefix('s')?.parse().ok()
}

fn setup(c: &Case) -> (Wave, Regions) {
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
                mem.regions.insert(num(&v[0]), vec![0; num(&v[1]) as usize]);
            }
            "mem" => {
                let at = num(&v[0]);
                for (i, x) in v[1..].iter().enumerate() {
                    use opgpu_gcn::interp::Memory;
                    mem.write(at + 4 * i as u64, &(num(x) as u32).to_le_bytes())
                        .expect("init memory inside a region");
                }
            }
            _ => {
                if let Some(n) = sreg(k) {
                    w.sgpr[n] = value(&v[0], 0).unwrap();
                } else if let Some((n, lane)) = vreg(k) {
                    match lane {
                        Some(l) => w.vgpr[n][l] = value(&v[0], l).unwrap(),
                        None => (0..LANES).for_each(|l| w.vgpr[n][l] = value(&v[0], l).unwrap()),
                    }
                } else {
                    panic!("{}: init {k}", c.name);
                }
            }
        }
    }
    (w, mem)
}

fn check(c: &Case) -> Result<(), String> {
    let (mut w, mut mem) = setup(c);
    let init = w.clone();
    let p = Program::build(&c.code, Kind::Shader).map_err(|e| format!("program: {e:?}"))?;
    let subs = BTreeMap::new();
    let mut env = Env {
        code_va: CODE_VA,
        subroutines: &subs,
        memory: &mut mem,
        images: None,
        max_instructions: 100_000,
        memtime: 0,
    };
    let r = interp::run(&mut w, &p, &mut env);
    if let Some((_, e)) = c.expect.iter().find(|(k, _)| k == "error") {
        let kind = match &r {
            Err(InterpError::Unimplemented { .. }) => "unimplemented",
            Err(InterpError::Unsupported { .. }) => "unsupported",
            Err(InterpError::Mode { .. }) => "mode",
            Err(InterpError::Memory { .. }) => "memory",
            Err(InterpError::Image { .. }) => "image",
            Err(e) => return Err(format!("unexpected error {e:?}")),
            Ok(_) => "none",
        };
        return if kind == e[0] {
            Ok(())
        } else {
            Err(format!("expected error {}, got {r:?}", e[0]))
        };
    }
    r.map_err(|e| format!("run: {e:?}"))?;
    let eq = |want: Option<u32>, got: u32| match want {
        None => got & 0x7fff_ffff > 0x7f80_0000,
        Some(x) => x == got,
    };
    for (k, v) in &c.expect {
        match k.as_str() {
            "exec" => {
                if w.exec != num(&v[0]) {
                    return Err(format!("exec {:#x}", w.exec));
                }
            }
            "vcc" => {
                if w.vcc != num(&v[0]) {
                    return Err(format!("vcc {:#x}", w.vcc));
                }
            }
            "scc" => {
                if w.scc != (num(&v[0]) != 0) {
                    return Err(format!("scc {}", w.scc));
                }
            }
            "m0" => {
                if u64::from(w.m0) != num(&v[0]) {
                    return Err(format!("m0 {:#x}", w.m0));
                }
            }
            "mode" => {
                if u64::from(w.mode) != num(&v[0]) {
                    return Err(format!("mode {:#x}", w.mode));
                }
            }
            "lds" => {
                let at = num(&v[0]) as usize;
                for (i, x) in v[1..].iter().enumerate() {
                    let b = &w.lds[at + 4 * i..at + 4 * i + 4];
                    let got = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                    if u64::from(got) != num(x) {
                        return Err(format!("lds[{:#x}] = {got:#x}", at + 4 * i));
                    }
                }
            }
            "mem" => {
                let at = num(&v[0]);
                for (i, x) in v[1..].iter().enumerate() {
                    let mut b = [0u8; 4];
                    use opgpu_gcn::interp::Memory;
                    mem.read(at + 4 * i as u64, &mut b).unwrap();
                    let got = u32::from_le_bytes(b);
                    if u64::from(got) != num(x) {
                        return Err(format!("mem[{:#x}] = {got:#x}", at + 4 * i as u64));
                    }
                }
            }
            _ => {
                if let Some(n) = sreg(k) {
                    if !eq(value(&v[0], 0), w.sgpr[n]) {
                        return Err(format!("s{n} = {:#x}", w.sgpr[n]));
                    }
                } else if let Some((n, lane)) = vreg(k) {
                    let lanes: Vec<usize> = match lane {
                        Some(l) => vec![l],
                        None => (0..LANES).filter(|l| init.exec >> l & 1 == 1).collect(),
                    };
                    for l in lanes {
                        if !eq(value(&v[0], l), w.vgpr[n][l]) {
                            return Err(format!("v{n}[{l}] = {:#x}", w.vgpr[n][l]));
                        }
                    }
                    // lanes outside the initial EXEC keep their value
                    for l in (0..LANES).filter(|l| init.exec >> l & 1 == 0) {
                        if lane.is_none() && w.vgpr[n][l] != init.vgpr[n][l] {
                            return Err(format!(
                                "v{n}[{l}] outside EXEC changed to {:#x}",
                                w.vgpr[n][l]
                            ));
                        }
                    }
                } else {
                    return Err(format!("expect {k}"));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn known_answers_hold() {
    let cs = cases();
    let mut fails = Vec::new();
    for c in &cs {
        if let Err(e) = check(c) {
            fails.push(format!("{}: {e}", c.name));
        }
    }
    let open = cs.iter().filter(|c| c.open.is_some()).count();
    println!("{} cases, {} tied to open questions", cs.len(), open);
    assert!(
        fails.is_empty(),
        "{} failing:\n{}",
        fails.len(),
        fails.join("\n")
    );
}
