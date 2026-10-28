// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Scalar memory (SMRD) and buffers (MUBUF, MTBUF): port 8d, research note
//! `docs/research/port-gcn-spirv-8d.md`.
//!
//! Buffers are addressed at run time, as the hardware does (owner decision O-1): the
//! module reads the V# fields from the SGPRs and computes the address, stride, swizzle and
//! range check itself, case by case as `gcn::interp` (`interp/vmem.rs`). Guest memory is
//! reached word by word through [`HostAbi::mem_word`](crate::HostAbi::mem_word), which turns
//! a guest VA into a device address; [`map_walk`] walks the page table of the research note
//! for an ABI that keeps that layout.
//!
//! Rules (research note docs/research/port-gcn-spirv-8d.md, "Memory invariant"):
//!
//! * R-M1: a load (scalar or vector) that may run after a vector store in the same program
//!   is a named error (`Flow::stored`): the invocations of a wave are not
//!   ordered, so a lane could miss another lane's store, and a scalar load could give the
//!   invocations different values.
//! * R-M2: a vector access happens only in a lane in EXEC (its own exact bit, port 8c).
//! * R-M4: buffer atomics are a named error in this piece.
//! * R-M5 (ASSUMED, named boundary): no two lanes write the same byte.
//! * R-M6 (ASSUMED, named boundary; review A1, round 2 T6): no lane writes a byte another
//!   lane reads with a vector load earlier in the program (the host runs lanes 0-31 and
//!   32-63 of a wave unordered). The test ABI reports it in both directions, whichever
//!   order the host ran the two lanes in: a store of a byte another lane read (WAR), and a
//!   vector load of a byte another lane wrote (RAW: on the host the store ran first).
//! * R-M7 (review A1): in a program with a vector store, a scalar load is followed by a
//!   barrier over the wave ([`crate::HostAbi::wave_barrier`]), so every invocation has the
//!   wave's value before any stores; it must stand outside per-lane control flow and after
//!   no instruction that may stop only some lanes, else a named error.
//!
//! Every access in range of its resource whose word is not mapped (or lacks the
//! permission) reports [`Fault::Memory`] and stops the invocation, as the interpreter stops
//! the wave. A word is translated per access; one walk per instruction when all its words
//! fall in one 16 KiB page is the obvious later optimisation (not done: correctness first).

use opgpu_gcn::decode::{Body, Instruction, SmrdOffset};
use opgpu_gcn::disasm::widths::mem_data;
use opgpu_gcn::Operand;
use rspirv::spirv::{Op, Word};

use crate::abi::{Access, Fault, StateReg};
use crate::regs::{abi, unsupported, CResult, Ctx};
use crate::spv::{glsl, Spv};
use crate::valu::fp::{f16_to_f32, f32_to_f16};

#[cfg(test)]
#[path = "mem_tests.rs"]
mod tests;

type R<T> = Result<T, rspirv::dr::Error>;

/// Page size of the page table (16 KiB, the Orbis page; S07).
pub const PAGE_BITS: u32 = 14;
/// Bits of guest VA the page table covers (the 40-bit GPU address space).
pub const VA_BITS: u32 = 40;
/// Level 1 of the table: one entry per 64 MiB, indexed by `va[39:26]`.
pub const L1_ENTRIES: u64 = 1 << (VA_BITS - 26);
/// Level 2: one entry per page, indexed by `va[25:14]`.
pub const L2_ENTRIES: u64 = 1 << (26 - PAGE_BITS);
/// Page entry bit: the GPU may read the page.
pub const PAGE_READ: u64 = 1;
/// Page entry bit: the GPU may write the page.
pub const PAGE_WRITE: u64 = 2;

/// The device address of the word at guest VA `va` (u64) through the page table at `root`
/// (u64 device address of level 1), or 0.
///
/// Layout (the executor's contract, research note 8d): level 1 has [`L1_ENTRIES`] `u64`
/// entries, each the device address of a level-2 table or 0; level 2 has [`L2_ENTRIES`]
/// `u64` entries, each the device address of a 16 KiB page (16 KiB aligned) with
/// [`PAGE_READ`] and [`PAGE_WRITE`] in bits 0-1 and bits 2-13 zero (ignored), or 0. A VA at or past 2^40 maps nothing.
///
/// The walk has no branch: when level 1 has no entry it reads level 2 at `root` instead (a
/// valid address, as level 1 has more entries than level 2) and discards the result. An
/// entry whose address bits are 0 is no entry, whatever its low bits hold, so a broken
/// table never makes the walk or the access touch device address 0; an entry with a
/// nonzero address must point at a table or page of the layout (the executor's contract:
/// the walk cannot check that).
pub fn map_walk(s: &mut Spv, root: Word, va: Word, write: bool) -> R<Word> {
    walk(s, root, va, write, PAGE_BITS)
}

/// Graphics runtime variant: 4 KiB translation granules admit fragmented host
/// pages without changing guest VM page sizes or permissions. L1 still covers
/// 64 MiB per entry; each L2 has 16384 entries. Frames are 4 KiB aligned.
pub fn map_walk_4k(s: &mut Spv, root: Word, va: Word, write: bool) -> R<Word> {
    walk(s, root, va, write, 12)
}

fn walk(s: &mut Spv, root: Word, va: Word, write: bool, page_bits: u32) -> R<Word> {
    let u64 = s.u64();
    let k = |s: &mut Spv, v: u64| s.u64c(v);
    let k40 = k(s, u64::from(VA_BITS));
    let high = s.shr(u64, va, k40)?;
    let z = k(s, 0);
    let in_va = s.cmp(Op::IEqual, high, z)?;
    let k26 = k(s, 26);
    let i1 = s.shr(u64, va, k26)?;
    let m1 = k(s, L1_ENTRIES - 1);
    let i1 = s.and(u64, i1, m1)?;
    let k3 = k(s, 3);
    let o1 = s.shl(u64, i1, k3)?;
    let a1 = s.add(u64, root, o1)?;
    let e1 = s.load_u64_at(a1)?;
    // Level-1 entries carry no flag bits (the contract: low 3 bits zero); masked anyway
    // (review A5), and the test is of the masked entry (review round 2, B3): an entry with
    // only flag bits is no table, not a table at device address 0.
    let k7 = k(s, 7);
    let m7 = s.not(u64, k7)?;
    let e1 = s.and(u64, e1, m7)?;
    let has1 = s.cmp(Op::INotEqual, e1, z)?;
    let l2 = s.select(u64, has1, e1, root)?;
    let kp = k(s, u64::from(page_bits));
    let i2 = s.shr(u64, va, kp)?;
    let m2 = k(s, (1 << (26 - page_bits)) - 1);
    let i2 = s.and(u64, i2, m2)?;
    let o2 = s.shl(u64, i2, k3)?;
    let a2 = s.add(u64, l2, o2)?;
    let e2 = s.load_u64_at(a2)?;
    let perm = k(s, if write { PAGE_WRITE } else { PAGE_READ });
    let p = s.and(u64, e2, perm)?;
    let allowed = s.cmp(Op::INotEqual, p, z)?;
    let bt = s.t.bool;
    let ok = s.op2(Op::LogicalAnd, bt, in_va, has1)?;
    let ok = s.op2(Op::LogicalAnd, bt, ok, allowed)?;
    // The frame is aligned to the translation granule. Bits 0-1 are permissions;
    // the remaining low bits must be zero
    // and are ignored (review round 3, C3: masked with !3 only, `PAGE | 4` and offset 0x3ffc
    // reached the next page).
    let low = k(s, (1 << page_bits) - 1);
    let frame = s.not(u64, low)?;
    let page = s.and(u64, e2, frame)?;
    // A page entry with permission bits and frame 0 maps nothing (review round 2, B3).
    let has2 = s.cmp(Op::INotEqual, page, z)?;
    let ok = s.op2(Op::LogicalAnd, bt, ok, has2)?;
    let mo = k(s, (1 << page_bits) - 1);
    let off = s.and(u64, va, mo)?;
    let addr = s.add(u64, page, off)?;
    s.select(u64, ok, addr, z)
}

/// A V# (guide table 8.5), its fields as SPIR-V values (u32 unless noted).
struct VSharp {
    words: [Word; 4],
    /// u64.
    base: Word,
    stride: Word,
    swizzle: Word,
    num_records: Word,
    dst_sel: [Word; 4],
    nfmt: Word,
    dfmt: Word,
    element_size: Word,
    index_stride: Word,
    add_tid: Word,
    kind: Word,
}

fn field(s: &mut Spv, w: Word, at: u32, bits: u32) -> R<Word> {
    let u32 = s.t.u32;
    let sh = s.u32c(at);
    let x = s.shr(u32, w, sh)?;
    let m = s.u32c(((1u64 << bits) - 1) as u32);
    s.and(u32, x, m)
}

impl VSharp {
    fn read(c: &mut Ctx, first: u8) -> CResult<VSharp> {
        let mut words = [0; 4];
        for (k, w) in words.iter_mut().enumerate() {
            *w = c.get(StateReg::Sgpr(first + k as u8))?;
        }
        Ok(Self::from_words(&mut c.s, words)?)
    }

    fn from_words(s: &mut Spv, words: [Word; 4]) -> R<VSharp> {
        let u32 = s.t.u32;
        let u64 = s.u64();
        // Liverpool V# byte base is 40 bits (not the generic SI 48-bit field).
        // Decode here for both vector and scalar buffer loads, before offsets
        // and bounds checks. Never fold the final address in map_walk.
        let hi = field(s, words[1], 0, 8)?;
        let base = s.pack(words[0], hi)?;
        let _ = u64;
        let stride = field(s, words[1], 16, 14)?;
        let swizzle = field(s, words[1], 31, 1)?;
        let mut dst_sel = [0; 4];
        for (k, d) in dst_sel.iter_mut().enumerate() {
            *d = field(s, words[3], 3 * k as u32, 3)?;
        }
        let nfmt = field(s, words[3], 12, 3)?;
        let dfmt = field(s, words[3], 15, 4)?;
        // "2, 4, 8, or 16 bytes" and "8, 16, 32, or 64" from 2-bit fields (as the
        // interpreter: 2 << n and 8 << n, ASSUMED encodings).
        let es = field(s, words[3], 19, 2)?;
        let two = s.u32c(2);
        let element_size = s.shl(u32, two, es)?;
        let is = field(s, words[3], 21, 2)?;
        let eight = s.u32c(8);
        let index_stride = s.shl(u32, eight, is)?;
        let add_tid = field(s, words[3], 23, 1)?;
        let kind = field(s, words[3], 30, 2)?;
        Ok(VSharp {
            words,
            base,
            stride,
            swizzle,
            num_records: words[2],
            dst_sel,
            nfmt,
            dfmt,
            element_size,
            index_stride,
            add_tid,
            kind,
        })
    }

    /// A V# of all zeros, or with data format INVALID: unbound (8.1.4).
    fn unbound(&self, s: &mut Spv) -> R<Word> {
        let u32 = s.t.u32;
        let a = s.or(u32, self.words[0], self.words[1])?;
        let b = s.or(u32, self.words[2], self.words[3])?;
        let all = s.or(u32, a, b)?;
        let z = s.u32c(0);
        let zero = s.cmp(Op::IEqual, all, z)?;
        let inv = s.cmp(Op::IEqual, self.dfmt, z)?;
        let bt = s.t.bool;
        s.op2(Op::LogicalOr, bt, zero, inv)
    }
}

fn not(s: &mut Spv, x: Word) -> R<Word> {
    let bt = s.t.bool;
    s.op1(Op::LogicalNot, bt, x)
}

fn and(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let bt = s.t.bool;
    s.op2(Op::LogicalAnd, bt, a, b)
}

fn or(s: &mut Spv, a: Word, b: Word) -> R<Word> {
    let bt = s.t.bool;
    s.op2(Op::LogicalOr, bt, a, b)
}

fn eq(s: &mut Spv, a: Word, k: u32) -> R<Word> {
    let k = s.u32c(k);
    s.cmp(Op::IEqual, a, k)
}

/// R-M1 (research note 8d): a load after a vector store in the same program.
pub(crate) fn no_load_after_store(c: &Ctx, o: usize, i: &Instruction) -> CResult<()> {
    if c.flow.stored {
        return Err(unsupported(
            o,
            i,
            "a load after a vector store in the same program (the lanes of a wave are not \
             ordered; port 8d, rule R-M1)",
        ));
    }
    Ok(())
}

/// The device address of the word at guest VA `va` (u64, 4-byte aligned) when `guard`
/// holds, else 0 (the ABI is asked only when the access happens).
fn translate(c: &mut Ctx, o: usize, va: Word, write: bool, guard: Word) -> CResult<Word> {
    translate_buffer(c, o, va, write, guard, None)
}
fn translate_buffer(
    c: &mut Ctx,
    o: usize,
    va: Word,
    write: bool,
    guard: Word,
    slot: Option<u8>,
) -> CResult<Word> {
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(guard, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let access = if write { Access::Write } else { Access::Read };
    let addr = if let Some(slot) = slot {
        c.abi.buffer_word(&mut c.s, va, access, slot)
    } else {
        c.abi.mem_word(&mut c.s, va, access)
    }
    .map_err(abi(Some(o)))?;
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let (u64, z) = (c.s.u64(), c.s.u64c(0));
    Ok(c.s.b.phi(u64, None, [(addr, tail), (z, head)])?)
}

/// `guard && addr == 0`: an access that happens to an unmapped word.
fn missing(s: &mut Spv, addr: Word, guard: Word) -> R<Word> {
    let z = s.u64c(0);
    let none = s.cmp(Op::IEqual, addr, z)?;
    and(s, guard, none)
}

/// The byte bits (bits 0-3) of a 32-bit byte mask.
fn bytes_of(s: &mut Spv, mask: Word) -> R<Word> {
    let u32 = s.t.u32;
    let mut bytes = s.u32c(0);
    for k in 0..4u32 {
        let m = s.u32c(0xff << (8 * k));
        let b = s.and(u32, mask, m)?;
        let set = s.nz(b)?;
        let bit = s.u32c(1 << k);
        let z = s.u32c(0);
        let x = s.select(u32, set, bit, z)?;
        bytes = s.or(u32, bytes, x)?;
    }
    Ok(bytes)
}

/// Tell the ABI which bytes a vector access makes, when `guard` holds
/// ([`crate::HostAbi::mem_witness`]; the test ABI's model boundaries R-M5, R-M6).
fn witness(c: &mut Ctx, o: usize, va: Word, mask: Word, write: bool, guard: Word) -> CResult<()> {
    let bytes = bytes_of(&mut c.s, mask)?;
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(guard, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    c.abi
        .mem_witness(&mut c.s, va, bytes, write)
        .map_err(abi(Some(o)))?;
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    Ok(())
}

/// The `u32` at device address `addr` when `guard` holds, else 0.
fn load_at(c: &mut Ctx, addr: Word, guard: Word) -> CResult<Word> {
    let head = c.s.label();
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(guard, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let v = c.s.load_u32_at(addr)?;
    let tail = c.s.label();
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    let (u32, z) = (c.s.t.u32, c.s.u32c(0));
    Ok(c.s.b.phi(u32, None, [(v, tail), (z, head)])?)
}

/// Store the bytes `mask` of `v` at device address `addr` when `guard` holds (all four: a
/// plain store; fewer: atomics, so lanes writing other bytes of the word keep theirs).
fn store_at(c: &mut Ctx, addr: Word, v: Word, mask: Word, guard: Word) -> CResult<()> {
    let (then, merge) = (c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(guard, then, merge, [])?;
    c.s.b.begin_block(Some(then))?;
    let ones = c.s.u32c(u32::MAX);
    let full = c.s.cmp(Op::IEqual, mask, ones)?;
    let (a, b, m2) = (c.s.b.id(), c.s.b.id(), c.s.b.id());
    c.s.b
        .selection_merge(m2, rspirv::spirv::SelectionControl::NONE)?;
    c.s.b.branch_conditional(full, a, b, [])?;
    c.s.b.begin_block(Some(a))?;
    c.s.store_u32_at(addr, v)?;
    c.s.b.branch(m2)?;
    c.s.b.begin_block(Some(b))?;
    c.s.store_bytes_at(addr, v, mask)?;
    c.s.b.branch(m2)?;
    c.s.b.begin_block(Some(m2))?;
    c.s.b.branch(merge)?;
    c.s.b.begin_block(Some(merge))?;
    Ok(())
}

/// The `u32` at guest VA `va` (u64, 4-byte aligned) when `guard` holds, else 0, for a
/// scalar load: an unmapped word under `guard` reports [`Fault::Memory`] and stops the
/// invocation.
fn load_word(c: &mut Ctx, o: usize, va: Word, guard: Word, slot: u8) -> CResult<Word> {
    let addr = translate_buffer(c, o, va, false, guard, Some(slot))?;
    let bad = missing(&mut c.s, addr, guard)?;
    c.fault_stop(Fault::Memory, o, bad)?;
    load_at(c, addr, guard)
}

/// `x & !3` on a u64 address.
fn align4(s: &mut Spv, x: Word) -> R<Word> {
    let u64 = s.u64();
    let m = s.u64c(!3);
    s.and(u64, x, m)
}

/// The two words an access of `bits` (u32: 8, 16 or 32) at guest VA `va` (u64; aligned to
/// 4 when `bits` is 32) touches: their VAs, the byte shift in the first, and the byte masks
/// in each (the second is 0 unless a 16-bit value starts at a byte offset of 3).
struct Span {
    w0: Word,
    w1: Word,
    sh: Word,
    m_lo: Word,
    m_hi: Word,
}

fn span(s: &mut Spv, va: Word, bits: Word) -> R<Span> {
    let (u32, u64) = (s.t.u32, s.u64());
    let w0 = align4(s, va)?;
    let k4 = s.u64c(4);
    let w1 = s.add(u64, w0, k4)?;
    let lo3 = s.u64c(3);
    let sub = s.and(u64, va, lo3)?;
    let k8 = s.u64c(8);
    let sh64 = s.op2(Op::IMul, u64, sub, k8)?;
    let m = width_mask(s, bits)?;
    let m64 = s.op1(Op::UConvert, u64, m)?;
    let mm = s.shl(u64, m64, sh64)?;
    let (m_lo, m_hi) = s.split(mm)?;
    let sh = s.op1(Op::UConvert, u32, sh64)?;
    Ok(Span {
        w0,
        w1,
        sh,
        m_lo,
        m_hi,
    })
}

/// `bits` (u32: 8, 16 or 32) zero-extended from guest VA `va` (u64; aligned to 4 when
/// `bits` is 32), when `guard` holds (else 0), for a vector load. Both words are
/// translated and checked before either is read (review A4: all or nothing, as the
/// interpreter).
pub(crate) fn read_bits(c: &mut Ctx, o: usize, va: Word, bits: Word, guard: Word) -> CResult<Word> {
    read_buffer_bits(c, o, va, bits, guard, None)
}
fn read_buffer_bits(
    c: &mut Ctx,
    o: usize,
    va: Word,
    bits: Word,
    guard: Word,
    slot: Option<u8>,
) -> CResult<Word> {
    let sp = span(&mut c.s, va, bits)?;
    let s = &mut c.s;
    let z = s.u32c(0);
    let any_hi = s.cmp(Op::INotEqual, sp.m_hi, z)?;
    let g1 = and(s, guard, any_hi)?;
    let a0 = translate_buffer(c, o, sp.w0, false, guard, slot)?;
    let a1 = translate_buffer(c, o, sp.w1, false, g1, slot)?;
    let b0 = missing(&mut c.s, a0, guard)?;
    let b1 = missing(&mut c.s, a1, g1)?;
    let bad = or(&mut c.s, b0, b1)?;
    c.fault_stop(Fault::Memory, o, bad)?;
    witness(c, o, sp.w0, sp.m_lo, false, guard)?;
    witness(c, o, sp.w1, sp.m_hi, false, g1)?;
    let w0 = load_at(c, a0, guard)?;
    let w1 = load_at(c, a1, g1)?;
    let s = &mut c.s;
    let u32 = s.t.u32;
    let lo = s.shr(u32, w0, sp.sh)?;
    let k32 = s.u32c(32);
    let rs = s.sub(u32, k32, sp.sh)?;
    let aligned = s.cmp(Op::IEqual, sp.sh, z)?;
    // No shift by 32: the second word only counts when the first is not aligned.
    let rs = s.select(u32, aligned, z, rs)?;
    let hi = s.shl(u32, w1, rs)?;
    let hi = s.select(u32, aligned, z, hi)?;
    let v = s.or(u32, lo, hi)?;
    let m = width_mask(s, bits)?;
    Ok(s.and(u32, v, m)?)
}

/// `(1 << bits) - 1` for `bits` (u32) 8, 16 or 32 (and 0 for 0); no shift by 32.
fn width_mask(s: &mut Spv, bits: Word) -> R<Word> {
    let u32 = s.t.u32;
    let is32 = eq(s, bits, 32)?;
    let z = s.u32c(0);
    let b = s.select(u32, is32, z, bits)?;
    let one = s.u32c(1);
    let p = s.shl(u32, one, b)?;
    let m = s.sub(u32, p, one)?;
    let all = s.u32c(u32::MAX);
    s.select(u32, is32, all, m)
}

/// Write the low `bits` (u32: 8, 16 or 32) of `raw` at guest VA `va` (u64; aligned to 4
/// when `bits` is 32) when `guard` holds. Both words are translated and checked before
/// either is written (review A4: all or nothing, as the interpreter).
fn write_bits(c: &mut Ctx, o: usize, va: Word, raw: Word, bits: Word, guard: Word) -> CResult<()> {
    let sp = span(&mut c.s, va, bits)?;
    let s = &mut c.s;
    let (u32, u64) = (s.t.u32, s.u64());
    let m = width_mask(s, bits)?;
    let r = s.and(u32, raw, m)?;
    let r64 = s.op1(Op::UConvert, u64, r)?;
    let sh64 = s.op1(Op::UConvert, u64, sp.sh)?;
    let vv = s.shl(u64, r64, sh64)?;
    let (v_lo, v_hi) = s.split(vv)?;
    let z = s.u32c(0);
    let any_hi = s.cmp(Op::INotEqual, sp.m_hi, z)?;
    let g1 = and(s, guard, any_hi)?;
    let a0 = translate(c, o, sp.w0, true, guard)?;
    let a1 = translate(c, o, sp.w1, true, g1)?;
    let b0 = missing(&mut c.s, a0, guard)?;
    let b1 = missing(&mut c.s, a1, g1)?;
    let bad = or(&mut c.s, b0, b1)?;
    c.fault_stop(Fault::Memory, o, bad)?;
    witness(c, o, sp.w0, sp.m_lo, true, guard)?;
    witness(c, o, sp.w1, sp.m_hi, true, g1)?;
    store_at(c, a0, v_lo, sp.m_lo, guard)?;
    store_at(c, a1, v_hi, sp.m_hi, g1)
}

/// Data format (table 8.2) to bits per component and component count; 0 bits for the
/// packed and invalid formats.
pub(crate) fn dfmt_bits(dfmt: u32) -> Option<(u32, u32)> {
    Some(match dfmt {
        1 => (8, 1),
        2 => (16, 1),
        3 => (8, 2),
        4 => (32, 1),
        5 => (16, 2),
        10 => (8, 4),
        11 => (32, 2),
        12 => (16, 4),
        13 => (32, 3),
        14 => (32, 4),
        _ => return None,
    })
}

/// The run-time data format `dfmt` (u32): (bits, components, valid) as values.
fn dfmt_runtime(s: &mut Spv, dfmt: Word) -> R<(Word, Word, Word)> {
    let u32 = s.t.u32;
    let (mut bits, mut n) = (s.u32c(0), s.u32c(0));
    for d in 0..16u32 {
        if let Some((b, k)) = dfmt_bits(d) {
            let is = eq(s, dfmt, d)?;
            let bk = s.u32c(b);
            bits = s.select(u32, is, bk, bits)?;
            let nk = s.u32c(k);
            n = s.select(u32, is, nk, n)?;
        }
    }
    let valid = s.nz(bits)?;
    Ok((bits, n, valid))
}

/// The exactly rounded f32 (bits) of `num / den` for `num` a signed integer (i32 value in a
/// u32, |num| < 2^20) and `den` (u32, 0 < den < 2^20): what the interpreter's f32 division
/// of two exactly representable integers gives (correctly rounded, RNE), computed on
/// integers so the host's division and denormal handling play no part. The quotient is
/// never denormal (|num| >= 1, den < 2^20).
fn exact_quotient(s: &mut Spv, num: Word, den: Word) -> R<Word> {
    s.u32_helper("exact_quotient", &[num, den], |s, p| {
        exact_quotient_body(s, p[0], p[1])
    })
}

fn exact_quotient_body(s: &mut Spv, num: Word, den: Word) -> R<Word> {
    let (u32, u64, i32) = (s.t.u32, s.u64(), s.t.i32);
    let n_i = s.as_i32(num)?;
    let z_i = s.i32c(0);
    let neg = s.cmp(Op::SLessThan, n_i, z_i)?;
    let negated = s.op1(Op::SNegate, i32, n_i)?;
    let a_i = s.select(i32, neg, negated, n_i)?;
    let a = s.as_u32(a_i)?;
    // Guards (review A3): the operation runs for every format and is discarded for the
    // others, so its inputs are forced into the precondition: 1 <= a < 2^17 and
    // 1 <= den <= 2^16 (then q >= 2^24, no shift reaches 64 and no division is by 0).
    let k17 = s.u32c(0x1_ffff);
    let a = s.and(u32, a, k17)?;
    let one32 = s.u32c(1);
    let a = s.ext(u32, glsl::U_MAX, &[a, one32])?;
    let k16 = s.u32c(0x1_0000);
    let den = s.ext(u32, glsl::U_MIN, &[den, k16])?;
    let den = s.ext(u32, glsl::U_MAX, &[den, one32])?;
    let a64 = s.op1(Op::UConvert, u64, a)?;
    let d64 = s.op1(Op::UConvert, u64, den)?;
    let k40 = s.u64c(40);
    let big = s.shl(u64, a64, k40)?;
    let q = s.op2(Op::UDiv, u64, big, d64)?;
    let r = s.op2(Op::UMod, u64, big, d64)?;
    // The most significant bit of q (q >= 2^20 when a >= 1).
    let (qlo, qhi) = s.split(q)?;
    let z = s.u32c(0);
    let has_hi = s.cmp(Op::INotEqual, qhi, z)?;
    let mh = s.ext(u32, glsl::FIND_U_MSB, &[qhi])?;
    let ml = s.ext(u32, glsl::FIND_U_MSB, &[qlo])?;
    let k32 = s.u32c(32);
    let mh = s.add(u32, mh, k32)?;
    let msb = s.select(u32, has_hi, mh, ml)?;
    let k23 = s.u32c(23);
    let shift = s.sub(u32, msb, k23)?; // >= 1 (msb >= 24 for a >= 1, den <= 2^16)
    let shift64 = s.op1(Op::UConvert, u64, shift)?;
    let m = s.shr(u64, q, shift64)?;
    let one64 = s.u64c(1);
    let below = s.sub(u64, shift64, one64)?;
    let half_bit = s.shr(u64, q, below)?;
    let half = s.and(u64, half_bit, one64)?;
    let rest_mask = s.shl(u64, one64, below)?;
    let rest_mask = s.sub(u64, rest_mask, one64)?;
    let rest = s.and(u64, q, rest_mask)?;
    let z64 = s.u64c(0);
    let rest_nz = s.cmp(Op::INotEqual, rest, z64)?;
    let r_nz = s.cmp(Op::INotEqual, r, z64)?;
    let sticky = or(s, rest_nz, r_nz)?;
    let odd = s.and(u64, m, one64)?;
    let odd = s.cmp(Op::INotEqual, odd, z64)?;
    let h = s.cmp(Op::INotEqual, half, z64)?;
    let tie_or_more = or(s, sticky, odd)?;
    let up = and(s, h, tie_or_more)?;
    let inc = s.select(u64, up, one64, z64)?;
    let m = s.add(u64, m, inc)?;
    // m in [2^23, 2^24]; 2^24 carries into the exponent.
    let k24 = s.u64c(1 << 24);
    let carry = s.cmp(Op::IEqual, m, k24)?;
    let m_half = s.shr(u64, m, one64)?;
    let m = s.select(u64, carry, m_half, m)?;
    let one = s.u32c(1);
    let shift_c = s.add(u32, shift, one)?;
    let shift = s.select(u32, carry, shift_c, shift)?;
    // value = m * 2^(shift - 40); exponent field = shift - 40 + 23 + 127.
    let k110 = s.u32c(110);
    let e = s.add(u32, shift, k110)?;
    let e = s.shl(u32, e, k23)?;
    let m32 = s.op1(Op::UConvert, u32, m)?;
    let mm = s.u32c(0x7f_ffff);
    let man = s.and(u32, m32, mm)?;
    let bits = s.or(u32, e, man)?;
    let sign = s.u32c(0x8000_0000);
    let sb = s.select(u32, neg, sign, z)?;
    let v = s.or(u32, bits, sb)?;
    let n_zero = s.cmp(Op::IEqual, num, z)?;
    s.select(u32, n_zero, z, v)
}

/// Statically admitted image/typed-buffer conversion: format is a class, not a runtime
/// branch over every supported buffer format. Use the same exact primitives as
/// to_reg, shared once per actual format in this module.
pub(crate) fn image_to_reg(s: &mut Spv, raw: Word, bits: u32, nfmt: u32) -> R<Word> {
    if bits == 32 || nfmt == 4 {
        return Ok(raw);
    }
    s.u32_helper(&format!("image_to_reg_{bits}_{nfmt}"), &[raw], |s, p| {
        let raw = p[0];
        let u32 = s.t.u32;
        let signed = |s: &mut Spv| -> R<Word> {
            let shift = s.u32c(32 - bits);
            let v = s.shl(s.t.u32, raw, shift)?;
            let v = s.as_i32(v)?;
            s.sar(s.t.i32, v, shift)
        };
        Ok(match nfmt {
            0 => {
                let max = s.u32c((1 << bits) - 1);
                exact_quotient(s, raw, max)?
            }
            1 => {
                let v = signed(s)?;
                let max = s.u32c((1 << (bits - 1)) - 1);
                let num = s.as_u32(v)?;
                let q = exact_quotient(s, num, max)?;
                let neg = s.op1(Op::SNegate, s.t.i32, v)?;
                let max = s.as_i32(max)?;
                let below = s.cmp(Op::SGreaterThan, neg, max)?;
                let minus_one = s.u32c(0xbf80_0000);
                s.select(u32, below, minus_one, q)?
            }
            2 => {
                let v = s.op1(Op::ConvertUToF, s.t.f32, raw)?;
                s.op1(Op::Bitcast, u32, v)?
            }
            3 => {
                let v = signed(s)?;
                let v = s.op1(Op::ConvertSToF, s.t.f32, v)?;
                s.op1(Op::Bitcast, u32, v)?
            }
            5 => {
                let v = signed(s)?;
                s.as_u32(v)?
            }
            6 => {
                let v = signed(s)?;
                let v = s.as_u32(v)?;
                let two = s.u32c(2);
                let v = s.op2(Op::IMul, u32, v, two)?;
                let one = s.u32c(1);
                let v = s.add(u32, v, one)?;
                let max = s.u32c((1 << bits) - 1);
                exact_quotient(s, v, max)?
            }
            7 => f16_to_f32(s, raw)?,
            _ => unreachable!("CPU-admitted image format"),
        })
    })
}

/// A raw component (zero-extended, `bits` 8, 16 or 32) to its register value, and
/// whether `nfmt` can be read at that width (`to_reg` of `interp/vmem.rs`).
pub(crate) fn to_reg(s: &mut Spv, raw: Word, bits: Word, nfmt: Word) -> R<(Word, Word)> {
    let value = s.u32_helper("buffer_to_reg", &[raw, bits, nfmt], |s, p| {
        to_reg_body(s, p[0], p[1], p[2]).map(|v| v.0)
    })?;
    let float = eq(s, nfmt, 7)?;
    let is16 = eq(s, bits, 16)?;
    let is32 = eq(s, bits, 32)?;
    let not_float = not(s, float)?;
    let ok = or(s, not_float, is16)?;
    Ok((value, or(s, ok, is32)?))
}

fn to_reg_body(s: &mut Spv, raw: Word, bits: Word, nfmt: Word) -> R<(Word, Word)> {
    let (u32, i32, f32) = (s.t.u32, s.t.i32, s.t.f32);
    let is32 = eq(s, bits, 32)?;
    let k32 = s.u32c(32);
    // The narrow conversions run for every width and are discarded for 32 bits and an
    // invalid format: their width is forced to 8 or 16 (review A3: no shift by 32).
    let is8 = eq(s, bits, 8)?;
    let (k8, k16) = (s.u32c(8), s.u32c(16));
    let small = s.select(u32, is8, k8, k16)?;
    let up = s.sub(u32, k32, small)?;
    let z = s.u32c(0);
    let l = s.shl(u32, raw, up)?;
    let l_i = s.as_i32(l)?;
    let sext_i = s.sar(i32, l_i, up)?;
    let sext = s.as_u32(sext_i)?;
    let one = s.u32c(1);
    let max_p = s.shl(u32, one, small)?;
    let max = s.sub(u32, max_p, one)?;
    let sm1 = s.sub(u32, small, one)?;
    let smax_p = s.shl(u32, one, sm1)?;
    let smax = s.sub(u32, smax_p, one)?;
    // unorm: raw / max.
    let unorm = exact_quotient(s, raw, max)?;
    // snorm: sext / smax, at least -1.
    let snorm_q = exact_quotient(s, sext, smax)?;
    let nsmax = s.op1(Op::SNegate, i32, sext_i)?;
    let smax_i = s.as_i32(smax)?;
    let below = s.cmp(Op::SGreaterThan, nsmax, smax_i)?;
    let minus1 = s.u32c(0xbf80_0000);
    let snorm = s.select(u32, below, minus1, snorm_q)?;
    // uscaled, sscaled: exact conversions (|x| < 2^16).
    let uf = s.op1(Op::ConvertUToF, f32, raw)?;
    let uscaled = s.op1(Op::Bitcast, u32, uf)?;
    let sf = s.op1(Op::ConvertSToF, f32, sext_i)?;
    let sscaled = s.op1(Op::Bitcast, u32, sf)?;
    // snorm_ogl: (2 * sext + 1) / max.
    let two = s.u32c(2);
    let t = s.op2(Op::IMul, u32, sext, two)?;
    let t = s.add(u32, t, one)?;
    let ogl = exact_quotient(s, t, max)?;
    let lo16 = s.u32c(0xffff);
    let raw16 = s.and(u32, raw, lo16)?;
    let half = f16_to_f32(s, raw16)?;
    let mut v = z;
    for (n, x) in [
        (0, unorm),
        (1, snorm),
        (2, uscaled),
        (3, sscaled),
        (4, raw),
        (5, sext),
        (6, ogl),
        (7, half),
    ] {
        let is = eq(s, nfmt, n)?;
        v = s.select(u32, is, x, v)?;
    }
    let v = s.select(u32, is32, raw, v)?;
    // Float is readable only at 16 bits (and everything at 32).
    let is16 = eq(s, bits, 16)?;
    let fl = eq(s, nfmt, 7)?;
    let bad = and(s, fl, is16)?;
    let bad = not(s, bad)?;
    let bad = and(s, fl, bad)?;
    let ok = not(s, bad)?;
    let ok = or(s, ok, is32)?;
    Ok((v, ok))
}

/// A register value to a raw component of `bits` (8, 16 or 32), and whether `nfmt` can be
/// written at that width (`from_reg` of `interp/vmem.rs`: unorm, snorm, uint, sint and
/// 16-bit float; nearest even, saturating).
fn from_reg(s: &mut Spv, v: Word, bits: Word, nfmt: Word) -> R<(Word, Word)> {
    let (u32, i32, f32) = (s.t.u32, s.t.i32, s.t.f32);
    let is32 = eq(s, bits, 32)?;
    let mask = width_mask(s, bits)?;
    let one = s.u32c(1);
    // As in `to_reg`: the narrow conversions work at 8 or 16 bits (review A3).
    let is8 = eq(s, bits, 8)?;
    let (k8, k16) = (s.u32c(8), s.u32c(16));
    let small = s.select(u32, is8, k8, k16)?;
    let nmask = {
        let p = s.shl(u32, one, small)?;
        s.sub(u32, p, one)?
    };
    let sm1 = s.sub(u32, small, one)?;
    let smax_p = s.shl(u32, one, sm1)?;
    let smax = s.sub(u32, smax_p, one)?;
    let f = s.op1(Op::Bitcast, f32, v)?;
    let bt = s.t.bool;
    let nan = s.op1(Op::IsNan, bt, f)?;
    // NaN goes to 0 before the clamp and the conversion (review A3: a NaN converted to an
    // integer is undefined in SPIR-V); the result for NaN is 0 anyway.
    let fz = s.f32c(0);
    let f = s.select(f32, nan, fz, f)?;
    let maxf = s.op1(Op::ConvertUToF, f32, nmask)?;
    let smaxf = s.op1(Op::ConvertUToF, f32, smax)?;
    let (z, f0, f1, fm1) = (
        s.u32c(0),
        s.f32c(0),
        s.f32c(0x3f80_0000),
        s.f32c(0xbf80_0000),
    );
    // unorm: round(clamp(f, 0, 1) * max).
    let cl = s.ext(f32, glsl::FCLAMP, &[f, f0, f1])?;
    let p = s.op2(Op::FMul, f32, cl, maxf)?;
    let r = s.ext(f32, glsl::ROUND_EVEN, &[p])?;
    let un = s.op1(Op::ConvertFToU, u32, r)?;
    let un = s.select(u32, nan, z, un)?;
    // snorm: round(clamp(f, -1, 1) * smax) as i32, masked.
    let cl = s.ext(f32, glsl::FCLAMP, &[f, fm1, f1])?;
    let p = s.op2(Op::FMul, f32, cl, smaxf)?;
    let r = s.ext(f32, glsl::ROUND_EVEN, &[p])?;
    let sn = s.op1(Op::ConvertFToS, i32, r)?;
    let sn = s.as_u32(sn)?;
    let sn = s.and(u32, sn, mask)?;
    let sn = s.select(u32, nan, z, sn)?;
    let int = s.and(u32, v, mask)?;
    let half = f32_to_f16(s, v, false)?;
    let mut raw = z;
    for (n, x) in [(0, un), (1, sn), (4, int), (5, int), (7, half)] {
        let is = eq(s, nfmt, n)?;
        raw = s.select(u32, is, x, raw)?;
    }
    let raw = s.select(u32, is32, v, raw)?;
    let mut ok = s.boolc(false);
    for n in [0, 1, 4, 5] {
        let is = eq(s, nfmt, n)?;
        ok = or(s, ok, is)?;
    }
    let is16 = eq(s, bits, 16)?;
    let fl = eq(s, nfmt, 7)?;
    let f16 = and(s, fl, is16)?;
    let ok = or(s, ok, f16)?;
    let ok = or(s, ok, is32)?;
    Ok((raw, ok))
}

/// `buffer_offset` of the interpreter (8.1.5.1/8.1.5.2), modulo 2^32.
fn buffer_offset(s: &mut Spv, v: &VSharp, index: Word, off: Word) -> R<Word> {
    s.u32_helper(
        "buffer_offset",
        &[
            v.index_stride,
            v.element_size,
            v.stride,
            v.swizzle,
            index,
            off,
        ],
        |s, p| buffer_offset_body(s, p[0], p[1], p[2], p[3], p[4], p[5]),
    )
}
fn buffer_offset_body(
    s: &mut Spv,
    is: Word,
    es: Word,
    stride: Word,
    swizzle: Word,
    index: Word,
    off: Word,
) -> R<Word> {
    let u32 = s.t.u32;
    // These divisors are INDEX_STRIDE (8/16/32/64) and ELEMENT_SIZE
    // (2/4/8/16), not the record STRIDE, which may legitimately be zero.
    // The shared helper receives opaque parameters: re-establish positivity
    // here before *any* division, even when the swizzled result is discarded.
    // This is an identity for every decoded V# (AMD CI ISA 8.1.5.2, table 8.5).
    let one = s.u32c(1);
    let is = s.ext(u32, glsl::U_MAX, &[is, one])?;
    let es = s.ext(u32, glsl::U_MAX, &[es, one])?;
    let imsb = s.op2(Op::UDiv, u32, index, is)?;
    let ilsb = s.op2(Op::UMod, u32, index, is)?;
    let omsb = s.op2(Op::UDiv, u32, off, es)?;
    let olsb = s.op2(Op::UMod, u32, off, es)?;
    let a = s.op2(Op::IMul, u32, imsb, stride)?;
    let b = s.op2(Op::IMul, u32, omsb, es)?;
    let ab = s.add(u32, a, b)?;
    let ab = s.op2(Op::IMul, u32, ab, is)?;
    let c = s.op2(Op::IMul, u32, ilsb, es)?;
    let sw = s.add(u32, ab, c)?;
    let sw = s.add(u32, sw, olsb)?;
    let lin = s.op2(Op::IMul, u32, index, stride)?;
    let lin = s.add(u32, lin, off)?;
    let on = s.nz(swizzle)?;
    s.select(u32, on, sw, lin)
}

/// The interpreter's `in_range` (8.1.5.3) for an access of `len` bytes at `off`.
fn in_range(
    s: &mut Spv,
    v: &VSharp,
    index: Word,
    off: Word,
    soff: Word,
    idxen: bool,
    len: Word,
) -> R<Word> {
    let args = [v.num_records, v.stride, v.add_tid, index, off, soff, len];
    let args: Vec<_> = args.into_iter().map(|v| (s.t.u32, v)).collect();
    s.helper(
        if idxen {
            "buffer_in_range_indexed"
        } else {
            "buffer_in_range"
        },
        s.t.bool,
        &args,
        |s, p| in_range_body(s, p[0], p[1], p[2], p[3], p[4], p[5], idxen, p[6]),
    )
}
#[allow(clippy::too_many_arguments)]
fn in_range_body(
    s: &mut Spv,
    num_records: Word,
    stride: Word,
    add_tid: Word,
    index: Word,
    off: Word,
    soff: Word,
    idxen: bool,
    len: Word,
) -> R<Word> {
    let u32 = s.t.u32;
    // stride 0: off + len <= saturating_sub(num_records, soffset).
    // All descriptor fields are u32. Guard each subtraction instead of
    // widening the whole predicate (and every inlined access) to u64. The
    // ordered comparisons also reject a wrapped off+len; zero-length accesses
    // retain the original saturating-room rule when soffset > num_records.
    let fits = s.cmp(Op::UGreaterThanEqual, num_records, soff)?;
    let room = s.sub(u32, num_records, soff)?;
    let zero = s.u32c(0);
    let room = s.select(u32, fits, room, zero)?;
    let off_fits = s.cmp(Op::ULessThanEqual, off, room)?;
    let remaining = s.sub(u32, room, off)?;
    let len_fits = s.cmp(Op::ULessThanEqual, len, remaining)?;
    let flat = and(s, off_fits, len_fits)?;
    // stride != 0: index < num_records, and off < stride when indexed.
    let idx_ok = s.cmp(Op::ULessThan, index, num_records)?;
    let off_ok = s.cmp(Op::ULessThan, off, stride)?;
    let tid = s.nz(add_tid)?;
    let indexed = if idxen { s.boolc(true) } else { tid };
    let bad_off = not(s, off_ok)?;
    let bad_off = and(s, indexed, bad_off)?;
    let ok_off = not(s, bad_off)?;
    let strided = and(s, idx_ok, ok_off)?;
    let z = s.u32c(0);
    let flat_stride = s.cmp(Op::IEqual, stride, z)?;
    let bt = s.t.bool;
    s.select(bt, flat_stride, flat, strided)
}

/// One shared component operation: descriptor bounds, wrapped/swizzled offset,
/// resolved address (or exact ABI fallback), witness, and guarded load. The high
/// word reports an unmapped access; the caller stops before consuming its value.
#[allow(clippy::too_many_arguments)]
fn load_component32(
    c: &mut Ctx,
    o: usize,
    words: [Word; 4],
    slot: u8,
    idxen: bool,
    index: Word,
    off: Word,
    check_off: Word,
    soff: Word,
    len: Word,
    guard: Word,
) -> CResult<Word> {
    let (s, host) = (&mut c.s, &mut c.abi);
    let mut args: Vec<_> = words
        .into_iter()
        .chain([index, off, check_off, soff, len])
        .map(|v| (s.t.u32, v))
        .collect();
    args.push((s.t.bool, guard));
    let wide = s.u64();
    let result = s
        .helper(
            &format!("buffer_load32_{slot}_{idxen}"),
            wide,
            &args,
            |s, p| {
                let v = VSharp::from_words(s, p[..4].try_into().unwrap())?;
                let inr = in_range_body(
                    s,
                    v.num_records,
                    v.stride,
                    v.add_tid,
                    p[4],
                    p[6],
                    p[7],
                    idxen,
                    p[8],
                )?;
                let go = and(s, p[9], inr)?;
                let zero = s.u64c(0);
                let head = s.label();
                let (read, done) = (s.b.id(), s.b.id());
                s.b.selection_merge(done, rspirv::spirv::SelectionControl::NONE)?;
                s.b.branch_conditional(go, read, done, [])?;
                s.b.begin_block(Some(read))?;
                let offset = buffer_offset_body(
                    s,
                    v.index_stride,
                    v.element_size,
                    v.stride,
                    v.swizzle,
                    p[4],
                    p[5],
                )?;
                let offset = s.op1(Op::UConvert, wide, offset)?;
                let soff = s.op1(Op::UConvert, wide, p[7])?;
                let va = s.add(wide, v.base, soff)?;
                let va = s.add(wide, va, offset)?;
                let va = align4(s, va)?;
                let address = host.buffer_word(s, va, Access::Read, slot)?;
                let mapped = s.nz64(address)?;
                let (load, missing, merge) = (s.b.id(), s.b.id(), s.b.id());
                s.b.selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
                s.b.branch_conditional(mapped, load, missing, [])?;
                s.b.begin_block(Some(load))?;
                let mask = s.u32c(15);
                host.mem_witness(s, va, mask, false)?;
                let value = s.load_u32_at(address)?;
                let value = s.op1(Op::UConvert, wide, value)?;
                let loaded = s.label();
                s.b.branch(merge)?;
                s.b.begin_block(Some(missing))?;
                let bad = s.u64c(1 << 32);
                s.b.branch(merge)?;
                s.b.begin_block(Some(merge))?;
                let value = s.b.phi(wide, None, [(value, loaded), (bad, missing)])?;
                s.b.branch(done)?;
                s.b.begin_block(Some(done))?;
                Ok::<_, crate::abi::AbiError>(s.b.phi(
                    wide,
                    None,
                    [(value, merge), (zero, head)],
                )?)
            },
        )
        .map_err(abi(Some(o)))?;
    let (value, bad) = c.s.split(result)?;
    let bad = c.s.nz(bad)?;
    c.fault_stop(Fault::Memory, o, bad)?;
    Ok(value)
}

// Formatted 32-bit XY/XYZ/XYZW loads share descriptor decoding, the formatted
// access bounds and the 64-bit base+soffset addition. Preserve component order,
// wrapped/swizzled offsets, witnesses and first-unmapped-component termination.
fn load_vector32(
    c: &mut Ctx,
    o: usize,
    words: [Word; 4],
    slot: u8,
    idxen: bool,
    index: Word,
    off: Word,
    soff: Word,
    n: u32,
    width: u32,
    guard: Word,
) -> CResult<Vec<Word>> {
    let (s, host) = (&mut c.s, &mut c.abi);
    let t = s.t.u32;
    let v4 = s.b.type_vector(t, 4);
    let result_ty = s.b.type_struct([v4, t]);
    let zero = s.u32c(0);
    let one = s.u32c(1);
    let zero_vector = s.b.constant_composite(v4, [zero; 4]);
    let empty = s.b.constant_composite(result_ty, [zero_vector, zero]);
    let bad = s.b.constant_composite(result_ty, [zero_vector, one]);
    let mut args: Vec<_> = words
        .into_iter()
        .chain([index, off, soff])
        .map(|v| (t, v))
        .collect();
    args.push((s.t.bool, guard));
    let result = s
        .helper(
            &format!("buffer_vector32_{slot}_{idxen}_{n}"),
            result_ty,
            &args,
            |s, p| {
                let v = VSharp::from_words(s, p[..4].try_into().unwrap())?;
                let len = s.u32c(n * 4);
                let inr = in_range_body(
                    s,
                    v.num_records,
                    v.stride,
                    v.add_tid,
                    p[4],
                    p[5],
                    p[6],
                    idxen,
                    len,
                )?;
                let go = and(s, p[7], inr)?;
                let head = s.label();
                let (read, done) = (s.b.id(), s.b.id());
                s.b.selection_merge(done, rspirv::spirv::SelectionControl::NONE)?;
                s.b.branch_conditional(go, read, done, [])?;
                s.b.begin_block(Some(read))?;
                let wide = s.u64();
                let soff = s.op1(Op::UConvert, wide, p[6])?;
                let base = s.add(wide, v.base, soff)?;
                // A plain strided vector needs one contiguous span check, not
                // three/four independent descriptor decodes and VA walks.
                // Keep the ordered scalar path for swizzle, offset wrap, holes,
                // feedback aliases, and ABIs that do not supply this hint.
                let linear = s.op2(Op::IMul, t, p[4], v.stride)?;
                let linear = s.add(t, linear, p[5])?;
                let offset = s.op1(Op::UConvert, wide, linear)?;
                let va = s.add(wide, base, offset)?;
                let va = align4(s, va)?;
                // MSL uint3 has uint4 size/alignment. Prove its padded span
                // too; four-byte-aligned or exact-tail vectors use scalar loads.
                let vector_bytes = if n == 2 { 8 } else { 16 };
                if let Some(address) = host.buffer_block(s, va, vector_bytes, slot)? {
                    let is_linear = s.cmp(Op::IEqual, v.swizzle, zero)?;
                    let last = s.u32c(u32::MAX - (n - 1) * 4);
                    let no_wrap = s.cmp(Op::ULessThanEqual, linear, last)?;
                    let eligible = and(s, is_linear, no_wrap)?;
                    let mapped = s.nz64(address)?;
                    let alignment_mask = s.u64c(u64::from(vector_bytes - 1));
                    let low = s.op2(Op::BitwiseAnd, wide, address, alignment_mask)?;
                    let wide_zero = s.u64c(0);
                    let aligned = s.cmp(Op::IEqual, low, wide_zero)?;
                    let fast = and(s, eligible, mapped)?;
                    let fast = and(s, fast, aligned)?;
                    let (load, slow) = (s.b.id(), s.b.id());
                    s.b.selection_merge(slow, rspirv::spirv::SelectionControl::NONE)?;
                    s.b.branch_conditional(fast, load, slow, [])?;
                    s.b.begin_block(Some(load))?;
                    for k in 0..n {
                        let step = s.u64c(u64::from(k * 4));
                        let word = s.add(wide, va, step)?;
                        let mask = s.u32c(15);
                        host.mem_witness(s, word, mask, false)?;
                    }
                    let _ = s.physical();
                    let vector_ty = s.b.type_vector(t, n);
                    let pointer_ty = s.b.type_pointer(
                        None,
                        rspirv::spirv::StorageClass::PhysicalStorageBuffer,
                        vector_ty,
                    );
                    let pointer = s.op1(Op::ConvertUToPtr, pointer_ty, address)?;
                    let loaded = s.b.load(
                        vector_ty,
                        None,
                        pointer,
                        Some(rspirv::spirv::MemoryAccess::ALIGNED),
                        [rspirv::dr::Operand::LiteralBit32(vector_bytes)],
                    )?;
                    let mut values = [zero; 4];
                    for k in 0..n {
                        values[k as usize] = s.b.composite_extract(t, None, loaded, [k])?;
                    }
                    let vector = s.b.composite_construct(v4, None, values)?;
                    let result = s.b.composite_construct(result_ty, None, [vector, zero])?;
                    s.b.ret_value(result)?;
                    s.b.begin_block(Some(slow))?;
                }
                let mut values = [zero; 4];
                for k in 0..n {
                    let step = s.u32c(k * 4);
                    let off = s.add(t, p[5], step)?;
                    let offset = buffer_offset_body(
                        s,
                        v.index_stride,
                        v.element_size,
                        v.stride,
                        v.swizzle,
                        p[4],
                        off,
                    )?;
                    let offset = s.op1(Op::UConvert, wide, offset)?;
                    let va = s.add(wide, base, offset)?;
                    let va = align4(s, va)?;
                    let address = host.buffer_word(s, va, Access::Read, slot)?;
                    let mapped = s.nz64(address)?;
                    let (load, missing, merge) = (s.b.id(), s.b.id(), s.b.id());
                    s.b.selection_merge(merge, rspirv::spirv::SelectionControl::NONE)?;
                    s.b.branch_conditional(mapped, load, missing, [])?;
                    s.b.begin_block(Some(missing))?;
                    s.b.ret_value(bad)?;
                    s.b.begin_block(Some(load))?;
                    let mask = s.u32c(15);
                    host.mem_witness(s, va, mask, false)?;
                    values[k as usize] = s.load_u32_at(address)?;
                    s.b.branch(merge)?;
                    s.b.begin_block(Some(merge))?;
                }
                let vector = s.b.composite_construct(v4, None, values)?;
                let value = s.b.composite_construct(result_ty, None, [vector, zero])?;
                let tail = s.label();
                s.b.branch(done)?;
                s.b.begin_block(Some(done))?;
                s.b.phi(result_ty, None, [(value, tail), (empty, head)])
                    .map_err(crate::abi::AbiError::from)
            },
        )
        .map_err(abi(Some(o)))?;
    let bad = c.s.b.composite_extract(t, None, result, [1])?;
    let bad = c.s.nz(bad)?;
    c.fault_stop(Fault::Memory, o, bad)?;
    (0..width)
        .map(|k| {
            c.s.b
                .composite_extract(t, None, result, [0, k])
                .map_err(Into::into)
        })
        .collect()
}

/// SMRD (guide chapter 7; `interp/vmem.rs` `smrd`), then the barrier of rule R-M7.
pub(crate) fn smrd(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    smrd_load(c, o, i)?;
    // A scalar load faults in every invocation that runs it alike, so it stops all lanes at
    // once only at level 0. Under per-lane control flow (an EXEC arm, a per-lane loop) only
    // that region's invocations run it (review 8d round 3, C1).
    if c.divergent() > 0 && i.name() != "s_memtime" && !i.name().starts_with("s_dcache") {
        c.flow.lane_fault = true;
    }
    if c.stores_possible && i.name() != "s_memtime" && !i.name().starts_with("s_dcache") {
        c.abi.wave_barrier(&mut c.s).map_err(|e| match e {
            crate::abi::AbiError::Unsupported(why) => unsupported(o, i, why),
            e => abi(Some(o))(e),
        })?;
    }
    Ok(())
}

fn smrd_load(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    let Body::Smrd {
        sdst,
        sbase,
        offset,
    } = i.body
    else {
        return Err(unsupported(o, i, "not an SMRD instruction"));
    };
    let name = i.name();
    if name == "s_memtime" {
        return Err(unsupported(o, i, "s_memtime (the host ABI has no clock)"));
    }
    no_load_after_store(c, o, i)?;
    // Rule R-M7: in a program with a vector store, every invocation must have read the
    // scalar value before any invocation stores (lanes 0-31 and 32-63 of a wave are not
    // ordered on the host, and the value is the wave's in every invocation, INV point 4).
    // A barrier over the wave follows the load; every invocation must reach it.
    if c.stores_possible {
        if c.divergent() > 0 {
            return Err(unsupported(
                o,
                i,
                "a scalar load under per-lane control flow in a program with a vector store \
                 (port 8d, rule R-M7)",
            ));
        }
        if c.flow.lane_fault {
            return Err(unsupported(
                o,
                i,
                "a scalar load after an instruction that may stop some lanes, in a program \
                 with a vector store (the barrier would not be met by every invocation; port \
                 8d, rule R-M7)",
            ));
        }
    }
    let n = u32::from(mem_data(name));
    let buffer = name.starts_with("s_buffer_load");
    let u64 = c.s.u64();
    // IMM: an unsigned dword offset; SGPR: a byte offset; CI literal: a dword offset.
    let off = match offset {
        SmrdOffset::Imm(k) => c.s.u64c(u64::from(k) * 4),
        SmrdOffset::Literal(k) => c.s.u64c(u64::from(k) * 4),
        SmrdOffset::Sgpr(op) => {
            let v = c.src(o, i, op)?;
            c.s.op1(Op::UConvert, u64, v)?
        }
    };
    let (addr, limit) = if buffer {
        let v = VSharp::read(c, sbase)?;
        let s = &mut c.s;
        let nr = s.op1(Op::UConvert, u64, v.num_records)?;
        let st = s.op1(Op::UConvert, u64, v.stride)?;
        let z = s.u32c(0);
        let flat = s.cmp(Op::IEqual, v.stride, z)?;
        let prod = s.op2(Op::IMul, u64, nr, st)?;
        let size = s.select(u64, flat, nr, prod)?;
        let end = s.add(u64, v.base, size)?;
        let a = s.add(u64, v.base, off)?;
        (align4(s, a)?, Some(end))
    } else {
        let base = c.get64(StateReg::Sgpr(sbase), StateReg::Sgpr(sbase + 1))?;
        let a = c.s.add(u64, base, off)?;
        // A sum past 2^64 is a memory error, not a wrapped address (review A6, ASSUMED,
        // as the interpreter).
        let over = c.s.cmp(Op::ULessThan, a, base)?;
        c.fault_stop(Fault::Memory, o, over)?;
        (align4(&mut c.s, a)?, None)
    };
    let yes = c.s.boolc(true);
    // "If the memory address is out-of-range (clamped), the operation is not performed for
    // any Dwords that are out-of-range" (7.4, whatever SDST is: review round 2, B5).
    let in_range = |c: &mut Ctx, a: Word| -> CResult<Word> {
        Ok(match limit {
            Some(end) => {
                let k4 = c.s.u64c(4);
                let e = c.s.add(u64, a, k4)?;
                c.s.cmp(Op::ULessThanEqual, e, end)?
            }
            None => yes,
        })
    };
    let Operand::Sgpr(d) = sdst else {
        // A special register: one or two dwords. The old value is read only when a dword
        // may be out of range (`s_buffer_load`): `s_load` into VCC after a `v_cmp` must not
        // read the per-lane mask (review round 3, C4).
        if n == 1 {
            let inr = in_range(c, addr)?;
            let w = load_word(c, o, addr, inr, sbase)?;
            let w = if limit.is_some() {
                let old = c.src(o, i, sdst)?;
                let u32 = c.s.t.u32;
                c.s.select(u32, inr, w, old)?
            } else {
                w
            };
            return c.dst(o, i, sdst, w);
        }
        if n == 2 {
            let old = if limit.is_some() {
                let old = c.src64(o, i, sdst, crate::regs::Wide::Zero)?;
                Some(c.s.split(old)?)
            } else {
                None
            };
            let u32 = c.s.t.u32;
            let inr0 = in_range(c, addr)?;
            let mut w0 = load_word(c, o, addr, inr0, sbase)?;
            let k4 = c.s.u64c(4);
            let a1 = c.s.add(u64, addr, k4)?;
            let inr1 = in_range(c, a1)?;
            let mut w1 = load_word(c, o, a1, inr1, sbase)?;
            if let Some((old0, old1)) = old {
                w0 = c.s.select(u32, inr0, w0, old0)?;
                w1 = c.s.select(u32, inr1, w1, old1)?;
            }
            let v = c.s.pack(w0, w1)?;
            return c.dst64(o, i, sdst, v);
        }
        return Err(unsupported(o, i, "SMRD wide load to a special register"));
    };
    for k in 0..n {
        let r = StateReg::Sgpr(
            d.checked_add(k as u8)
                .ok_or_else(|| unsupported(o, i, "SGPR outside the wave's allocation"))?,
        );
        let kk = c.s.u64c(4 * u64::from(k));
        let a = c.s.add(u64, addr, kk)?;
        let inr = in_range(c, a)?;
        let w = load_word(c, o, a, inr, sbase)?;
        let nv = if limit.is_some() {
            // The old value matters only on OOB. An ABI may refuse that path
            // before supplying an unreachable placeholder, including when the
            // previous destination held a mask. Otherwise the normal W2/W3
            // scalar read rules apply; no whole-wave mask is fabricated.
            let supplied =
                if !c.regs.definite.contains(&r) || c.spread(r) != crate::abi::Spread::Wave {
                    let spread = c.spread(r);
                    c.abi
                        .scalar_load_old(&mut c.s, r, inr, spread)
                        .map_err(abi(Some(o)))?
                } else {
                    None
                };
            let old = if let Some(old) = supplied {
                old
            } else {
                c.get(r)?
            };
            let u32 = c.s.t.u32;
            c.s.select(u32, inr, w, old)?
        } else {
            w
        };
        c.set(r, nv)?;
    }
    Ok(())
}

/// MUBUF and MTBUF loads and stores (guide 8.1; `interp/vmem.rs` `buffer`).
pub(crate) fn buffer(c: &mut Ctx, o: usize, i: &Instruction) -> CResult<()> {
    let Body::Buffer {
        offset,
        offen,
        idxen,
        addr64,
        lds,
        dfmt,
        nfmt,
        vaddr,
        vdata,
        srsrc,
        tfe,
        soffset,
        ..
    } = i.body
    else {
        return Err(unsupported(o, i, "not a buffer instruction"));
    };
    let name = i.name();
    if addr64 {
        return Err(unsupported(o, i, "ADDR64 buffer addressing"));
    }
    if lds {
        return Err(unsupported(o, i, "buffer load to LDS"));
    }
    if tfe {
        return Err(unsupported(o, i, "TFE"));
    }
    if name.starts_with("buffer_atomic") {
        return Err(unsupported(
            o,
            i,
            "buffer atomics (not in port 8d, rule R-M4)",
        ));
    }
    let typed = name.starts_with("tbuffer");
    let format = typed || name.contains("_format_");
    let store = name.contains("store");
    // What the opcode moves: (bits, components, nfmt) known statically, or from the V#.
    enum Kind {
        Fixed { bits: u32, n: u32, nf: u32 },
        Typed { bits: u32, n: u32, nf: u32 },
        Resource,
    }
    let count = name.rsplit('_').next().map_or(1, |t| t.len()) as u32;
    let kind = if typed {
        let Some((b, k)) = dfmt_bits(u32::from(dfmt)) else {
            return Err(unsupported(o, i, "packed or invalid data format"));
        };
        let nf = u32::from(nfmt);
        let readable = b == 32 || nf != 7 || b == 16;
        let writable = b == 32 || matches!(nf, 0 | 1 | 4 | 5) || (nf == 7 && b == 16);
        if !store && !readable {
            return Err(unsupported(o, i, "number format not readable"));
        }
        if store && !writable {
            return Err(unsupported(o, i, "number format not writable"));
        }
        Kind::Typed {
            bits: b,
            n: k.min(count),
            nf,
        }
    } else if format {
        Kind::Resource
    } else {
        let tail = name
            .trim_start_matches("buffer_")
            .split_once('_')
            .map_or("", |x| x.1);
        let (bits, n) = match tail {
            "ubyte" | "byte" | "sbyte" => (8, 1),
            "ushort" | "short" | "sshort" => (16, 1),
            "dword" => (32, 1),
            "dwordx2" => (32, 2),
            "dwordx3" => (32, 3),
            "dwordx4" => (32, 4),
            _ => return Err(crate::regs::unimplemented(o, i, "MUBUF opcode")),
        };
        let nf = if tail == "sbyte" || tail == "sshort" {
            5
        } else {
            4
        };
        Kind::Fixed { bits, n, nf }
    };
    if !store {
        no_load_after_store(c, o, i)?;
    }
    // VGPRs the instruction names must be in the allocation (reads and writes check).
    let width = match kind {
        Kind::Fixed { n, .. } => n,
        _ => count,
    };
    let v = VSharp::read(c, srsrc)?;
    let live = c.live(o)?;
    let live = c
        .abi
        .buffer_live(&mut c.s, v.words, live)
        .map_err(abi(Some(o)))?;
    // Every buffer access may stop some lanes (rule R-M7).
    c.flow.lane_fault = true;
    let soff = c.src(o, i, soffset)?;
    let s = &mut c.s;
    let u32 = s.t.u32;
    let z = s.u32c(0);
    let not_buffer = s.cmp(Op::INotEqual, v.kind, z)?;
    let bad = and(s, live, not_buffer)?;
    c.fault_stop(Fault::Resource, o, bad)?;
    let s = &mut c.s;
    let unbound = v.unbound(s)?;
    let bound = not(s, unbound)?;
    let go = and(s, live, bound)?;
    // Per component: bits, nfmt, whether present.
    let (bits, ncomp, nf, valid) = match kind {
        Kind::Fixed { bits, n, nf } | Kind::Typed { bits, n, nf } => {
            (s.u32c(bits), s.u32c(n), s.u32c(nf), s.boolc(true))
        }
        Kind::Resource => {
            let (b, k, ok) = dfmt_runtime(s, v.dfmt)?;
            let cnt = s.u32c(count);
            let n = s.ext(u32, glsl::U_MIN, &[k, cnt])?;
            (b, n, v.nfmt, ok)
        }
    };
    if matches!(kind, Kind::Resource) {
        let invalid = not(s, valid)?;
        let bad = and(s, go, invalid)?;
        c.fault_stop(Fault::Format, o, bad)?;
    }
    let s = &mut c.s;
    let go = and(s, go, valid)?;
    // Address: index (vindex, plus the lane with ADD_TID), offset (voffset, plus OFFSET).
    let lane = c.lane(o)?;
    let mut index = c.s.u32c(0);
    if idxen {
        index = c.get(StateReg::Vgpr(vaddr))?;
    }
    let s = &mut c.s;
    let tid = s.nz(v.add_tid)?;
    let lane_t = s.select(u32, tid, lane, z)?;
    let index = s.add(u32, index, lane_t)?;
    let voff = if offen {
        let r = vaddr
            .checked_add(u8::from(idxen))
            .ok_or_else(|| unsupported(o, i, "VGPR outside the wave's allocation"))?;
        c.get(StateReg::Vgpr(r))?
    } else {
        z
    };
    let s = &mut c.s;
    let imm = s.u32c(u32::from(offset));
    let off = s.add(u32, voff, imm)?;
    let k8 = s.u32c(8);
    let bytes_per = s.op2(Op::UDiv, u32, bits, k8)?;
    let elem = s.op2(Op::IMul, u32, bytes_per, ncomp)?;
    let is32 = eq(s, bits, 32)?;
    let mut regs = Vec::new();
    let vector = if !store && width <= 4 {
        if let Kind::Typed { bits: 32, n, .. } = kind {
            n > 1
        } else {
            false
        }
    } else {
        false
    };
    if vector {
        let Kind::Typed { n, .. } = kind else {
            unreachable!()
        };
        regs = load_vector32(c, o, v.words, srsrc, idxen, index, off, soff, n, width, go)?;
    }
    for k in 0..if vector { 0 } else { width } {
        let s = &mut c.s;
        let kk = s.u32c(k);
        let present = s.cmp(Op::ULessThan, kk, ncomp)?;
        let byte = s.op2(Op::IMul, u32, bytes_per, kk)?;
        let ob = s.add(u32, off, byte)?;
        let (coff, len) = if format { (off, elem) } else { (ob, bytes_per) };
        if !store
            && matches!(
                kind,
                Kind::Fixed { bits: 32, .. } | Kind::Typed { bits: 32, .. }
            )
        {
            let guard = and(s, go, present)?;
            let value = load_component32(
                c, o, v.words, srsrc, idxen, index, ob, coff, soff, len, guard,
            )?;
            // Every 32-bit number format is a bit-preserving load. Absent and
            // out-of-range components return zero, including formatted loads.
            regs.push(value);
            continue;
        }
        let inr = in_range(s, &v, index, coff, soff, idxen, len)?;
        let bo = buffer_offset(s, &v, index, ob)?;
        let u64 = s.u64();
        let soff64 = s.op1(Op::UConvert, u64, soff)?;
        let bo64 = s.op1(Op::UConvert, u64, bo)?;
        let va = s.add(u64, v.base, soff64)?;
        let va = s.add(u64, va, bo64)?;
        let va_al = align4(s, va)?;
        let va = s.select(u64, is32, va_al, va)?;
        let g = and(s, go, present)?;
        if store {
            let src = c.get(StateReg::Vgpr(vdata.checked_add(k as u8).ok_or_else(
                || unsupported(o, i, "VGPR outside the wave's allocation"),
            )?))?;
            let s = &mut c.s;
            let (raw, ok) = from_reg(s, src, bits, nf)?;
            let unw = not(s, ok)?;
            let bad = and(s, g, unw)?;
            c.fault_stop(Fault::Format, o, bad)?;
            let wg = and(&mut c.s, g, inr)?;
            write_bits(c, o, va, raw, bits, wg)?;
        } else {
            let rg = and(s, g, inr)?;
            let raw = read_buffer_bits(c, o, va, bits, rg, Some(srsrc))?;
            let s = &mut c.s;
            let (val, ok) = match kind {
                Kind::Fixed { bits, nf, .. } | Kind::Typed { bits, nf, .. } => {
                    (image_to_reg(s, raw, bits, nf)?, s.boolc(true))
                }
                Kind::Resource => to_reg(s, raw, bits, nf)?,
            };
            // Format accesses out of range give 0 without conversion; dword ones convert
            // the 0 (as the interpreter).
            let converts = if format { inr } else { s.boolc(true) };
            let need = and(s, g, converts)?;
            if matches!(kind, Kind::Resource) {
                let unr = not(s, ok)?;
                let bad = and(s, need, unr)?;
                c.fault_stop(Fault::Format, o, bad)?;
            }
            let s = &mut c.s;
            let val = s.select(u32, converts, val, z)?;
            let val = s.select(u32, present, val, z)?;
            regs.push(val);
        }
    }
    if store {
        c.flow.stored = true;
        return Ok(());
    }
    let s = &mut c.s;
    let out: Vec<Word> = if format && !typed {
        // dst_sel: 0 = 0, 1 = 1 (1.0 for float and normalised formats), 4-7 = R, G, B, A.
        let int = {
            let a = eq(s, v.nfmt, 4)?;
            let b = eq(s, v.nfmt, 5)?;
            or(s, a, b)?
        };
        let (one_i, one_f) = (s.u32c(1), s.u32c(0x3f80_0000));
        let one = s.select(u32, int, one_i, one_f)?;
        let mut full = [z; 4];
        for (k, f) in full.iter_mut().enumerate() {
            let sel = v.dst_sel[k];
            let mut x = z;
            let is1 = eq(s, sel, 1)?;
            x = s.select(u32, is1, one, x)?;
            for (c4, r) in regs.iter().enumerate() {
                let is = eq(s, sel, 4 + c4 as u32)?;
                x = s.select(u32, is, *r, x)?;
            }
            *f = x;
        }
        full[..width as usize].to_vec()
    } else {
        regs
    };
    for (k, x) in out.into_iter().enumerate() {
        let s = &mut c.s;
        let x = s.select(u32, unbound, z, x)?;
        let r = StateReg::Vgpr(
            vdata
                .checked_add(k as u8)
                .ok_or_else(|| unsupported(o, i, "VGPR outside the wave's allocation"))?,
        );
        let nv = if c.proven_active() {
            x
        } else {
            let old = c.get(r)?;
            c.s.select(u32, live, x, old)?
        };
        c.set(r, nv)?;
    }
    Ok(())
}
