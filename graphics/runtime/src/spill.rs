// SPDX-License-Identifier: BSD-2-Clause
//! Pipeline compiler fallback: replace uninitialized private scalar variables with
//! an array indexed through the ABI's runtime-zero push word. No arithmetic changes.
use opgpu_gcn_spirv::rspirv::{
    self,
    binary::Assemble,
    dr::{Instruction, Operand},
    spirv::{Op, StorageClass},
};
pub fn register_array(words: &[u32]) -> Result<Vec<u32>, String> {
    let mut m = rspirv::dr::load_words(words).map_err(|e| e.to_string())?;
    let mut next = m.header.as_ref().unwrap().bound;
    let mut id = || {
        let v = next;
        next += 1;
        v
    };
    let u32_ty = m
        .types_global_values
        .iter()
        .find(|i| {
            i.class.opcode == Op::TypeInt
                && i.operands == [Operand::LiteralBit32(32), Operand::LiteralBit32(0)]
        })
        .and_then(|i| i.result_id)
        .ok_or("spill u32 type")?;
    // No Private u32 pointer type means no register variable to spill (the
    // host-built null-PS fragment stage, shader::null_fragment).
    let Some(ptr) = m
        .types_global_values
        .iter()
        .find(|i| {
            i.class.opcode == Op::TypePointer
                && i.operands
                    == [
                        Operand::StorageClass(StorageClass::Private),
                        Operand::IdRef(u32_ty),
                    ]
        })
        .and_then(|i| i.result_id)
    else {
        return Ok(words.to_vec());
    };
    let vars: Vec<_> = m
        .types_global_values
        .iter()
        .filter(|i| {
            i.class.opcode == Op::Variable
                && i.result_type == Some(ptr)
                && i.operands == [Operand::StorageClass(StorageClass::Private)]
        })
        .filter_map(|i| i.result_id)
        .collect();
    if vars.is_empty() {
        return Ok(words.to_vec());
    }
    let mut constants = Vec::new();
    for n in 0..vars.len() {
        let c = id();
        constants.push(c);
        m.types_global_values.push(Instruction::new(
            Op::Constant,
            Some(u32_ty),
            Some(c),
            vec![Operand::LiteralBit32(n as u32)],
        ));
    }
    let len = id();
    let array_ty = id();
    let array_ptr = id();
    let array = id();
    m.types_global_values.push(Instruction::new(
        Op::Constant,
        Some(u32_ty),
        Some(len),
        vec![Operand::LiteralBit32(vars.len() as u32)],
    ));
    m.types_global_values.push(Instruction::new(
        Op::TypeArray,
        None,
        Some(array_ty),
        vec![Operand::IdRef(u32_ty), Operand::IdRef(len)],
    ));
    m.types_global_values.push(Instruction::new(
        Op::TypePointer,
        None,
        Some(array_ptr),
        vec![
            Operand::StorageClass(StorageClass::Private),
            Operand::IdRef(array_ty),
        ],
    ));
    m.types_global_values.push(Instruction::new(
        Op::Variable,
        Some(array_ptr),
        Some(array),
        vec![Operand::StorageClass(StorageClass::Private)],
    ));
    m.types_global_values
        .retain(|i| i.result_id.is_none_or(|v| !vars.contains(&v)));
    // Locate the graphics ABI's PushConstant block and pointer-to-u32 type.
    let push = m
        .types_global_values
        .iter()
        .find(|i| {
            i.class.opcode == Op::Variable
                && i.operands == [Operand::StorageClass(StorageClass::PushConstant)]
        })
        .and_then(|i| i.result_id)
        .ok_or("spill ABI push")?;
    let push_ptr = id();
    let eight = id();
    m.types_global_values.push(Instruction::new(
        Op::TypePointer,
        None,
        Some(push_ptr),
        vec![
            Operand::StorageClass(StorageClass::PushConstant),
            Operand::IdRef(u32_ty),
        ],
    ));
    m.types_global_values.push(Instruction::new(
        Op::Constant,
        Some(u32_ty),
        Some(eight),
        vec![Operand::LiteralBit32(8)],
    ));
    for f in &mut m.functions {
        for b in &mut f.blocks {
            let old = std::mem::take(&mut b.instructions);
            for mut inst in old {
                let operand = if matches!(inst.class.opcode, Op::Load | Op::Store) {
                    Some(0)
                } else {
                    None
                };
                if let Some(pos) = operand {
                    if let Some(Operand::IdRef(v)) = inst.operands.get(pos) {
                        if let Some(slot) = vars.iter().position(|x| x == v) {
                            let zp = id();
                            let zero = id();
                            let index = id();
                            let p = id();
                            b.instructions.push(Instruction::new(
                                Op::AccessChain,
                                Some(push_ptr),
                                Some(zp),
                                vec![Operand::IdRef(push), Operand::IdRef(eight)],
                            ));
                            b.instructions.push(Instruction::new(
                                Op::Load,
                                Some(u32_ty),
                                Some(zero),
                                vec![Operand::IdRef(zp)],
                            ));
                            b.instructions.push(Instruction::new(
                                Op::BitwiseXor,
                                Some(u32_ty),
                                Some(index),
                                vec![Operand::IdRef(constants[slot]), Operand::IdRef(zero)],
                            ));
                            b.instructions.push(Instruction::new(
                                Op::AccessChain,
                                Some(ptr),
                                Some(p),
                                vec![Operand::IdRef(array), Operand::IdRef(index)],
                            ));
                            inst.operands[pos] = Operand::IdRef(p);
                        }
                    }
                }
                b.instructions.push(inst);
            }
        }
    }
    m.header.as_mut().unwrap().bound = next;
    Ok(m.assemble())
}
