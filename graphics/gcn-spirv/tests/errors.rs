// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Named refusals: shapes outside piece 8a and an ABI that cannot provide what the
//! program needs.

mod support;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn_spirv::abi::{AbiError, ExportSite, Fault, Interp, Message, State, StateReg};
use opgpu_gcn_spirv::rspirv::spirv::Word;
use opgpu_gcn_spirv::{compile, CompileError, HostAbi, Spv};
use support::state_abi::StateAbi;

/// The test ABI, refusing a lane index (a stage without one) and the initial value of
/// `s0` (a launch that does not define it).
struct NoLane(StateAbi);

impl HostAbi for NoLane {
    fn begin(&mut self, s: &mut Spv) -> Result<(), AbiError> {
        self.0.begin(s)
    }
    fn initial(&mut self, s: &mut Spv, r: StateReg) -> Result<Word, AbiError> {
        if r == StateReg::Sgpr(0) {
            return Err(AbiError::Undefined(r));
        }
        self.0.initial(s, r)
    }
    fn lane(&mut self, _: &mut Spv) -> Result<Word, AbiError> {
        Err(AbiError::Unsupported("no lane index in this stage"))
    }
    fn sgpr_allocation(&mut self) -> Result<u32, AbiError> {
        self.0.sgpr_allocation()
    }
    fn code_va(&mut self, s: &mut Spv) -> Result<Word, AbiError> {
        self.0.code_va(s)
    }
    fn export(
        &mut self,
        s: &mut Spv,
        e: &ExportSite,
        d: [Word; 4],
        l: Word,
    ) -> Result<(), AbiError> {
        self.0.export(s, e, d, l)
    }
    fn interpolate(&mut self, s: &mut Spv, i: &Interp) -> Result<Word, AbiError> {
        self.0.interpolate(s, i)
    }
    fn message(
        &mut self,
        s: &mut Spv,
        m: &Message,
        m0: Word,
        e: [Word; 2],
    ) -> Result<(), AbiError> {
        self.0.message(s, m, m0, e)
    }
    fn barrier(&mut self, s: &mut Spv, o: usize) -> Result<(), AbiError> {
        self.0.barrier(s, o)
    }
    fn fault(&mut self, s: &mut Spv, f: Fault, o: usize, w: Word) -> Result<(), AbiError> {
        self.0.fault(s, f, o, w)
    }
    fn end(&mut self, _: &mut dyn State) -> Result<(), AbiError> {
        Ok(())
    }
    fn entry(&mut self, s: &mut Spv, m: Word) -> Result<(), AbiError> {
        self.0.entry(s, m)
    }
}

fn program(code: &[u32]) -> Program {
    Program::build(code, Kind::Shader).unwrap()
}

#[test]
fn shapes_outside_8a_are_named() {
    // s_cbranch_scc0 +1; s_nop; s_endpgm
    let p = program(&[0xbf84_0001, 0xbf80_0000, 0xbf81_0000]);
    assert_eq!(
        compile(&p, &mut StateAbi::default()),
        Err(CompileError::Shape("control flow (port 8c)"))
    );
    // A subroutine: s_setpc_b64 s[0:1].
    let p = Program::build(&[0xbe80_2000], Kind::Subroutine).unwrap();
    assert!(matches!(
        compile(&p, &mut StateAbi::default()),
        Err(CompileError::Shape(_))
    ));
    // v_mov_b32 v1, v0
    let p = program(&[0x7e02_0300, 0xbf81_0000]);
    let e = compile(&p, &mut StateAbi::default()).unwrap_err();
    assert_eq!(e.reason(), "vector ALU (port 8b)");
    assert!(e.to_string().contains("v_mov_b32"), "{e}");
}

#[test]
fn abi_refusals_are_named() {
    // exp mrt0 v0, v0, v0, v0: needs the lane's EXEC bit.
    let p = program(&[0xf800_000f, 0x0000_0000, 0xbf81_0000]);
    let e = compile(&p, &mut NoLane(StateAbi::default())).unwrap_err();
    assert_eq!(
        e,
        CompileError::Abi {
            offset: Some(0),
            error: AbiError::Unsupported("no lane index in this stage")
        }
    );
    // s_mov_b32 s1, s0 needs no lane, but reads s0 before writing it.
    let p = program(&[0xbe81_0300, 0xbf81_0000]);
    assert_eq!(
        compile(&p, &mut NoLane(StateAbi::default())),
        Err(CompileError::Abi {
            offset: None,
            error: AbiError::Undefined(StateReg::Sgpr(0))
        })
    );
    // s_mov_b32 s0, 5; s_mov_b32 s1, s0: s0 is written first, nothing is undefined.
    let p = program(&[0xbe80_0385, 0xbe81_0300, 0xbf81_0000]);
    assert!(compile(&p, &mut NoLane(StateAbi::default())).is_ok());
}

/// Guide 10.3.2, table 10.1 (as `gcn::interp`): ATTR 0 to 32, VSRC not VDST except for
/// `v_interp_mov_f32`, whose VSRC is a selector.
#[test]
fn v_interp_limits_are_named() {
    let vintrp = |vdst: u32, op: u32, attr: u32, vsrc: u32| {
        0xc800_0000 | vdst << 18 | op << 16 | attr << 10 | vsrc
    };
    let why = |code: u32| match compile(&program(&[code, 0xbf81_0000]), &mut StateAbi::default()) {
        Err(CompileError::Unsupported { why, .. }) => why,
        r => panic!("{code:#x}: {r:?}"),
    };
    assert_eq!(why(vintrp(1, 0, 33, 0)), "v_interp attribute above 32");
    assert_eq!(why(vintrp(1, 2, 63, 0)), "v_interp attribute above 32");
    assert_eq!(why(vintrp(3, 0, 0, 3)), "v_interp with VSRC = VDST");
    assert_eq!(why(vintrp(3, 1, 0, 3)), "v_interp with VSRC = VDST");
    for ok in [vintrp(1, 0, 32, 0), vintrp(2, 2, 0, 2)] {
        assert!(compile(&program(&[ok, 0xbf81_0000]), &mut StateAbi::default()).is_ok());
    }
}
