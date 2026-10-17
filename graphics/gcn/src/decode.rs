// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Decoding one GFX7 instruction from a dword stream.
//!
//! Encodings and field positions are those of AMD's Sea Islands ISA guide, chapter 13; the
//! guide's per-format `ENCODE` values select the format. Every instruction either decodes to
//! an [`Instruction`] with its length in dwords, or to a named [`DecodeError`]. There is no
//! "unknown instruction" value and no default for a missing dword.

use crate::opcodes as t;
use crate::operand::{self, Operand, OperandError, LITERAL};

/// The microcode formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    /// Scalar, two sources.
    Sop2,
    /// Scalar, 16-bit immediate.
    Sopk,
    /// Scalar, one source.
    Sop1,
    /// Scalar compare.
    Sopc,
    /// Scalar program control.
    Sopp,
    /// Scalar memory read.
    Smrd,
    /// Vector, two sources.
    Vop2,
    /// Vector, one source.
    Vop1,
    /// Vector compare.
    Vopc,
    /// Vector, three sources and modifiers (64-bit encoding).
    Vop3,
    /// Parameter interpolation.
    Vintrp,
    /// Local/global data share.
    Ds,
    /// Untyped buffer.
    Mubuf,
    /// Typed buffer.
    Mtbuf,
    /// Image.
    Mimg,
    /// Export.
    Exp,
    /// Flat memory.
    Flat,
}

impl Format {
    /// The opcode table.
    pub fn table(self) -> &'static [(u16, &'static str)] {
        match self {
            Format::Sop2 => t::SOP2,
            Format::Sopk => t::SOPK,
            Format::Sop1 => t::SOP1,
            Format::Sopc => t::SOPC,
            Format::Sopp => t::SOPP,
            Format::Smrd => t::SMRD,
            Format::Vop2 => t::VOP2,
            Format::Vop1 => t::VOP1,
            Format::Vopc => t::VOPC,
            Format::Vop3 => t::VOP3,
            Format::Vintrp => t::VINTRP,
            Format::Ds => t::DS,
            Format::Mubuf => t::MUBUF,
            Format::Mtbuf => t::MTBUF,
            Format::Mimg => t::MIMG,
            Format::Exp => t::EXP,
            Format::Flat => t::FLAT,
        }
    }

    /// The name of opcode `op`, if the guide defines it.
    pub fn name(self, op: u16) -> Option<&'static str> {
        let tab = self.table();
        tab.binary_search_by_key(&op, |&(v, _)| v)
            .ok()
            .map(|i| tab[i].1)
    }

    /// Instruction length without a literal, in dwords.
    pub fn base_dwords(self) -> usize {
        match self {
            Format::Sop2
            | Format::Sopk
            | Format::Sop1
            | Format::Sopc
            | Format::Sopp
            | Format::Smrd
            | Format::Vop2
            | Format::Vop1
            | Format::Vopc
            | Format::Vintrp => 1,
            _ => 2,
        }
    }
}

/// SMRD offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SmrdOffset {
    /// 8-bit dword offset (`IMM` set).
    Imm(u8),
    /// Offset in an SGPR (`IMM` clear).
    Sgpr(Operand),
    /// 32-bit dword offset in the following literal (`IMM` clear, `OFFSET` = 255; CI).
    Literal(u32),
}

/// Export target (`TGT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportTarget {
    /// `mrt0..7`.
    Mrt(u8),
    /// `mrtz`.
    MrtZ,
    /// `null`.
    Null,
    /// `pos0..3`.
    Pos(u8),
    /// `param0..31`.
    Param(u8),
}

/// The fields of one instruction, per format. Field names are the ISA guide's field names
/// in lower case; register fields hold the first register number.
#[allow(missing_docs)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Body {
    /// SOP2.
    Sop2 {
        sdst: Operand,
        ssrc0: Operand,
        ssrc1: Operand,
    },
    /// SOPK; `imm32` is the literal of `s_setreg_imm32_b32`.
    Sopk {
        sdst: Operand,
        simm16: u16,
        imm32: Option<u32>,
    },
    /// SOP1.
    Sop1 { sdst: Operand, ssrc0: Operand },
    /// SOPC.
    Sopc { ssrc0: Operand, ssrc1: Operand },
    /// SOPP.
    Sopp { simm16: u16 },
    /// SMRD: `sbase` is the first SGPR of the base pair or quad.
    Smrd {
        sdst: Operand,
        sbase: u8,
        offset: SmrdOffset,
    },
    /// VOP2: `vdst`/`vsrc1` are VGPRs except for the lane ops, where they are scalar codes;
    /// `k` is the literal of `v_madmk_f32`/`v_madak_f32`.
    Vop2 {
        vdst: Operand,
        src0: Operand,
        vsrc1: Operand,
        k: Option<u32>,
    },
    /// VOP1 (`vdst` is a scalar code for `v_readfirstlane_b32`).
    Vop1 { vdst: Operand, src0: Operand },
    /// VOPC (destination is VCC).
    Vopc { src0: Operand, vsrc1: Operand },
    /// VOP3. `sdst` is set for the VOP3b opcodes; `abs` and `clamp` are then zero.
    Vop3 {
        vdst: Operand,
        sdst: Option<Operand>,
        src: [Operand; 3],
        abs: u8,
        neg: u8,
        clamp: bool,
        omod: u8,
    },
    /// VINTRP.
    Vintrp {
        vdst: u8,
        vsrc: u8,
        attr: u8,
        chan: u8,
    },
    /// DS.
    Ds {
        offset0: u8,
        offset1: u8,
        gds: bool,
        addr: u8,
        data0: u8,
        data1: u8,
        vdst: u8,
    },
    /// MUBUF / MTBUF (`dfmt`/`nfmt` zero for MUBUF).
    Buffer {
        offset: u16,
        offen: bool,
        idxen: bool,
        glc: bool,
        addr64: bool,
        lds: bool,
        dfmt: u8,
        nfmt: u8,
        vaddr: u8,
        vdata: u8,
        srsrc: u8,
        slc: bool,
        tfe: bool,
        soffset: Operand,
    },
    /// MIMG.
    Mimg {
        dmask: u8,
        unorm: bool,
        glc: bool,
        da: bool,
        r128: bool,
        tfe: bool,
        lwe: bool,
        slc: bool,
        vaddr: u8,
        vdata: u8,
        srsrc: u8,
        ssamp: u8,
    },
    /// EXP.
    Exp {
        en: u8,
        target: ExportTarget,
        compr: bool,
        done: bool,
        vm: bool,
        vsrc: [u8; 4],
    },
    /// FLAT.
    Flat {
        glc: bool,
        slc: bool,
        addr: u8,
        data: u8,
        tfe: bool,
        vdst: u8,
    },
}

/// One decoded instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Instruction {
    /// Format.
    pub format: Format,
    /// Opcode within the format.
    pub op: u16,
    /// Fields.
    pub body: Body,
    /// Length in dwords, literal included.
    pub dwords: u8,
}

impl Instruction {
    /// Lower-case instruction name from the ISA guide.
    pub fn name(&self) -> &'static str {
        // Decoding only produces opcodes that are in the table.
        self.format.name(self.op).unwrap_or("?")
    }
}

/// Why a dword stream does not start with an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecodeError {
    /// No dwords.
    Empty,
    /// The encoding bits name no format (`word` is the first dword).
    ReservedEncoding(u32),
    /// The format has no instruction with this opcode.
    UnknownOpcode(Format, u16),
    /// The instruction is longer than the dwords given.
    Truncated {
        /// Format.
        format: Format,
        /// Dwords needed.
        need: usize,
        /// Dwords available.
        have: usize,
    },
    /// An operand field holds a reserved code.
    ReservedOperand {
        /// Format.
        format: Format,
        /// Field name.
        field: &'static str,
        /// The code.
        code: u16,
    },
    /// A literal (code 255) where the format has no room for one (VOP3, buffer `SOFFSET`).
    LiteralNotAllowed {
        /// Format.
        format: Format,
        /// Field name.
        field: &'static str,
    },
    /// An export target the guide does not define (10, 11, 16-31, 64+).
    ReservedExportTarget(u8),
}

struct Cursor<'a> {
    words: &'a [u32],
    format: Format,
    len: usize,
}

impl Cursor<'_> {
    fn need(&self, n: usize) -> Result<(), DecodeError> {
        if self.words.len() < n {
            return Err(DecodeError::Truncated {
                format: self.format,
                need: n,
                have: self.words.len(),
            });
        }
        Ok(())
    }

    /// A source that may be followed by a literal (one literal per instruction).
    fn src(
        &mut self,
        field: &'static str,
        code: u32,
        vector: bool,
    ) -> Result<Operand, DecodeError> {
        let code = code as u16;
        match operand::decode(code, vector) {
            Ok(o) => Ok(o),
            Err(OperandError::Literal) => {
                self.need(self.format.base_dwords() + 1)?;
                self.len = self.format.base_dwords() + 1;
                Ok(Operand::Literal(self.words[self.format.base_dwords()]))
            }
            Err(OperandError::Reserved(c)) => Err(DecodeError::ReservedOperand {
                format: self.format,
                field,
                code: c,
            }),
        }
    }

    /// A source with no literal allowed.
    fn src_no_literal(
        &self,
        field: &'static str,
        code: u32,
        vector: bool,
    ) -> Result<Operand, DecodeError> {
        match operand::decode(code as u16, vector) {
            Ok(o) => Ok(o),
            Err(OperandError::Literal) => Err(DecodeError::LiteralNotAllowed {
                format: self.format,
                field,
            }),
            Err(OperandError::Reserved(c)) => Err(DecodeError::ReservedOperand {
                format: self.format,
                field,
                code: c,
            }),
        }
    }
}

fn bits(w: u32, lo: u32, n: u32) -> u32 {
    (w >> lo) & ((1 << n) - 1)
}

fn flag(w: u32, b: u32) -> bool {
    (w >> b) & 1 != 0
}

/// The format a first dword selects.
pub fn format_of(w0: u32) -> Option<Format> {
    Some(match w0 >> 30 {
        0b10 => match w0 >> 23 {
            0b1_0111_1111 => Format::Sopp,
            0b1_0111_1110 => Format::Sopc,
            0b1_0111_1101 => Format::Sop1,
            _ if w0 >> 28 == 0b1011 => Format::Sopk,
            _ => Format::Sop2,
        },
        0b00 | 0b01 => match w0 >> 25 {
            0b011_1111 => Format::Vop1,
            0b011_1110 => Format::Vopc,
            _ => Format::Vop2,
        },
        _ if w0 >> 27 == 0b11000 => Format::Smrd,
        _ => match w0 >> 26 {
            0b11_0010 => Format::Vintrp,
            0b11_0100 => Format::Vop3,
            0b11_0110 => Format::Ds,
            0b11_0111 => Format::Flat,
            0b11_1000 => Format::Mubuf,
            0b11_1010 => Format::Mtbuf,
            0b11_1100 => Format::Mimg,
            0b11_1110 => Format::Exp,
            _ => return None,
        },
    })
}

fn opcode(format: Format, w0: u32) -> u16 {
    (match format {
        Format::Sop2 => bits(w0, 23, 7),
        Format::Sopk => bits(w0, 23, 5),
        Format::Sop1 => bits(w0, 8, 8),
        Format::Sopc | Format::Sopp => bits(w0, 16, 7),
        Format::Smrd => bits(w0, 22, 5),
        Format::Vop2 => bits(w0, 25, 6),
        Format::Vop1 => bits(w0, 9, 8),
        Format::Vopc => bits(w0, 17, 8),
        Format::Vop3 => bits(w0, 17, 9),
        Format::Vintrp => bits(w0, 16, 2),
        Format::Ds => bits(w0, 18, 8),
        Format::Mubuf | Format::Mimg | Format::Flat => bits(w0, 18, 7),
        Format::Mtbuf => bits(w0, 16, 3),
        Format::Exp => 0,
    }) as u16
}

// Opcodes whose operand shapes differ from their format's default.
const SOPK_SETREG_IMM32: u16 = 21;
const VOP2_READLANE: u16 = 1;
const VOP2_WRITELANE: u16 = 2;
const VOP2_MADMK: u16 = 32;
const VOP2_MADAK: u16 = 33;
const VOP1_READFIRSTLANE: u16 = 2;
const VOP3_READLANE: u16 = 256 + VOP2_READLANE;

/// Decode the instruction at the start of `words`.
pub fn decode(words: &[u32]) -> Result<Instruction, DecodeError> {
    let &w0 = words.first().ok_or(DecodeError::Empty)?;
    let format = format_of(w0).ok_or(DecodeError::ReservedEncoding(w0))?;
    let op = opcode(format, w0);
    if format.name(op).is_none() {
        return Err(DecodeError::UnknownOpcode(format, op));
    }
    let mut c = Cursor {
        words,
        format,
        len: format.base_dwords(),
    };
    c.need(c.len)?;
    let w1 = words.get(1).copied().unwrap_or(0);
    let body = match format {
        Format::Sop2 => Body::Sop2 {
            ssrc0: c.src("SSRC0", bits(w0, 0, 8), false)?,
            ssrc1: c.src("SSRC1", bits(w0, 8, 8), false)?,
            sdst: c.src_no_literal("SDST", bits(w0, 16, 7), false)?,
        },
        Format::Sopk => {
            let imm32 = if op == SOPK_SETREG_IMM32 {
                c.need(2)?;
                c.len = 2;
                Some(words[1])
            } else {
                None
            };
            Body::Sopk {
                sdst: c.src_no_literal("SDST", bits(w0, 16, 7), false)?,
                simm16: w0 as u16,
                imm32,
            }
        }
        Format::Sop1 => Body::Sop1 {
            ssrc0: c.src("SSRC0", bits(w0, 0, 8), false)?,
            sdst: c.src_no_literal("SDST", bits(w0, 16, 7), false)?,
        },
        Format::Sopc => Body::Sopc {
            ssrc0: c.src("SSRC0", bits(w0, 0, 8), false)?,
            ssrc1: c.src("SSRC1", bits(w0, 8, 8), false)?,
        },
        Format::Sopp => Body::Sopp { simm16: w0 as u16 },
        Format::Smrd => {
            let field = bits(w0, 0, 8);
            let offset = if flag(w0, 8) {
                SmrdOffset::Imm(field as u8)
            } else if field == u32::from(LITERAL) {
                c.need(2)?;
                c.len = 2;
                SmrdOffset::Literal(words[1])
            } else {
                SmrdOffset::Sgpr(c.src_no_literal("OFFSET", field, false)?)
            };
            Body::Smrd {
                sdst: c.src_no_literal("SDST", bits(w0, 15, 7), false)?,
                sbase: (bits(w0, 9, 6) * 2) as u8,
                offset,
            }
        }
        Format::Vop2 => {
            let lane = op == VOP2_READLANE || op == VOP2_WRITELANE;
            let src0 = c.src("SRC0", bits(w0, 0, 9), true)?;
            let vsrc1 = if lane {
                c.src_no_literal("VSRC1", bits(w0, 9, 8), false)?
            } else {
                Operand::Vgpr(bits(w0, 9, 8) as u8)
            };
            let vdst = if op == VOP2_READLANE {
                c.src_no_literal("VDST", bits(w0, 17, 8), false)?
            } else {
                Operand::Vgpr(bits(w0, 17, 8) as u8)
            };
            let k = if op == VOP2_MADMK || op == VOP2_MADAK {
                if matches!(src0, Operand::Literal(_)) {
                    return Err(DecodeError::LiteralNotAllowed {
                        format,
                        field: "SRC0",
                    });
                }
                c.need(2)?;
                c.len = 2;
                Some(words[1])
            } else {
                None
            };
            Body::Vop2 {
                vdst,
                src0,
                vsrc1,
                k,
            }
        }
        Format::Vop1 => Body::Vop1 {
            src0: c.src("SRC0", bits(w0, 0, 9), true)?,
            vdst: if op == VOP1_READFIRSTLANE {
                c.src_no_literal("VDST", bits(w0, 17, 8), false)?
            } else {
                Operand::Vgpr(bits(w0, 17, 8) as u8)
            },
        },
        Format::Vopc => Body::Vopc {
            src0: c.src("SRC0", bits(w0, 0, 9), true)?,
            vsrc1: Operand::Vgpr(bits(w0, 9, 8) as u8),
        },
        Format::Vop3 => {
            let vop3b = t::VOP3B.contains(&op);
            let scalar_dst = op < 256 || op == VOP3_READLANE;
            let vdst = if scalar_dst {
                c.src_no_literal("VDST", bits(w0, 0, 8), false)?
            } else {
                Operand::Vgpr(bits(w0, 0, 8) as u8)
            };
            let sdst = if vop3b {
                Some(c.src_no_literal("SDST", bits(w0, 8, 7), false)?)
            } else {
                None
            };
            Body::Vop3 {
                vdst,
                sdst,
                src: [
                    c.src_no_literal("SRC0", bits(w1, 0, 9), true)?,
                    c.src_no_literal("SRC1", bits(w1, 9, 9), true)?,
                    c.src_no_literal("SRC2", bits(w1, 18, 9), true)?,
                ],
                abs: if vop3b { 0 } else { bits(w0, 8, 3) as u8 },
                clamp: !vop3b && flag(w0, 11),
                omod: bits(w1, 27, 2) as u8,
                neg: bits(w1, 29, 3) as u8,
            }
        }
        Format::Vintrp => Body::Vintrp {
            vsrc: bits(w0, 0, 8) as u8,
            chan: bits(w0, 8, 2) as u8,
            attr: bits(w0, 10, 6) as u8,
            vdst: bits(w0, 18, 8) as u8,
        },
        Format::Ds => Body::Ds {
            offset0: bits(w0, 0, 8) as u8,
            offset1: bits(w0, 8, 8) as u8,
            gds: flag(w0, 17),
            addr: bits(w1, 0, 8) as u8,
            data0: bits(w1, 8, 8) as u8,
            data1: bits(w1, 16, 8) as u8,
            vdst: bits(w1, 24, 8) as u8,
        },
        Format::Mubuf | Format::Mtbuf => {
            let mtbuf = format == Format::Mtbuf;
            Body::Buffer {
                offset: bits(w0, 0, 12) as u16,
                offen: flag(w0, 12),
                idxen: flag(w0, 13),
                glc: flag(w0, 14),
                addr64: flag(w0, 15),
                lds: !mtbuf && flag(w0, 16),
                dfmt: if mtbuf { bits(w0, 19, 4) as u8 } else { 0 },
                nfmt: if mtbuf { bits(w0, 23, 3) as u8 } else { 0 },
                vaddr: bits(w1, 0, 8) as u8,
                vdata: bits(w1, 8, 8) as u8,
                srsrc: (bits(w1, 16, 5) * 4) as u8,
                slc: flag(w1, 22),
                tfe: flag(w1, 23),
                soffset: c.src_no_literal("SOFFSET", bits(w1, 24, 8), false)?,
            }
        }
        Format::Mimg => Body::Mimg {
            dmask: bits(w0, 8, 4) as u8,
            unorm: flag(w0, 12),
            glc: flag(w0, 13),
            da: flag(w0, 14),
            r128: flag(w0, 15),
            tfe: flag(w0, 16),
            lwe: flag(w0, 17),
            slc: flag(w0, 25),
            vaddr: bits(w1, 0, 8) as u8,
            vdata: bits(w1, 8, 8) as u8,
            srsrc: (bits(w1, 16, 5) * 4) as u8,
            ssamp: (bits(w1, 21, 5) * 4) as u8,
        },
        Format::Exp => {
            let tgt = bits(w0, 4, 6) as u8;
            let target = match tgt {
                0..=7 => ExportTarget::Mrt(tgt),
                8 => ExportTarget::MrtZ,
                9 => ExportTarget::Null,
                12..=15 => ExportTarget::Pos(tgt - 12),
                32..=63 => ExportTarget::Param(tgt - 32),
                other => return Err(DecodeError::ReservedExportTarget(other)),
            };
            Body::Exp {
                en: bits(w0, 0, 4) as u8,
                target,
                compr: flag(w0, 10),
                done: flag(w0, 11),
                vm: flag(w0, 12),
                vsrc: [
                    w1 as u8,
                    (w1 >> 8) as u8,
                    (w1 >> 16) as u8,
                    (w1 >> 24) as u8,
                ],
            }
        }
        Format::Flat => Body::Flat {
            glc: flag(w0, 16),
            slc: flag(w0, 17),
            addr: bits(w1, 0, 8) as u8,
            data: bits(w1, 8, 8) as u8,
            tfe: flag(w1, 23),
            vdst: bits(w1, 24, 8) as u8,
        },
    };
    Ok(Instruction {
        format,
        op,
        body,
        dwords: c.len as u8,
    })
}

/// Decode a whole program: every instruction with its dword offset, stopping at the
/// first error (returned with its offset).
pub fn decode_all(words: &[u32]) -> Result<Vec<(usize, Instruction)>, (usize, DecodeError)> {
    let mut out = Vec::new();
    let mut pc = 0;
    while pc < words.len() {
        let i = decode(&words[pc..]).map_err(|e| (pc, e))?;
        out.push((pc, i));
        pc += usize::from(i.dwords);
    }
    Ok(out)
}
