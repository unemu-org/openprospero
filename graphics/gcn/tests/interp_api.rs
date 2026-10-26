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
    assert_eq!(r.quad_addr[0], [0x3f00_0000, 0, 0, 0]);
    assert_eq!(r.quad_exec, 1);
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
fn mimg_quad_addresses_precede_every_aliased_result_write() {
    // image_sample v[4:5],v[4:5],s[8:15],s[16:19] dmask:9; end.
    let p = Program::build(&[0xf080_0900, 0x0082_0404, 0xbf81_0000], Kind::Shader).unwrap();
    let mut w = Wave {
        exec: 3,
        ..Wave::default()
    };
    for l in 0..4 {
        w.vgpr[4][l] = ((l + 1) as f32).to_bits();
    }
    let expected = std::array::from_fn(|l| ((l + 1) as f32).to_bits());
    let mut rec = Recorder(Vec::new());
    let mut mem = Zeros;
    let subs = BTreeMap::new();
    interp::run(&mut w, &p, &mut env(&subs, &mut mem, Some(&mut rec))).unwrap();
    assert_eq!(rec.0.len(), 2);
    for req in rec.0 {
        assert_eq!(req.quad_addr[0], expected);
        assert_eq!(req.quad_exec, 3);
    }
    assert_eq!(w.vgpr[4][0], 10);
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

fn run1(code: &[u32], w: &mut Wave) -> Result<interp::Outcome, InterpError> {
    let p = Program::build(code, Kind::Shader).unwrap();
    let subs = BTreeMap::new();
    let mut mem = Zeros;
    interp::run(w, &p, &mut env(&subs, &mut mem, None))
}

/// `s_movrel*` against the wave's SGPR allocation (guide 3.6.1: out of range is
/// `sgpr >= sgpr_size`), not the 104 architectural SGPRs.
#[test]
fn movrel_range_is_the_sgpr_allocation() {
    // s_movrels_b32 s1, s4 with M0 = 10: reads s14.
    let code = [0xbe81_2e04, 0xbf81_0000];
    let mut w = Wave {
        m0: 10,
        sgprs: 16,
        ..Wave::default()
    };
    w.sgpr[0] = 0x55;
    w.sgpr[14] = 0x77;
    run1(&code, &mut w).unwrap();
    assert_eq!(w.sgpr[1], 0x77);
    // With 8 SGPRs allocated, s14 is out of range: SGPR0.
    let mut w = Wave {
        m0: 10,
        sgprs: 8,
        ..Wave::default()
    };
    w.sgpr[0] = 0x55;
    w.sgpr[14] = 0x77;
    run1(&code, &mut w).unwrap();
    assert_eq!(w.sgpr[1], 0x55);
    // s_movreld_b32 s4, s1 with M0 = 10 writes s14: nothing with 8 allocated.
    let code = [0xbe84_3001, 0xbf81_0000];
    let mut w = Wave {
        m0: 10,
        sgprs: 8,
        ..Wave::default()
    };
    w.sgpr[1] = 0x99;
    run1(&code, &mut w).unwrap();
    assert_eq!(w.sgpr[14], 0);
    // s_movreld_b64 s[4:5], s[2:3] with M0 = 11 on 16 SGPRs: s15 written, s16 not
    // (dword by dword, ASSUMED).
    let code = [0xbe84_3102, 0xbf81_0000];
    let mut w = Wave {
        m0: 11,
        sgprs: 16,
        ..Wave::default()
    };
    w.sgpr[2] = 0xa;
    w.sgpr[3] = 0xb;
    run1(&code, &mut w).unwrap();
    assert_eq!((w.sgpr[15], w.sgpr[16]), (0xa, 0));
    // s_movrels_b64 s[4:5], s[2:3] with M0 = 1 reads s3 and s4 before writing s4: both
    // source dwords first, as every 64-bit scalar move.
    let code = [0xbe84_2f02, 0xbf81_0000];
    let mut w = Wave {
        m0: 1,
        ..Wave::default()
    };
    w.sgpr[3] = 0x33;
    w.sgpr[4] = 0x44;
    run1(&code, &mut w).unwrap();
    assert_eq!((w.sgpr[4], w.sgpr[5]), (0x33, 0x44));
}

/// Guide 10.3.2, table 10.1: ATTR is 0 to 32, and VSRC must not be VDST.
#[test]
fn v_interp_attribute_and_register_limits() {
    let vintrp = |vdst: u32, op: u32, attr: u32, vsrc: u32| {
        0xc800_0000 | vdst << 18 | op << 16 | attr << 10 | vsrc
    };
    let mut w = Wave {
        exec: u64::MAX,
        lds: vec![0; 65536],
        ..Wave::default()
    };
    assert!(run1(&[vintrp(1, 0, 32, 0), 0xbf81_0000], &mut w).is_ok());
    for (code, why) in [
        (vintrp(1, 0, 33, 0), "v_interp attribute above 32"),
        (vintrp(1, 2, 63, 2), "v_interp attribute above 32"),
        (vintrp(3, 1, 0, 3), "v_interp with VSRC = VDST"),
    ] {
        match run1(&[code, 0xbf81_0000], &mut w.clone()) {
            Err(InterpError::Unsupported { why: w, .. }) => assert_eq!(w, why),
            r => panic!("{code:#x}: {r:?}"),
        }
    }
    w.lds[0..4].copy_from_slice(&0.25f32.to_le_bytes());
    w.lds[16..20].copy_from_slice(&2f32.to_le_bytes());
    w.vgpr[3].fill(0.5f32.to_bits());
    assert!(run1(&[vintrp(3, 0, 0, 3), 0xbf81_0000], &mut w).is_ok());
    assert!(w.vgpr[3].iter().all(|v| *v == 1.25f32.to_bits()));
    // v_interp_mov_f32: VSRC is a selector, so VSRC = VDST is allowed.
    assert!(run1(&[vintrp(2, 2, 0, 2), 0xbf81_0000], &mut w).is_ok());
}
