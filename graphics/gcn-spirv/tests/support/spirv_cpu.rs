// SPDX-License-Identifier: BSD-2-Clause
//! Small, strict evaluator for emitted integer memory/control-flow regressions.
//! It executes the module, not a second implementation of buffer translation.
#![allow(dead_code)]
use opgpu_gcn_spirv::rspirv::{
    dr::{load_words, Module, Operand},
    spirv::{Op, StorageClass, Word},
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(u64),
    Composite(Vec<Value>),
    Pointer(Word, Vec<usize>),
    Physical(u64),
}
impl Value {
    pub fn int(&self) -> u64 {
        match self {
            Self::Int(x) => *x,
            _ => panic!("expected integer: {self:?}"),
        }
    }
    pub fn words(words: &[u32]) -> Self {
        Self::Composite(words.iter().map(|&x| Self::Int(x.into())).collect())
    }
    pub fn at(&self, indices: &[usize]) -> &Self {
        if indices.is_empty() {
            return self;
        }
        match self {
            Self::Composite(v) => v[indices[0]].at(&indices[1..]),
            _ => panic!("index {self:?}"),
        }
    }
    fn at_mut(&mut self, indices: &[usize]) -> &mut Self {
        if indices.is_empty() {
            return self;
        }
        match self {
            Self::Composite(v) => v[indices[0]].at_mut(&indices[1..]),
            _ => panic!("index {self:?}"),
        }
    }
}
// Native f32 operations for authored geometry and float-lowering regressions.
// Buffer number conversions and exact quotient tests execute their integer lowering.
fn float_binary(op: Op, a: Value, b: Value, flush_results: bool) -> Value {
    match (a, b) {
        (Value::Composite(a), Value::Composite(b)) => Value::Composite(
            a.into_iter()
                .zip(b)
                .map(|(a, b)| float_binary(op, a, b, flush_results))
                .collect(),
        ),
        (Value::Int(a), Value::Int(b)) => {
            let (a, b) = (f32::from_bits(a as u32), f32::from_bits(b as u32));
            let result = match op {
                Op::FAdd => a + b,
                Op::FSub => a - b,
                Op::FMul => a * b,
                Op::FDiv => a / b,
                _ => unreachable!(),
            };
            let bits = if flush_results && result.is_subnormal() {
                result.to_bits() & 0x8000_0000
            } else {
                result.to_bits()
            };
            Value::Int(u64::from(bits))
        }
        _ => panic!("float operand shape"),
    }
}
fn integer_lanes(op: Op, a: Value, b: Value) -> Value {
    match (a, b) {
        (Value::Composite(a), Value::Composite(b)) => Value::Composite(
            a.into_iter()
                .zip(b)
                .map(|(a, b)| integer_lanes(op, a, b))
                .collect(),
        ),
        (Value::Int(a), Value::Int(b)) => Value::Int(match op {
            Op::BitwiseAnd => a & b,
            Op::UGreaterThan => u64::from(a > b),
            Op::ULessThan => u64::from(a < b),
            _ => panic!("unsupported integer lane operation {op:?}"),
        }),
        _ => panic!("integer operand shape"),
    }
}
fn select(condition: Value, yes: Value, no: Value) -> Value {
    match (condition, yes, no) {
        (Value::Composite(c), Value::Composite(y), Value::Composite(n)) => Value::Composite(
            c.into_iter()
                .zip(y)
                .zip(n)
                .map(|((c, y), n)| select(c, y, n))
                .collect(),
        ),
        (c, y, n) => {
            if c.int() != 0 {
                y
            } else {
                n
            }
        }
    }
}

fn id(o: &Operand) -> Word {
    match o {
        Operand::IdRef(x) => *x,
        _ => panic!("ID: {o:?}"),
    }
}
fn literal(o: &Operand) -> usize {
    match o {
        Operand::LiteralBit32(x) | Operand::LiteralExtInstInteger(x) => *x as usize,
        _ => panic!("literal: {o:?}"),
    }
}

pub struct Cpu {
    pub module: Module,
    constants: BTreeMap<Word, Value>,
    pub variables: BTreeMap<Word, Value>,
    pub memory: Vec<(u64, Vec<u32>)>,
    pub reads: Vec<u64>,
    pub atomics: Vec<(u64, u32)>,
    pub killed: bool,
    /// Model a host that flushes native float arithmetic results to signed zero.
    pub flush_float_results: bool,
    /// One competing physical-word write immediately before the next CAS.
    pub cas_interference: Option<(u64, u32)>,
    steps: usize,
}
impl Cpu {
    pub fn new(words: &[u32]) -> Self {
        let mut cpu = Self {
            module: load_words(words).unwrap(),
            constants: BTreeMap::new(),
            variables: BTreeMap::new(),
            memory: vec![],
            reads: vec![],
            atomics: vec![],
            killed: false,
            flush_float_results: false,
            cas_interference: None,
            steps: 0,
        };
        for i in cpu.module.types_global_values.clone() {
            let Some(r) = i.result_id else { continue };
            let value = match i.class.opcode {
                Op::Constant => Some(Value::Int(match i.operands[0] {
                    Operand::LiteralBit32(x) => x.into(),
                    Operand::LiteralBit64(x) => x,
                    _ => panic!("constant"),
                })),
                Op::ConstantTrue => Some(Value::Int(1)),
                Op::ConstantFalse => Some(Value::Int(0)),
                Op::ConstantNull => Some(cpu.zero(i.result_type.unwrap())),
                Op::ConstantComposite => Some(Value::Composite(
                    i.operands
                        .iter()
                        .map(|o| cpu.constants[&id(o)].clone())
                        .collect(),
                )),
                Op::Variable => {
                    let ty = cpu.definition(i.result_type.unwrap());
                    let value = i
                        .operands
                        .get(1)
                        .map(|o| cpu.constants[&id(o)].clone())
                        .unwrap_or_else(|| cpu.zero(id(&ty.operands[1])));
                    cpu.variables.insert(r, value);
                    Some(Value::Pointer(r, vec![]))
                }
                _ => None,
            };
            if let Some(value) = value {
                cpu.constants.insert(r, value);
            }
        }
        cpu
    }
    fn definition(&self, ty: Word) -> &opgpu_gcn_spirv::rspirv::dr::Instruction {
        self.module
            .types_global_values
            .iter()
            .find(|i| i.result_id == Some(ty))
            .unwrap()
    }
    fn zero(&self, ty: Word) -> Value {
        let i = self.definition(ty);
        let v = match i.class.opcode {
            Op::TypeStruct => i.operands.iter().map(|o| self.zero(id(o))).collect(),
            Op::TypeArray => vec![
                self.zero(id(&i.operands[0]));
                self.constants[&id(&i.operands[1])].int() as usize
            ],
            Op::TypeVector => vec![self.zero(id(&i.operands[0])); literal(&i.operands[1])],
            Op::TypeRuntimeArray => vec![],
            _ => return Value::Int(0),
        };
        Value::Composite(v)
    }
    pub fn storage(&mut self, class: StorageClass, value: Value) {
        let vars: Vec<_> = self
            .module
            .types_global_values
            .iter()
            .filter(|i| {
                i.class.opcode == Op::Variable && i.operands[0] == Operand::StorageClass(class)
            })
            .filter_map(|i| i.result_id)
            .collect();
        assert_eq!(vars.len(), 1);
        self.variables.insert(vars[0], value);
    }
    pub fn binding(&mut self, binding: u32, words: &[u32]) -> Word {
        let var = self.module.annotations.iter().find_map(|i| match i.operands.as_slice() {
            [Operand::IdRef(var), Operand::Decoration(opgpu_gcn_spirv::rspirv::spirv::Decoration::Binding), Operand::LiteralBit32(b)] if *b == binding => Some(*var), _ => None,
        }).unwrap();
        self.variables
            .insert(var, Value::Composite(vec![Value::words(words)]));
        var
    }
    pub fn read32(&self, at: u64) -> u32 {
        self.memory
            .iter()
            .find_map(|(base, words)| {
                at.checked_sub(*base)
                    .filter(|off| *off % 4 == 0)
                    .and_then(|off| words.get(off as usize / 4).copied())
            })
            .unwrap_or_else(|| panic!("unmapped physical read {at:#x}"))
    }
    fn write32(&mut self, at: u64, value: u32) {
        for (base, words) in &mut self.memory {
            if let Some(off) = at.checked_sub(*base) {
                if off % 4 == 0 {
                    if let Some(word) = words.get_mut(off as usize / 4) {
                        *word = value;
                        return;
                    }
                }
            }
        }
        panic!("unmapped physical write {at:#x}")
    }
    fn load(&mut self, pointer: &Value, ty: Word) -> Value {
        match pointer {
            Value::Pointer(root, indices) => self.variables[root].at(indices).clone(),
            Value::Physical(at) => {
                self.reads.push(*at);
                let lo = u64::from(self.read32(*at));
                let t = self.definition(ty);
                let wide =
                    t.class.opcode == Op::TypeInt && t.operands[0] == Operand::LiteralBit32(64);
                Value::Int(if wide {
                    lo | u64::from(self.read32(at + 4)) << 32
                } else {
                    lo
                })
            }
            _ => panic!("load {pointer:?}"),
        }
    }
    fn store(&mut self, pointer: &Value, value: Value) {
        match pointer {
            Value::Pointer(root, indices) => {
                *self.variables.get_mut(root).unwrap().at_mut(indices) = value
            }
            Value::Physical(at) => self.write32(*at, value.int() as u32),
            _ => panic!("store"),
        }
    }
    pub fn run(&mut self) {
        let main = id(&self.module.entry_points[0].operands[1]);
        self.call(main, &[]);
    }
    pub fn call(&mut self, function: Word, args: &[Value]) -> Value {
        let f = self
            .module
            .functions
            .iter()
            .find(|f| f.def.as_ref().unwrap().result_id == Some(function))
            .unwrap()
            .clone();
        let mut v = self.constants.clone();
        for (p, a) in f.parameters.iter().zip(args) {
            v.insert(p.result_id.unwrap(), a.clone());
        }
        let mut block = &f.blocks[0];
        let mut previous = 0;
        loop {
            let mut next = None;
            // Phi operands are read simultaneously on entry to the block.
            let phis: Vec<_> = block
                .instructions
                .iter()
                .filter(|i| i.class.opcode == Op::Phi)
                .map(|i| {
                    let value = i
                        .operands
                        .chunks_exact(2)
                        .find(|p| id(&p[1]) == previous)
                        .unwrap();
                    (i.result_id.unwrap(), v[&id(&value[0])].clone())
                })
                .collect();
            v.extend(phis);
            for i in &block.instructions {
                self.steps += 1;
                assert!(self.steps < 1_000_000, "execution did not terminate");
                let a = |k: usize| v[&id(&i.operands[k])].int();
                let val = |k: usize| v[&id(&i.operands[k])].clone();
                let int = |x| Some(Value::Int(x));
                let result = match i.class.opcode {
                    Op::Phi
                    | Op::SelectionMerge
                    | Op::LoopMerge
                    | Op::ControlBarrier
                    | Op::MemoryBarrier => None,
                    Op::Return => return Value::Int(0),
                    Op::ReturnValue => return val(0),
                    Op::Kill => {
                        self.killed = true;
                        return Value::Int(0);
                    }
                    Op::Branch => {
                        next = Some(id(&i.operands[0]));
                        break;
                    }
                    Op::BranchConditional => {
                        next = Some(id(&i.operands[if a(0) != 0 { 1 } else { 2 }]));
                        break;
                    }
                    Op::Variable => {
                        let r = i.result_id.unwrap();
                        let ty = id(&self.definition(i.result_type.unwrap()).operands[1]);
                        let init = i
                            .operands
                            .get(1)
                            .map(|o| v[&id(o)].clone())
                            .unwrap_or_else(|| self.zero(ty));
                        self.variables.insert(r, init);
                        Some(Value::Pointer(r, vec![]))
                    }
                    Op::FunctionCall => {
                        let args: Vec<_> =
                            i.operands[1..].iter().map(|o| v[&id(o)].clone()).collect();
                        let result = self.call(id(&i.operands[0]), &args);
                        if self.killed {
                            return result;
                        }
                        Some(result)
                    }
                    Op::CompositeConstruct => Some(Value::Composite(
                        i.operands.iter().map(|o| v[&id(o)].clone()).collect(),
                    )),
                    Op::CompositeExtract => Some(
                        val(0)
                            .at(&i.operands[1..].iter().map(literal).collect::<Vec<_>>())
                            .clone(),
                    ),
                    Op::AccessChain | Op::InBoundsAccessChain => {
                        let Value::Pointer(root, mut indices) = val(0) else {
                            panic!("chain")
                        };
                        indices.extend(i.operands[1..].iter().map(|o| v[&id(o)].int() as usize));
                        Some(Value::Pointer(root, indices))
                    }
                    Op::Load | Op::AtomicLoad => Some(self.load(&val(0), i.result_type.unwrap())),
                    Op::Store => {
                        self.store(&val(0), val(1));
                        None
                    }
                    Op::AtomicOr => {
                        let pointer = val(0);
                        let old = self.load(&pointer, i.result_type.unwrap()).int();
                        let bits = a(3);
                        if let Value::Physical(at) = pointer {
                            self.atomics.push((at, bits as u32));
                        }
                        self.store(&pointer, Value::Int(old | bits));
                        int(old)
                    }
                    Op::AtomicCompareExchange => {
                        let pointer = val(0);
                        if let Some((at, word)) = self.cas_interference {
                            assert_eq!(pointer, Value::Physical(at));
                            self.write32(at, word);
                            self.cas_interference = None;
                        }
                        let old = self.load(&pointer, i.result_type.unwrap()).int();
                        if old == a(5) {
                            self.store(&pointer, val(4));
                        }
                        int(old)
                    }
                    Op::ConvertUToPtr => Some(Value::Physical(a(0))),
                    Op::Bitcast => {
                        let target = self.definition(i.result_type.unwrap());
                        Some(match val(0) {
                            Value::Composite(parts) => {
                                Value::Int(parts[0].int() | parts[1].int() << 32)
                            }
                            Value::Int(x) if target.class.opcode == Op::TypeVector => {
                                Value::Composite(vec![
                                    Value::Int(x & 0xffff_ffff),
                                    Value::Int(x >> 32),
                                ])
                            }
                            x => x,
                        })
                    }
                    Op::UConvert | Op::CopyObject => Some(val(0)),
                    Op::IAdd => int(a(0).wrapping_add(a(1))),
                    Op::ISub => int(a(0).wrapping_sub(a(1))),
                    Op::IMul => int(a(0).wrapping_mul(a(1))),
                    Op::UMulExtended => {
                        let product = (a(0) as u32 as u64) * (a(1) as u32 as u64);
                        Some(Value::words(&[product as u32, (product >> 32) as u32]))
                    }
                    Op::UDiv => int(a(0) / a(1)),
                    Op::UMod => int(a(0) % a(1)),
                    Op::SNegate => int((-(a(0) as u32 as i32 as i64)) as u64),
                    Op::ShiftRightArithmetic => int(((a(0) as u32 as i32) >> a(1)) as u32 as u64),
                    Op::SLessThan => int(u64::from((a(0) as u32 as i32) < (a(1) as u32 as i32))),
                    Op::SGreaterThan => int(u64::from((a(0) as u32 as i32) > (a(1) as u32 as i32))),
                    Op::SLessThanEqual => {
                        int(u64::from((a(0) as u32 as i32) <= (a(1) as u32 as i32)))
                    }
                    Op::SGreaterThanEqual => {
                        int(u64::from((a(0) as u32 as i32) >= (a(1) as u32 as i32)))
                    }
                    Op::ConvertUToF => int(u64::from((a(0) as u32 as f32).to_bits())),
                    Op::ConvertSToF => int(u64::from((a(0) as u32 as i32 as f32).to_bits())),
                    Op::ConvertFToS => int(u64::from(f32::from_bits(a(0) as u32) as i32 as u32)),
                    Op::FNegate => int(a(0) ^ 0x8000_0000),
                    Op::FOrdLessThan => int(u64::from(
                        f32::from_bits(a(0) as u32) < f32::from_bits(a(1) as u32),
                    )),
                    Op::FOrdGreaterThan => int(u64::from(
                        f32::from_bits(a(0) as u32) > f32::from_bits(a(1) as u32),
                    )),
                    Op::FOrdGreaterThanEqual => int(u64::from(
                        f32::from_bits(a(0) as u32) >= f32::from_bits(a(1) as u32),
                    )),
                    Op::FAdd | Op::FSub | Op::FMul | Op::FDiv => Some(float_binary(
                        i.class.opcode,
                        val(0),
                        val(1),
                        self.flush_float_results,
                    )),
                    Op::ExtInst => int(match literal(&i.operands[1]) {
                        // Floor, FMin, FMax, FClamp (operands ordered and not NaN).
                        8 => u64::from(f32::from_bits(a(2) as u32).floor().to_bits()),
                        37 => u64::from(
                            f32::from_bits(a(2) as u32)
                                .min(f32::from_bits(a(3) as u32))
                                .to_bits(),
                        ),
                        40 => u64::from(
                            f32::from_bits(a(2) as u32)
                                .max(f32::from_bits(a(3) as u32))
                                .to_bits(),
                        ),
                        43 => u64::from(
                            f32::from_bits(a(2) as u32)
                                .max(f32::from_bits(a(3) as u32))
                                .min(f32::from_bits(a(4) as u32))
                                .to_bits(),
                        ),
                        38 => a(2).min(a(3)), // UMin
                        39 => ((a(2) as u32 as i32).min(a(3) as u32 as i32)) as u32 as u64,
                        41 => a(2).max(a(3)), // UMax
                        42 => ((a(2) as u32 as i32).max(a(3) as u32 as i32)) as u32 as u64,
                        45 => {
                            ((a(2) as u32 as i32).clamp(a(3) as u32 as i32, a(4) as u32 as i32))
                                as u32 as u64
                        }
                        50 => u64::from(
                            f32::from_bits(a(2) as u32)
                                .mul_add(f32::from_bits(a(3) as u32), f32::from_bits(a(4) as u32))
                                .to_bits(),
                        ),
                        75 => {
                            if a(2) == 0 {
                                u64::from(u32::MAX)
                            } else {
                                u64::from(31 - (a(2) as u32).leading_zeros())
                            }
                        }
                        op => panic!("unsupported GLSL instruction {op}"),
                    }),
                    Op::BitwiseXor => int(a(0) ^ a(1)),
                    Op::BitwiseAnd => Some(integer_lanes(i.class.opcode, val(0), val(1))),
                    Op::LogicalAnd => int(a(0) & a(1)),
                    Op::BitwiseOr | Op::LogicalOr => int(a(0) | a(1)),
                    Op::Not => int(!a(0)),
                    Op::LogicalNot => int(u64::from(a(0) == 0)),
                    Op::ShiftRightLogical => int(a(0).checked_shr(a(1) as u32).unwrap()),
                    Op::ShiftLeftLogical => int(a(0).checked_shl(a(1) as u32).unwrap()),
                    Op::IEqual => int(u64::from(a(0) == a(1))),
                    Op::INotEqual => int(u64::from(a(0) != a(1))),
                    Op::UGreaterThan => Some(integer_lanes(i.class.opcode, val(0), val(1))),
                    Op::UGreaterThanEqual => int(u64::from(a(0) >= a(1))),
                    Op::ULessThan => Some(integer_lanes(i.class.opcode, val(0), val(1))),
                    Op::ULessThanEqual => int(u64::from(a(0) <= a(1))),
                    Op::Select => Some(select(val(0), val(1), val(2))),
                    op => panic!("unsupported emitted instruction {op:?}: {i:?}"),
                };
                if let Some(mut value) = result {
                    if let Some(ty) = i.result_type {
                        let ty = self.definition(ty);
                        if ty.class.opcode == Op::TypeInt
                            && ty.operands[0] == Operand::LiteralBit32(32)
                        {
                            value = Value::Int(value.int() & u64::from(u32::MAX));
                        }
                    }
                    v.insert(i.result_id.unwrap(), value);
                }
            }
            previous = block.label.as_ref().unwrap().result_id.unwrap();
            block = f
                .blocks
                .iter()
                .find(|b| b.label.as_ref().unwrap().result_id == next)
                .unwrap();
        }
    }
}
