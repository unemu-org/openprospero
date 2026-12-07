// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Execute the emitted repair instructions on the CPU, with deliberately broken
//! host zero/NaN results as measured by S21. This tests the lowering, not a copy
//! of its integer predicates. The oracle uses f64 exact arithmetic for two f32
//! operands, rounds to f32 and applies the interpreter's FTZ/first-NaN contract.
use super::*;
use rspirv::dr::{Module, Operand};
use rspirv::spirv::FunctionControl;

struct Eval {
    module: Module,
    constants: Vec<Vec<u32>>,
}

impl Eval {
    fn new(op: &str) -> Self {
        Self::known(op, 0)
    }

    fn known(op: &str, mask: u32) -> Self {
        let mut s = Spv::new();
        let t = s.t.u32;
        let ty = s.b.type_function(t, [t, t, t]);
        s.b.begin_function(t, None, FunctionControl::NONE, ty)
            .unwrap();
        let p: Vec<_> = (0..3).map(|_| s.b.function_parameter(t).unwrap()).collect();
        s.b.begin_block(None).unwrap();
        for (k, &id) in p.iter().enumerate() {
            if mask & (1 << k) != 0 {
                s.record_positive_range(id, (f32::MIN_POSITIVE, f32::MAX));
            }
        }
        let e = Env {
            m: Mode::of(0xc0),
            nan: NanMode::Gcn,
        };
        let mut args = p.clone();
        if mask & 8 != 0 {
            args[1] = s.u32c(1f32.to_bits());
        }
        if mask & 16 != 0 {
            args[0] = s.u32c(1f32.to_bits());
        }
        let r = match op {
            "flush" => flush(&mut s, p[0]).unwrap(),
            "mad" => mad(&mut s, e, args[0], args[1], args[2]).unwrap(),
            _ => binary(&mut s, e, op, p[0], p[1]).unwrap(),
        };
        s.b.ret_value(r).unwrap();
        s.b.end_function().unwrap();
        let module = s.b.module();
        let mut constants = vec![vec![0]; module.header.as_ref().unwrap().bound as usize];
        for i in &module.types_global_values {
            if i.class.opcode == Op::Constant {
                let Operand::LiteralBit32(x) = i.operands[0] else {
                    panic!("{i:?}")
                };
                constants[i.result_id.unwrap() as usize] = vec![x];
            } else if i.class.opcode == Op::ConstantComposite {
                constants[i.result_id.unwrap() as usize] = i
                    .operands
                    .iter()
                    .flat_map(|o| {
                        let Operand::IdRef(id) = o else {
                            panic!("{i:?}")
                        };
                        constants[*id as usize].clone()
                    })
                    .collect();
            }
        }
        Self { module, constants }
    }

    fn call(&self, id: Word, args: &[u32]) -> u32 {
        let f = self
            .module
            .functions
            .iter()
            .find(|f| f.def_id() == Some(id))
            .unwrap();
        let mut v = self.constants.clone();
        for (p, &x) in f.parameters.iter().zip(args) {
            v[p.result_id.unwrap() as usize] = vec![x];
        }
        assert_eq!(f.blocks.len(), 1);
        for i in &f.blocks[0].instructions {
            let arg = |k: usize| match i.operands[k] {
                Operand::IdRef(id) => v[id as usize].clone(),
                _ => panic!("{i:?}"),
            };
            if i.class.opcode == Op::CompositeConstruct {
                v[i.result_id.unwrap() as usize] = (0..i.operands.len()).flat_map(arg).collect();
                continue;
            }
            if i.class.opcode == Op::CompositeExtract {
                let Operand::LiteralBit32(k) = i.operands[1] else {
                    panic!("{i:?}")
                };
                v[i.result_id.unwrap() as usize] = vec![arg(0)[k as usize]];
                continue;
            }
            let lanes = i
                .operands
                .iter()
                .filter_map(|o| match o {
                    Operand::IdRef(id) => Some(v[*id as usize].len()),
                    _ => None,
                })
                .max()
                .unwrap_or(1);
            let mut values = Vec::new();
            for lane in 0..lanes {
                let a = |k| {
                    let value = arg(k);
                    value[if value.len() == 1 { 0 } else { lane }]
                };
                let x = match i.class.opcode {
                    Op::ReturnValue => return a(0),
                    Op::Bitcast => a(0),
                    Op::BitwiseAnd => a(0) & a(1),
                    Op::BitwiseOr => a(0) | a(1),
                    Op::BitwiseXor => a(0) ^ a(1),
                    Op::IEqual => u32::from(a(0) == a(1)),
                    Op::UGreaterThan => u32::from(a(0) > a(1)),
                    Op::ULessThan => u32::from(a(0) < a(1)),
                    Op::Select => {
                        if a(0) != 0 {
                            a(1)
                        } else {
                            a(2)
                        }
                    }
                    Op::FunctionCall => {
                        let Operand::IdRef(id) = i.operands[0] else {
                            panic!("{i:?}")
                        };
                        self.call(id, &(1..i.operands.len()).map(a).collect::<Vec<_>>())
                    }
                    Op::FNegate => a(0) ^ SIGN,
                    Op::FOrdLessThan => u32::from(f32::from_bits(a(0)) < f32::from_bits(a(1))),
                    Op::FAdd | Op::FMul => {
                        let (a, b) = (f32::from_bits(a(0)), f32::from_bits(a(1)));
                        let x = if i.class.opcode == Op::FAdd {
                            a + b
                        } else {
                            a * b
                        };
                        // S21: host FTZ, wrong zero sign, canonicalized NaNs.
                        if x.is_nan() {
                            0x7fc0_0000
                        } else if x.to_bits() & INF == 0 {
                            0
                        } else {
                            x.to_bits()
                        }
                    }
                    op => panic!("unexpected repair instruction {op:?}"),
                };
                values.push(x);
            }
            v[i.result_id.unwrap() as usize] = values;
        }
        panic!("missing return")
    }

    fn run(&self, args: &[u32]) -> u32 {
        self.call(self.module.functions[0].def_id().unwrap(), args)
    }
}

#[test]
fn mad_positive_multiplier_and_addend_keep_exact_edge_bits() {
    let emitted = Eval::known("mad", 6);
    let positives = [
        0x0080_0000,
        0x0080_0001,
        0x3f00_0000,
        0x3f80_0001,
        0x7f7f_ffff,
    ];
    let mut values = vec![
        0,
        SIGN,
        1,
        SIGN | 1,
        INF,
        INF | SIGN,
        0x7fa1_2345,
        0xffc2_3456,
    ];
    for exponent in 0..=255 {
        for mantissa in [0, 1, 0x3f_ffff, 0x7f_ffff] {
            values.extend([exponent << 23 | mantissa, SIGN | exponent << 23 | mantissa]);
        }
    }
    for a in values {
        for &b in &positives {
            for &c in &positives {
                assert_eq!(
                    emitted.run(&[a, b, c]),
                    reference("mad", a, b, c),
                    "positive bc: {a:08x} {b:08x} {c:08x}"
                );
            }
        }
    }
    let mut seed = 0x3dec_2026u32;
    for _ in 0..20_000 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let b = positives[seed as usize % positives.len()];
        let c = positives[seed.rotate_left(7) as usize % positives.len()];
        for a in [seed, (c | SIGN).wrapping_add(1), (c | SIGN).wrapping_sub(1)] {
            assert_eq!(
                emitted.run(&[a, b, c]),
                reference("mad", a, b, c),
                "positive bc: {a:08x} {b:08x} {c:08x}"
            );
        }
    }
    let helper = &emitted.module.functions[1];
    let instructions = helper.blocks.iter().flat_map(|b| &b.instructions).count();
    assert!(
        instructions <= 28,
        "specialized MAD expanded to {instructions}"
    );
    assert_eq!(helper.blocks.len(), 1);
}

#[test]
fn mad_plain_operations_require_positive_normal_product_and_sum_proofs() {
    let mut s = Spv::new();
    let t = s.t.u32;
    let ty = s.b.type_function(t, [t, t, t]);
    s.b.begin_function(t, None, FunctionControl::NONE, ty)
        .unwrap();
    let p: Vec<_> = (0..3).map(|_| s.b.function_parameter(t).unwrap()).collect();
    s.b.begin_block(None).unwrap();
    // A runtime integer bit pattern masked to [0.5, 1): never a constant result.
    let (mantissa, half) = (s.u32c(0x7f_ffff), s.u32c(0x3f00_0000));
    let mut args = Vec::new();
    for &id in &p {
        let bits = s.and(t, id, mantissa).unwrap();
        args.push(s.or(t, bits, half).unwrap());
    }
    let e = Env {
        m: Mode::of(0xc0),
        nan: NanMode::Gcn,
    };
    let result = mad(&mut s, e, args[0], args[1], args[2]).unwrap();
    assert!(s.positive_range(result).is_some());
    s.b.ret_value(result).unwrap();
    s.b.end_function().unwrap();
    let module = s.b.module();
    assert_eq!(module.functions.len(), 2);
    assert!(module.functions[1].blocks[0]
        .instructions
        .iter()
        .all(|i| matches!(
            i.class.opcode,
            Op::Bitcast | Op::FMul | Op::FAdd | Op::ReturnValue
        )));
    let ops: Vec<_> = module.functions[1].blocks[0]
        .instructions
        .iter()
        .filter(|i| matches!(i.class.opcode, Op::FMul | Op::FAdd))
        .collect();
    assert_eq!(ops.len(), 2);
    for op in ops {
        assert!(module.annotations.iter().any(|i| i.operands
            == [
                Operand::IdRef(op.result_id.unwrap()),
                Operand::Decoration(Decoration::NoContraction)
            ]));
    }
    let mut constants = vec![vec![0]; module.header.as_ref().unwrap().bound as usize];
    for i in &module.types_global_values {
        if i.class.opcode == Op::Constant {
            let Operand::LiteralBit32(x) = i.operands[0] else {
                panic!("constant")
            };
            constants[i.result_id.unwrap() as usize] = vec![x];
        }
    }
    let emitted = Eval { module, constants };
    let mut seed = 0x2026_1207u32;
    let mut distinguishes_fma = false;
    for _ in 0..20_000 {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let raw = [seed, seed.rotate_left(13), seed.rotate_right(7)];
        let [a, b, c] = raw.map(|x| (x & 0x7f_ffff) | 0x3f00_0000);
        let want = reference("mad", a, b, c);
        assert_eq!(emitted.run(&raw), want);
        distinguishes_fma |= f32::from_bits(a)
            .mul_add(f32::from_bits(b), f32::from_bits(c))
            .to_bits()
            != want;
    }
    assert!(
        distinguishes_fma,
        "fixture must distinguish fused arithmetic"
    );
    // Broad positive-normal inputs can still underflow or overflow the product.
    let mut bounds = Spv::new();
    for (a, b, c) in [
        (f32::MIN_POSITIVE, f32::MIN_POSITIVE, f32::MIN_POSITIVE),
        (f32::MAX, 2.0, 1.0),
        (f32::MAX, 1.0, f32::MAX),
    ] {
        let (a, b, c) = (
            bounds.u32c(a.to_bits()),
            bounds.u32c(b.to_bits()),
            bounds.u32c(c.to_bits()),
        );
        assert!(positive_mad_range(&bounds, a, b, c).is_none());
    }
    let unsafe_range = Eval::known("mad", 7);
    assert_eq!(unsafe_range.module.functions.len(), 2);
}

fn ftz(x: u32) -> u32 {
    if x & INF == 0 && x & 0x007f_ffff != 0 {
        x & SIGN
    } else {
        x
    }
}

fn reference(op: &str, a: u32, b: u32, c: u32) -> u32 {
    let (x, y, z) = (
        f32::from_bits(ftz(a)) as f64,
        f32::from_bits(ftz(b)) as f64,
        f32::from_bits(ftz(c)) as f64,
    );
    let r = match op {
        "v_add_f32" => x + y,
        "v_sub_f32" => x - y,
        "v_subrev_f32" => y - x,
        "v_mul_f32" => x * y,
        "mad" => f32::from_bits(ftz(((x * y) as f32).to_bits())) as f64 + z,
        _ => unreachable!(),
    } as f32;
    if r.is_nan() {
        [a, b, c]
            .into_iter()
            .take(if op == "mad" { 3 } else { 2 })
            .find(|x| x & ABS > INF)
            .map_or(DEFAULT_NAN, |x| x | 0x0040_0000)
    } else {
        ftz(r.to_bits())
    }
}

#[test]
fn emitted_flush_and_native_repairs_match_exact_oracle_without_gpu() {
    let flush = Eval::new("flush");
    let edges = [
        0,
        1,
        0x003f_ffff,
        0x007f_fffe,
        0x007f_ffff,
        0x0080_0000,
        0x0080_0001,
        0x0080_0002,
        0x0100_0000,
        0x3f00_0000,
        0x3f80_0000,
        0x3f80_0001,
        0x4000_0000,
        0x7f7f_ffff,
        INF,
        INF | 1,
        INF | 0x0040_0001,
    ];
    let values: Vec<_> = edges.into_iter().flat_map(|x| [x, x | SIGN]).collect();
    // Every exponent, both signs, payload and exponent boundaries.
    for exponent in 0..=255 {
        for mantissa in [0, 1, 0x003f_ffff, 0x0040_0000, 0x007f_ffff] {
            for sign in [0, SIGN] {
                let x = sign | exponent << 23 | mantissa;
                assert_eq!(flush.run(&[x, 0, 0]), ftz(x), "flush {x:08x}");
            }
        }
    }
    for op in ["v_add_f32", "v_sub_f32", "v_subrev_f32", "v_mul_f32", "mad"] {
        let emitted = Eval::new(op);
        let check = |a, b, c| {
            assert_eq!(
                emitted.run(&[a, b, c]),
                reference(op, a, b, c),
                "{op} {a:08x} {b:08x} {c:08x}"
            )
        };
        for &a in &values {
            for &b in &values {
                for &c in &values {
                    check(a, b, c);
                }
            }
        }
        let mut seed = 0x2026_1027u32;
        for _ in 0..20_000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let a = seed;
            let b = seed.rotate_left(13);
            check(a, b, seed.rotate_right(7));
            // Dense cancellation/underflow neighbours, both signs and zeros.
            check(a, (a ^ SIGN).wrapping_add(1), 0x0080_0000);
        }
    }
}

#[test]
fn mad_unit_multiplier_and_unknown_operands_keep_exact_bits_and_small_bodies() {
    let generic = Eval::new("mad");
    let body = &generic.module.functions[1];
    assert!(body.blocks.iter().flat_map(|b| &b.instructions).count() <= 46);
    for mask in [8, 16] {
        let emitted = Eval::known("mad", mask);
        let body = &emitted.module.functions[1];
        assert!(body.blocks.iter().flat_map(|b| &b.instructions).count() <= 35);
        let mut values = vec![
            0,
            SIGN,
            1,
            SIGN | 1,
            INF,
            INF | SIGN,
            0x7fa12345,
            0xffc23456,
        ];
        for exponent in 0..=255 {
            for mantissa in [0, 1, 0x3fffff, 0x7fffff] {
                values.extend([exponent << 23 | mantissa, SIGN | exponent << 23 | mantissa]);
            }
        }
        let mut seed = 0x20261207u32;
        for x in values {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            for z in [
                0,
                SIGN,
                1,
                SIGN | 1,
                INF,
                INF | SIGN,
                0x7fa12345,
                0xffc23456,
                x ^ SIGN,
                (x ^ SIGN).wrapping_add(1),
                (x ^ SIGN).wrapping_sub(1),
                seed,
            ] {
                let (a, b) = if mask == 8 {
                    (x, 1f32.to_bits())
                } else {
                    (1f32.to_bits(), x)
                };
                assert_eq!(
                    emitted.run(&[x, x, z]),
                    reference("mad", a, b, z),
                    "unit mask={mask}: {a:08x} {b:08x} {z:08x}"
                );
            }
        }
    }
}
