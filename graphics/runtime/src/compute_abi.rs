// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Host ABI for GCN compute dispatches on Vulkan (S35 GPU compute, phase 1;
//! docs/research/s35-gpu-compute.md). Buffer-only programs: no images, LDS,
//! workgroup barriers, exports or messages.
//!
//! * The launch follows `opgpu_gcn_spirv::compute`: one Vulkan workgroup per GCN
//!   workgroup, local size COMPUTE_NUM_THREAD_X/Y/Z, 64-lane waves in linear order.
//!   Workgroup SGPRs are WorkgroupId plus COMPUTE_START (push constants); thread VGPRs
//!   are LocalInvocationId; user SGPRs come from the launch words in the heap.
//! * Loads translate guest VAs through the same MAP mirror walk and byte coverage
//!   as graphics (`shader::mirror_word`). The mirror is read-only.
//! * Stores never reach guest memory or the mirror. Each stored word goes to a
//!   staging page in the scratch store pool, found by guest page in an open-addressed
//!   table, and its bytes are marked in the page's byte mask. The executor reads the
//!   pool after completion and commits the marked bytes through the same checked MAP
//!   write path and all-or-nothing commit as the interpreter (`compute.rs`).
//!   Because loads never observe this dispatch's stores, the R-M7 wave barrier the
//!   recompiler asks for has nothing to order and is empty here.
use opgpu_drawstate::launch::{Axis, Launch, SgprInput, VgprInput};
use opgpu_gcn_spirv::{
    abi::*,
    compute::{self as launch_model, Builtins, Group},
    rspirv::{dr::Operand, spirv::*},
    AbiError, HostAbi, Spv,
};
type R<T> = Result<T, AbiError>;

// Push-constant words (u32 index). Addresses are u64 little-endian pairs.
pub(crate) const PUSH_ROOT: usize = 0;
pub(crate) const PUSH_STATUS: usize = 2;
pub(crate) const PUSH_USER: usize = 4;
pub(crate) const PUSH_KEYS: usize = 6;
pub(crate) const PUSH_MASKS: usize = 8;
pub(crate) const PUSH_DATA: usize = 10;
pub(crate) const PUSH_CODE: usize = 12;
pub(crate) const PUSH_START: usize = 14;
pub(crate) const PUSH_SLOT_MASK: usize = 17;
const PUSH_WORDS: u32 = (opgpu_vulkan::GUEST_COMPUTE_PUSH_BYTES / 4) as u32;

/// Bytes of one staged guest page, the granule of the store pool.
pub(crate) const STORE_PAGE: usize = 4096;
/// Byte-mask bytes of one staged page: one bit per guest byte.
pub(crate) const STORE_MASK: usize = STORE_PAGE / 8;
/// Linear probes before a store reports the pool full.
const STORE_PROBES: u32 = 64;
/// Executor refusal, not a program fault: the store pool has no slot for a page.
/// The dispatch then runs on the interpreter.
pub(crate) const STORE_POOL_FULL: u32 = 1 << 28;
const NO_SLOT: u32 = u32::MAX;

pub(crate) struct ComputeAbi {
    pub launch: Launch,
    pub group: Group,
    builtins: Builtins,
    push: Word,
}

impl ComputeAbi {
    pub fn new(launch: Launch, group: Group) -> Self {
        Self {
            launch,
            group,
            builtins: Builtins::default(),
            push: 0,
        }
    }
    fn word(&self, s: &mut Spv, index: usize) -> R<Word> {
        let ptr = s.b.type_pointer(None, StorageClass::PushConstant, s.t.u32);
        let index = s.u32c(index as u32);
        let p = s.b.access_chain(ptr, None, self.push, [index])?;
        Ok(s.load(s.t.u32, p)?)
    }
    fn address(&self, s: &mut Spv, index: usize) -> R<Word> {
        let lo = self.word(s, index)?;
        let hi = self.word(s, index + 1)?;
        Ok(s.pack(lo, hi)?)
    }
    fn status_ptr(&self, s: &mut Spv) -> R<Word> {
        let addr = self.address(s, PUSH_STATUS)?;
        let (p, _) = s.physical();
        Ok(s.op1(Op::ConvertUToPtr, p, addr)?)
    }
    /// OR `bit` into the dispatch status when `when` holds.
    fn report(&self, s: &mut Spv, bit: u32, when: Word) -> R<()> {
        let p = self.status_ptr(s)?;
        let bit = s.u32c(bit);
        let scope = s.u32c(Scope::Device as u32);
        let sem = s.u32c(0);
        s.when(when, |s| {
            s.b.atomic_or(s.t.u32, None, p, scope, sem, bit)?;
            Ok(())
        })?;
        Ok(())
    }
    /// The pool slot of guest page `page` (u32, VA >> 12), inserting it on first use,
    /// or NO_SLOT when STORE_PROBES consecutive slots hold other pages.
    fn store_slot(&self, s: &mut Spv, page: Word) -> R<Word> {
        let keys = self.address(s, PUSH_KEYS)?;
        let mask = self.word(s, PUSH_SLOT_MASK)?;
        let u32 = s.t.u32;
        let wide = s.u64();
        s.helper(
            "compute_store_slot",
            u32,
            &[(u32, page), (wide, keys), (u32, mask)],
            |s, p| {
                let (page, keys, mask) = (p[0], p[1], p[2]);
                let one = s.u32c(1);
                let key = s.add(u32, page, one)?;
                // Fibonacci hashing; the table is a power of two.
                let golden = s.u32c(0x9e37_79b1);
                let h = s.op2(Op::IMul, u32, page, golden)?;
                let sixteen = s.u32c(16);
                let high = s.shr(u32, h, sixteen)?;
                let h = s.xor(u32, h, high)?;
                let h = s.and(u32, h, mask)?;
                let slot = s.global(u32, StorageClass::Private);
                let at = s.global(u32, StorageClass::Private);
                let count = s.global(u32, StorageClass::Private);
                let none = s.u32c(NO_SLOT);
                let zero = s.u32c(0);
                s.store(slot, none)?;
                s.store(at, h)?;
                s.store(count, zero)?;
                let (header, body, cont, merge) = (s.b.id(), s.b.id(), s.b.id(), s.b.id());
                s.b.branch(header)?;
                s.b.begin_block(Some(header))?;
                let n = s.load(u32, count)?;
                let probes = s.u32c(STORE_PROBES);
                let more = s.cmp(Op::ULessThan, n, probes)?;
                let found = s.load(u32, slot)?;
                let open = s.cmp(Op::IEqual, found, none)?;
                let go = s.op2(Op::LogicalAnd, s.t.bool, more, open)?;
                s.b.loop_merge(merge, cont, LoopControl::NONE, [])?;
                s.b.branch_conditional(go, body, merge, [])?;
                s.b.begin_block(Some(body))?;
                let index = s.load(u32, at)?;
                let index64 = s.op1(Op::UConvert, wide, index)?;
                let four = s.u64c(4);
                let off = s.op2(Op::IMul, wide, index64, four)?;
                let addr = s.add(wide, keys, off)?;
                let (p32, _) = s.physical();
                let ptr = s.op1(Op::ConvertUToPtr, p32, addr)?;
                let scope = s.u32c(Scope::Device as u32);
                let sem = s.u32c(0);
                let old =
                    s.b.atomic_compare_exchange(u32, None, ptr, scope, sem, sem, key, zero)?;
                let empty = s.cmp(Op::IEqual, old, zero)?;
                let same = s.cmp(Op::IEqual, old, key)?;
                let hit = s.op2(Op::LogicalOr, s.t.bool, empty, same)?;
                let chosen = s.select(u32, hit, index, none)?;
                s.store(slot, chosen)?;
                let next = s.add(u32, index, one)?;
                let next = s.and(u32, next, mask)?;
                s.store(at, next)?;
                s.b.branch(cont)?;
                s.b.begin_block(Some(cont))?;
                let n = s.load(u32, count)?;
                let n = s.add(u32, n, one)?;
                s.store(count, n)?;
                s.b.branch(header)?;
                s.b.begin_block(Some(merge))?;
                Ok::<_, AbiError>(s.load(u32, slot)?)
            },
        )
    }
    /// Whether `va` (u64) is inside the 40-bit GPU VA space, and its page (u32).
    fn page_of(s: &mut Spv, va: Word) -> R<(Word, Word)> {
        let wide = s.u64();
        let forty = s.u64c(40);
        let high = s.shr(wide, va, forty)?;
        let zero = s.u64c(0);
        let inside = s.cmp(Op::IEqual, high, zero)?;
        let twelve = s.u64c(12);
        let page = s.shr(wide, va, twelve)?;
        let page = s.op1(Op::UConvert, s.t.u32, page)?;
        Ok((inside, page))
    }
}

impl HostAbi for ComputeAbi {
    fn atomic_buffer_stores(&self) -> bool {
        true
    }
    fn initially_active(&self) -> bool {
        // Exactly COMPUTE_NUM_THREAD invocations exist, and each is in its wave's EXEC.
        true
    }
    fn begin(&mut self, s: &mut Spv) -> R<()> {
        self.builtins = Builtins::declare(s);
        let ty = s.b.type_struct((0..PUSH_WORDS).map(|_| s.t.u32));
        s.b.decorate(ty, Decoration::Block, []);
        for i in 0..PUSH_WORDS {
            s.b.member_decorate(ty, i, Decoration::Offset, [Operand::LiteralBit32(i * 4)]);
        }
        self.push = s.global(ty, StorageClass::PushConstant);
        Ok(())
    }
    fn initial(&mut self, s: &mut Spv, r: StateReg) -> R<Word> {
        let axis = |a: Axis| match a {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        };
        match r {
            StateReg::Exec(half) => self.builtins.exec(s, self.group, half),
            StateReg::Sgpr(n) if n < self.launch.user_sgprs => {
                let base = self.address(s, PUSH_USER)?;
                let off = s.u64c(u64::from(n) * 4);
                let wide = s.u64();
                let at = s.add(wide, base, off)?;
                Ok(s.load_u32_at(at)?)
            }
            StateReg::Sgpr(n) => match self.launch.sgprs.iter().find(|(r, _)| *r == n) {
                Some(&(_, SgprInput::WorkgroupId(a))) => {
                    let id = self.builtins.workgroup_id(s, axis(a))?;
                    let start = self.word(s, PUSH_START + axis(a))?;
                    Ok(s.add(s.t.u32, id, start)?)
                }
                // TG_SIZE, scratch and other system values have no launch contract.
                _ => Err(AbiError::Undefined(r)),
            },
            StateReg::Vgpr(n) => match self.launch.vgprs.iter().find(|(v, _)| *v == n) {
                Some(&(_, VgprInput::ThreadId(a))) => self.builtins.thread_id(s, axis(a)),
                _ => Err(AbiError::Undefined(r)),
            },
            _ => Err(AbiError::Undefined(r)),
        }
    }
    fn lane(&mut self, s: &mut Spv) -> R<Word> {
        self.builtins.lane(s)
    }
    fn sgpr_allocation(&mut self) -> R<u32> {
        Ok(self.launch.rsrc1.sgprs)
    }
    fn vgpr_allocation(&mut self) -> R<u32> {
        Ok(self.launch.rsrc1.vgprs)
    }
    fn initial_mode(&mut self) -> R<u32> {
        let r = self.launch.rsrc1;
        Ok(
            u32::from(r.float_mode)
                | (u32::from(r.dx10_clamp) << 8)
                | (u32::from(r.ieee_mode) << 9),
        )
    }
    fn code_va(&mut self, s: &mut Spv) -> R<Word> {
        self.address(s, PUSH_CODE)
    }
    fn export(&mut self, _: &mut Spv, _: &ExportSite, _: [Word; 4], _: Word) -> R<()> {
        Err(AbiError::Unsupported("compute exports"))
    }
    fn interpolate(&mut self, _: &mut Spv, _: &Interp) -> R<(Word, Option<Word>)> {
        Err(AbiError::Unsupported("pixel interpolation in compute"))
    }
    fn message(&mut self, _: &mut Spv, _: &Message, _: Word, _: [Word; 2]) -> R<()> {
        Err(AbiError::Unsupported("compute messages"))
    }
    fn barrier(&mut self, _: &mut Spv, _: usize) -> R<()> {
        Err(AbiError::Unsupported(
            "s_barrier on the GPU compute route (phase 2)",
        ))
    }
    fn wave_barrier(&mut self, _: &mut Spv) -> R<()> {
        // R-M7 orders a wave's scalar loads before its stores so that no store changes
        // what another invocation's scalar load reads. Stores here are staged in the
        // store pool, which no load reads, so there is nothing to order.
        Ok(())
    }
    fn fault(&mut self, s: &mut Spv, f: Fault, _: usize, when: Word) -> R<()> {
        self.report(s, f.bit(), when)
    }
    fn wave_faulted(&mut self, s: &mut Spv) -> R<Word> {
        // Dispatch-wide: any fault discards the whole dispatch.
        let p = self.status_ptr(s)?;
        let scope = s.u32c(Scope::Device as u32);
        let sem = s.u32c(0);
        let value = s.b.atomic_load(s.t.u32, None, p, scope, sem)?;
        Ok(s.nz(value)?)
    }
    fn end(&mut self, _: &mut dyn State) -> R<()> {
        Ok(())
    }
    fn entry(&mut self, s: &mut Spv, main: Word) -> R<()> {
        launch_model::entry(s, main, self.group, &self.builtins.interface());
        Ok(())
    }
    fn mem_word(&mut self, s: &mut Spv, va: Word, access: Access) -> R<Word> {
        let wide = s.u64();
        if access == Access::Read {
            let root = self.address(s, PUSH_ROOT)?;
            return s.helper(
                "compute_mem_read",
                wide,
                &[(wide, va), (wide, root)],
                |s, p| {
                    let (addr, allowed) = crate::shader::mirror_word(s, p[1], p[0])?;
                    let zero = s.u64c(0);
                    Ok::<_, AbiError>(s.select(wide, allowed, addr, zero)?)
                },
            );
        }
        let (inside, page) = Self::page_of(s, va)?;
        let slot = self.store_slot(s, page)?;
        let none = s.u32c(NO_SLOT);
        let missing = s.cmp(Op::IEqual, slot, none)?;
        let full = s.op2(Op::LogicalAnd, s.t.bool, inside, missing)?;
        self.report(s, STORE_POOL_FULL, full)?;
        let data = self.address(s, PUSH_DATA)?;
        let slot64 = s.op1(Op::UConvert, wide, slot)?;
        let size = s.u64c(STORE_PAGE as u64);
        let base = s.op2(Op::IMul, wide, slot64, size)?;
        let low = s.u64c(STORE_PAGE as u64 - 1);
        let offset = s.and(wide, va, low)?;
        let addr = s.add(wide, data, base)?;
        let addr = s.add(wide, addr, offset)?;
        // Outside the VA space or without a slot: zero, which the recompiler reports
        // as a memory fault; the executor then decides on the interpreter.
        let ok = s.op1(Op::LogicalNot, s.t.bool, missing)?;
        let ok = s.op2(Op::LogicalAnd, s.t.bool, ok, inside)?;
        let zero = s.u64c(0);
        Ok(s.select(wide, ok, addr, zero)?)
    }
    fn mem_witness(&mut self, s: &mut Spv, va: Word, bytes: Word, write: bool) -> R<()> {
        if !write {
            return Ok(());
        }
        // Called after both words were translated (so the page has its slot) and before
        // the store is made: mark exactly the bytes this lane writes.
        let (inside, page) = Self::page_of(s, va)?;
        let slot = self.store_slot(s, page)?;
        let none = s.u32c(NO_SLOT);
        let has = s.cmp(Op::INotEqual, slot, none)?;
        let ok = s.op2(Op::LogicalAnd, s.t.bool, has, inside)?;
        let masks = self.address(s, PUSH_MASKS)?;
        let wide = s.u64();
        let u32 = s.t.u32;
        let slot64 = s.op1(Op::UConvert, wide, slot)?;
        let size = s.u64c(STORE_MASK as u64);
        let base = s.op2(Op::IMul, wide, slot64, size)?;
        let low = s.u64c(STORE_PAGE as u64 - 1);
        let offset = s.and(wide, va, low)?;
        let five = s.u64c(5);
        let word = s.shr(wide, offset, five)?;
        let four = s.u64c(4);
        let word = s.op2(Op::IMul, wide, word, four)?;
        let addr = s.add(wide, masks, base)?;
        let addr = s.add(wide, addr, word)?;
        let offset32 = s.op1(Op::UConvert, u32, offset)?;
        let bit_mask = s.u32c(31);
        let shift = s.and(u32, offset32, bit_mask)?;
        let bits = s.shl(u32, bytes, shift)?;
        let (p32, _) = s.physical();
        let scope = s.u32c(Scope::Device as u32);
        let sem = s.u32c(0);
        s.when(ok, |s| {
            let ptr = s.op1(Op::ConvertUToPtr, p32, addr)?;
            s.b.atomic_or(u32, None, ptr, scope, sem, bits)?;
            Ok(())
        })?;
        Ok(())
    }
}

/// Name every set status bit, like `shader::fault_names` for graphics.
pub(crate) fn status_names(flags: u32) -> Vec<String> {
    (0..32)
        .map(|bit| 1u32 << bit)
        .filter(|bit| flags & bit != 0)
        .map(|bit| {
            if bit == STORE_POOL_FULL {
                "StorePoolFull".to_string()
            } else if let Some(f) = Fault::ALL.into_iter().find(|f| f.bit() == bit) {
                format!("{f:?}")
            } else {
                format!("Unknown({bit:#x})")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_names_cover_pool_and_program_faults() {
        assert_eq!(
            status_names(STORE_POOL_FULL | Fault::Memory.bit() | 1 << 27),
            ["Memory", "Unknown(0x8000000)", "StorePoolFull"]
        );
        assert!(Fault::ALL.iter().all(|f| f.bit() & STORE_POOL_FULL == 0));
    }
}
