// SPDX-License-Identifier: BSD-2-Clause
//! Execute complete recompiled shaders, including the production fault epilogue.
use super::*;
use opgpu_gcn::cfg::{Kind, Program};
use std::collections::BTreeMap;
#[path = "../../gcn-spirv/tests/support/spirv_cpu.rs"]
mod spirv_cpu;
use spirv_cpu::{Cpu, Value};

const FAULT: u64 = 0x5000_0000;
const MOVES: [u32; 4] = [0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2];
const EXP: [u32; 2] = [0xf800180f, 0x03020100];
const END: u32 = 0xbf810000;

fn compiled(stage: Stage, body: &[u32], helper: bool) -> (Cpu, GraphicsAbi) {
    compiled_with_format(stage, body, helper, 9)
}

fn compiled_with_format(
    stage: Stage,
    body: &[u32],
    helper: bool,
    col_format: u32,
) -> (Cpu, GraphicsAbi) {
    let shader = Shader {
        stage,
        addr: 0,
        rsrc1: 0x002c0001,
        rsrc2: 0,
        user_data: vec![],
    };
    let launch = if stage == Stage::Ps {
        opgpu_drawstate::launch::pixel(shader.rsrc1, 0, 2, 2).unwrap()
    } else {
        opgpu_drawstate::launch::vertex(shader.rsrc1, 0, Some(0)).unwrap()
    };
    let mut abi = GraphicsAbi::new(shader, launch, col_format, true);
    let code = [&MOVES[..], body].concat();
    let program = Program::build(&code, Kind::Shader).unwrap();
    let words = opgpu_gcn_spirv::compile(&program, &mut abi).unwrap();
    let mut cpu = Cpu::new(&words);
    let mut push = vec![0; 24];
    push[2] = FAULT as u32;
    push[3] = (FAULT >> 32) as u32;
    cpu.storage(StorageClass::PushConstant, Value::words(&push));
    cpu.memory = vec![(FAULT, vec![0; 4])];
    if abi.helper != 0 {
        cpu.variables
            .insert(abi.helper, Value::Int(u64::from(helper)));
    }
    (cpu, abi)
}

#[test]
fn runtime_export_faults_execute_full_shaders_and_publish_named_flags() {
    let cases: &[(&[u32], u32, bool)] = &[
        // Review 2 SCC guard: SCC=1, so it always exports.
        (&[0x87fec17e, 0xbf840002, EXP[0], EXP[1], END], 0, false),
        // Review 3: EXEC-masked exports in the same basic block. The first
        // has no live lanes; restoring EXEC makes the second the sole write.
        (
            &[
                0xbe80047e, 0xbefe0480, EXP[0], EXP[1], 0xbefe0400, EXP[0], EXP[1], END,
            ],
            0,
            false,
        ),
        // Same-block duplicates still fault for live lanes.
        (
            &[EXP[0], EXP[1], EXP[0], EXP[1], END],
            Fault::DuplicateExport.bit(),
            false,
        ),
        // if/else: precisely one of the static exports executes.
        (
            &[
                0xbf068080, 0xbf850003, EXP[0], EXP[1], 0xbf820002, EXP[0], EXP[1], END,
            ],
            0,
            false,
        ),
        // Missing live export, and a duplicate across two basic blocks.
        (
            &[0xbf068080, 0xbf850002, EXP[0], EXP[1], END],
            Fault::MissingExport.bit(),
            true,
        ),
        (
            &[EXP[0], EXP[1], 0xbf068180, 0xbf850002, EXP[0], EXP[1], END],
            Fault::DuplicateExport.bit(),
            false,
        ),
        // Alpha-test cmpx kills lane 0 (0.5 < v0=0.5 is false), then execz END.
        (&[0x7c2200f0, 0xbf880002, EXP[0], EXP[1], END], 0, true),
        // Alpha-test survivor: 0.5 < v1=1, followed by the same branch.
        (&[0x7c2202f0, 0xbf880002, EXP[0], EXP[1], END], 0, false),
        // Killed/discarded lanes, including NULL and zero-enable completion.
        (
            &[0xbefe0480, 0xbf880002, EXP[0], EXP[1], 0xf8001890, 0, END],
            0,
            true,
        ),
        (
            &[0xbefe0480, 0xbf880002, EXP[0], EXP[1], 0xf8001800, 0, END],
            0,
            true,
        ),
        // A lane killed after exporting is also discarded.
        (&[EXP[0], EXP[1], 0xbefe0480, END], 0, true),
        // Acyclic jumps can reverse instruction order: export, then kill.
        (
            &[0xbf820002, 0xbefe0480, END, EXP[0], EXP[1], 0xbf82fffb],
            0,
            true,
        ),
        // Empty EXEC exports do not count if the lane is later restored.
        (
            &[0xbefe0480, EXP[0], EXP[1], 0xbefe04c1, END],
            Fault::MissingExport.bit(),
            true,
        ),
        // Other lanes' nonempty EXEC does not exempt/make live this lane.
        (&[0xbefe0482, 0xbf880002, EXP[0], EXP[1], END], 0, true),
        // Duplicate exports on a subsequently killed lane are exempt.
        (
            &[
                EXP[0], EXP[1], 0xbf068180, 0xbf850002, EXP[0], EXP[1], 0xbefe0480, END,
            ],
            0,
            true,
        ),
    ];
    for &(body, want, killed) in cases {
        for helper in [false, true] {
            let (mut cpu, abi) = compiled(Stage::Ps, body, helper);
            cpu.run();
            let expected = if helper { 0 } else { want };
            assert_eq!(
                cpu.read32(FAULT),
                expected,
                "body={body:x?} helper={helper}"
            );
            assert_eq!(cpu.killed, killed);
            if expected != 0 {
                let words = &cpu.memory[0].1;
                let detail: Vec<_> = words[1..4].iter().flat_map(|x| x.to_le_bytes()).collect();
                let message = fault_message(expected, detail.as_slice().try_into().unwrap());
                assert!(message.contains(if expected == Fault::MissingExport.bit() {
                    "MissingExport"
                } else {
                    "DuplicateExport"
                }));
                assert!(message.contains("target=mrt0"));
                assert!(
                    cpu.atomics.contains(&(FAULT, expected)),
                    "fault reached publication"
                );
            }
            for var in abi.export_counts.into_iter().filter(|&v| v != 0) {
                assert_eq!(
                    cpu.variables[&var].int(),
                    0,
                    "counters reset after each guest execution"
                );
            }
        }
    }
    // VS missing pos0 is a fault even when EXEC is empty at exit.
    let (mut cpu, _) = compiled(
        Stage::Vs,
        &[0xbefe0480, 0xbf880002, 0xf80008cf, EXP[1], END],
        false,
    );
    cpu.run();
    assert_eq!(cpu.read32(FAULT), Fault::MissingExport.bit());
}

#[test]
fn checked_exports_reset_between_guest_executions_and_saturate_on_loops() {
    let (mut cpu, abi) = compiled(
        Stage::Ps,
        &[
            0xbf068080, 0xbf850003, EXP[0], EXP[1], 0xbf820002, EXP[0], EXP[1], END,
        ],
        false,
    );
    assert_ne!(abi.checked_exports, 0);
    cpu.run();
    cpu.run(); // same private storage, as with repeated coefficient-corner calls
    assert_eq!(cpu.read32(FAULT), 0);
    // s_mov_b32 s0,4; LOOP: exp; s_sub_u32 s0,s0,1; s_cmp_gt_u32 s0,0; s_cbranch_scc1 LOOP.
    let (mut cpu, abi) = compiled(
        Stage::Ps,
        &[
            0xbe800384, EXP[0], EXP[1], 0x80808100, 0xbf088000, 0xbf85fffb, END,
        ],
        false,
    );
    assert_ne!(abi.checked_exports, 0);
    cpu.run();
    assert_eq!(cpu.read32(FAULT), Fault::DuplicateExport.bit());
}

#[test]
fn straight_line_export_structure_skips_all_counter_code() {
    use opgpu_gcn::cfg::{Kind, Program};
    let shader = Shader {
        stage: Stage::Ps,
        addr: 0,
        rsrc1: 0x002c0001,
        rsrc2: 0,
        user_data: vec![],
    };
    let launch = opgpu_drawstate::launch::pixel(shader.rsrc1, 0, 2, 2).unwrap();
    let mut abi = GraphicsAbi::new(shader, launch, 9, true);
    // Celeste-like: arbitrary alpha cmpx, then the sole terminal MRT export.
    for code in [
        vec![
            0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
        ],
        vec![0x7c220ef0, 0xf800180f, 0x07060504, 0xbf810000],
        // A common tail after a selection cannot be skipped by that branch.
        vec![
            0xbf068080, 0xbf850001, 0xbf800000, 0xf800180f, 0x03020100, 0xbf810000,
        ],
        // An unrelated conditional branch after the export cannot skip it.
        vec![
            0xf800180f, 0x03020100, 0xbf068080, 0xbf850001, 0xbf800000, 0xbf810000,
        ],
    ] {
        abi.prepare_export_checks(
            &Program::build(&code, Kind::Shader).unwrap(),
            &BTreeMap::new(),
        );
        assert_eq!(abi.checked_exports, 0);
        let mut s = Spv::new();
        abi.begin(&mut s).unwrap();
        assert_eq!(abi.export_counts, [0; 9]);
        assert_eq!(abi.export_seen, [0; 9]);
    }
    // A branch around the only export, or an EXEC write after it, needs checks.
    for code in [
        vec![0x87fec17e, 0xbf840002, 0xf800180f, 0x03020100, 0xbf810000],
        vec![0xf800180f, 0x03020100, 0xbefe0480, 0xbf810000],
    ] {
        abi.prepare_export_checks(
            &Program::build(&code, Kind::Shader).unwrap(),
            &BTreeMap::new(),
        );
        assert_eq!(abi.checked_exports, 2);
    }
    // Formats select separate per-target checks. Exports are compacted: CB
    // slots 0 and 2 are exported as mrt0 and mrt1.
    assert_eq!(mrt_slots(9 | (4 << 8)), (1 << 1) | (1 << 2));
    assert_eq!(mrt_slots(4 << 28), 1 << 1);
    assert_eq!(mrt_slots(0), 0);
}

#[test]
fn single_straight_line_exports_never_get_counting_code() {
    for (stage, body) in [
        (Stage::Ps, vec![EXP[0], EXP[1], 0xbefe0480, END]),
        (Stage::Ps, vec![0xbefe0480, EXP[0], EXP[1], 0xbefe04c1, END]),
        (Stage::Vs, vec![0xbefe0480, 0xf80008cf, EXP[1], END]),
    ] {
        let (_, abi) = compiled(stage, &body, false);
        assert_eq!(abi.counted_exports, 0);
        assert_eq!(abi.export_counts, [0; 9]);
    }
}

#[test]
fn mrt_checks_only_exported_targets_and_count_only_where_multiplicity_varies() {
    use opgpu_gcn::cfg::{Kind, Program};
    let shader = Shader {
        stage: Stage::Ps,
        addr: 0,
        rsrc1: 0x002c0001,
        rsrc2: 0,
        user_data: vec![],
    };
    let launch = opgpu_drawstate::launch::pixel(shader.rsrc1, 0, 2, 2).unwrap();
    // Two formatted slots: mrt0 and mrt1.
    let mut abi = GraphicsAbi::new(shader, launch, 9 | (9 << 4), true);
    let check = |abi: &mut GraphicsAbi, code: &[u32]| {
        abi.prepare_export_checks(
            &Program::build(code, Kind::Shader).unwrap(),
            &BTreeMap::new(),
        );
        (abi.checked_exports, abi.counted_exports)
    };
    // Sole straight-line exports of both targets: no checks at all.
    let both = [0xf800101f, 0x03020100, 0xf800180f, 0x03020100, 0xbf810000];
    assert_eq!(check(&mut abi, &both), (0, 0));
    // Only mrt0, behind a branch: mrt0 is counted; the unexported mrt1 (an
    // unattached slot for draw admission) is not checked.
    let branchy = [0x87fec17e, 0xbf840002, 0xf800180f, 0x03020100, 0xbf810000];
    assert_eq!(check(&mut abi, &branchy), (1 << 1, 1 << 1));
    // mrt1 twice in one block reaches the run-time duplicate count; the sole
    // mrt0 export stays unchecked.
    let twice = [
        0xf800101f, 0x03020100, 0xf800101f, 0x03020100, 0xf800180f, 0x03020100, 0xbf810000,
    ];
    assert_eq!(check(&mut abi, &twice), (1 << 2, 1 << 2));
}

/// S35 exports: a VS with parameters whose program writes EXEC.
fn compiled_vs_with_parameter(body: &[u32]) -> (Cpu, GraphicsAbi) {
    let shader = Shader {
        stage: Stage::Vs,
        addr: 0,
        rsrc1: 0x002c0001,
        rsrc2: 0,
        user_data: vec![],
    };
    let launch = opgpu_drawstate::launch::vertex(shader.rsrc1, 0, Some(0)).unwrap();
    let io = opgpu_drawstate::state::ShaderIo {
        vs_out_config: 0,
        pos_format: 4,
        ps_input_ena: 0,
        ps_input_addr: 0,
        ps_in_control: 1,
        baryc_cntl: 0,
        z_format: 0,
        col_format: 9,
        ps_input_cntl: [0; 32],
        primitive_id_en: 0,
    };
    let mut abi = GraphicsAbi::new(shader, launch, 9, false).with_io(io);
    let code = [&MOVES[..], body].concat();
    let program = Program::build(&code, Kind::Shader).unwrap();
    let words = opgpu_gcn_spirv::compile(&program, &mut abi).unwrap();
    let mut cpu = Cpu::new(&words);
    let mut push = vec![0; 64];
    push[2] = FAULT as u32;
    push[3] = (FAULT >> 32) as u32;
    cpu.storage(StorageClass::PushConstant, Value::words(&push));
    // Zero-filled runtime words (vertex record and index reads) at address 0.
    cpu.memory = vec![(FAULT, vec![0; 4]), (0, vec![0; 256])];
    (cpu, abi)
}

#[test]
fn vs_parameter_exports_out_of_exec_fault_by_name() {
    const POS: [u32; 2] = [0xf80008cf, 0x03020100];
    const PARAM0: [u32; 2] = [0xf800020f, 0x03020100];
    // s_mov_b64 s[0:1], exec; s_mov_b64 exec, 0; ...; s_mov_b64 exec, s[0:1].
    let (save, clear, restore) = (0xbe80047e, 0xbefe0480, 0xbefe0400);
    let (mut cpu, abi) = compiled_vs_with_parameter(&[
        POS[0], POS[1], save, clear, PARAM0[0], PARAM0[1], restore, END,
    ]);
    assert!(abi.parameter_lanes);
    cpu.run();
    assert_eq!(cpu.read32(FAULT), Fault::MissingExport.bit());
    let words = &cpu.memory[0].1;
    let detail: Vec<_> = words[1..4].iter().flat_map(|x| x.to_le_bytes()).collect();
    let message = fault_message(
        Fault::MissingExport.bit(),
        detail.as_slice().try_into().unwrap(),
    );
    assert!(message.contains("target=param0"), "{message}");
    // EXEC restored before the export: the lane writes its parameter.
    let (mut cpu, _) = compiled_vs_with_parameter(&[
        POS[0], POS[1], save, clear, restore, PARAM0[0], PARAM0[1], END,
    ]);
    cpu.run();
    assert_eq!(cpu.read32(FAULT), 0);
}

// S35 exports: the PS4 compiler's kill exit in an MRT shader. Authored with
// LLVM `llvm-mc -mcpu=gfx701`; the shape is the one every LN material and
// global PS with a kill uses (docs/research/s35-exports.md).
const KILL_MRT1: [u32; 2] = [0xf8001c10, 0]; // exp mrt1 off x4 done compr vm
const MRT1_DATA: [u32; 2] = [0xf800141f, 0x0100]; // exp mrt1 v0,v0,v1,v1 compr vm
const MRT0_DONE: [u32; 2] = [0xf8000c0f, 0x0100]; // exp mrt0 v0,v0,v1,v1 done compr

fn kill_exit(scc: u32, exports: [[u32; 2]; 3]) -> Vec<u32> {
    vec![
        scc,        // s_cmp_eq_u32 0, 0 (taken) or 0, 1 (not taken)
        0xbf850005, // s_cbranch_scc1 KILL
        exports[0][0],
        exports[0][1],
        exports[1][0],
        exports[1][1],
        END,
        0xbefe0480, // KILL: s_mov_b64 exec, 0
        exports[2][0],
        exports[2][1],
        END,
    ]
}

#[test]
fn mrt_kill_exit_completes_on_the_last_formatted_slot() {
    // Two 32_ABGR slots, uncompressed: the CPU evaluator has no half unpack.
    // exp mrt1 v0..v3 vm; exp mrt0 v0..v3 done; KILL: exp mrt1 off x4 done vm.
    let exports = [
        [0xf800101f, 0x03020100],
        [0xf800080f, 0x03020100],
        [0xf8001810, 0],
    ];
    for (scc, killed) in [(0xbf068080, true), (0xbf068180, false)] {
        let (mut cpu, _) = compiled_with_format(Stage::Ps, &kill_exit(scc, exports), false, 0x99);
        cpu.run();
        assert_eq!(cpu.read32(FAULT), 0, "scc={scc:#x}");
        assert_eq!(cpu.killed, killed, "scc={scc:#x}");
    }
    // Six slots (the UE4 GBuffer): the kill exit names mrt5.
    let shader = Shader {
        stage: Stage::Ps,
        addr: 0,
        rsrc1: 0x002c0001,
        rsrc2: 0,
        user_data: vec![],
    };
    let launch = opgpu_drawstate::launch::pixel(shader.rsrc1, 0, 2, 2).unwrap();
    let compile = |col_format: u32, kill: u32| {
        let mut abi = GraphicsAbi::new(shader.clone(), launch.clone(), col_format, true);
        let mut code = MOVES.to_vec();
        code.extend(kill_exit(0xbf068080, [MRT1_DATA, MRT0_DONE, KILL_MRT1]));
        let n = code.len();
        code[n - 3] = kill;
        let program = Program::build(&code, Kind::Shader).unwrap();
        opgpu_gcn_spirv::compile(&program, &mut abi).map(|_| ())
    };
    // FP16_ABGR (compressed), as in LN: two slots, and six with mrt5.
    assert!(compile(0x44, KILL_MRT1[0]).is_ok());
    assert!(compile(0x444444, 0xf8001c50).is_ok());
    // A zero-enable export past the formatted slots (mrt2 of two) keeps its
    // refusal, at the kill export itself (dword 12).
    let error = compile(0x44, 0xf8001c20).unwrap_err();
    assert!(
        matches!(
            error,
            opgpu_gcn_spirv::CompileError::Abi {
                offset: Some(12),
                error: AbiError::Unsupported("export target"),
            }
        ),
        "{error:?}"
    );
}

#[test]
fn parameter_exports_once_admits_only_a_common_tail() {
    const PARAM0: [u32; 2] = [0xf800020f, 0x03020100];
    const POS: [u32; 2] = [0xf80008cf, 0x03020100];
    let once = |code: &[u32]| parameter_exports_once(&Program::build(code, Kind::Shader).unwrap());
    // Whole-wave selection, then the exports in the final block.
    assert!(once(&[
        0xbf068180, 0xbf840001, 0x7e080280, POS[0], POS[1], PARAM0[0], PARAM0[1], END
    ]));
    // EXEC-skip selection (s_and_saveexec / execz / restore), then exports.
    assert!(once(&[
        0x7c020300, 0xbe80246a, 0xbf880001, 0x7e080280, 0xbefe0400, POS[0], POS[1], PARAM0[0],
        PARAM0[1], END
    ]));
    // The parameter export inside the selection arm can be skipped.
    assert!(!once(&[
        0xbf068180, 0xbf840002, PARAM0[0], PARAM0[1], POS[0], POS[1], END
    ]));
    // On a cycle it can repeat.
    assert!(!once(&[
        0xbe800384, PARAM0[0], PARAM0[1], 0x80808100, 0xbf088000, 0xbf85fffb, POS[0], POS[1], END
    ]));
    // Two exits: an export in one of them does not run on the other path.
    assert!(!once(&[
        0xbf068180, 0xbf840003, POS[0], POS[1], END, PARAM0[0], PARAM0[1], POS[0], POS[1], END
    ]));
}
