// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Scalar facts for buffer hints and a conservative shader read set. A read
//! set is bounded only when every reachable memory access is covered; unknown
//! facts explicitly require the full-MAP refresh. Hints never grant access.
use crate::{Backing, Mappings};
use opgpu_drawstate::state::Shader;
use opgpu_gcn::{
    cfg::{Program, Terminator},
    decode::{Body, SmrdOffset},
    operand::Operand,
};
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "buffer_ranges_tests.rs"]
mod tests;
pub const SLOTS: usize = 104;
pub const TABLE_WORDS: usize = SLOTS * 6;
#[derive(Clone, Copy, Debug, Default)]
pub struct BufferStats {
    pub catalogued: u64,
    pub resolved: u64,
    pub unresolved: u64,
    pub host_us: u64,
}
#[derive(Default, Debug)]
pub struct ReadSet {
    pub ranges: Vec<(u64, u64)>,
    pub wide_reasons: std::collections::BTreeSet<&'static str>,
}
impl ReadSet {
    pub fn add(&mut self, start: u64, len: u64) {
        let Some(end) = start.checked_add(len).and_then(|v| v.checked_add(3)) else {
            self.wide_reasons.insert("address_overflow");
            return;
        };
        // Graphics memory reads are aligned words. Never widen MAP permissions
        // or alias a non-40-bit address back into the accessible domain.
        let end = end.min(1 << 40) & !3;
        let start = start & !3;
        if start < end && len != 0 {
            self.ranges.push((start, end));
        }
    }
    pub fn merge(&mut self, other: Self) {
        self.ranges.extend(other.ranges);
        self.wide_reasons.extend(other.wide_reasons);
    }
    pub fn normalize(&mut self) {
        self.ranges.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::new();
        for (lo, hi) in self.ranges.drain(..) {
            if let Some(last) = merged.last_mut().filter(|r| lo <= r.1) {
                last.1 = last.1.max(hi);
            } else {
                merged.push((lo, hi));
            }
        }
        self.ranges = merged;
    }
    pub fn bounded(&self) -> Option<&[(u64, u64)]> {
        self.wide_reasons
            .is_empty()
            .then_some(self.ranges.as_slice())
    }
}
pub struct Discovery {
    pub bases: [Option<u64>; SLOTS],
    pub reads: ReadSet,
}
type Regs = [Option<u32>; SLOTS];

pub fn discover(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
    subs: &BTreeMap<u64, Program>,
    aliases: &[(u64, u64)],
) -> [Option<u64>; SLOTS] {
    analyze(maps, backing, ctx, shader, p, subs, aliases).bases
}
pub fn analyze(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &Program,
    subs: &BTreeMap<u64, Program>,
    aliases: &[(u64, u64)],
) -> Discovery {
    let plan = crate::shader_analysis::Plan::new(p);
    let subs = subs
        .iter()
        .map(|(&va, p)| {
            (
                va,
                std::sync::Arc::new(crate::shader_analysis::Plan::new(p)),
            )
        })
        .collect();
    analyze_plan(maps, backing, ctx, shader, &plan, &subs, aliases)
}
pub(crate) fn analyze_plan(
    maps: &Mappings,
    backing: &impl Backing,
    ctx: u32,
    shader: &Shader,
    p: &crate::shader_analysis::Plan,
    subs: &BTreeMap<u64, std::sync::Arc<crate::shader_analysis::Plan>>,
    aliases: &[(u64, u64)],
) -> Discovery {
    let mut r = [None; SLOTS];
    for (d, v) in r
        .iter_mut()
        .zip(&shader.user_data)
        .take(shader.user_sgprs() as usize)
    {
        *d = Some(*v);
    }
    let mut a = Analysis {
        maps,
        backing,
        ctx,
        subs,
        aliases,
        bases: [None; SLOTS],
        budget: 8192,
        reads: ReadSet::default(),
    };
    a.run(p, r, 0, shader.addr);
    a.reads.normalize();
    Discovery {
        bases: a.bases,
        reads: a.reads,
    }
}
fn value(r: &Regs, v: Operand) -> Option<u32> {
    match v {
        Operand::Sgpr(n) => r.get(n as usize).copied().flatten(),
        Operand::Int(n) => Some(n as i32 as u32),
        Operand::Literal(n) => Some(n),
        _ => None,
    }
}
fn base(r: &Regs, n: u8, buffer: bool) -> Option<u64> {
    let lo = r.get(n as usize).copied().flatten()?;
    let hi = r.get(n as usize + 1).copied().flatten()?;
    Some(u64::from(lo) | (u64::from(if buffer { hi & 255 } else { hi }) << 32))
}
fn forget(r: &mut Regs, d: Operand, n: usize) {
    if let Operand::Sgpr(d) = d {
        for v in r.iter_mut().skip(d as usize).take(n) {
            *v = None;
        }
    }
}
struct Analysis<'a, B> {
    maps: &'a Mappings,
    backing: &'a B,
    ctx: u32,
    subs: &'a BTreeMap<u64, std::sync::Arc<crate::shader_analysis::Plan>>,
    aliases: &'a [(u64, u64)],
    bases: [Option<u64>; SLOTS],
    budget: usize,
    reads: ReadSet,
}
impl<B: Backing> Analysis<'_, B> {
    fn run(
        &mut self,
        p: &crate::shader_analysis::Plan,
        initial: Regs,
        depth: usize,
        code_va: u64,
    ) -> Regs {
        if depth > 8 {
            self.reads.wide_reasons.insert("call_depth");
            return [None; SLOTS];
        }
        self.reads.add(code_va, p.extent as u64 * 4);
        // Loops and relative SGPR addressing can invalidate arbitrary facts.
        if p.relative || p.loops {
            self.reads.wide_reasons.insert("relative_register_or_loop");
            return [None; SLOTS];
        }
        let mut incoming = vec![None; p.blocks.len()];
        incoming[0] = Some(initial);
        let mut output: Option<Regs> = None;
        for (bi, block) in p.blocks.iter().enumerate() {
            let Some(mut r) = incoming[bi] else { continue };
            let mut call_address = None;
            // Only adjacent add/addc chains are inferred. An intervening
            // instruction or CFG edge discards the SCC fact; never guess carry.
            let mut carry = None;
            for step in &block.steps {
                let instruction_offset = step.offset;
                let i = &step.instruction;
                if step.cost > 1 {
                    carry = None;
                }
                let carry_in = carry.take();
                if self.budget < step.cost {
                    self.reads.wide_reasons.insert("analysis_budget");
                    return [None; SLOTS];
                }
                self.budget -= step.cost;
                if i.format == opgpu_gcn::decode::Format::Sop1 && i.op == 33 {
                    // The target may alias the return pair. Capture it before
                    // invalidating the destination, just as the CP reads it.
                    if let Terminator::Call { target, .. } = block.term {
                        call_address = base(&r, target, false);
                    }
                }
                match i.body {
                    Body::Buffer {
                        srsrc,
                        soffset,
                        idxen,
                        offen,
                        offset,
                        ..
                    } => {
                        self.buffer(&r, srsrc, soffset, idxen, offen, offset);
                        if let Some(b) = base(&r, srsrc, true) {
                            if let Some(slot) = self.bases.get_mut(srsrc as usize) {
                                slot.get_or_insert(b);
                            }
                        }
                    }
                    Body::Mimg { srsrc, r128, .. } => {
                        let resource = r
                            .get(srsrc as usize..srsrc as usize + if r128 { 4 } else { 8 })
                            .and_then(|r| r.iter().copied().collect::<Option<Vec<_>>>())
                            .and_then(|w| p.resource(&w).ok());
                        if let Some(resource) = resource {
                            let s = resource.surface();
                            self.reads.add(s.base, s.bytes);
                        } else {
                            self.reads.wide_reasons.insert("image_descriptor");
                        }
                    }
                    Body::Smrd {
                        sdst,
                        sbase,
                        offset,
                    } if crate::shader_analysis::scalar_load(i.op).is_some() => {
                        let (n, buffer) = crate::shader_analysis::scalar_load(i.op).unwrap();
                        let b = base(&r, sbase, buffer);
                        let off = match offset {
                            SmrdOffset::Imm(v) => Some(u64::from(v) * 4),
                            SmrdOffset::Literal(v) => Some(u64::from(v) * 4),
                            SmrdOffset::Sgpr(v) => value(&r, v).map(u64::from),
                        };
                        let start = b
                            .zip(off)
                            .and_then(|(b, o)| b.checked_add(o))
                            .map(|a| a & !3);
                        if let Some(start) = start {
                            self.reads.add(start, n as u64 * 4);
                        } else {
                            self.reads.wide_reasons.insert("scalar_address");
                        }
                        let permitted = if buffer {
                            r.get(sbase as usize + 2)
                                .copied()
                                .flatten()
                                .zip(r.get(sbase as usize + 1).copied().flatten())
                                .and_then(|(nr, word)| {
                                    b?.checked_add(
                                        u64::from(nr) * u64::from(((word >> 16) & 16383).max(1)),
                                    )
                                })
                        } else {
                            Some(u64::MAX)
                        };
                        if let Some(a) = if buffer { b } else { start } {
                            if let Some(slot) = self.bases.get_mut(sbase as usize) {
                                slot.get_or_insert(a);
                            }
                        }
                        forget(&mut r, sdst, n);
                        if let (Some(start), Some(limit), Operand::Sgpr(d)) =
                            (start, permitted, sdst)
                        {
                            for k in 0..n {
                                let Some(at) = start.checked_add(k as u64 * 4) else {
                                    continue;
                                };
                                if at.checked_add(4).is_none_or(|end| end > limit)
                                    || self.aliases.iter().any(|&(lo, hi)| at < hi && at + 4 > lo)
                                {
                                    continue;
                                }
                                let mut bytes = [0; 4];
                                if self
                                    .maps
                                    .read(self.backing, self.ctx, at, &mut bytes)
                                    .is_ok()
                                {
                                    if let Some(dst) = r.get_mut(d as usize + k) {
                                        *dst = Some(u32::from_le_bytes(bytes));
                                    }
                                }
                            }
                        }
                    }
                    Body::Sop1 { sdst, ssrc0 } => {
                        let n = step.dst_words;
                        let lo = if i.op == 31 {
                            code_va
                                .checked_add((instruction_offset as u64 + u64::from(i.dwords)) * 4)
                                .map(|v| v as u32)
                        } else {
                            value(&r, ssrc0)
                        };
                        let hi = if n == 2 {
                            if i.op == 31 {
                                code_va
                                    .checked_add(
                                        (instruction_offset as u64 + u64::from(i.dwords)) * 4,
                                    )
                                    .map(|v| (v >> 32) as u32)
                            } else {
                                match ssrc0 {
                                    Operand::Sgpr(v) => r.get(v as usize + 1).copied().flatten(),
                                    Operand::Int(v) => Some(if v < 0 { u32::MAX } else { 0 }),
                                    // s_mov_b64 uses Wide::Zero for a literal,
                                    // unlike inline negative integer operands.
                                    Operand::Literal(_) => Some(0),
                                    _ => None,
                                }
                            }
                        } else {
                            None
                        };
                        forget(&mut r, sdst, n);
                        if matches!(i.op, 3 | 4 | 31) {
                            if let Operand::Sgpr(d) = sdst {
                                if let Some(v) = r.get_mut(d as usize) {
                                    *v = lo;
                                }
                                if n == 2 {
                                    if let Some(v) = r.get_mut(d as usize + 1) {
                                        *v = hi;
                                    }
                                }
                            }
                        }
                    }
                    Body::Sop2 { sdst, ssrc0, ssrc1 } => {
                        let v = value(&r, ssrc0).zip(value(&r, ssrc1)).and_then(|(a, b)| {
                            Some(match i.op {
                                0 => {
                                    let (v, overflow) = a.overflowing_add(b);
                                    carry = Some(overflow);
                                    v
                                }
                                4 => {
                                    let v = u64::from(a) + u64::from(b) + u64::from(carry_in?);
                                    carry = Some(v > u64::from(u32::MAX));
                                    v as u32
                                }
                                2 => a.wrapping_add(b),
                                1 | 3 => a.wrapping_sub(b),
                                38 => a.wrapping_mul(b),
                                14 => a & b,
                                16 => a | b,
                                18 => a ^ b,
                                30 => a.wrapping_shl(b & 31),
                                32 => a.wrapping_shr(b & 31),
                                _ => return None,
                            })
                        });
                        forget(&mut r, sdst, step.dst_words);
                        if let Operand::Sgpr(d) = sdst {
                            if let Some(dst) = r.get_mut(d as usize) {
                                *dst = v;
                            }
                        }
                    }
                    Body::Sopk { sdst, simm16, .. } => {
                        forget(&mut r, sdst, step.dst_words);
                        if i.op == 0 {
                            if let Operand::Sgpr(d) = sdst {
                                if let Some(dst) = r.get_mut(d as usize) {
                                    *dst = Some(simm16 as i16 as i32 as u32);
                                }
                            }
                        }
                    }
                    Body::Vop1 { vdst, .. } | Body::Vop2 { vdst, .. } => forget(&mut r, vdst, 2),
                    Body::Vop3 { vdst, sdst, .. } => {
                        forget(&mut r, vdst, 2);
                        if let Some(d) = sdst {
                            forget(&mut r, d, 2);
                        }
                    }
                    Body::Flat { .. } => {
                        self.reads.wide_reasons.insert("flat_address");
                    }
                    Body::Smrd { sdst, .. } => {
                        self.reads.wide_reasons.insert("unknown_scalar_memory");
                        forget(&mut r, sdst, 16);
                    }
                    _ => (),
                }
            }
            if self.budget < block.trailing {
                self.reads.wide_reasons.insert("analysis_budget");
                return [None; SLOTS];
            }
            self.budget -= block.trailing;
            if let Terminator::Call { target, .. } = block.term {
                r = if let Some((address, sub)) = call_address
                    .or_else(|| base(&r, target, false))
                    .and_then(|a| self.subs.get(&a).map(|sub| (a, sub)))
                {
                    self.run(sub, r, depth + 1, address)
                } else {
                    self.reads.wide_reasons.insert("call_target");
                    [None; SLOTS]
                };
            }
            if matches!(block.term, Terminator::End | Terminator::Return { .. }) {
                join(&mut output, r);
            }
            for next in block.term.successors() {
                join(&mut incoming[next], r);
            }
        }
        output.unwrap_or([None; SLOTS])
    }
    fn buffer(
        &mut self,
        r: &Regs,
        slot: u8,
        soffset: Operand,
        idxen: bool,
        offen: bool,
        offset: u16,
    ) {
        let raw = r
            .get(slot as usize..slot as usize + 4)
            .and_then(|r| r.iter().copied().collect::<Option<Vec<_>>>());
        let Some(raw) = raw else {
            self.reads.wide_reasons.insert("buffer_descriptor");
            return;
        };
        let v = opgpu_drawstate::descriptor::BufferRsrc(raw.try_into().unwrap());
        let Some(soff) = value(r, soffset) else {
            self.reads.wide_reasons.insert("buffer_soffset");
            return;
        };
        if v.swizzle_enable() {
            self.reads.wide_reasons.insert("buffer_swizzle");
            return;
        }
        let records = u64::from(v.num_records());
        let stride = u64::from(v.stride());
        let bytes = if stride == 0 {
            records.saturating_sub(u64::from(soff))
        } else if idxen || v.add_tid() {
            // The lane-varying index must pass index < records. Typed component
            // offsets can cross the stride checked for the whole element. All
            // offset arithmetic wraps at 32 bits; padding covers word loads.
            (records * stride + 16).min(1 << 32)
        } else if !offen {
            u64::from(offset) + 16
        } else {
            self.reads.wide_reasons.insert("buffer_voffset");
            return;
        };
        if records != 0 && bytes != 0 {
            self.reads.add(v.base() + u64::from(soff), bytes + 4);
        }
    }
}
fn join(dst: &mut Option<Regs>, r: Regs) {
    if let Some(dst) = dst {
        for (a, b) in dst.iter_mut().zip(r) {
            if *a != b {
                *a = None;
            }
        }
    } else {
        *dst = Some(r);
    }
}
