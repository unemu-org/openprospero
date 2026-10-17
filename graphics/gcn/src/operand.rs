// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Source and destination operand codes (the SSRC/SRC/SDST fields).
//!
//! Codes from AMD's Sea Islands ISA guide, chapter 13 (SOP2 `SSRC0` and VOPC `SRC0`
//! tables): 0-103 SGPRs, 106/107 VCC, 108-111 TBA/TMA, 112-123 TTMP0-11, 124 M0,
//! 126/127 EXEC, 128-208 integer constants, 240-247 float constants, 251 VCCZ, 252 EXECZ,
//! 253 SCC, 254 LDS direct (vector sources only), 255 literal, 256-511 VGPRs. The guide
//! marks 104/105 reserved; LLVM's GFX7 target names them `flat_scratch_lo/hi` (the FLAT
//! scratch base on parts with FLAT), and so does this crate.

/// One operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operand {
    /// SGPR `n` (0..=103).
    Sgpr(u8),
    /// VGPR `n` (0..=255).
    Vgpr(u8),
    /// `vcc_lo` (106).
    VccLo,
    /// `vcc_hi` (107).
    VccHi,
    /// `flat_scratch_lo` (104).
    FlatScratchLo,
    /// `flat_scratch_hi` (105).
    FlatScratchHi,
    /// `tba_lo` (108).
    TbaLo,
    /// `tba_hi` (109).
    TbaHi,
    /// `tma_lo` (110).
    TmaLo,
    /// `tma_hi` (111).
    TmaHi,
    /// `ttmp<n>` (112..=123).
    Ttmp(u8),
    /// `m0` (124).
    M0,
    /// `exec_lo` (126).
    ExecLo,
    /// `exec_hi` (127).
    ExecHi,
    /// Inline integer -16..=64 (128..=208).
    Int(i8),
    /// Inline float (240..=247).
    Float(InlineFloat),
    /// `vccz` (251).
    Vccz,
    /// `execz` (252).
    Execz,
    /// `scc` (253).
    Scc,
    /// LDS direct (254), vector sources only.
    LdsDirect,
    /// 32-bit literal that followed the instruction (255).
    Literal(u32),
}

/// The eight inline float constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InlineFloat {
    /// 0.5
    Half,
    /// -0.5
    NegHalf,
    /// 1.0
    One,
    /// -1.0
    NegOne,
    /// 2.0
    Two,
    /// -2.0
    NegTwo,
    /// 4.0
    Four,
    /// -4.0
    NegFour,
}

impl InlineFloat {
    /// The value.
    pub fn value(self) -> f64 {
        match self {
            InlineFloat::Half => 0.5,
            InlineFloat::NegHalf => -0.5,
            InlineFloat::One => 1.0,
            InlineFloat::NegOne => -1.0,
            InlineFloat::Two => 2.0,
            InlineFloat::NegTwo => -2.0,
            InlineFloat::Four => 4.0,
            InlineFloat::NegFour => -4.0,
        }
    }
}

/// Code 255: a literal dword follows.
pub const LITERAL: u16 = 255;

/// Why an operand code is not an operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperandError {
    /// A code the guide marks reserved (125, 209-239, 248-250, or 254 in a scalar field).
    Reserved(u16),
    /// The literal code where no literal is allowed.
    Literal,
}

/// Decode a source code that is not 255. `vector` allows LDS direct (254) and VGPRs
/// (256..=511); scalar fields are 8 bits and never see VGPR codes.
pub fn decode(code: u16, vector: bool) -> Result<Operand, OperandError> {
    Ok(match code {
        0..=103 => Operand::Sgpr(code as u8),
        104 => Operand::FlatScratchLo,
        105 => Operand::FlatScratchHi,
        106 => Operand::VccLo,
        107 => Operand::VccHi,
        108 => Operand::TbaLo,
        109 => Operand::TbaHi,
        110 => Operand::TmaLo,
        111 => Operand::TmaHi,
        112..=123 => Operand::Ttmp((code - 112) as u8),
        124 => Operand::M0,
        126 => Operand::ExecLo,
        127 => Operand::ExecHi,
        128..=192 => Operand::Int((code - 128) as i8),
        193..=208 => Operand::Int(-((code - 192) as i8)),
        240 => Operand::Float(InlineFloat::Half),
        241 => Operand::Float(InlineFloat::NegHalf),
        242 => Operand::Float(InlineFloat::One),
        243 => Operand::Float(InlineFloat::NegOne),
        244 => Operand::Float(InlineFloat::Two),
        245 => Operand::Float(InlineFloat::NegTwo),
        246 => Operand::Float(InlineFloat::Four),
        247 => Operand::Float(InlineFloat::NegFour),
        251 => Operand::Vccz,
        252 => Operand::Execz,
        253 => Operand::Scc,
        254 if vector => Operand::LdsDirect,
        255 => return Err(OperandError::Literal),
        256..=511 if vector => Operand::Vgpr((code - 256) as u8),
        other => return Err(OperandError::Reserved(other)),
    })
}

impl Operand {
    /// Whether the operand is a register (SGPR, VGPR or a named scalar register).
    pub fn is_register(&self) -> bool {
        !matches!(
            self,
            Operand::Int(_)
                | Operand::Float(_)
                | Operand::Literal(_)
                | Operand::Vccz
                | Operand::Execz
                | Operand::Scc
                | Operand::LdsDirect
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_follow_the_isa_guide() {
        assert_eq!(decode(0, false), Ok(Operand::Sgpr(0)));
        assert_eq!(decode(103, false), Ok(Operand::Sgpr(103)));
        assert_eq!(decode(106, false), Ok(Operand::VccLo));
        assert_eq!(decode(112, false), Ok(Operand::Ttmp(0)));
        assert_eq!(decode(123, false), Ok(Operand::Ttmp(11)));
        assert_eq!(decode(128, false), Ok(Operand::Int(0)));
        assert_eq!(decode(192, false), Ok(Operand::Int(64)));
        assert_eq!(decode(193, false), Ok(Operand::Int(-1)));
        assert_eq!(decode(208, false), Ok(Operand::Int(-16)));
        assert_eq!(decode(247, false), Ok(Operand::Float(InlineFloat::NegFour)));
        assert_eq!(decode(254, true), Ok(Operand::LdsDirect));
        assert_eq!(decode(256, true), Ok(Operand::Vgpr(0)));
        assert_eq!(decode(511, true), Ok(Operand::Vgpr(255)));
        for r in [125, 209, 239, 248, 250] {
            assert_eq!(decode(r, true), Err(OperandError::Reserved(r)));
        }
        assert_eq!(decode(254, false), Err(OperandError::Reserved(254)));
        assert_eq!(decode(255, true), Err(OperandError::Literal));
    }
}
