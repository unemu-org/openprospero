// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! A thin layer over `rspirv`'s builder: the types the recompiler uses, cached constants,
//! module-scope variables, capabilities on demand, and one-line forms of the instructions.

use std::collections::{BTreeSet, HashMap};

use rspirv::dr::{Builder, InsertPoint, Instruction, Operand};
use rspirv::spirv::{self, Capability, Op, StorageClass, Word};

/// GLSL.std.450 instruction numbers this crate uses.
pub mod glsl {
    /// FindILsb.
    pub const FIND_I_LSB: u32 = 73;
    /// FindUMsb.
    pub const FIND_U_MSB: u32 = 75;
    /// RoundEven.
    pub const ROUND_EVEN: u32 = 2;
    /// Trunc.
    pub const TRUNC: u32 = 3;
    /// Floor.
    pub const FLOOR: u32 = 8;
    /// Ceil.
    pub const CEIL: u32 = 9;
    /// Sin.
    pub const SIN: u32 = 13;
    /// Cos.
    pub const COS: u32 = 14;
    /// Exp2.
    pub const EXP2: u32 = 29;
    /// Log2.
    pub const LOG2: u32 = 30;
    /// Sqrt.
    pub const SQRT: u32 = 31;
    /// Fma.
    pub const FMA: u32 = 50;
    /// UMin.
    pub const U_MIN: u32 = 38;
    /// UMax.
    pub const U_MAX: u32 = 41;
    /// FClamp.
    pub const FCLAMP: u32 = 43;
}

/// The types every module has.
#[derive(Debug, Clone, Copy)]
pub struct Types {
    /// `void`.
    pub void: Word,
    /// `bool`.
    pub bool: Word,
    /// `u32`.
    pub u32: Word,
    /// `i32`.
    pub i32: Word,
    /// `f32`.
    pub f32: Word,
    /// `u64`, 0 until [`Spv::u64`] declares it (with `Int64`).
    u64: Word,
    /// `uvec2`.
    pub uvec2: Word,
}

/// The module under construction.
pub struct Spv {
    /// Arithmetic policy for this module, including host ABI float helpers.
    pub float_mode: crate::FloatMode,
    /// Static lowering counters, discarded with an unsuccessful attempt.
    pub shape: crate::shape::LoweringShape,
    /// The builder. Host ABIs use it directly for their own declarations.
    pub b: Builder,
    /// The common types.
    pub t: Types,
    /// The GLSL.std.450 import.
    pub glsl: Word,
    consts: HashMap<(Word, u64), Word>,
    caps: BTreeSet<u32>,
    /// `PhysicalStorageBuffer` pointers to `u32` and `u64` (0 until [`Spv::physical`]).
    psb: (Word, Word),
    helpers: HashMap<(String, Word, Vec<Word>), Word>,
    pure_calls: HashMap<(usize, Word, String, Vec<Word>), Word>,
    u32_values: HashMap<Word, u32>,
    known_bits: HashMap<Word, (u32, u32)>,
    positive_ranges: HashMap<Word, (f32, f32)>,
}

type R<T> = Result<T, rspirv::dr::Error>;

impl Default for Spv {
    fn default() -> Self {
        Self::new()
    }
}

impl Spv {
    /// A SPIR-V 1.3 (Vulkan 1.1) module, logical addressing, GLSL450 memory model, the
    /// `Shader` capability.
    pub fn new() -> Self {
        let mut b = Builder::new();
        b.set_version(1, 3);
        b.capability(Capability::Shader);
        let glsl = b.ext_inst_import("GLSL.std.450");
        b.memory_model(spirv::AddressingModel::Logical, spirv::MemoryModel::GLSL450);
        let t = Types {
            void: b.type_void(),
            bool: b.type_bool(),
            u32: b.type_int(32, 0),
            i32: b.type_int(32, 1),
            f32: b.type_float(32, None),
            u64: 0,
            uvec2: 0,
        };
        let uvec2 = b.type_vector(t.u32, 2);
        let mut caps = BTreeSet::new();
        caps.insert(Capability::Shader as u32);
        Spv {
            float_mode: crate::FloatMode::Exact,
            shape: Default::default(),
            b,
            t: Types { uvec2, ..t },
            glsl,
            consts: HashMap::new(),
            caps,
            psb: (0, 0),
            helpers: HashMap::new(),
            pure_calls: HashMap::new(),
            u32_values: HashMap::new(),
            known_bits: HashMap::new(),
            positive_ranges: HashMap::new(),
        }
    }

    /// Call a module-local helper without cloning its body at each use. The
    /// emitter may use arguments, constants and module-scope variables, never
    /// caller-local IDs. Names and complete type signatures identify helpers;
    /// emitters must not recursively request the helper they are defining.
    pub fn helper<E: From<rspirv::dr::Error>>(
        &mut self,
        name: &str,
        result: Word,
        args: &[(Word, Word)],
        emit: impl FnOnce(&mut Self, &[Word]) -> Result<Word, E>,
    ) -> Result<Word, E> {
        let types: Vec<_> = args.iter().map(|&(ty, _)| ty).collect();
        let key = (name.to_owned(), result, types.clone());
        let id = if let Some(&id) = self.helpers.get(&key) {
            id
        } else {
            let function = self.b.selected_function();
            let block = self.b.selected_block();
            self.b.select_function(None)?;
            let ty = self.b.type_function(result, types.iter().copied());
            let id =
                self.b
                    .begin_function(result, None, spirv::FunctionControl::DONT_INLINE, ty)?;
            let parameters = types
                .into_iter()
                .map(|ty| self.b.function_parameter(ty))
                .collect::<R<Vec<_>>>()?;
            self.b.name(id, name);
            self.b.begin_block(None)?;
            let value = emit(self, &parameters)?;
            self.b.ret_value(value)?;
            self.b.end_function()?;
            self.b.select_function(function)?;
            self.b.select_block(block)?;
            self.helpers.insert(key, id);
            id
        };
        Ok(self
            .b
            .function_call(result, None, id, args.iter().map(|&(_, v)| v))?)
    }

    /// Pure u32 helpers retain the exact RNE/FTZ/NaN arithmetic while avoiding
    /// a separate large expression tree at every software texture tap.
    pub(crate) fn u32_helper(
        &mut self,
        name: &str,
        args: &[Word],
        emit: impl FnOnce(&mut Self, &[Word]) -> R<Word>,
    ) -> R<Word> {
        let args: Vec<_> = args.iter().map(|&v| (self.t.u32, v)).collect();
        self.helper(name, self.t.u32, &args, emit)
    }

    /// Reuse a pure arithmetic call for identical SSA operands in a block.
    /// A block-local key guarantees dominance even across helper emission,
    /// guest register writes and sibling branches. Never use for memory/ABI calls.
    pub(crate) fn pure_u32_helper(
        &mut self,
        name: &str,
        args: &[Word],
        emit: impl FnOnce(&mut Self, &[Word]) -> R<Word>,
    ) -> R<Word> {
        let key = (
            self.b.selected_function().unwrap(),
            self.label(),
            name.to_owned(),
            args.to_vec(),
        );
        if let Some(&value) = self.pure_calls.get(&key) {
            return Ok(value);
        }
        let value = self.u32_helper(name, args, emit)?;
        self.pure_calls.insert(key, value);
        Ok(value)
    }

    /// Guest memory through device addresses (port 8d): the
    /// `PhysicalStorageBufferAddresses` capability, `SPV_KHR_physical_storage_buffer`, the
    /// `PhysicalStorageBuffer64` addressing model; returns the pointer types to `u32` and
    /// `u64`.
    pub fn physical(&mut self) -> (Word, Word) {
        if self.psb.0 == 0 {
            self.need(Capability::PhysicalStorageBufferAddresses);
            self.b.extension("SPV_KHR_physical_storage_buffer");
            self.b.memory_model(
                spirv::AddressingModel::PhysicalStorageBuffer64,
                spirv::MemoryModel::GLSL450,
            );
            let (u32, u64) = (self.t.u32, self.u64());
            let p32 = self
                .b
                .type_pointer(None, StorageClass::PhysicalStorageBuffer, u32);
            let p64 = self
                .b
                .type_pointer(None, StorageClass::PhysicalStorageBuffer, u64);
            self.psb = (p32, p64);
        }
        self.psb
    }

    /// The `u32` at device address `addr` (u64, 4-byte aligned).
    pub fn load_u32_at(&mut self, addr: Word) -> R<Word> {
        let (p32, _) = self.physical();
        let p = self.op1(Op::ConvertUToPtr, p32, addr)?;
        let u32 = self.t.u32;
        self.b.load(
            u32,
            None,
            p,
            Some(spirv::MemoryAccess::ALIGNED),
            [Operand::LiteralBit32(4)],
        )
    }

    /// The `u64` at device address `addr` (u64, 8-byte aligned).
    pub fn load_u64_at(&mut self, addr: Word) -> R<Word> {
        let (_, p64) = self.physical();
        let p = self.op1(Op::ConvertUToPtr, p64, addr)?;
        let u64 = self.u64();
        self.b.load(
            u64,
            None,
            p,
            Some(spirv::MemoryAccess::ALIGNED),
            [Operand::LiteralBit32(8)],
        )
    }

    /// Store `v` (u32) at device address `addr` (u64, 4-byte aligned).
    pub fn store_u32_at(&mut self, addr: Word, v: Word) -> R<()> {
        let (p32, _) = self.physical();
        let p = self.op1(Op::ConvertUToPtr, p32, addr)?;
        self.b.store(
            p,
            v,
            Some(spirv::MemoryAccess::ALIGNED),
            [Operand::LiteralBit32(4)],
        )
    }

    /// Replace the bytes `mask` (u32) of the word at device address `addr` with those of
    /// `v`, atomically per operation (`OpAtomicAnd` then `OpAtomicOr`, device scope,
    /// relaxed): two invocations writing other bytes of the word do not undo each other.
    pub fn store_bytes_at(&mut self, addr: Word, v: Word, mask: Word) -> R<()> {
        let (p32, _) = self.physical();
        let p = self.op1(Op::ConvertUToPtr, p32, addr)?;
        let u32 = self.t.u32;
        let scope = self.u32c(spirv::Scope::Device as u32);
        let sem = self.u32c(0);
        let keep = self.not(u32, mask)?;
        self.b.atomic_and(u32, None, p, scope, sem, keep)?;
        let set = self.and(u32, v, mask)?;
        self.b.atomic_or(u32, None, p, scope, sem, set)?;
        Ok(())
    }

    /// Indivisibly replace `mask` bits of a physical u32 with those of `v`.
    /// Retry the whole-word CAS using the observed word, preserving every other
    /// byte even when another invocation updates it between the load and CAS.
    /// All writers sharing this word must use atomic replacement (also for a
    /// full-word mask), rather than mixing these operations with plain stores.
    pub fn replace_bytes_at(&mut self, addr: Word, v: Word, mask: Word) -> R<()> {
        let u32 = self.t.u32;
        let wide = self.u64();
        self.helper(
            "replace_bytes_at",
            u32,
            &[(wide, addr), (u32, v), (u32, mask)],
            |s, args| {
                let (p32, _) = s.physical();
                let p = s.op1(Op::ConvertUToPtr, p32, args[0])?;
                let scope = s.u32c(spirv::Scope::Device as u32);
                let sem = s.u32c(0);
                let keep = s.not(u32, args[2])?;
                let set = s.and(u32, args[1], args[2])?;
                let initial = s.b.atomic_load(u32, None, p, scope, sem)?;
                let entry = s.label();
                let (header, cont, done) = (s.b.id(), s.b.id(), s.b.id());
                let observed = s.b.id();
                s.b.branch(header)?;
                s.b.begin_block(Some(header))?;
                let old = s.b.phi(u32, None, [(initial, entry), (observed, cont)])?;
                let kept = s.and(u32, old, keep)?;
                let new = s.or(u32, kept, set)?;
                s.b.atomic_compare_exchange(u32, Some(observed), p, scope, sem, sem, new, old)?;
                let success = s.cmp(Op::IEqual, observed, old)?;
                s.b.loop_merge(done, cont, spirv::LoopControl::DONT_UNROLL, [])?;
                s.b.branch_conditional(success, done, cont, [])?;
                s.b.begin_block(Some(cont))?;
                s.b.branch(header)?;
                s.b.begin_block(Some(done))?;
                Ok(observed)
            },
        )?;
        Ok(())
    }

    /// Declare `cap` once.
    pub fn need(&mut self, cap: Capability) {
        if self.caps.insert(cap as u32) {
            self.b.capability(cap);
        }
    }

    /// `u64`, declaring `Int64` and the type on first use.
    pub fn u64(&mut self) -> Word {
        if self.t.u64 == 0 {
            self.need(Capability::Int64);
            self.t.u64 = self.b.type_int(64, 0);
        }
        self.t.u64
    }

    fn constant(&mut self, ty: Word, v: u64, wide: bool) -> Word {
        if let Some(&id) = self.consts.get(&(ty, v)) {
            return id;
        }
        let id = if wide {
            self.b.constant_bit64(ty, v)
        } else {
            self.b.constant_bit32(ty, v as u32)
        };
        self.consts.insert((ty, v), id);
        id
    }

    /// A `u32` constant.
    pub fn u32c(&mut self, v: u32) -> Word {
        let t = self.t.u32;
        let id = self.constant(t, u64::from(v), false);
        self.u32_values.insert(id, v);
        id
    }

    fn bits(&self, id: Word) -> (u32, u32) {
        self.u32_values.get(&id).map_or_else(
            || self.known_bits.get(&id).copied().unwrap_or_default(),
            |&v| (v, !v),
        )
    }

    pub(crate) fn known_u32(&self, id: Word) -> Option<u32> {
        let (ones, zeros) = self.bits(id);
        (ones | zeros == u32::MAX).then_some(ones)
    }

    /// Bounds on positive, finite normal f32 bit patterns. Unknown SSA values
    /// have no facts; constants and integer masks need no control-flow inference.
    pub(crate) fn positive_range(&self, id: Word) -> Option<(f32, f32)> {
        if let Some(&range) = self.positive_ranges.get(&id) {
            return Some(range);
        }
        let (ones, zeros) = self.bits(id);
        let hi = !zeros;
        (ones >= 0x0080_0000 && hi < 0x7f80_0000)
            .then(|| (f32::from_bits(ones), f32::from_bits(hi)))
    }

    pub(crate) fn record_positive_range(&mut self, id: Word, range: (f32, f32)) {
        self.positive_ranges.insert(id, range);
    }

    /// An `i32` constant.
    pub fn i32c(&mut self, v: i32) -> Word {
        let t = self.t.i32;
        self.constant(t, u64::from(v as u32), false)
    }

    /// A `u64` constant.
    pub fn u64c(&mut self, v: u64) -> Word {
        let t = self.u64();
        self.constant(t, v, true)
    }

    /// An `f32` constant from its bits.
    pub fn f32c(&mut self, bits: u32) -> Word {
        let t = self.t.f32;
        self.constant(t, u64::from(bits), false)
    }

    /// A `bool` constant.
    pub fn boolc(&mut self, v: bool) -> Word {
        let key = (self.t.bool, u64::from(v));
        if let Some(&id) = self.consts.get(&key) {
            return id;
        }
        let id = if v {
            self.b.constant_true(self.t.bool)
        } else {
            self.b.constant_false(self.t.bool)
        };
        self.consts.insert(key, id);
        id
    }

    /// A module-scope variable of type `ty` in `sc`; returns the variable.
    pub fn global(&mut self, ty: Word, sc: StorageClass) -> Word {
        let ptr = self.b.type_pointer(None, sc, ty);
        let id = self.b.id();
        self.b
            .module_mut()
            .types_global_values
            .push(Instruction::new(
                Op::Variable,
                Some(ptr),
                Some(id),
                vec![Operand::StorageClass(sc)],
            ));
        id
    }

    /// A module-scope variable of type `ty` in `sc` with an initial value.
    pub fn global_init(&mut self, ty: Word, sc: StorageClass, init: Word) -> Word {
        let ptr = self.b.type_pointer(None, sc, ty);
        let id = self.b.id();
        self.b
            .module_mut()
            .types_global_values
            .push(Instruction::new(
                Op::Variable,
                Some(ptr),
                Some(id),
                vec![Operand::StorageClass(sc), Operand::IdRef(init)],
            ));
        id
    }

    /// Run `f` in a block that runs only when `cond` holds (a structured selection).
    pub fn when(&mut self, cond: Word, f: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        let (then, merge) = (self.b.id(), self.b.id());
        self.b
            .selection_merge(merge, spirv::SelectionControl::NONE)?;
        self.b.branch_conditional(cond, then, merge, [])?;
        self.b.begin_block(Some(then))?;
        f(self)?;
        self.b.branch(merge)?;
        self.b.begin_block(Some(merge))?;
        Ok(())
    }

    fn emit(&mut self, op: Op, ty: Option<Word>, ops: Vec<Operand>) -> R<Word> {
        let id = self.b.id();
        let inst = Instruction::new(op, ty, ty.map(|_| id), ops);
        self.b.insert_into_block(InsertPoint::End, inst)?;
        Ok(id)
    }

    /// A one-operand instruction.
    pub fn op1(&mut self, op: Op, ty: Word, a: Word) -> R<Word> {
        self.emit(op, Some(ty), vec![Operand::IdRef(a)])
    }

    /// A two-operand instruction.
    pub fn op2(&mut self, op: Op, ty: Word, a: Word, b: Word) -> R<Word> {
        let id = self.emit(op, Some(ty), vec![Operand::IdRef(a), Operand::IdRef(b)])?;
        if ty == self.t.u32 && matches!(op, Op::BitwiseAnd | Op::BitwiseOr) {
            let ((ao, az), (bo, bz)) = (self.bits(a), self.bits(b));
            let bits = if op == Op::BitwiseAnd {
                (ao & bo, az | bz)
            } else {
                (ao | bo, az & bz)
            };
            self.known_bits.insert(id, bits);
        }
        Ok(id)
    }

    /// `OpSelect`.
    pub fn select(&mut self, ty: Word, c: Word, a: Word, b: Word) -> R<Word> {
        self.emit(
            Op::Select,
            Some(ty),
            vec![Operand::IdRef(c), Operand::IdRef(a), Operand::IdRef(b)],
        )
    }

    /// `OpLoad` of a `u32`-typed or other pointer.
    pub fn load(&mut self, ty: Word, ptr: Word) -> R<Word> {
        self.emit(Op::Load, Some(ty), vec![Operand::IdRef(ptr)])
    }

    /// `OpStore`.
    pub fn store(&mut self, ptr: Word, v: Word) -> R<()> {
        self.b.store(ptr, v, None, [])
    }

    /// The label of the selected block.
    pub fn label(&self) -> Word {
        let f = self.b.selected_function().expect("inside a function");
        let blk = self.b.selected_block().expect("inside a block");
        self.b.module_ref().functions[f].blocks[blk]
            .label
            .as_ref()
            .and_then(|l| l.result_id)
            .expect("labelled block")
    }

    /// `cond ? slow() : fast` where `slow` is emitted in a block that runs only when
    /// `cond` holds (a structured selection), so a rare slow path costs little.
    pub fn guarded(
        &mut self,
        ty: Word,
        cond: Word,
        fast: Word,
        slow: impl FnOnce(&mut Self) -> R<Word>,
    ) -> R<Word> {
        let head = self.label();
        let (then, merge) = (self.b.id(), self.b.id());
        self.b
            .selection_merge(merge, spirv::SelectionControl::NONE)?;
        self.b.branch_conditional(cond, then, merge, [])?;
        self.b.begin_block(Some(then))?;
        let v = slow(self)?;
        let tail = self.label();
        self.b.branch(merge)?;
        self.b.begin_block(Some(merge))?;
        self.b.phi(ty, None, [(v, tail), (fast, head)])
    }

    /// A GLSL.std.450 instruction.
    pub fn ext(&mut self, ty: Word, inst: u32, args: &[Word]) -> R<Word> {
        let g = self.glsl;
        self.b
            .ext_inst(ty, None, g, inst, args.iter().map(|a| Operand::IdRef(*a)))
    }

    /// `OpAccessChain` with constant or computed indices.
    pub fn chain(&mut self, ptr_ty: Word, base: Word, idx: &[Word]) -> R<Word> {
        self.b.access_chain(ptr_ty, None, base, idx.iter().copied())
    }

    // ---- integer helpers -----------------------------------------------------------

    /// `a + b` (wrapping).
    pub fn add(&mut self, ty: Word, a: Word, b: Word) -> R<Word> {
        self.op2(Op::IAdd, ty, a, b)
    }
    /// `a - b` (wrapping).
    pub fn sub(&mut self, ty: Word, a: Word, b: Word) -> R<Word> {
        self.op2(Op::ISub, ty, a, b)
    }
    /// `a & b`.
    pub fn and(&mut self, ty: Word, a: Word, b: Word) -> R<Word> {
        self.op2(Op::BitwiseAnd, ty, a, b)
    }
    /// `a | b`.
    pub fn or(&mut self, ty: Word, a: Word, b: Word) -> R<Word> {
        self.op2(Op::BitwiseOr, ty, a, b)
    }
    /// `a ^ b`.
    pub fn xor(&mut self, ty: Word, a: Word, b: Word) -> R<Word> {
        self.op2(Op::BitwiseXor, ty, a, b)
    }
    /// `!a`.
    pub fn not(&mut self, ty: Word, a: Word) -> R<Word> {
        self.op1(Op::Not, ty, a)
    }
    /// `a << s`; `s` must be below the width.
    pub fn shl(&mut self, ty: Word, a: Word, s: Word) -> R<Word> {
        self.op2(Op::ShiftLeftLogical, ty, a, s)
    }
    /// `a >> s` (logical); `s` must be below the width.
    pub fn shr(&mut self, ty: Word, a: Word, s: Word) -> R<Word> {
        self.op2(Op::ShiftRightLogical, ty, a, s)
    }
    /// `a >> s` (arithmetic); `s` must be below the width.
    pub fn sar(&mut self, ty: Word, a: Word, s: Word) -> R<Word> {
        self.op2(Op::ShiftRightArithmetic, ty, a, s)
    }
    /// A comparison producing `bool`.
    pub fn cmp(&mut self, op: Op, a: Word, b: Word) -> R<Word> {
        let t = self.t.bool;
        self.op2(op, t, a, b)
    }
    /// `x != 0` for a `u32`.
    pub fn nz(&mut self, x: Word) -> R<Word> {
        let z = self.u32c(0);
        self.cmp(Op::INotEqual, x, z)
    }
    /// `x != 0` for a `u64`.
    pub fn nz64(&mut self, x: Word) -> R<Word> {
        let z = self.u64c(0);
        self.cmp(Op::INotEqual, x, z)
    }
    /// A `bool` as `u32` 0 or 1.
    pub fn bit(&mut self, c: Word) -> R<Word> {
        let (one, zero, t) = (self.u32c(1), self.u32c(0), self.t.u32);
        self.select(t, c, one, zero)
    }
    /// `lo | hi << 32`.
    pub fn pack(&mut self, lo: Word, hi: Word) -> R<Word> {
        let (v2, u64) = (self.t.uvec2, self.u64());
        let v = self.b.composite_construct(v2, None, [lo, hi])?;
        self.op1(Op::Bitcast, u64, v)
    }
    /// The two halves (lo, hi) of a `u64`.
    pub fn split(&mut self, x: Word) -> R<(Word, Word)> {
        let (v2, u32) = (self.t.uvec2, self.t.u32);
        let v = self.op1(Op::Bitcast, v2, x)?;
        let lo = self.b.composite_extract(u32, None, v, [0])?;
        let hi = self.b.composite_extract(u32, None, v, [1])?;
        Ok((lo, hi))
    }
    /// A `u32` reinterpreted as `i32`, and back.
    pub fn as_i32(&mut self, x: Word) -> R<Word> {
        let t = self.t.i32;
        self.op1(Op::Bitcast, t, x)
    }
    /// An `i32` reinterpreted as `u32`.
    pub fn as_u32(&mut self, x: Word) -> R<Word> {
        let t = self.t.u32;
        self.op1(Op::Bitcast, t, x)
    }
}
