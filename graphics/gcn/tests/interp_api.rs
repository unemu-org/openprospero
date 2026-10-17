// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The parts of the interpreter the known-answer file does not cover: calls into a
//! subroutine, exports, messages, the texture-unit trait and the step limit. Programs are
//! assembled by llvm-mc (gfx701); the encodings are written out here.

mod interp_support;

use std::collections::BTreeMap;

use interp_support::Zeros;
use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::decode::ExportTarget;
use opgpu_gcn::interp::{self, Env, ImageRequest, Images, InterpError, Wave};

fn env<'a>(
    subs: &'a BTreeMap<u64, Program>,
    mem: &'a mut Zeros,
    images: Option<&'a mut dyn Images>,
) -> Env<'a> {
    Env {
        code_va: 0x1000_0000,
        subroutines: subs,
        memory: mem,
        images,
        max_instructions: 1000,
        memtime: 0,
    }
}

/// `s_mov_b32 s0, 0x2000; s_mov_b32 s1, 0; s_swappc_b64 s[2:3], s[0:1];
/// v_mov_b32_e32 v1, v4; s_endpgm`
const CALLER: &[u32] = &[
    0xbe8003ff, 0x2000, 0xbe810380, 0xbe822100, 0x7e020304, 0xbf810000,
];
/// `v_mov_b32_e32 v4, 7; s_setpc_b64 s[2:3]`
const CALLEE: &[u32] = &[0x7e080287, 0xbe802002];
/// `v_mov_b32_e32 v4, 7; s_setpc_b64 s[0:1]` (returns through the pair holding its own
/// address)
const CALLEE_BAD: &[u32] = &[0x7e080287, 0xbe802000];

#[test]
fn a_call_runs_the_subroutine_and_returns() {
    let main = Program::build(CALLER, Kind::Shader).unwrap();
    let mut subs = BTreeMap::new();
    subs.insert(0x2000, Program::build(CALLEE, Kind::Subroutine).unwrap());
    let mut w = Wave {
        exec: 1,
        ..Wave::default()
    };
    let mut mem = Zeros;
    interp::run(&mut w, &main, &mut env(&subs, &mut mem, None)).unwrap();
    assert_eq!(w.vgpr[1][0], 7);
    // "D.u = PC + 4": the address of the instruction after the call.
    assert_eq!(
        u64::from(w.sgpr[2]) | u64::from(w.sgpr[3]) << 32,
        0x1000_0000 + 4 * 4
    );
}

#[test]
fn a_call_needs_a_registered_subroutine_and_a_matching_return() {
    let main = Program::build(CALLER, Kind::Shader).unwrap();
    let mut mem = Zeros;
    let none = BTreeMap::new();
    let mut w = Wave {
        exec: 1,
        ..Wave::default()
    };
    assert_eq!(
        interp::run(&mut w, &main, &mut env(&none, &mut mem, None)),
        Err(InterpError::NoSubroutine {
            offset: 3,
            va: 0x2000
        })
    );
    let mut subs = BTreeMap::new();
    subs.insert(
        0x2000,
        Program::build(CALLEE_BAD, Kind::Subroutine).unwrap(),
    );
    let mut w = Wave {
        exec: 1,
        ..Wave::default()
    };
    assert_eq!(
        interp::run(&mut w, &main, &mut env(&subs, &mut mem, None)),
        Err(InterpError::BadReturn {
            offset: 1,
            va: 0x2000,
            expected: 0x1000_0010
        })
    );
}

#[test]
fn exports_and_messages_are_recorded() {
    // exp mrt0 v0, v1, v2, v3 done vm; s_sendmsg sendmsg(MSG_GS_DONE, GS_OP_NOP); s_endpgm
    let code = [0xf800180f, 0x03020100, 0xbf900003, 0xbf810000];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mut w = Wave {
        exec: 0b10,
        m0: 9,
        ..Wave::default()
    };
    w.vgpr[2][1] = 0x55;
    let subs = BTreeMap::new();
    let mut mem = Zeros;
    let out = interp::run(&mut w, &p, &mut env(&subs, &mut mem, None)).unwrap();
    assert_eq!(out.exports.len(), 1);
    let e = &out.exports[0];
    assert_eq!(
        (e.target, e.en, e.done, e.vm, e.exec),
        (ExportTarget::Mrt(0), 0xf, true, true, 0b10)
    );
    assert_eq!(e.data[1], [0, 0, 0x55, 0]);
    assert_eq!(e.data[0], [0; 4]);
    assert_eq!(out.messages.len(), 1);
    assert_eq!(
        (
            out.messages[0].simm16,
            out.messages[0].m0,
            out.messages[0].exec
        ),
        (3, 9, 0b10)
    );
}

struct Recorder(Vec<ImageRequest>);

impl Images for Recorder {
    fn image(&mut self, req: &ImageRequest) -> Result<[u32; 4], &'static str> {
        self.0.push(req.clone());
        Ok([10, 20, 30, 40])
    }
}

#[test]
fn image_instructions_go_to_the_texture_unit() {
    // image_sample v[0:1], v[4:5], s[8:15], s[16:19] dmask:0xa; s_endpgm
    let code = [0xf0800a00, 0x00820004, 0xbf810000];
    let p = Program::build(&code, Kind::Shader).unwrap();
    let mut w = Wave {
        exec: 0b1,
        ..Wave::default()
    };
    w.sgpr[8] = 0x1111;
    w.sgpr[16] = 0x2222;
    w.vgpr[4][0] = 0x3f00_0000;
    let subs = BTreeMap::new();
    let mut mem = Zeros;
    let mut rec = Recorder(Vec::new());
    interp::run(&mut w, &p, &mut env(&subs, &mut mem, Some(&mut rec))).unwrap();
    assert_eq!(rec.0.len(), 1, "one request per lane in EXEC");
    let r = &rec.0[0];
    assert_eq!(
        (r.name, r.dmask, r.resource[0], r.sampler.map(|s| s[0])),
        ("image_sample", 0xa, 0x1111, Some(0x2222))
    );
    assert_eq!(r.addr, vec![0x3f00_0000, 0]);
    // dmask 0b1010: G and A, packed into v0 and v1.
    assert_eq!((w.vgpr[0][0], w.vgpr[1][0]), (20, 40));
    // without a texture unit the instruction is an error
    let mut w = Wave {
        exec: 1,
        ..Wave::default()
    };
    assert!(matches!(
        interp::run(&mut w, &p, &mut env(&subs, &mut mem, None)),
        Err(InterpError::Image { .. })
    ));
}

#[test]
fn an_endless_loop_hits_the_step_limit() {
    // loop: s_cbranch_scc0 loop; s_endpgm, with SCC 0
    let p = Program::build(&[0xbf84ffff, 0xbf810000], Kind::Shader).unwrap();
    let mut w = Wave::default();
    let subs = BTreeMap::new();
    let mut mem = Zeros;
    assert_eq!(
        interp::run(&mut w, &p, &mut env(&subs, &mut mem, None)),
        Err(InterpError::StepLimit)
    );
}
