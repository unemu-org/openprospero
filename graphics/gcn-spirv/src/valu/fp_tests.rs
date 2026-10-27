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
    constants: Vec<u32>,
}

impl Eval {
    fn new(op: &str) -> Self {
        let mut s = Spv::new();
        let t = s.t.u32;
        let ty = s.b.type_function(t, [t, t, t]);
        s.b.begin_function(t, None, FunctionControl::NONE, ty)
            .unwrap();
        let p: Vec<_> = (0..3).map(|_| s.b.function_parameter(t).unwrap()).collect();
        s.b.begin_block(None).unwrap();
        let e = Env {
            m: Mode::of(0xc0),
            nan: NanMode::Gcn,
        };
        let r = match op {
            "flush" => flush(&mut s, p[0]).unwrap(),
            "mad" => mad(&mut s, e, p[0], p[1], p[2]).unwrap(),
            _ => binary(&mut s, e, op, p[0], p[1]).unwrap(),
        };
        s.b.ret_value(r).unwrap();
        s.b.end_function().unwrap();
        let module = s.b.module();
        let mut constants = vec![0; module.header.as_ref().unwrap().bound as usize];
        for i in &module.types_global_values {
            if i.class.opcode == Op::Constant {
                let Operand::LiteralBit32(x) = i.operands[0] else {
                    panic!("{i:?}")
                };
                constants[i.result_id.unwrap() as usize] = x;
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
                Op::Bitcast => a(0),
                Op::BitwiseAnd => a(0) & a(1),
                Op::BitwiseOr => a(0) | a(1),
                Op::BitwiseXor => a(0) ^ a(1),
                Op::IEqual => u32::from(a(0) == a(1)),
                Op::UGreaterThan => u32::from(a(0) > a(1)),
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
            v[i.result_id.unwrap() as usize] = x;
        }
        panic!("missing return")
    }

    fn run(&self, args: &[u32]) -> u32 {
        self.call(self.module.functions[0].def_id().unwrap(), args)
    }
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
