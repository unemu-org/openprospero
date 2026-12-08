// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Memory: SMRD (guide chapter 7, 12-44 to 12-48), MUBUF and MTBUF (8.1, 12-149 to 12-153),
//! DS (10.3, 3.6.1, 12-142 to 12-148), MIMG (8.2, through [`super::Images`]) and FLAT (not
//! modelled: the flat apertures are not part of the wave state).

use super::fp;
use super::{unimplemented, unsupported, Exec, ImageRequest, InterpError, MemFault, LANES};
use crate::decode::{Body, Instruction, SmrdOffset};
use crate::disasm::mimg_addr_dwords;
use crate::operand::Operand;

/// A buffer resource (V#), guide table 8.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VSharp {
    pub base: u64,
    pub stride: u32,
    pub swizzle: bool,
    pub num_records: u32,
    pub dst_sel: [u8; 4],
    pub nfmt: u8,
    pub dfmt: u8,
    pub element_size: u32,
    pub index_stride: u32,
    pub add_tid: bool,
    pub kind: u8,
}

impl VSharp {
    pub fn of(w: [u32; 4]) -> VSharp {
        VSharp {
            // Liverpool V# has a 40-bit byte base; bits 47:40 are not VA.
            // Decode before adding offsets: a real sum past 2^40 must still fault.
            // See docs/research/t5-setup-page.md, round 4 descriptor evidence.
            base: u64::from(w[0]) | u64::from(w[1] & 0xff) << 32,
            stride: w[1] >> 16 & 0x3fff,
            swizzle: w[1] >> 31 == 1,
            num_records: w[2],
            dst_sel: [
                (w[3] & 7) as u8,
                (w[3] >> 3 & 7) as u8,
                (w[3] >> 6 & 7) as u8,
                (w[3] >> 9 & 7) as u8,
            ],
            nfmt: (w[3] >> 12 & 7) as u8,
            dfmt: (w[3] >> 15 & 0xf) as u8,
            // "2, 4, 8, or 16 bytes" and "8, 16, 32, or 64" from 2-bit fields: 2 << n and
            // 8 << n (ASSUMED encodings; the table gives only the values).
            element_size: 2 << (w[3] >> 19 & 3),
            index_stride: 8 << (w[3] >> 21 & 3),
            add_tid: w[3] >> 23 & 1 == 1,
            kind: (w[3] >> 30) as u8,
        }
    }
}

/// Components of a buffer data format (table 12.11): bit widths, or None for the packed
/// formats whose component order the guide does not give.
fn dfmt_bits(dfmt: u8) -> Option<&'static [u32]> {
    Some(match dfmt {
        1 => &[8],
        2 => &[16],
        3 => &[8, 8],
        4 => &[32],
        5 => &[16, 16],
        10 => &[8, 8, 8, 8],
        11 => &[32, 32],
        12 => &[16, 16, 16, 16],
        13 => &[32, 32, 32],
        14 => &[32, 32, 32, 32],
        _ => return None,
    })
}

/// A raw component (zero-extended) to its 32-bit register value (8.1.3: floats and normalised
/// values as floats, integers as integers, 32-bit data unconverted).
pub(super) fn to_reg(raw: u32, bits: u32, nfmt: u8) -> Option<u32> {
    if bits == 32 {
        return Some(raw);
    }
    let max = ((1u64 << bits) - 1) as f32;
    let sext = ((raw << (32 - bits)) as i32) >> (32 - bits);
    let smax = ((1u64 << (bits - 1)) - 1) as f32;
    Some(match nfmt {
        0 => (raw as f32 / max).to_bits(),
        // snorm: x / (2^(n-1) - 1), the most negative code clamps to -1 (ASSUMED, DX rule)
        1 => (sext as f32 / smax).max(-1.0).to_bits(),
        2 => (raw as f32).to_bits(),
        3 => (sext as f32).to_bits(),
        4 => raw,
        5 => sext as u32,
        6 => ((2.0 * sext as f32 + 1.0) / max).to_bits(),
        7 if bits == 16 => fp::f16_to_f32(raw as u16),
        _ => return None,
    })
}

/// A register value to a raw component of `bits` (writable formats: unorm, snorm, uint,
/// sint, float). Rounding: nearest even, saturating (ASSUMED).
pub(super) fn from_reg(v: u32, bits: u32, nfmt: u8) -> Option<u32> {
    if bits == 32 {
        return Some(v);
    }
    let mask = ((1u64 << bits) - 1) as u32;
    let f = f32::from_bits(v);
    let max = mask as f32;
    let smax = ((1u64 << (bits - 1)) - 1) as f32;
    Some(match nfmt {
        0 => {
            if f.is_nan() {
                0
            } else {
                (f.clamp(0.0, 1.0) * max).round_ties_even() as u32
            }
        }
        1 => {
            if f.is_nan() {
                0
            } else {
                ((f.clamp(-1.0, 1.0) * smax).round_ties_even() as i32 as u32) & mask
            }
        }
        4 | 5 => v & mask,
        7 if bits == 16 => u32::from(fp::f32_to_f16(v, false)),
        _ => return None,
    })
}

/// VGPRs a DS instruction (name without `ds_`) names: address, data0, data1, destination.
fn ds_widths(name: &str) -> (usize, usize, usize, usize) {
    let wide = |n: &str| {
        if n.ends_with("b128") {
            4
        } else if n.ends_with("b96") {
            3
        } else if n.ends_with("b64")
            || n.ends_with("_x2")
            || n.ends_with("i64")
            || n.ends_with("u64")
            || n.ends_with("f64")
        {
            2
        } else {
            1
        }
    };
    let w = wide(name);
    if name == "swizzle_b32" {
        return (0, 1, 0, 1);
    }
    if name == "nop" {
        return (0, 0, 0, 0);
    }
    if let Some(n) = name.strip_prefix("read2") {
        let _ = n;
        return (1, 0, 0, 2 * w);
    }
    if name.starts_with("read") {
        return (1, 0, 0, w);
    }
    if name.starts_with("write2") {
        return (1, w, w, 0);
    }
    if name.starts_with("wrxchg2") {
        return (1, w, w, 2 * w);
    }
    if name.starts_with("write") {
        return (1, w, 0, 0);
    }
    let two = name.contains("cmpst") || name.contains("wrap") || name.contains("mskor");
    let rtn = name.contains("_rtn_");
    (1, w, if two { w } else { 0 }, if rtn { w } else { 0 })
}

impl Exec<'_, '_, '_> {
    fn mread(&mut self, o: usize, va: u64, len: usize) -> Result<Vec<u8>, InterpError> {
        let mut b = vec![0; len];
        self.env
            .memory
            .read(va, &mut b)
            .map_err(|MemFault| InterpError::Memory { offset: o, va, len })?;
        Ok(b)
    }

    fn mwrite(&mut self, o: usize, va: u64, data: &[u8]) -> Result<(), InterpError> {
        self.env
            .memory
            .write(va, data)
            .map_err(|MemFault| InterpError::Memory {
                offset: o,
                va,
                len: data.len(),
            })
    }

    pub(super) fn smrd(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        let Body::Smrd {
            sdst,
            sbase,
            offset,
        } = i.body
        else {
            unreachable!()
        };
        let name = i.name();
        if name == "s_memtime" {
            let t = self.env.memtime;
            return self.swrite64(o, i, sdst, t);
        }
        let n = crate::disasm::widths::mem_data(name) as usize;
        // IMM: an unsigned dword offset; SGPR: a byte offset; CI literal: dword offset.
        let off = match offset {
            SmrdOffset::Imm(k) => u64::from(k) * 4,
            SmrdOffset::Sgpr(s) => u64::from(self.sread(o, i, s)?),
            SmrdOffset::Literal(k) => u64::from(k) * 4,
        };
        let sb = sbase as usize;
        // Every SGPR the instruction names must be in the allocation (op-3yj.1, as for the
        // ALU): SBASE (a pair, or four for a V#) and SDST.
        let buffer = name.starts_with("s_buffer_load");
        for k in 0..if buffer { 4 } else { 2 } {
            self.sgpr_ok(o, i, sb + k)?;
        }
        if let Operand::Sgpr(d) = sdst {
            self.sgpr_ok(o, i, d as usize + n - 1)?;
        }
        let (addr, limit) = if buffer {
            let v = VSharp::of([
                self.w.sgpr[sb],
                self.w.sgpr[sb + 1],
                self.w.sgpr[sb + 2],
                self.w.sgpr[sb + 3],
            ]);
            // Scalar buffer loads clamp per dword. Out-of-range words return
            // zero without accessing memory, including special destinations.
            let size = if v.stride == 0 {
                u64::from(v.num_records)
            } else {
                u64::from(v.num_records) * u64::from(v.stride)
            };
            (v.base.wrapping_add(off) & !3, Some((v.base, size)))
        } else {
            // A sum past 2^64 is a memory error, not a wrapped address (review A6;
            // ASSUMED: the guide's "BASE + OFFSET, truncated to a Dword address" (7.2.1)
            // gives no wrap).
            let base = u64::from(self.w.sgpr[sb]) | u64::from(self.w.sgpr[sb + 1]) << 32;
            let Some(a) = base.checked_add(off) else {
                return Err(InterpError::Memory {
                    offset: o,
                    va: base,
                    len: 4 * n,
                });
            };
            (a & !3, None)
        };
        let in_range = |a: u64| limit.is_none_or(|(base, size)| a + 4 <= base + size);
        let read_word = |this: &mut Self, a| -> Result<u32, InterpError> {
            if !in_range(a) {
                return Ok(0);
            }
            let b = this.mread(o, a, 4)?;
            Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let Operand::Sgpr(d) = sdst else {
            if n == 1 {
                let v = read_word(self, addr)?;
                return self.swrite(o, i, sdst, v);
            }
            if n == 2 {
                let lo = u64::from(read_word(self, addr)?);
                let hi = u64::from(read_word(self, addr.wrapping_add(4))?);
                return self.swrite64(o, i, sdst, lo | hi << 32);
            }
            return Err(unsupported(o, i, "SMRD wide load to a special register"));
        };
        for k in 0..n {
            let a = addr.wrapping_add(4 * k as u64);
            let v = read_word(self, a)?;
            // Every destination was checked against the wave's allocation above.
            self.w.sgpr[d as usize + k] = v;
        }
        Ok(())
    }

    pub(super) fn buffer(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        let Body::Buffer {
            offset,
            offen,
            idxen,
            glc,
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
            unreachable!()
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
        let r = srsrc as usize;
        for k in 0..4 {
            self.sgpr_ok(o, i, r + k)?;
        }
        // The address VGPRs (index, offset) and the data VGPRs must be in the allocation.
        let naddr = usize::from(idxen) + usize::from(offen);
        if naddr > 0 {
            self.vgpr_ok(o, i, usize::from(vaddr) + naddr - 1)?;
        }
        let ndata = if name.starts_with("buffer_atomic") {
            let pair = if name.ends_with("_x2") { 2 } else { 1 };
            if name.contains("cmpswap") {
                2 * pair
            } else {
                pair
            }
        } else {
            crate::disasm::widths::mem_data(name) as usize
        };
        if !name.starts_with("buffer_wbinvl1") {
            self.vgpr_ok(o, i, usize::from(vdata) + ndata - 1)?;
        }
        // SOFFSET is checked like the other operands, also with no lane (review I4).
        if let Operand::Sgpr(n) = soffset {
            self.sgpr_ok(o, i, usize::from(n))?;
        }
        // With no lane in EXEC the instruction does nothing: the resource errors below are
        // those of the lanes that run it (the recompiler reports them per lane, port 8d).
        if self.w.exec == 0 {
            return Ok(());
        }
        let v = VSharp::of([
            self.w.sgpr[r],
            self.w.sgpr[r + 1],
            self.w.sgpr[r + 2],
            self.w.sgpr[r + 3],
        ]);
        if v.kind != 0 {
            return Err(unsupported(o, i, "resource TYPE is not a buffer"));
        }
        let soff = u64::from(self.sread(o, i, soffset)?);
        // "A resource set to all zeros acts as an unbound texture or buffer (return
        // 0,0,0,0)"; a resource data format of INVALID also means unbound (8.1.4).
        let words = [
            self.w.sgpr[r],
            self.w.sgpr[r + 1],
            self.w.sgpr[r + 2],
            self.w.sgpr[r + 3],
        ];
        if words == [0; 4] || v.dfmt == 0 {
            if !name.contains("store") && !name.starts_with("buffer_wbinvl1") {
                let n = if name.starts_with("buffer_atomic") {
                    usize::from(glc)
                } else {
                    let tail = name.rsplit('_').next().unwrap_or("");
                    match tail {
                        "x" | "dword" | "ubyte" | "sbyte" | "ushort" | "sshort" => 1,
                        "xy" | "dwordx2" => 2,
                        "xyz" | "dwordx3" => 3,
                        "xyzw" | "dwordx4" => 4,
                        _ => 0,
                    }
                };
                for l in 0..LANES {
                    if self.w.exec >> l & 1 == 1 {
                        for k in 0..n {
                            if let Some(x) = self.w.vgpr.get_mut(usize::from(vdata) + k) {
                                x[l] = 0;
                            }
                        }
                    }
                }
            }
            return Ok(());
        }
        // What the instruction moves: components of (bits, nfmt), whether a store, whether
        // the format comes with the resource's dst_sel.
        let typed = name.starts_with("tbuffer");
        let (comps, store, sel): (Vec<(u32, u8)>, bool, bool) =
            if typed || name.contains("_format_") {
                let (df, nf) = if typed {
                    (dfmt, nfmt)
                } else {
                    (v.dfmt, v.nfmt)
                };
                let Some(bits) = dfmt_bits(df) else {
                    return Err(unsupported(o, i, "packed or invalid data format"));
                };
                let n = name.rsplit('_').next().map_or(0, str::len);
                let mut c: Vec<(u32, u8)> = bits.iter().map(|&b| (b, nf)).collect();
                c.truncate(n.max(1));
                (c, name.contains("store"), !typed)
            } else {
                let (b, n): (u32, usize) = match name
                    .trim_start_matches("buffer_")
                    .split_once('_')
                    .map_or("", |x| x.1)
                {
                    "ubyte" | "byte" => (8, 1),
                    "sbyte" => (8, 1),
                    "ushort" | "short" => (16, 1),
                    "sshort" => (16, 1),
                    "dword" => (32, 1),
                    "dwordx2" => (32, 2),
                    "dwordx3" => (32, 3),
                    "dwordx4" => (32, 4),
                    _ if name.starts_with("buffer_atomic_") => return self.atomic(o, i, &v, soff),
                    _ => return Err(unimplemented(o, i, "MUBUF opcode")),
                };
                let nf = if name.contains("sbyte") || name.contains("sshort") {
                    5
                } else {
                    4
                };
                (vec![(b, nf); n], name.contains("store"), false)
            };
        let elem: u32 = comps.iter().map(|c| c.0 / 8).sum();
        let format = typed || name.contains("_format_");
        for l in 0..LANES {
            if self.w.exec >> l & 1 == 0 {
                continue;
            }
            let vg = |k: u8| {
                self.w
                    .vgpr
                    .get(usize::from(vaddr) + usize::from(k))
                    .map_or(0, |r| r[l])
            };
            let index =
                (if idxen { vg(0) } else { 0 }).wrapping_add(if v.add_tid { l as u32 } else { 0 });
            let voff = if offen { vg(u8::from(idxen)) } else { 0 };
            let off = voff.wrapping_add(u32::from(offset));
            // Format accesses are range-checked as a whole, dword ones per component.
            let mut regs = [0u32; 4];
            let mut byte = 0u32;
            for (k, &(bits, nf)) in comps.iter().enumerate() {
                // Modulo 2^32, as the address arithmetic (review I3).
                let coff = if format { off } else { off.wrapping_add(byte) };
                let in_range = self.in_range(
                    &v,
                    index,
                    coff,
                    soff,
                    idxen,
                    if format { elem } else { bits / 8 },
                );
                let bo = self.buffer_offset(&v, index, off.wrapping_add(byte));
                let va = v.base + soff + u64::from(bo);
                let va = if bits >= 32 { va & !3 } else { va };
                let nbytes = (bits / 8) as usize;
                if store {
                    let src = self.w.vgpr.get(usize::from(vdata) + k).map_or(0, |r| r[l]);
                    let Some(raw) = from_reg(src, bits, nf) else {
                        return Err(unsupported(o, i, "number format not writable"));
                    };
                    if in_range {
                        self.mwrite(o, va, &raw.to_le_bytes()[..nbytes])?;
                    }
                } else {
                    let raw = if in_range {
                        let b = self.mread(o, va, nbytes)?;
                        let mut w = [0u8; 4];
                        w[..nbytes].copy_from_slice(&b);
                        u32::from_le_bytes(w)
                    } else {
                        0
                    };
                    regs[k] = if in_range || !format {
                        to_reg(raw, bits, nf)
                            .ok_or_else(|| unsupported(o, i, "number format not readable"))?
                    } else {
                        0
                    };
                }
                byte += bits / 8;
            }
            if !store {
                let n = if format {
                    name.rsplit('_').next().map_or(1, str::len)
                } else {
                    comps.len()
                };
                let full = if sel {
                    // dst_sel: 0 = 0, 1 = 1, 4-7 = R, G, B, A (table 8.5); "1" is 1.0 for
                    // float and normalised formats, else 1 (ASSUMED).
                    let one = if matches!(v.nfmt, 4 | 5) {
                        1
                    } else {
                        0x3f80_0000
                    };
                    v.dst_sel.map(|s| match s {
                        0 => 0,
                        1 => one,
                        4..=7 => regs[usize::from(s - 4)],
                        _ => 0,
                    })
                } else {
                    regs
                };
                for (k, x) in full.iter().enumerate().take(n) {
                    if let Some(r) = self.w.vgpr.get_mut(usize::from(vdata) + k) {
                        r[l] = *x;
                    }
                }
            }
        }
        let _ = glc;
        Ok(())
    }

    /// Guide 8.1.5.1/8.1.5.2.
    fn buffer_offset(&self, v: &VSharp, index: u32, offset: u32) -> u32 {
        if v.swizzle {
            let (is, es) = (v.index_stride, v.element_size);
            let (imsb, ilsb) = (index / is, index % is);
            let (omsb, olsb) = (offset / es, offset % es);
            // Modulo 2^32, as the linear form (a hostile V# overflows 32 bits).
            imsb.wrapping_mul(v.stride)
                .wrapping_add(omsb.wrapping_mul(es))
                .wrapping_mul(is)
                .wrapping_add(ilsb.wrapping_mul(es))
                .wrapping_add(olsb)
        } else {
            index.wrapping_mul(v.stride).wrapping_add(offset)
        }
    }

    /// Guide 8.1.5.3, for an access of `len` bytes at `offset`. With stride 0 the guide
    /// tests `buffer_offset >= num_records - sgpr_offset`; the whole access must fit
    /// (ASSUMED).
    #[allow(clippy::too_many_arguments)]
    fn in_range(
        &self,
        v: &VSharp,
        index: u32,
        offset: u32,
        soff: u64,
        idxen: bool,
        len: u32,
    ) -> bool {
        if v.stride == 0 {
            let bo = u64::from(offset);
            bo + u64::from(len) <= u64::from(v.num_records).saturating_sub(soff)
        } else {
            !(index >= v.num_records || ((idxen || v.add_tid) && offset >= v.stride))
        }
    }

    /// 32-bit buffer atomics (12-150): the old value is returned to VDATA when GLC is set.
    fn atomic(
        &mut self,
        o: usize,
        i: &Instruction,
        v: &VSharp,
        soff: u64,
    ) -> Result<(), InterpError> {
        let Body::Buffer {
            offset,
            offen,
            idxen,
            glc,
            vaddr,
            vdata,
            ..
        } = i.body
        else {
            unreachable!()
        };
        let op = &i.name()["buffer_atomic_".len()..];
        if op.ends_with("_x2") || op.starts_with('f') {
            return Err(unimplemented(o, i, "64-bit or float buffer atomic"));
        }
        for l in 0..LANES {
            if self.w.exec >> l & 1 == 0 {
                continue;
            }
            let vg = |k: u8| {
                self.w
                    .vgpr
                    .get(usize::from(vaddr) + usize::from(k))
                    .map_or(0, |r| r[l])
            };
            let index =
                (if idxen { vg(0) } else { 0 }).wrapping_add(if v.add_tid { l as u32 } else { 0 });
            let off = (if offen { vg(u8::from(idxen)) } else { 0 }).wrapping_add(u32::from(offset));
            let src = self.w.vgpr[usize::from(vdata)][l];
            let cmp = self.w.vgpr.get(usize::from(vdata) + 1).map_or(0, |r| r[l]);
            if !self.in_range(v, index, off, soff, idxen, 4) {
                if glc {
                    self.w.vgpr[usize::from(vdata)][l] = 0;
                }
                continue;
            }
            let va = (v.base + soff + u64::from(self.buffer_offset(v, index, off))) & !3;
            let b = self.mread(o, va, 4)?;
            let old = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            let new = match op {
                "swap" => src,
                "cmpswap" => {
                    if old == cmp {
                        src
                    } else {
                        old
                    }
                }
                "add" => old.wrapping_add(src),
                "sub" => old.wrapping_sub(src),
                "smin" => (old as i32).min(src as i32) as u32,
                "umin" => old.min(src),
                "smax" => (old as i32).max(src as i32) as u32,
                "umax" => old.max(src),
                "and" => old & src,
                "or" => old | src,
                "xor" => old ^ src,
                "inc" => {
                    if old >= src {
                        0
                    } else {
                        old + 1
                    }
                }
                "dec" => {
                    if old == 0 || old > src {
                        src
                    } else {
                        old - 1
                    }
                }
                _ => return Err(unimplemented(o, i, "buffer atomic")),
            };
            self.mwrite(o, va, &new.to_le_bytes())?;
            if glc {
                self.w.vgpr[usize::from(vdata)][l] = old;
            }
        }
        Ok(())
    }

    /// Plan every value of an admitted memory form before touching LDS or destinations.
    /// CI ISA 10.3/table 10.3: B8..B128 move one value, READ2/WRITE2/WRXCHG2 move two
    /// independently addressed values (table 12.7 scales each offset by the value width,
    /// and by another 64 for ST64). Equal WRITE2 offsets use only DATA0.
    ///
    /// Bounds are [0, min(LDS_SIZE, M0[16:0])) (3.6.1, 3.7, 9.4, 10.3). A whole value
    /// must fit: partial/out-of-range reads return all zero, writes are discarded, and
    /// atomics return zero without modifying memory. In particular a B96/B128 value
    /// is not clamped dword by dword; a pair is not clamped as one contiguous span.
    /// 3.6.1 leaves writes undefined if SIZE is not a multiple of write-data-size;
    /// discarding the whole value is our deterministic policy for those limits too.
    ///
    /// M0 bits 31:17 are ignored (3.7 and the operand tables 9.1/10.3; LLVM/ACO set
    /// M0=-1 on GFX7). Alignment violations remain named errors (3.11); B96/B128
    /// need 16-byte alignment on GFX8 and older (LLVM allowsMisalignedMemoryAccessesImpl).
    fn lds_access(
        &self,
        o: usize,
        i: &Instruction,
        op: &str,
        base: u32,
        offsets: [u8; 2],
    ) -> Result<(LdsAccess, Option<LdsAccess>), InterpError> {
        let bytes = match op {
            "write_b8" | "read_u8" | "read_i8" => 1,
            "write_b16" | "read_u16" | "read_i16" => 2,
            _ if op.ends_with("b64") => 8,
            _ if op.ends_with("b96") => 12,
            _ if op.ends_with("b128") => 16,
            _ => 4, // Remaining admitted forms: B32 reads/writes and 32-bit atomics.
        };
        let align = if bytes == 12 { 16 } else { bytes as u32 };
        let limit = self.w.lds.len().min((self.w.m0 & 0x1_ffff) as usize);
        let access = |a| {
            lds_aligned(o, i, a, align)?;
            let start = a as usize;
            Ok(if start >= limit {
                LdsAccess::OutOfRange
            } else if bytes > limit - start {
                LdsAccess::Partial
            } else {
                LdsAccess::InRange { start, bytes }
            })
        };
        if op.starts_with("read2") || op.starts_with("write2") || op.starts_with("wrxchg2") {
            let unit = bytes as u32 * if op.contains("st64") { 64 } else { 1 };
            let first = access(base.wrapping_add(u32::from(offsets[0]) * unit))?;
            let second = if offsets[0] == offsets[1] {
                None
            } else {
                Some(access(base.wrapping_add(u32::from(offsets[1]) * unit))?)
            };
            Ok((first, second))
        } else {
            let offset = u32::from(offsets[0]) | u32::from(offsets[1]) << 8;
            Ok((access(base.wrapping_add(offset))?, None))
        }
    }

    pub(super) fn ds(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        let Body::Ds {
            offset0,
            offset1,
            gds,
            addr,
            data0,
            data1,
            vdst,
        } = i.body
        else {
            unreachable!()
        };
        let name = &i.name()[3..];
        if name.starts_with("gws_") || matches!(name, "append" | "consume" | "ordered_count") {
            return Err(unimplemented(o, i, "GDS, GWS and append counters"));
        }
        if gds {
            return Err(unsupported(o, i, "GDS"));
        }
        // Every VGPR the instruction names must be in the allocation (review I2).
        let (na, nd0, nd1, nv) = ds_widths(name);
        for (r, n) in [(addr, na), (data0, nd0), (data1, nd1), (vdst, nv)] {
            if n > 0 {
                self.vgpr_ok(o, i, usize::from(r) + n - 1)?;
            }
        }
        let off16 = u32::from(offset0) | u32::from(offset1) << 8;
        if name == "swizzle_b32" {
            return self.swizzle(o, i, off16, data0, vdst);
        }
        if name == "nop" {
            return Ok(());
        }
        let rtn = name.contains("_rtn_");
        let base_op = name.replace("_rtn", "");
        // The opcode is decided before any lane, so an unimplemented one is named whatever
        // EXEC and the addresses are.
        if !DS_DIRECT.contains(&base_op.as_str()) && atomic32(&base_op, 0, 0, 0).is_none() {
            return Err(unimplemented(
                o,
                i,
                "DS opcode (64-bit atomics, float ops, src2, GWS and append/consume are not \
                 implemented)",
            ));
        }
        // Double-address forms (10.3): "Specify only one address by setting both offsets to
        // the same value. This causes only one read or write to occur and uses only the first
        // DATA0." Which destination VGPRs such a read or exchange writes is not given.
        let double = base_op.starts_with("read2")
            || base_op.starts_with("write2")
            || base_op.starts_with("wrxchg2");
        if double && offset0 == offset1 && !base_op.starts_with("write2") {
            return Err(unsupported(
                o,
                i,
                "DS read2/wrxchg2 with equal offsets (destinations not defined)",
            ));
        }
        for l in 0..LANES {
            if self.w.exec >> l & 1 == 0 {
                continue;
            }
            let g = |r: u8, k: usize| {
                self.w
                    .vgpr
                    .get(usize::from(r) + k)
                    .map_or(self.w.vgpr[0][l], |x| x[l])
            };
            let a = g(addr, 0);
            let dd0 = [g(data0, 0), g(data0, 1), g(data0, 2), g(data0, 3)];
            let dd1 = [g(data1, 0), g(data1, 1)];
            let (d0, d1) = (dd0[0], dd1[0]);
            let (first, second) = self.lds_access(o, i, &base_op, a, [offset0, offset1])?;
            let put = |s: &mut Self, k: usize, x: u32| {
                if let Some(r) = s.w.vgpr.get_mut(usize::from(vdst) + k) {
                    r[l] = x;
                }
            };
            match base_op.as_str() {
                "write_b8" | "write_b16" | "write_b32" | "write_b64" | "write_b96"
                | "write_b128" => first.write(&mut self.w.lds, &dd0),
                "write2_b32" | "write2st64_b32" | "write2_b64" | "write2st64_b64" => {
                    first.write(&mut self.w.lds, &dd0);
                    if let Some(second) = second {
                        second.write(&mut self.w.lds, &dd1);
                    }
                }
                "read_i8" | "read_i16" => {
                    let x = first.read(&self.w.lds)[0];
                    let x = if base_op == "read_i8" {
                        x as u8 as i8 as i32 as u32
                    } else {
                        x as u16 as i16 as i32 as u32
                    };
                    put(self, 0, x);
                }
                "read_u8" | "read_u16" | "read_b32" | "read_b64" | "read_b96" | "read_b128" => {
                    let x = first.read(&self.w.lds);
                    for (k, value) in x.into_iter().enumerate().take(nv) {
                        put(self, k, value);
                    }
                }
                "read2_b32" | "read2st64_b32" | "read2_b64" | "read2st64_b64" => {
                    let x = first.read(&self.w.lds);
                    let y = second
                        .expect("distinct offsets checked above")
                        .read(&self.w.lds);
                    for (k, value) in x[..nv / 2].iter().chain(&y[..nv / 2]).enumerate() {
                        put(self, k, *value);
                    }
                }
                "wrxchg2_b32" | "wrxchg2st64_b32" => {
                    let second = second.expect("distinct offsets checked above");
                    let x = first.read(&self.w.lds)[0];
                    let y = second.read(&self.w.lds)[0];
                    first.write(&mut self.w.lds, &dd0);
                    second.write(&mut self.w.lds, &dd1);
                    put(self, 0, x);
                    put(self, 1, y);
                }
                op => {
                    // A lane completes its read-modify-write before the next lane starts,
                    // so lanes that hit one address observe one another in lane order.
                    let old = first.read(&self.w.lds)[0];
                    let new = atomic32(op, old, d0, d1).expect("checked before the lanes");
                    first.write(&mut self.w.lds, &[new]);
                    if rtn {
                        put(self, 0, old);
                    }
                }
            }
        }
        Ok(())
    }

    /// `DS_SWIZZLE_B32` (12-144): within each group of 32 lanes; a lane outside EXEC
    /// contributes 0.
    fn swizzle(
        &mut self,
        _o: usize,
        _i: &Instruction,
        off: u32,
        data0: u8,
        vdst: u8,
    ) -> Result<(), InterpError> {
        let exec = self.w.exec;
        let input = self.w.vgpr[usize::from(data0)];
        let mut out = self.w.vgpr[usize::from(vdst)];
        for half in [0usize, 32] {
            for i in 0..32 {
                let j = if off & 0x8000 != 0 {
                    let q = i & !3;
                    let sel = (off >> (2 * (i & 3))) & 3;
                    q + sel as usize
                } else {
                    let and = (off & 0x1f) as usize;
                    let or = (off >> 5 & 0x1f) as usize;
                    let xor = (off >> 10 & 0x1f) as usize;
                    ((i & and) | or) ^ xor
                };
                let l = half + i;
                if exec >> l & 1 == 1 {
                    let src = half + j;
                    out[l] = if exec >> src & 1 == 1 { input[src] } else { 0 };
                }
            }
        }
        self.w.vgpr[usize::from(vdst)] = out;
        Ok(())
    }

    pub(super) fn flat(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        Err(unimplemented(
            o,
            i,
            "FLAT (the flat apertures are not modelled)",
        ))
    }

    pub(super) fn mimg(&mut self, o: usize, i: &Instruction) -> Result<(), InterpError> {
        let Body::Mimg {
            dmask,
            unorm,
            glc,
            da,
            r128,
            tfe,
            lwe,
            slc,
            vaddr,
            vdata,
            srsrc,
            ssamp,
        } = i.body
        else {
            unreachable!()
        };
        let name = i.name();
        if tfe || lwe {
            return Err(unsupported(o, i, "TFE/LWE"));
        }
        let sampling = name.starts_with("image_sample")
            || name.starts_with("image_gather")
            || name == "image_get_lod";
        let store = name.starts_with("image_store");
        if name.starts_with("image_atomic") {
            return Err(unimplemented(o, i, "image atomics"));
        }
        let r = srsrc as usize;
        let mut res = [0u32; 8];
        let n = if r128 { 4 } else { 8 };
        // Every register the instruction names must be in the allocation (review I1): the
        // resource, the sampler, the address and the data VGPRs.
        self.sgpr_ok(o, i, r + n - 1)?;
        if sampling {
            self.sgpr_ok(o, i, ssamp as usize + 3)?;
        }
        res[..n].copy_from_slice(&self.w.sgpr[r..r + n]);
        // The disassembler prints the conventional 2D span. Execution knows
        // the T# and must not consume an extra coordinate for a 1D view.
        let naddr_ok = usize::from(mimg_addr_dwords(name, da))
            - usize::from(res[3] >> 28 == 8 && name != "image_get_resinfo");
        self.vgpr_ok(o, i, usize::from(vaddr) + naddr_ok - 1)?;
        let ndata = if name.starts_with("image_gather") {
            4
        } else {
            (dmask & 0xf).count_ones().max(1) as usize
        };
        self.vgpr_ok(o, i, usize::from(vdata) + ndata - 1)?;
        res[..n].copy_from_slice(&self.w.sgpr[r..r + n]);
        let sampler = sampling.then(|| {
            let s = ssamp as usize;
            [
                self.w.sgpr[s],
                self.w.sgpr[s + 1],
                self.w.sgpr[s + 2],
                self.w.sgpr[s + 3],
            ]
        });
        let naddr = naddr_ok;
        let gather = name.starts_with("image_gather");
        let comps: Vec<usize> = if gather {
            (0..4).collect()
        } else {
            (0..4).filter(|c| dmask >> c & 1 == 1).collect()
        };
        let addresses: Vec<_> = (0..naddr)
            .map(|k| self.w.vgpr[usize::from(vaddr) + k])
            .collect();
        let Some(images) = self.env.images.as_deref_mut() else {
            return Err(InterpError::Image {
                offset: o,
                why: "no texture unit",
            });
        };
        for l in 0..LANES {
            if self.w.exec >> l & 1 == 0 {
                continue;
            }
            let addr = addresses.iter().map(|v| v[l]).collect();
            let quad_addr = addresses
                .iter()
                .map(|v| std::array::from_fn(|k| v[(l & !3) + k]))
                .collect();
            let mut data = [0u32; 4];
            if store {
                for (k, _) in comps.iter().enumerate() {
                    data[k] = self.w.vgpr.get(usize::from(vdata) + k).map_or(0, |x| x[l]);
                }
            }
            let req = ImageRequest {
                offset: o,
                name,
                lane: l,
                addr,
                quad_addr,
                quad_exec: (self.w.exec >> (l & !3)) as u8 & 15,
                data,
                resource: res,
                sampler,
                dmask,
                unorm,
                da,
                glc,
                slc,
                tfe,
                lwe,
            };
            let got = images
                .image(&req)
                .map_err(|why| InterpError::Image { offset: o, why })?;
            if !store {
                for (k, &c) in comps.iter().enumerate() {
                    if let Some(x) = self.w.vgpr.get_mut(usize::from(vdata) + k) {
                        x[l] = got[c];
                    }
                }
            }
        }
        Ok(())
    }
}

/// A complete addressed value, not one component dword of a wide value. Only InRange
/// carries a physical slice, so neither partial nor absent values can read/write a prefix.
#[derive(Clone, Copy)]
enum LdsAccess {
    InRange { start: usize, bytes: usize },
    Partial,
    OutOfRange,
}

impl LdsAccess {
    fn read(self, lds: &[u8]) -> [u32; 4] {
        let mut words = [0; 4];
        if let Self::InRange { start, bytes } = self {
            for (dst, src) in words.iter_mut().zip(lds[start..start + bytes].chunks(4)) {
                let mut b = [0; 4];
                b[..src.len()].copy_from_slice(src);
                *dst = u32::from_le_bytes(b);
            }
        }
        words
    }

    fn write(self, lds: &mut [u8], words: &[u32]) {
        if let Self::InRange { start, bytes } = self {
            for (dst, src) in lds[start..start + bytes].chunks_mut(4).zip(words) {
                dst.copy_from_slice(&src.to_le_bytes()[..dst.len()]);
            }
        }
    }
}

/// DS opcodes (name without `ds_` and `_rtn`) that move data without an ALU operation.
const DS_DIRECT: &[&str] = &[
    "write_b32",
    "write_b8",
    "write_b16",
    "write_b64",
    "write_b96",
    "write_b128",
    "write2_b32",
    "write2st64_b32",
    "write2_b64",
    "write2st64_b64",
    "read_b32",
    "read_u8",
    "read_i8",
    "read_u16",
    "read_i16",
    "read_b64",
    "read_b96",
    "read_b128",
    "read2_b32",
    "read2st64_b32",
    "read2_b64",
    "read2st64_b64",
    "wrxchg2_b32",
    "wrxchg2st64_b32",
];

/// A 32-bit LDS read-modify-write (table 12.7, 12-142/12-143): the new dword from the old one
/// and DATA0/DATA1, or `None` for an opcode outside this set (name without `ds_`/`_rtn`).
fn atomic32(op: &str, old: u32, d0: u32, d1: u32) -> Option<u32> {
    Some(match op {
        "add_u32" => old.wrapping_add(d0),
        "sub_u32" => old.wrapping_sub(d0),
        "rsub_u32" => d0.wrapping_sub(old),
        "inc_u32" => {
            if old >= d0 {
                0
            } else {
                old + 1
            }
        }
        "dec_u32" => {
            if old == 0 || old > d0 {
                d0
            } else {
                old - 1
            }
        }
        "min_i32" => (old as i32).min(d0 as i32) as u32,
        "max_i32" => (old as i32).max(d0 as i32) as u32,
        "min_u32" => old.min(d0),
        "max_u32" => old.max(d0),
        "and_b32" => old & d0,
        "or_b32" => old | d0,
        "xor_b32" => old ^ d0,
        // Table 12.7 prints "(DS[A] ^ ~D0) | D1"; the opcode table of chapter 13 (13.5,
        // 13-36), the SI guide's chapter 13 and the RDNA2 guide's pseudo-code
        // ("MEM[ADDR] = (MEM[ADDR] & ~DATA) | DATA2") give AND-NOT (Q-ds-mskor).
        "mskor_b32" => (old & !d0) | d1,
        "wrxchg_b32" => d0,
        "cmpst_b32" => {
            if old == d0 {
                d1
            } else {
                old
            }
        }
        "wrap_b32" => {
            if old >= d0 {
                old - d0
            } else {
                old.wrapping_add(d1)
            }
        }
        _ => return None,
    })
}

/// A DS address that is not a multiple of the access's natural alignment.
fn lds_aligned(o: usize, i: &Instruction, a: u32, align: u32) -> Result<(), InterpError> {
    if !a.is_multiple_of(align) {
        return Err(unsupported(
            o,
            i,
            "misaligned LDS address (memory violation, guide 3.11)",
        ));
    }
    Ok(())
}
