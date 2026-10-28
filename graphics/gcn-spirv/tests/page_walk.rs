// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The page-table walk [`map_walk`] on broken tables, evaluated on the CPU (port 8d review
//! round 2, B3): the walk has no branch, so its SPIR-V is one block, run here by a small
//! evaluator of the operations it uses, which records every device address it loads. A
//! broken table must never make the walk, or the access it returns, touch device memory
//! that is not a table of the layout (on the GPU that would be undefined behaviour, so the
//! test is not run there).

use std::collections::BTreeMap;

use opgpu_gcn_spirv::mem::{map_walk, map_walk_4k, L1_ENTRIES, L2_ENTRIES, PAGE_READ, PAGE_WRITE};
use opgpu_gcn_spirv::rspirv::dr::{Instruction, Operand};
use opgpu_gcn_spirv::rspirv::spirv::{FunctionControl, Op, Word};
use opgpu_gcn_spirv::Spv;

/// Device address of level 1.
const ROOT: u64 = 0x100_0000_0000;
/// Device address of the one level-2 table.
const L2: u64 = 0x200_0000_0000;
/// Device address of the one page.
const PAGE: u64 = 0x300_0000_0000;

/// The walk as a module: a function of (root, va) returning the walk's result.
fn walk_module(write: bool, small: bool) -> (opgpu_gcn_spirv::rspirv::dr::Module, Word) {
    let mut s = Spv::new();
    let u64 = s.u64();
    let void = s.t.void;
    let fty = s.b.type_function(void, [u64, u64]);
    s.b.begin_function(void, None, FunctionControl::NONE, fty)
        .unwrap();
    let root = s.b.function_parameter(u64).unwrap();
    let va = s.b.function_parameter(u64).unwrap();
    s.b.begin_block(None).unwrap();
    let out = if small {
        map_walk_4k(&mut s, root, va, write)
    } else {
        map_walk(&mut s, root, va, write)
    }
    .unwrap();
    s.b.ret().unwrap();
    s.b.end_function().unwrap();
    let m = s.b.module_ref().clone();
    let f = &m.functions[0];
    let params: Vec<Word> = f.parameters.iter().filter_map(|p| p.result_id).collect();
    assert_eq!(params, [root, va]);
    (m, out)
}

/// Run the walk for `va` over the table `mem` (u64 entries by device address); returns
/// the result and every address loaded.
fn eval(write: bool, mem: &BTreeMap<u64, u64>, va: u64) -> (u64, Vec<u64>) {
    eval_granule(write, mem, va, false)
}
fn eval_granule(write: bool, mem: &BTreeMap<u64, u64>, va: u64, small: bool) -> (u64, Vec<u64>) {
    let (m, out) = walk_module(write, small);
    let mut v: BTreeMap<Word, u64> = BTreeMap::new();
    for i in &m.types_global_values {
        let Some(id) = i.result_id else { continue };
        match i.class.opcode {
            Op::Constant => {
                let x = match i.operands[0] {
                    Operand::LiteralBit32(x) => u64::from(x),
                    Operand::LiteralBit64(x) => x,
                    ref o => panic!("{o:?}"),
                };
                v.insert(id, x);
            }
            Op::ConstantTrue => {
                v.insert(id, 1);
            }
            Op::ConstantFalse => {
                v.insert(id, 0);
            }
            _ => {}
        }
    }
    let f = &m.functions[0];
    let p: Vec<Word> = f.parameters.iter().filter_map(|p| p.result_id).collect();
    v.insert(p[0], ROOT);
    v.insert(p[1], va);
    assert_eq!(f.blocks.len(), 1, "the walk has no branch");
    let mut loads = Vec::new();
    let arg = |v: &BTreeMap<Word, u64>, i: &Instruction, k: usize| -> u64 {
        match i.operands[k] {
            Operand::IdRef(id) => *v.get(&id).unwrap_or_else(|| panic!("%{id} in {i:?}")),
            ref o => panic!("{o:?}"),
        }
    };
    for i in &f.blocks[0].instructions {
        let a = |k| arg(&v, i, k);
        let r = match i.class.opcode {
            Op::Return => break,
            Op::ShiftRightLogical => a(0) >> a(1),
            Op::ShiftLeftLogical => a(0) << a(1),
            Op::BitwiseAnd => a(0) & a(1),
            Op::IAdd => a(0).wrapping_add(a(1)),
            Op::Not => !a(0),
            Op::IEqual => u64::from(a(0) == a(1)),
            Op::INotEqual => u64::from(a(0) != a(1)),
            Op::LogicalAnd => a(0) & a(1),
            Op::Select => {
                if a(0) != 0 {
                    a(1)
                } else {
                    a(2)
                }
            }
            Op::ConvertUToPtr => a(0),
            Op::Load => {
                let at = a(0);
                loads.push(at);
                mem.get(&at).copied().unwrap_or(0)
            }
            op => panic!("operation {op:?} not in the evaluator"),
        };
        v.insert(i.result_id.unwrap(), r);
    }
    (v[&out], loads)
}

/// Every load is of an entry of level 1 or of the level-2 table, and the result is 0 or in
/// the page.
fn sound(what: &str, write: bool, mem: &BTreeMap<u64, u64>, va: u64) -> u64 {
    let (r, loads) = eval(write, mem, va);
    for a in loads {
        let in_l1 = (ROOT..ROOT + 8 * L1_ENTRIES).contains(&a);
        let in_l2 = (L2..L2 + 8 * L2_ENTRIES).contains(&a);
        assert!(in_l1 || in_l2, "{what}: load at device address {a:#x}");
    }
    assert!(
        r == 0 || (PAGE..PAGE + 0x4000).contains(&r),
        "{what}: access at device address {r:#x}"
    );
    r
}

#[test]
fn a_good_table_maps_the_page() {
    let mut mem = BTreeMap::new();
    mem.insert(ROOT, L2);
    mem.insert(L2 + 8, PAGE | PAGE_READ);
    assert_eq!(sound("good", false, &mem, 0x4000 + 0x124), PAGE + 0x124);
    assert_eq!(sound("read-only", true, &mem, 0x4000 + 0x124), 0);
    assert_eq!(sound("unmapped", false, &mem, 0x8000), 0);
}

/// B3: a level-1 entry with only flag bits (before the fix: a level-2 table at device
/// address 0), and a level-2 entry with permission bits and frame 0 (before the fix: a page
/// at device address 0).
#[test]
fn a_broken_table_maps_nothing() {
    let mut mem = BTreeMap::new();
    mem.insert(ROOT, 0x5);
    assert_eq!(sound("level-1 flags only", false, &mem, 0x4124), 0);
    let mut mem = BTreeMap::new();
    mem.insert(ROOT, L2);
    mem.insert(L2 + 8, PAGE_READ | PAGE_WRITE);
    assert_eq!(sound("frame 0", false, &mem, 0x4124), 0);
    assert_eq!(sound("frame 0, write", true, &mem, 0x4124), 0);
}

/// C3 (review round 3): bits 2-13 of a page entry are ignored: `PAGE | 4 | READ` at offset
/// 0x3ffc is the last word of the page, not the first of the next (before the fix the
/// frame was masked with !3 only).
#[test]
fn page_entry_low_bits_are_ignored() {
    let mut mem = BTreeMap::new();
    mem.insert(ROOT, L2);
    mem.insert(L2 + 8, PAGE | 0x4 | PAGE_READ);
    assert_eq!(
        sound("bit 2 set", false, &mem, 0x4000 + 0x3ffc),
        PAGE + 0x3ffc
    );
    mem.insert(L2 + 8, PAGE | 0x3ffc | PAGE_READ | PAGE_WRITE);
    assert_eq!(
        sound("bits 2-13 set", true, &mem, 0x4000 + 0x10),
        PAGE + 0x10
    );
}

#[test]
fn graphics_4k_walk_separates_subpages_and_preserves_fault_boundaries() {
    let mut mem = BTreeMap::new();
    mem.insert(ROOT, L2);
    for (index, frame) in [(4, PAGE + 0x1000), (5, PAGE + 0x9000), (7, PAGE + 0x3000)] {
        mem.insert(L2 + index * 8, frame | PAGE_READ);
    }
    for (va, expected) in [
        (0x4000, PAGE + 0x1000),
        (0x4ffc, PAGE + 0x1ffc),
        (0x5000, PAGE + 0x9000),
        (0x5ffc, PAGE + 0x9ffc),
        (0x6000, 0),
        (0x7000, PAGE + 0x3000),
        (1 << 40, 0),
        (u64::MAX - 3, 0),
    ] {
        let (value, loads) = eval_granule(false, &mem, va, true);
        assert_eq!(value, expected, "{va:#x}");
        assert!(loads
            .into_iter()
            .all(|at| (ROOT..ROOT + 8 * L1_ENTRIES).contains(&at)
                || (L2..L2 + 8 * 16384).contains(&at)));
        assert_eq!(eval_granule(true, &mem, va, true).0, 0);
    }
    mem.insert(L2 + 4 * 8, PAGE_READ | PAGE_WRITE);
    assert_eq!(
        eval_granule(false, &mem, 0x4000, true).0,
        0,
        "permission-only entry is not a frame"
    );
    mem.insert(L2 + 4 * 8, PAGE | 0xffc | PAGE_READ);
    assert_eq!(
        eval_granule(false, &mem, 0x4ffc, true).0,
        PAGE + 0xffc,
        "low flag bits cannot cross a frame"
    );
}
