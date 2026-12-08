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
    let mut abi = GraphicsAbi::new(shader, launch, 9, true);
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
