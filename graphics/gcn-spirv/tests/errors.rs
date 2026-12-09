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
    fn vgpr_allocation(&mut self) -> Result<u32, AbiError> {
        self.0.vgpr_allocation()
    }
    fn initial_mode(&mut self) -> Result<u32, AbiError> {
        self.0.initial_mode()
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
    fn interpolate(&mut self, s: &mut Spv, i: &Interp) -> Result<(Word, Option<Word>), AbiError> {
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
    fn wave_faulted(&mut self, s: &mut Spv) -> Result<Word, AbiError> {
        self.0.wave_faulted(s)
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
fn shapes_outside_8c_are_named() {
    // s_cbranch_scc0 +1; s_nop; s_endpgm: control flow translates now.
    let p = program(&[0xbf84_0001, 0xbf80_0000, 0xbf81_0000]);
    assert!(compile(&p, &mut StateAbi::default()).is_ok());
    // A subroutine: s_setpc_b64 s[0:1].
    let p = Program::build(&[0xbe80_2000], Kind::Subroutine).unwrap();
    assert!(matches!(
        compile(&p, &mut StateAbi::default()),
        Err(CompileError::Shape(_))
    ));
    // s_load_dword s0, s[0:1], 0: scalar memory translates since port 8d (its named
    // errors are in tests/buffer_rules.rs).
    let p = program(&[0xc000_0100, 0xbf81_0000]);
    assert!(compile(&p, &mut StateAbi::default()).is_ok());
}

const V_CMP_LT_F32: u32 = 0x7c02_0300; // v_cmp_lt_f32 vcc, v0, v1
const END: u32 = 0xbf81_0000;

fn refusal(code: &[u32], abi: &mut StateAbi) -> &'static str {
    let mut c = code.to_vec();
    c.push(END);
    match compile(&program(&c), abi) {
        Err(CompileError::Unsupported { why, .. }) => why,
        r => panic!("{code:x?}: {r:?}"),
    }
}

/// Port 8b's named errors: no f64 on the host, cross-lane operations and per-lane masks
/// read as values (design note, section 5), MODE settings outside the chapter 09
/// policy, and registers outside the wave's allocation (`op-3yj.1`).
#[test]
fn valu_refusals_are_named() {
    let d = &mut StateAbi::default();
    // v_add_f64 v[0:1], v[0:1], v[2:3]
    assert_eq!(
        refusal(&[0xd2c8_0000, 0x0002_0500], d),
        "double precision: the host has no f64 (chapter 09)"
    );
    // v_readfirstlane_b32 s0, v0
    assert_eq!(
        refusal(&[0x7e00_0500], d),
        "a cross-lane operation (needs the whole wave; design note W1)"
    );
    // v_cmp; s_mov_b32 s0, vcc_lo
    assert_eq!(
        refusal(&[V_CMP_LT_F32, 0xbe80_036a], d),
        "a per-lane mask read as a value (needs the whole wave; design note W2)"
    );
    // v_cmp; s_and_b64 s[0:1], vcc, exec; s_cselect_b32 s2, 1, 0
    assert_eq!(
        refusal(&[V_CMP_LT_F32, 0x8780_7e6a, 0x8502_8081], d),
        "SCC of a per-lane mask (a whole-wave reduction; design note W3)"
    );
    // v_cmp; s_mov_b64 s[0:1], vccz: VCCZ is a reduction over the wave, also as the
    // source of a bitwise instruction.
    assert_eq!(
        refusal(&[V_CMP_LT_F32, 0xbe80_04fb], d),
        "a per-lane mask read as a value (needs the whole wave; design note W2)"
    );
    // ... with a wave-wide VCC it is exact.
    assert!(compile(&program(&[0xbe80_04fb, END]), d).is_ok());
    // ... while a per-lane consumer of the mask is fine: v_cndmask_b32 v0, v1, v2, vcc
    assert!(compile(&program(&[V_CMP_LT_F32, 0x8780_7e6a, 0x0000_0501, END]), d).is_ok());
    // v_mov_b32 v1, v200 with 128 VGPRs; v_mov_b32 v1, s50 with 48 SGPRs.
    let small = &mut StateAbi::default();
    (small.vgprs, small.sgprs) = (128, 48);
    assert_eq!(
        refusal(&[0x7e02_03c8], small),
        "VGPR outside the wave's allocation"
    );
    assert_eq!(
        refusal(&[0x7e02_0232], small),
        "SGPR outside the wave's allocation"
    );
    assert!(compile(&program(&[0x7e02_03c8, END]), d).is_ok());
    // v_add_f32 v0, v1, v2 and v_rcp_f32 v0, v1 under MODE values outside the native path.
    let mode = |m: u32| {
        let mut a = StateAbi::default();
        a.mode = m;
        a
    };
    assert_eq!(
        refusal(&[0x0600_0501], &mut mode(0x200)),
        "MODE.IEEE = 1 (chapter 09: a named error)"
    );
    assert_eq!(
        refusal(&[0x0600_0501], &mut mode(0x3)),
        "single-precision round mode other than nearest even"
    );
    assert!(compile(&program(&[0x0600_0501, END]), &mut mode(0x30)).is_ok());
    assert_eq!(
        refusal(&[0x7e00_5501], &mut mode(0x30)),
        "MODE keeps f32 denormals and this opcode has no exact lowering for them \
         (soft float covers add, multiply, mad)"
    );
    // VOP3 modifiers by operand type (guide 6.2.1-6.2.2, page 6-3), as `gcn::interp`:
    // v_cvt_flr_i32_f32 has an integer result, v_cvt_f16_f32 a half one, v_cvt_f32_f16 a
    // half source.
    let int_mod = "VOP3 modifier on an integer operand or result";
    assert_eq!(refusal(&[0xd31a_080a, 0x0000_0100], d), int_mod);
    assert_eq!(
        refusal(&[0xd314_000a, 0x0800_0100], d),
        "VOP3 OMOD/CLAMP on a half-precision result (the guide places them for f32)"
    );
    let half_src = "VOP3 ABS/NEG on a half-precision source (the guide places them for f32)";
    assert_eq!(refusal(&[0xd316_000a, 0x2000_0100], d), half_src);
    assert_eq!(refusal(&[0xd316_010a, 0x0000_0100], d), half_src);
    // v_mov_b32_e64: ABS/NEG on src0 are sign-bit operations (S35); CLAMP, OMOD and
    // modifiers on the sources a VOP1 opcode does not have stay refused, as in
    // `gcn::interp`.
    assert!(compile(&program(&[0xd302_0104, 0x2000_0100, END]), d).is_ok());
    assert_eq!(refusal(&[0xd302_0804, 0x0000_0100], d), int_mod);
    assert_eq!(refusal(&[0xd302_0004, 0x0800_0100], d), int_mod);
    assert_eq!(refusal(&[0xd302_0204, 0x0000_0100], d), int_mod);
    assert_eq!(refusal(&[0xd302_0004, 0x4000_0100], d), int_mod);
    // NEG on the f32 source of v_cvt_f16_f32 is fine.
    assert!(compile(&program(&[0xd314_000a, 0x2000_0100, END]), d).is_ok());
    // s_setreg_b32 hwreg(MODE, 0, 4), s0; v_mul_f32: the float fields are not known.
    assert_eq!(
        refusal(&[0xb980_1801, 0x1000_0501], d),
        "MODE float fields written from a register: the lowering needs them when the \
         module is built"
    );
    // A constant write keeps them known; VSKIP (bit 28) from a register does not matter.
    assert!(compile(&program(&[0xba80_1801, 0x0000_0000, 0x1000_0501, END]), d).is_ok());
    assert!(compile(&program(&[0xb980_0701, 0x1000_0501, END]), d).is_ok());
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

/// ATTR 0 to 32; P1 may overwrite its source (AMD GPUOpen compiler listing),
/// P2 keeps the guide's alias restriction, and MOV's VSRC is a selector.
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
    assert_eq!(why(vintrp(3, 1, 0, 3)), "v_interp with VSRC = VDST");
    for ok in [vintrp(3, 0, 0, 3), vintrp(1, 0, 32, 0), vintrp(2, 2, 0, 2)] {
        assert!(compile(&program(&[ok, 0xbf81_0000]), &mut StateAbi::default()).is_ok());
    }
}

/// Every reader of SCC refuses a per-lane SCC (`Spread::Any`, from a bitwise operation on
/// a per-lane mask, here `s_not_b64`): it is "result != 0" over the whole wave (W3).
#[test]
fn per_lane_scc_consumers_are_named() {
    let d = &mut StateAbi::default();
    // v_cmp_lt_f32 vcc, v0, v1; s_not_b64 s[2:3], vcc: SCC is per lane.
    let pre = [V_CMP_LT_F32, 0xbe82_086a];
    let w3 = "SCC of a per-lane mask (a whole-wave reduction; design note W3)";
    for (what, code) in [
        ("s_cselect_b32", &[0x8504_8081u32][..]),
        ("s_cselect_b64", &[0x8584_0200]),
        ("s_cmov_b32", &[0xbe84_0500]),
        ("s_cmov_b64", &[0xbe84_0600]),
        ("s_cmovk_i32", &[0xb104_0005]),
        ("s_addc_u32", &[0x8204_0100]),
        ("s_subb_u32", &[0x8284_0100]),
        ("s_mov_b32 s4, src_scc", &[0xbe84_03fd]),
        ("v_mov_b32 v10, src_scc", &[0x7e14_02fd]),
        ("v_add_i32 v10, vcc, src_scc, v0", &[0x4a14_00fd]),
    ] {
        let mut c = pre.to_vec();
        c.extend_from_slice(code);
        assert_eq!(refusal(&c, d), w3, "{what}");
    }
    // A branch on it is refused when a lane of an empty quad could export after it
    // (op-3yj.3, `tests/scc_mask.rs`): s_cbranch_scc0/scc1 +1; s_nop; exp mrt0 v0 done vm.
    for br in [0xbf84_0001u32, 0xbf85_0001] {
        assert_eq!(
            refusal(
                &[
                    V_CMP_LT_F32,
                    0xbe82_086a,
                    br,
                    0xbf80_0000,
                    0xf800_180f,
                    0,
                    END
                ],
                d
            ),
            "SCC of a per-lane mask: a lane of an empty quad may be in EXEC at an export or \
             memory access after the branch (design note W3)"
        );
    }
    // s_cmp writes a wave-wide SCC again: s_cselect then reads it.
    assert!(compile(
        &program(&[V_CMP_LT_F32, 0xbe82_086a, 0xbf06_0100, 0x8504_8081, END]),
        d
    )
    .is_ok());
}

/// Port 8c's named errors of hypothesis H-pas: a scalar value written under per-lane
/// control flow (an arm a lane may skip by its own EXEC bit) is the value of each lane's
/// own path; a vector instruction that reads it after the region is refused.
#[test]
fn diverged_scalars_read_after_the_region_are_named() {
    let d = &mut StateAbi::default();
    // v_cmp_lt_f32 vcc, v0, v1; s_and_saveexec_b64 s[16:17], vcc; s_cbranch_execz +1;
    // s_mov_b32 s5, 1; s_or_b64 exec, exec, s[16:17]; then the read.
    let pre = [
        V_CMP_LT_F32,
        0xbe90_246a,
        0xbf88_0001,
        0xbe85_0381,
        0x88fe_107e,
    ];
    let mut c = pre.to_vec();
    c.push(0x7e02_0205); // v_mov_b32 v1, s5
    assert_eq!(
        refusal(&c, d),
        "a scalar value written under per-lane control flow is read by a vector \
         instruction outside that region (H-pas, not proven)"
    );
    // A scalar instruction may read it (the value goes on being diverged), and the
    // arm's vector code is fine.
    let mut c = pre.to_vec();
    c.extend([0x8106_8105, END]); // s_add_i32 s6, s5, 1
    assert!(compile(&program(&c), d).is_ok());
}

/// Review R3: `s_sendmsg` inside a per-lane region is refused by name (a wave sends a
/// message once). `v_cmp_lt_f32 vcc, v0, v1; s_and_saveexec_b64 s[16:17], vcc;
/// s_cbranch_execz +1; s_sendmsg sendmsg(MSG_GS_DONE, GS_OP_NOP); s_or_b64 exec, exec,
/// s[16:17]`.
#[test]
fn s_sendmsg_under_per_lane_control_flow_is_named() {
    let d = &mut StateAbi::default();
    let code = [
        V_CMP_LT_F32,
        0xbe90_246a,
        0xbf88_0001,
        0xbf90_0003,
        0x88fe_107e,
    ];
    assert_eq!(refusal(&code, d), "s_sendmsg under per-lane control flow");
    // The same message outside the region is translated.
    assert!(compile(&program(&[0xbf90_0003, END]), d).is_ok());
}
