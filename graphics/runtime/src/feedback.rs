// SPDX-License-Identifier: BSD-2-Clause
//! Dirty-target feedback metadata, snapshotted with each draw's private uploads.
//! Host range resolution keeps scans out of the inlined memory-access hot path:
//! Metal LICM was superlinear in the caller's live scalar register state.
use opgpu_gcn_spirv::rspirv::spirv::Word;
use opgpu_gcn_spirv::{rspirv::spirv::Op, Spv};
use std::{collections::BTreeMap, sync::Arc};

// Feedback is independent of the shader translation granule.
const PAGE: u64 = 16384;
const ROOT_BYTES: usize = 131072;
const L2_BYTES: usize = 4096 * 8;
const MASK_BYTES: usize = PAGE as usize / 4 / 8;

/// L1/L2 entries: zero = clean; L2 1 = every word dirty; otherwise a bitmap
/// pointer. One bit per aligned four-byte read: any dirty byte marks that word.
/// This metadata grants no guest read permission; the normal MAP walk and byte
/// coverage check still decide whether the read is allowed.
#[derive(Clone)]
pub(crate) struct Table {
    pub bytes: Arc<[u8]>,
    fixups: Vec<(usize, usize)>,
}
/// Canonical, unrelocated address metadata. Exact alias-union equality is its
/// complete proof: neither guest bytes nor a shader result are retained.
#[derive(Default)]
pub(crate) struct Cache {
    entries: std::collections::VecDeque<(Vec<(u64, u64)>, Arc<Table>)>,
    bytes: usize,
}
impl Cache {
    pub fn get(
        &mut self,
        aliases: &[(u64, u64)],
        profile: &opgpu_vulkan::PreparationProfile,
    ) -> Arc<Table> {
        if let Some((_, table)) = self.entries.iter().find(|(a, _)| a == aliases) {
            profile.count(opgpu_vulkan::PrepCounter::FeedbackHits, 1);
            return table.clone();
        }
        profile.count(opgpu_vulkan::PrepCounter::FeedbackMisses, 1);
        let table = Arc::new(Table::new(aliases));
        const BUDGET: usize = 8 * 1024 * 1024;
        if table.bytes.len()
            + table.fixups.len() * std::mem::size_of::<(usize, usize)>()
            + aliases.len() * std::mem::size_of::<(u64, u64)>()
            > BUDGET
        {
            return table;
        }
        let cached = table.clone();
        let key = aliases.to_vec();
        let size = cached.bytes.len()
            + cached.fixups.capacity() * std::mem::size_of::<(usize, usize)>()
            + key.capacity() * std::mem::size_of::<(u64, u64)>();
        if size <= BUDGET {
            while self.entries.len() >= 64 || self.bytes + size > BUDGET {
                let (a, t) = self.entries.pop_front().unwrap();
                self.bytes -= t.bytes.len()
                    + t.fixups.capacity() * std::mem::size_of::<(usize, usize)>()
                    + a.capacity() * std::mem::size_of::<(u64, u64)>();
            }
            self.bytes += size;
            self.entries.push_back((key, cached));
        }
        table
    }
}
impl Table {
    pub fn new(aliases: &[(u64, u64)]) -> Self {
        let mut pages: BTreeMap<u64, Vec<(usize, usize)>> = BTreeMap::new();
        for &(lo, hi) in aliases {
            // MAP aliases are inside the 40-bit domain. Clip defensively so
            // non-40-bit accesses retain their normal Memory fault.
            let hi = hi.min(1 << 40);
            if lo >= hi {
                continue;
            }
            let mut page = lo & !(PAGE - 1);
            while page < hi {
                let first = (lo.max(page) - page) as usize / 4;
                let end = (hi.min(page + PAGE) - page).div_ceil(4) as usize;
                pages.entry(page).or_default().push((first, end));
                page += PAGE;
            }
        }
        if pages.is_empty() {
            return Self {
                bytes: Arc::from([]),
                fixups: Vec::new(),
            };
        }
        let mut bytes = vec![0; ROOT_BYTES];
        let mut fixups = Vec::new();
        let mut roots = BTreeMap::new();
        for page in pages.keys() {
            roots.entry(page >> 26).or_insert(0);
        }
        for (&root, at) in &mut roots {
            *at = bytes.len();
            fixups.push((root as usize * 8, *at));
            bytes.resize(bytes.len() + L2_BYTES, 0);
        }
        for (page, ranges) in pages {
            let mut mask = [0u8; MASK_BYTES];
            for (lo, hi) in ranges {
                // CPU-only bounded page bitmap construction; never shader code.
                let mut bit = lo;
                while bit < hi && !bit.is_multiple_of(8) {
                    mask[bit / 8] |= 1 << (bit % 8);
                    bit += 1;
                }
                let end = hi / 8 * 8;
                if bit < end {
                    mask[bit / 8..end / 8].fill(255);
                    bit = end;
                }
                while bit < hi {
                    mask[bit / 8] |= 1 << (bit % 8);
                    bit += 1;
                }
            }
            let entry = roots[&(page >> 26)] + ((page >> 14) & 4095) as usize * 8;
            if mask.iter().all(|&v| v == 255) {
                bytes[entry..entry + 8].copy_from_slice(&1u64.to_le_bytes());
            } else {
                fixups.push((entry, bytes.len()));
                bytes.extend_from_slice(&mask);
            }
        }
        Self {
            bytes: bytes.into(),
            fixups,
        }
    }
    pub fn fixups(&self) -> &[(usize, usize)] {
        &self.fixups
    }
    /// Resolve only private metadata pointers, after the host heap is allocated.
    pub fn relocate(&mut self, base: u64) {
        for &(at, offset) in &self.fixups {
            Arc::make_mut(&mut self.bytes)[at..at + 8]
                .copy_from_slice(&(base + offset as u64).to_le_bytes());
        }
    }
}

/// Fixed-depth feedback lookup, independent of the number/order of aliases.
/// va is the aligned word supplied by HostAbi::mem_word. A zero root means no
/// dirty target; do not dereference it (also supports ABI test harnesses).
pub(crate) fn hit(
    s: &mut Spv,
    va: Word,
    root: Word,
) -> Result<Word, opgpu_gcn_spirv::rspirv::dr::Error> {
    let wide = s.u64();
    s.helper(
        "graphics_feedback",
        s.t.bool,
        &[(wide, va), (wide, root)],
        |s, p| {
            let no = s.boolc(false);
            let any = s.nz64(p[1])?;
            s.guarded(s.t.bool, any, no, |s| {
                let wide = s.u64();
                let shift26 = s.u64c(26);
                let i1 = s.shr(wide, p[0], shift26)?;
                let mask1 = s.u64c(16383);
                let i1 = s.and(wide, i1, mask1)?;
                let eight = s.u64c(8);
                let offset = s.op2(Op::IMul, wide, i1, eight)?;
                let at = s.add(wide, p[1], offset)?;
                let l2 = s.load_u64_at(at)?;
                let present = s.nz64(l2)?;
                // L1 is 128 KiB, large enough for every speculative L2/bitmap read.
                let safe_l2 = s.select(wide, present, l2, p[1])?;
                let shift14 = s.u64c(14);
                let i2 = s.shr(wide, p[0], shift14)?;
                let mask2 = s.u64c(4095);
                let i2 = s.and(wide, i2, mask2)?;
                let offset = s.op2(Op::IMul, wide, i2, eight)?;
                let at = s.add(wide, safe_l2, offset)?;
                let entry = s.load_u64_at(at)?;
                let one = s.u64c(1);
                let full = s.cmp(Op::IEqual, entry, one)?;
                let partial = s.cmp(Op::UGreaterThan, entry, one)?;
                let bitmap = s.select(wide, partial, entry, p[1])?;
                let low = s.u64c(PAGE - 1);
                let byte = s.and(wide, p[0], low)?;
                let shift7 = s.u64c(7); // 32 words per bitmap u32 = 128 guest bytes.
                let index = s.shr(wide, byte, shift7)?;
                let four = s.u64c(4);
                let offset = s.op2(Op::IMul, wide, index, four)?;
                let at = s.add(wide, bitmap, offset)?;
                let bits = s.load_u32_at(at)?;
                let byte = s.op1(Op::UConvert, s.t.u32, byte)?;
                let two = s.u32c(2);
                let word = s.shr(s.t.u32, byte, two)?;
                let low31 = s.u32c(31);
                let shift = s.and(s.t.u32, word, low31)?;
                let bit = s.shr(s.t.u32, bits, shift)?;
                let one32 = s.u32c(1);
                let bit = s.and(s.t.u32, bit, one32)?;
                let bit = s.nz(bit)?;
                let partial = s.op2(Op::LogicalAnd, s.t.bool, partial, bit)?;
                let hit = s.op2(Op::LogicalOr, s.t.bool, full, partial)?;
                let hit = s.op2(Op::LogicalAnd, s.t.bool, present, hit)?;
                let shift40 = s.u64c(40);
                let high = s.shr(wide, p[0], shift40)?;
                let zero = s.u64c(0);
                let valid = s.cmp(Op::IEqual, high, zero)?;
                s.op2(Op::LogicalAnd, s.t.bool, valid, hit)
            })
        },
    )
}

/// Conservative vector hint: every word in this 16 KiB feedback page is clean.
/// Partial alias masks deliberately decline the hint, even for clean words.
/// This grants no MAP permission and never records a speculative feedback fault.
pub(crate) fn page_clean(
    s: &mut Spv,
    va: Word,
    root: Word,
) -> Result<Word, opgpu_gcn_spirv::rspirv::dr::Error> {
    let wide = s.u64();
    s.helper(
        "graphics_feedback_page_clean",
        s.t.bool,
        &[(wide, va), (wide, root)],
        |s, p| {
            let yes = s.boolc(true);
            let any = s.nz64(p[1])?;
            s.guarded(s.t.bool, any, yes, |s| {
                let wide = s.u64();
                let shift26 = s.u64c(26);
                let i1 = s.shr(wide, p[0], shift26)?;
                let mask1 = s.u64c(16383);
                let i1 = s.and(wide, i1, mask1)?;
                let eight = s.u64c(8);
                let offset = s.op2(Op::IMul, wide, i1, eight)?;
                let at = s.add(wide, p[1], offset)?;
                let l2 = s.load_u64_at(at)?;
                let zero = s.u64c(0);
                let absent = s.cmp(Op::IEqual, l2, zero)?;
                let safe_l2 = s.select(wide, absent, p[1], l2)?;
                let shift14 = s.u64c(14);
                let i2 = s.shr(wide, p[0], shift14)?;
                let mask2 = s.u64c(4095);
                let i2 = s.and(wide, i2, mask2)?;
                let offset = s.op2(Op::IMul, wide, i2, eight)?;
                let at = s.add(wide, safe_l2, offset)?;
                let entry = s.load_u64_at(at)?;
                let clean = s.cmp(Op::IEqual, entry, zero)?;
                s.op2(Op::LogicalOr, s.t.bool, absent, clean)
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_cache_preserves_canonical_bits_relocation_changes_and_budget() {
        let mut cache = Cache::default();
        let profile = opgpu_vulkan::PreparationProfile::default();
        let aliases = [(0x4001, 0x4002), (0x10000, 0x14000)];
        for base in [0x800000, 0x1000000, 0x800000] {
            let shared = cache.get(&aliases, &profile);
            assert!(Arc::ptr_eq(&shared, &cache.get(&aliases, &profile)));
            let mut cached = (*shared).clone();
            let mut fresh = Table::new(&aliases);
            cached.relocate(base);
            fresh.relocate(base);
            assert_eq!(cached.bytes, fresh.bytes);
            assert_eq!(cached.fixups(), fresh.fixups());
        }
        assert_eq!(cache.entries.len(), 1);
        for n in 0..100 {
            let changed = [(0x4001 + n * 4, 0x4002 + n * 4)];
            assert_eq!(
                cache.get(&changed, &profile).bytes,
                Table::new(&changed).bytes
            );
        }
        assert!(cache.entries.len() <= 64 && cache.bytes <= 8 * 1024 * 1024);
        assert!(cache.get(&[], &profile).bytes.is_empty());
    }
    use opgpu_gcn_spirv::rspirv::{
        dr::{Function, Module, Operand},
        spirv::FunctionControl,
    };

    // Evaluate the actual emitted integer lookup, including its physical loads
    // and branch/phi selection. The oracle below is the original interval test,
    // not a second implementation of the page-table algorithm.
    struct Lookup {
        module: Module,
        function: usize,
    }
    impl Lookup {
        fn new() -> Self {
            Self::build(false)
        }
        fn build(clean_page: bool) -> Self {
            let mut s = Spv::new();
            let ty = s.b.type_function(s.t.void, []);
            s.b.begin_function(s.t.void, None, FunctionControl::NONE, ty)
                .unwrap();
            s.b.begin_block(None).unwrap();
            let va = s.u64c(0);
            let root = s.u64c(0);
            if clean_page {
                page_clean(&mut s, va, root).unwrap();
            } else {
                hit(&mut s, va, root).unwrap();
            }
            s.b.ret().unwrap();
            s.b.end_function().unwrap();
            let module = s.b.module();
            let function = module
                .functions
                .iter()
                .position(|f| f.parameters.len() == 2)
                .unwrap();
            assert!(module
                .functions
                .iter()
                .flat_map(|f| &f.blocks)
                .flat_map(|b| &b.instructions)
                .all(|i| i.class.opcode != Op::LoopMerge));
            Self { module, function }
        }
        fn run(&self, va: u64, root: u64, bytes: &[u8]) -> bool {
            fn id(o: &Operand) -> Word {
                if let Operand::IdRef(n) = o {
                    *n
                } else {
                    panic!("expected ID")
                }
            }
            let mut values = BTreeMap::new();
            let mut widths = BTreeMap::new();
            for i in &self.module.types_global_values {
                if i.class.opcode == Op::TypeInt {
                    if let Operand::LiteralBit32(bits) = i.operands[0] {
                        widths.insert(i.result_id.unwrap(), bits);
                    }
                }
                let value = match i.class.opcode {
                    Op::ConstantTrue => Some(1),
                    Op::ConstantFalse => Some(0),
                    Op::Constant => match i.operands[0] {
                        Operand::LiteralBit32(v) => Some(u64::from(v)),
                        Operand::LiteralBit64(v) => Some(v),
                        _ => panic!("constant"),
                    },
                    _ => None,
                };
                if let Some(value) = value {
                    values.insert(i.result_id.unwrap(), value);
                }
            }
            let function: &Function = &self.module.functions[self.function];
            for (p, value) in function.parameters.iter().zip([va, root]) {
                values.insert(p.result_id.unwrap(), value);
            }
            let mut block = &function.blocks[0];
            let mut previous = 0;
            loop {
                let mut next = None;
                for i in &block.instructions {
                    let v = |k: usize| values[&id(&i.operands[k])];
                    let value = match i.class.opcode {
                        Op::SelectionMerge => None,
                        Op::Branch => {
                            next = Some(id(&i.operands[0]));
                            None
                        }
                        Op::BranchConditional => {
                            next = Some(id(&i.operands[if v(0) != 0 { 1 } else { 2 }]));
                            None
                        }
                        Op::ReturnValue => return v(0) != 0,
                        Op::Phi => Some(
                            i.operands
                                .chunks_exact(2)
                                .find_map(|p| (id(&p[1]) == previous).then(|| values[&id(&p[0])]))
                                .unwrap(),
                        ),
                        Op::ConvertUToPtr | Op::UConvert => Some(v(0)),
                        Op::Load => {
                            let len = widths[&i.result_type.unwrap()] as usize / 8;
                            let at = v(0).checked_sub(root).unwrap() as usize;
                            assert!(
                                root != 0 && at + len <= bytes.len(),
                                "unsafe speculative load"
                            );
                            let mut word = [0; 8];
                            word[..len].copy_from_slice(&bytes[at..at + len]);
                            Some(u64::from_le_bytes(word))
                        }
                        Op::IAdd => Some(v(0).wrapping_add(v(1))),
                        Op::IMul => Some(v(0).wrapping_mul(v(1))),
                        Op::ShiftRightLogical => Some(v(0) >> v(1)),
                        Op::BitwiseAnd => Some(v(0) & v(1)),
                        Op::IEqual => Some(u64::from(v(0) == v(1))),
                        Op::INotEqual => Some(u64::from(v(0) != v(1))),
                        Op::UGreaterThan => Some(u64::from(v(0) > v(1))),
                        Op::LogicalAnd => Some(u64::from(v(0) != 0 && v(1) != 0)),
                        Op::LogicalOr => Some(u64::from(v(0) != 0 || v(1) != 0)),
                        Op::Select => Some(if v(0) != 0 { v(1) } else { v(2) }),
                        op => panic!("unexpected lookup instruction {op:?}"),
                    };
                    if let Some(mut value) = value {
                        if i.result_type.is_some_and(|t| widths.get(&t) == Some(&32)) {
                            value &= u64::from(u32::MAX);
                        }
                        values.insert(i.result_id.unwrap(), value);
                    }
                }
                let label = next.expect("lookup terminator");
                previous = block.label.as_ref().unwrap().result_id.unwrap();
                block = function
                    .blocks
                    .iter()
                    .find(|b| b.label.as_ref().unwrap().result_id == Some(label))
                    .unwrap();
            }
        }
    }
    #[test]
    fn emitted_vector_hint_rejects_entire_partial_and_full_feedback_pages() {
        let lookup = Lookup::build(true);
        let aliases = [(0x4001, 0x4002), (0x10000, 0x14000), (0x4000000, 0x4000004)];
        let mut table = Table::new(&aliases);
        let base = 0x1234_8000;
        table.relocate(base);
        for va in (0..0x20000)
            .step_by(256)
            .chain([0x4000000, 0x4003ffc, 0x4004000, (1 << 40) - 4])
        {
            let lo = va & !(PAGE - 1);
            let clean = !aliases.iter().any(|&(a, b)| a < lo + PAGE && b > lo);
            assert_eq!(lookup.run(va, base, &table.bytes), clean, "word {va:#x}");
        }
        assert!(lookup.run(0x4000, 0, &[]));
        let mut next = Table::new(&[(0x8000, 0x8004)]);
        next.relocate(base + 0x100000);
        assert!(lookup.run(0x4000, base + 0x100000, &next.bytes));
        assert!(!lookup.run(0x8004, base + 0x100000, &next.bytes));
    }
    #[test]
    fn emitted_lookup_matches_interval_overlap_at_pages_roots_and_domain_edges() {
        let lookup = Lookup::new();
        let mut aliases = vec![
            (0x4001, 0x4002),
            (0x8000, 0xc000),
            (0x3fff_ffff, 0x4000_0001),
            ((1 << 40) - 1, 1 << 40),
        ];
        // Many unsorted/overlapping aliases, including a combined full page.
        aliases.extend((0..600).map(|n| {
            let lo = (n % 17 + 3) * (1 << 26) + (n * 997 % PAGE);
            (lo, lo + n % 67 + 1)
        }));
        aliases.extend([(0x10000, 0x12000), (0x12000, 0x14000)]);
        aliases.reverse();
        let mut table = Table::new(&aliases);
        let base = 0x1234_8000;
        table.relocate(base);
        let mut addresses = vec![0, 4, 0x100000, 1 << 40, u64::MAX - 3];
        for &(lo, hi) in &aliases {
            for a in [lo.saturating_sub(4), lo, hi.saturating_sub(4), hi, hi + 4] {
                addresses.push(a & !3);
            }
        }
        for a in addresses {
            let expected = a < 1 << 40
                && aliases
                    .iter()
                    .any(|&(lo, hi)| a < hi && a.wrapping_add(4) > lo);
            assert_eq!(lookup.run(a, base, &table.bytes), expected, "word {a:#x}");
        }
        // The bitmap must distinguish every aligned word of a mixed page.
        for a in (0x4000..0x8000).step_by(4) {
            assert_eq!(lookup.run(a, base, &table.bytes), a == 0x4000);
        }
        assert!(!lookup.run(0x4000, 0, &[]));
        assert!(Table::new(&[]).bytes.is_empty());
        assert!(Table::new(&[(5, 5), (1 << 40, (1 << 40) + 4)])
            .bytes
            .is_empty());
        // Rebuild/relocate for another dirty target: no stale bits or host BDA.
        let mut next = Table::new(&[(0x4008, 0x4009)]);
        let next_base = base + 0x800000;
        next.relocate(next_base);
        assert!(!lookup.run(0x4000, next_base, &next.bytes));
        assert!(lookup.run(0x4008, next_base, &next.bytes));
    }
}
