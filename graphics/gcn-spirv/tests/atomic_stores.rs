// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Execute the emitted masked-store helper with a write between its load and CAS.
#[path = "support/spirv_cpu.rs"]
mod spirv_cpu;

use opgpu_gcn_spirv::{
    rspirv::{binary::Assemble, spirv::FunctionControl},
    Spv,
};
use spirv_cpu::{Cpu, Value};

fn store_module() -> (Vec<u32>, u32) {
    let mut s = Spv::new();
    let wide = s.u64();
    let ty = s.b.type_function(s.t.void, [wide, s.t.u32, s.t.u32]);
    let function =
        s.b.begin_function(s.t.void, None, FunctionControl::NONE, ty)
            .unwrap();
    let at = s.b.function_parameter(wide).unwrap();
    let value = s.b.function_parameter(s.t.u32).unwrap();
    let mask = s.b.function_parameter(s.t.u32).unwrap();
    s.b.begin_block(None).unwrap();
    s.replace_bytes_at(at, value, mask).unwrap();
    s.b.ret().unwrap();
    s.b.end_function().unwrap();
    (s.b.module().assemble(), function)
}

#[test]
fn failed_cas_retries_with_the_competing_writers_word() {
    let (words, function) = store_module();
    for (mask, value, competing, expected) in [
        // The review's colliding writes of 1 and 2 must never produce 3.
        (0xff, 2u32, 1, 2),
        (0xff, 1, 2, 1),
        // On retry, keep the other writer's bytes, not the initial word's bytes.
        (0xff, 1, 0x44332211, 0x44332201),
        (0xff00, 0x200, 0x44332211, 0x44330211),
        (0xffff0000, 0xabcd0000, 0x44332211, 0xabcd2211),
        (u32::MAX, 0xdeadbeef, 0x44332211, 0xdeadbeef),
    ] {
        let mut cpu = Cpu::new(&words);
        cpu.memory.push((0x1000, vec![0xa5a5a5a5]));
        cpu.cas_interference = Some((0x1000, competing));
        cpu.call(
            function,
            &[
                Value::Int(0x1000),
                Value::Int(value.into()),
                Value::Int(mask.into()),
            ],
        );
        assert_eq!(cpu.read32(0x1000), expected, "mask={mask:#x}");
        assert!(cpu.cas_interference.is_none());
    }
}
