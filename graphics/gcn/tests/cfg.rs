// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Control flow against the corpus in tests/data/cfg_corpus.txt (assembled by LLVM 21 for
//! gfx701; oracle/cfg_corpus.py):
//!
//! * hand-written programs (tests/data/cfg/*.s), one per branch form and nesting shape, each
//!   with its expected region tree or error written in the source;
//! * pixel shaders compiled by LLVM's AMDGPU backend from hand-written IR (*.ll) and from 150
//!   random structured programs: every one must build, structure, keep its source's loop
//!   count, and run the same blocks along the tree as along the CFG.

mod cfg_support;

use std::collections::BTreeMap;
use std::path::Path;

use cfg_support::{check_program, check_structure, check_traces};
use opgpu_gcn::cfg::{check_call, exec, structurize, CallMismatch, CfgError, Kind, Program};

struct Entry {
    loops: Option<usize>,
    words: Vec<u32>,
}

fn corpus() -> BTreeMap<String, Entry> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cfg_corpus.txt");
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let mut f = l.split('\t');
            let name = f.next().unwrap().to_string();
            let loops = f.next().unwrap().parse().ok();
            let words = f
                .next()
                .unwrap()
                .split(' ')
                .map(|h| u32::from_str_radix(h, 16).unwrap())
                .collect();
            (name, Entry { loops, words })
        })
        .collect()
}

/// `; key: value` lines of a source file.
fn directives(name: &str, ext: &str) -> BTreeMap<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/cfg/{name}.{ext}"));
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("; "))
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.starts_with("expect") || *k == "kind")
        .map(|(k, v)| (k.to_string(), v.trim().to_string()))
        .collect()
}

fn kind(d: &BTreeMap<String, String>) -> Kind {
    match d.get("kind").map(String::as_str) {
        Some("subroutine") => Kind::Subroutine,
        None => Kind::Shader,
        Some(k) => panic!("kind {k}"),
    }
}

fn build(c: &BTreeMap<String, Entry>, name: &str) -> Program {
    let d = directives(name, "s");
    Program::build(&c[name].words, kind(&d)).unwrap()
}

fn at(p: &Program, bs: &[usize]) -> String {
    bs.iter()
        .map(|&b| format!("@{}", p.blocks[b].start))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn hand_written_programs_match_their_expectations() {
    let c = corpus();
    let mut n = 0;
    for name in c
        .keys()
        .filter(|k| !k.starts_with("llc_") && !k.starts_with("random_"))
    {
        let d = directives(name, "s");
        let r = Program::build(&c[name].words, kind(&d)).and_then(|p| {
            check_program(&p);
            let s = structurize(&p)?;
            Ok((p, s))
        });
        match (d.get("expect"), d.get("expect-error"), r) {
            (Some(e), None, Ok((p, s))) => {
                check_structure(&p, &s);
                check_traces(&p, &s, 64);
                assert_eq!(&s.root.describe(&p), e, "{name}");
                let dup = d.get("expect-duplicated").map_or("", String::as_str);
                assert_eq!(at(&p, &s.duplicated), dup, "{name} duplicated");
                if let Some(m) = d.get("expect-scc-mask") {
                    assert_eq!(&at(&p, &exec::scc_mask_tests(&p)), m, "{name} scc mask");
                }
                if let Some(x) = d.get("expect-extent") {
                    let got = format!("{} {}", p.extent(), p.unreachable_dwords());
                    assert_eq!(&got, x, "{name} extent");
                }
            }
            (None, Some(e), Err(err)) => assert_eq!(err.reason(), e, "{name}: {err:?}"),
            (e, ee, r) => panic!("{name}: expected {e:?} / error {ee:?}, got {r:?}"),
        }
        n += 1;
    }
    assert_eq!(n, 50);
}

#[test]
fn errors_name_the_place() {
    let c = corpus();
    let err = |name: &str| {
        let d = directives(name, "s");
        Program::build(&c[name].words, kind(&d)).and_then(|p| structurize(&p).map(|_| ()))
    };
    use opgpu_gcn::cfg::Unsupported;
    assert_eq!(
        err("out_of_range"),
        Err(CfgError::TargetOutOfRange {
            branch: 1,
            target: 102
        })
    );
    assert_eq!(
        err("negative_target"),
        Err(CfgError::TargetOutOfRange {
            branch: 1,
            target: -3
        })
    );
    assert_eq!(err("overlap"), Err(CfgError::Overlap { offset: 2 }));
    assert_eq!(err("runs_off_end"), Err(CfgError::RunsOffEnd { offset: 2 }));
    assert_eq!(
        err("setpc_in_shader"),
        Err(CfgError::Unsupported {
            offset: 1,
            what: Unsupported::IndirectJump
        })
    );
    assert_eq!(
        err("irreducible"),
        Err(CfgError::Irreducible { from: 2, to: 5 })
    );
    assert_eq!(
        err("loop_exits_differ"),
        Err(CfgError::LoopExits {
            header: 1,
            first: 5,
            second: 7
        })
    );
    assert_eq!(
        err("exitless"),
        Err(CfgError::LoopWithoutExit { header: 1 })
    );
    assert!(matches!(
        err("decode_error"),
        Err(CfgError::Decode { offset: 1, .. })
    ));
}

#[test]
fn a_fetch_shader_fits_the_vertex_shader_call() {
    let c = corpus();
    let vs = build(&c, "call");
    let call: Vec<usize> = vs.calls().collect();
    assert_eq!(call, vec![0]);
    assert_eq!(check_call(&vs, 0, &build(&c, "fetch")), Ok(()));
    assert_eq!(
        check_call(&vs, 0, &build(&c, "fetch_other_pair")),
        Err(CfgError::Call {
            offset: 1,
            why: CallMismatch::ReturnPair {
                expected: 0,
                found: 4
            }
        })
    );
    assert_eq!(
        check_call(&vs, 0, &build(&c, "fetch_clobber")),
        Err(CfgError::Call {
            offset: 0,
            why: CallMismatch::Clobbered
        })
    );
    // A shader is not a callee, and a block without a call is not a call site.
    assert!(matches!(
        check_call(&vs, 0, &vs),
        Err(CfgError::Call {
            why: CallMismatch::NotASubroutine,
            ..
        })
    ));
    assert!(matches!(
        check_call(&vs, 1, &build(&c, "fetch")),
        Err(CfgError::Call {
            why: CallMismatch::NotACall,
            ..
        })
    ));
}

#[test]
fn llvm_compiled_shaders_structure() {
    let c = corpus();
    let mut n = 0;
    let mut dup = 0;
    let mut loops = 0;
    let mut source_loops = 0;
    let (mut insts, mut dup_insts, mut max_ratio) = (0, 0, 0f64);
    for (name, e) in c
        .iter()
        .filter(|(k, _)| k.starts_with("llc_") || k.starts_with("random_"))
    {
        let p =
            Program::build(&e.words, Kind::Shader).unwrap_or_else(|err| panic!("{name}: {err:?}"));
        check_program(&p);
        let s = structurize(&p).unwrap_or_else(|err| panic!("{name}: {err:?}"));
        check_structure(&p, &s);
        check_traces(&p, &s, 32);
        // LLVM deletes loops it proves dead (a kill of every lane before them), never adds.
        assert!(s.loops.len() <= e.loops.unwrap(), "{name}: loops");
        source_loops += e.loops.unwrap();
        n += 1;
        dup += usize::from(!s.duplicated.is_empty());
        insts += p.insts.len();
        dup_insts += s
            .duplicated
            .iter()
            .map(|&b| p.blocks[b].insts.len())
            .sum::<usize>();
        max_ratio = max_ratio.max(
            s.duplicated
                .iter()
                .map(|&b| p.blocks[b].insts.len())
                .sum::<usize>() as f64
                / p.insts.len() as f64,
        );
        loops += s.loops.len();
    }
    println!(
        "{n} LLVM-compiled shaders structured; {loops} loops ({source_loops} in the sources); \
         {dup} with duplicated tails ({dup_insts} of {insts} instructions emitted again, \
         at most {max_ratio:.2}x of one program)"
    );
    assert_eq!(n, 159);
}

fn reg_name(c: u32) -> String {
    match c {
        0..=103 => format!("s{c}"),
        104 => "flat_scratch_lo".into(),
        105 => "flat_scratch_hi".into(),
        106 => "vcc_lo".into(),
        107 => "vcc_hi".into(),
        108..=111 => ["tba_lo", "tba_hi", "tma_lo", "tma_hi"][(c - 108) as usize].into(),
        112..=123 => format!("ttmp{}", c - 112),
        124 => "m0".into(),
        126 => "exec_lo".into(),
        127 => "exec_hi".into(),
        _ => format!("?{c}"),
    }
}

#[test]
fn scalar_writes_follow_the_guide() {
    let c = corpus();
    let p = build(&c, "writes");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cfg/writes.s");
    let src = std::fs::read_to_string(path).unwrap();
    let expected: Vec<&str> = src
        .lines()
        .filter_map(|l| l.split_once("; writes: ").map(|(_, w)| w.trim()))
        .collect();
    assert_eq!(expected.len(), p.insts.len());
    for ((o, i), want) in p.insts.iter().zip(expected) {
        let w = exec::scalar_writes(i);
        let all_sgprs = (1u128 << 104) - 1;
        let mut names = Vec::new();
        if w.regs & all_sgprs == all_sgprs {
            names.push("s0-s103".to_string());
        }
        for r in 0..128 {
            if w.regs >> r & 1 == 1 && !(r < 104 && w.regs & all_sgprs == all_sgprs) {
                names.push(reg_name(r));
            }
        }
        if w.scc {
            names.push("scc".into());
        }
        let got = if names.is_empty() {
            "-".to_string()
        } else {
            names.join(" ")
        };
        assert_eq!(got, want, "@{o} {}", opgpu_gcn::disasm(i));
    }
}

/// Both signalling and quiet CMPX forms write EXEC, with either scalar destination
/// encoding. Scalar-write summaries must cover every member of these families.
#[test]
fn every_cmpx_form_writes_exec_and_its_destination() {
    for format in [
        opgpu_gcn::decode::Format::Vopc,
        opgpu_gcn::decode::Format::Vop3,
    ] {
        for &(op, name) in format.table() {
            if !name.starts_with("v_cmpx_") && !name.starts_with("v_cmpsx_") {
                continue;
            }
            let (words, dest) = if format == opgpu_gcn::decode::Format::Vopc {
                (vec![0x7c00_0300 | (u32::from(op) << 17)], 106)
            } else {
                (vec![0xd000_0004 | (u32::from(op) << 17), 0x0002_0300], 4)
            };
            let i = opgpu_gcn::decode::decode(&words).unwrap();
            assert_eq!(i.name(), name);
            assert_eq!(
                exec::scalar_writes(&i).regs,
                (3u128 << 126) | (3u128 << dest),
                "{name}"
            );
        }
    }
}
