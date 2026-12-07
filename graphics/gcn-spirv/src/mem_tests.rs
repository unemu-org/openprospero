// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Run emitted buffer bounds and offsets against independent arithmetic oracles,
//! including overflow, zero record stride and zero-length edge cases.
use super::*;
use rspirv::dr::{Module, Operand};
use rspirv::spirv::FunctionControl;

fn module(idxen: bool) -> (Module, Vec<u32>) {
    let mut s = Spv::new();
    let t = s.t.u32;
    let ty = s.b.type_function(s.t.bool, [t; 7]);
    s.b.begin_function(s.t.bool, None, FunctionControl::NONE, ty)
        .unwrap();
    let p: Vec<_> = (0..7).map(|_| s.b.function_parameter(t).unwrap()).collect();
    s.b.begin_block(None).unwrap();
    let r = in_range_body(&mut s, p[0], p[1], p[2], p[3], p[4], p[5], idxen, p[6]).unwrap();
    s.b.ret_value(r).unwrap();
    s.b.end_function().unwrap();
    let m = s.b.module();
    let mut constants = vec![0; m.header.as_ref().unwrap().bound as usize];
    for i in &m.types_global_values {
        assert!(
            i.class.opcode != Op::TypeInt || i.operands.first() != Some(&Operand::LiteralBit32(64)),
            "descriptor bounds must not require a u64 type"
        );
        if let Some(id) = i.result_id {
            constants[id as usize] = match i.class.opcode {
                Op::Constant => match i.operands[0] {
                    Operand::LiteralBit32(x) => x,
                    _ => panic!("{i:?}"),
                },
                Op::ConstantTrue => 1,
                _ => 0,
            };
        }
    }
    (m, constants)
}

fn eval(m: &Module, constants: &[u32], args: &[u32]) -> u32 {
    let mut v = constants.to_vec();
    let f = &m.functions[0];
    for (p, &x) in f.parameters.iter().zip(args) {
        v[p.result_id.unwrap() as usize] = x;
    }
    assert_eq!(f.blocks.len(), 1);
    for i in &f.blocks[0].instructions {
        let a = |k| match i.operands[k] {
            Operand::IdRef(id) => v[id as usize],
            _ => panic!("{i:?}"),
        };
        let x = match i.class.opcode {
            Op::ReturnValue => return a(0),
            Op::IAdd => a(0).wrapping_add(a(1)),
            Op::ISub => a(0).wrapping_sub(a(1)),
            Op::IMul => a(0).wrapping_mul(a(1)),
            Op::ShiftLeftLogical => a(0).checked_shl(a(1)).expect("defined u32 shift"),
            Op::ShiftRightLogical => a(0).checked_shr(a(1)).expect("defined u32 shift"),
            Op::ExtInst if i.operands[1] == Operand::LiteralExtInstInteger(glsl::FIND_U_MSB) => {
                assert_ne!(a(2), 0);
                31 - a(2).leading_zeros()
            }
            Op::UDiv | Op::UMod => {
                assert!(
                    a(1) >= 1,
                    "emitted division must have a positive divisor: {i:?}"
                );
                if i.class.opcode == Op::UDiv {
                    a(0) / a(1)
                } else {
                    a(0) % a(1)
                }
            }
            Op::ExtInst if i.operands[1] == Operand::LiteralExtInstInteger(glsl::U_MAX) => {
                a(2).max(a(3))
            }
            Op::UGreaterThanEqual => u32::from(a(0) >= a(1)),
            Op::ULessThanEqual => u32::from(a(0) <= a(1)),
            Op::ULessThan => u32::from(a(0) < a(1)),
            Op::IEqual => u32::from(a(0) == a(1)),
            Op::INotEqual => u32::from(a(0) != a(1)),
            Op::LogicalAnd => a(0) & a(1),
            Op::LogicalNot => u32::from(a(0) == 0),
            Op::Select => {
                if a(0) != 0 {
                    a(1)
                } else {
                    a(2)
                }
            }
            op => panic!("unexpected bounds instruction {op:?}"),
        };
        v[i.result_id.unwrap() as usize] = x;
    }
    panic!("missing return")
}

#[test]
fn emitted_u32_buffer_bounds_match_wide_oracle_without_gpu() {
    let edges = [
        0,
        1,
        2,
        3,
        4,
        16,
        0x7fff_ffff,
        0x8000_0000,
        u32::MAX - 1,
        u32::MAX,
    ];
    for idxen in [false, true] {
        let (m, constants) = module(idxen);
        let check = |args: [u32; 7]| {
            let [nr, stride, add_tid, index, off, soff, len] = args;
            let want = if stride == 0 {
                u64::from(off) + u64::from(len) <= u64::from(nr).saturating_sub(u64::from(soff))
            } else {
                index < nr && (!(idxen || add_tid != 0) || off < stride)
            };
            assert_eq!(
                eval(&m, &constants, &args) != 0,
                want,
                "idxen={idxen} {args:?}"
            );
        };
        for nr in edges {
            for off in edges {
                for soff in edges {
                    for len in edges {
                        check([nr, 0, 0, 0, off, soff, len]);
                    }
                }
            }
        }
        let mut seed = 0x2026_1027u32;
        for _ in 0..50_000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            for stride in [0, 16, seed] {
                check([
                    seed,
                    stride,
                    seed & 1,
                    seed.rotate_left(3),
                    seed.rotate_left(11),
                    seed.rotate_left(17),
                    seed.rotate_left(23),
                ]);
            }
        }
    }
}

#[test]
fn emitted_buffer_offsets_keep_zero_record_stride_and_swizzle_semantics() {
    let mut s = Spv::new();
    let t = s.t.u32;
    let ty = s.b.type_function(t, [t; 6]);
    s.b.begin_function(t, None, FunctionControl::NONE, ty)
        .unwrap();
    let p: Vec<_> = (0..6).map(|_| s.b.function_parameter(t).unwrap()).collect();
    s.b.begin_block(None).unwrap();
    let offset = buffer_offset_body(&mut s, p[0], p[1], p[2], p[3], p[4], p[5]).unwrap();
    s.b.ret_value(offset).unwrap();
    s.b.end_function().unwrap();
    let m = s.b.module();
    let mut constants = vec![0; m.header.as_ref().unwrap().bound as usize];
    for i in &m.types_global_values {
        if i.class.opcode == Op::Constant {
            let Operand::LiteralBit32(value) = i.operands[0] else {
                panic!("{i:?}")
            };
            constants[i.result_id.unwrap() as usize] = value;
        }
    }
    // AMD CI ISA 8.1.5.1/8.1.5.2 and table 8.5: INDEX_STRIDE and
    // ELEMENT_SIZE are positive; STRIDE=0 remains valid. The oracle keeps
    // that zero in both equations and uses wrapping u32 address arithmetic.
    let edges = [0, 1, 3, 16, 63, 64, 0x7fff_ffff, u32::MAX];
    for is in [8, 16, 32, 64] {
        for es in [2, 4, 8, 16] {
            for stride in [0, 1, 4, 16, 0x3fff] {
                for swizzle in [0, 1] {
                    for index in edges {
                        for off in edges {
                            let want = if swizzle == 0 {
                                index.wrapping_mul(stride).wrapping_add(off)
                            } else {
                                (index / is)
                                    .wrapping_mul(stride)
                                    .wrapping_add((off / es).wrapping_mul(es))
                                    .wrapping_mul(is)
                                    .wrapping_add((index % is).wrapping_mul(es))
                                    .wrapping_add(off % es)
                            };
                            let args = [is, es, stride, swizzle, index, off];
                            assert_eq!(eval(&m, &constants, &args), want, "{args:?}");
                        }
                    }
                }
            }
        }
    }
    // Even opaque zero helper arguments cannot leave speculative divide/modulo
    // by zero in the linear path. They are not guest INDEX_STRIDE encodings.
    assert_eq!(eval(&m, &constants, &[0, 0, 0, 0, u32::MAX, 7]), 7);
}

#[test]
fn exact_quotient_reuses_only_identical_dominating_operand_pairs() {
    let mut s = Spv::new();
    let t = s.t.u32;
    let ty = s.b.type_function(t, [t, t]);
    s.b.begin_function(t, None, FunctionControl::NONE, ty)
        .unwrap();
    let num = s.b.function_parameter(t).unwrap();
    let den = s.b.function_parameter(t).unwrap();
    s.b.begin_block(None).unwrap();
    let first = exact_quotient(&mut s, num, den).unwrap();
    assert_eq!(first, exact_quotient(&mut s, num, den).unwrap());
    assert_ne!(first, exact_quotient(&mut s, den, num).unwrap());
    let one = s.u32c(1);
    let changed = s.add(t, num, one).unwrap();
    assert_ne!(first, exact_quotient(&mut s, changed, den).unwrap());
    let next = s.b.id();
    s.b.branch(next).unwrap();
    s.b.begin_block(Some(next)).unwrap();
    // No unsafe cross-block use: sibling paths may not dominate each other.
    let later = exact_quotient(&mut s, num, den).unwrap();
    assert_ne!(first, later);
    assert_eq!(later, exact_quotient(&mut s, num, den).unwrap());
    s.b.ret_value(later).unwrap();
    s.b.end_function().unwrap();
    let module = s.b.module();
    let calls = module
        .functions
        .iter()
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .filter(|i| i.class.opcode == Op::FunctionCall)
        .count();
    assert_eq!(calls, 4);
}

#[test]
fn emitted_unorm8_native_sample_conversion_matches_every_interpreter_value() {
    let mut s = Spv::new();
    let t = s.t.u32;
    let ty = s.b.type_function(t, [t]);
    s.b.begin_function(t, None, FunctionControl::NONE, ty)
        .unwrap();
    let raw = s.b.function_parameter(t).unwrap();
    s.b.begin_block(None).unwrap();
    let value = unorm8_to_reg(&mut s, raw).unwrap();
    s.b.ret_value(value).unwrap();
    s.b.end_function().unwrap();
    let m = s.b.module();
    let mut constants = vec![0; m.header.as_ref().unwrap().bound as usize];
    for i in &m.types_global_values {
        if i.class.opcode == Op::Constant {
            let Operand::LiteralBit32(value) = i.operands[0] else {
                panic!("unexpected wide constant");
            };
            constants[i.result_id.unwrap() as usize] = value;
        }
        assert!(
            i.class.opcode != Op::TypeInt || i.operands.first() != Some(&Operand::LiteralBit32(64))
        );
    }
    for raw in 0..=255 {
        assert_eq!(
            eval(&m, &constants, &[raw]),
            opgpu_gcn::interp::texture::component(raw, 8, 0).unwrap(),
            "raw={raw}"
        );
    }
}
