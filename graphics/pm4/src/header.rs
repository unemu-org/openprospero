// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The PM4 packet header.
//!
//! Field layout from Mesa `src/amd/common/sid.h` (`PKT_TYPE_G`, `PKT_COUNT_G`,
//! `PKT3_IT_OPCODE_G`, `PKT3_PREDICATE`, `PKT3_SHADER_TYPE_G`, `PKT3_RESET_FILTER_CAM_G`,
//! `PKT3_NOP_PAD`, `PKT2_NOP_PAD`) and the Linux radeon `cikd.h` (`CP_PACKET_GET_TYPE`,
//! `CP_PACKET_GET_COUNT`, `CP_PACKET0_GET_REG`, `PACKET0`, `PACKET3`, `PACKET3_COMPUTE`).

/// The packet type in header bits \[31:30\].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketType {
    /// Register write run: base dword index in \[15:0\], `count + 1` values.
    Type0,
    /// Reserved. Never emitted by a driver.
    Type1,
    /// Filler: header only.
    Type2,
    /// Command packet: opcode in \[15:8\], `count + 1` body dwords.
    Type3,
}

/// Which CP pipe a Type-3 packet is meant for (header bit 1, `PKT3_SHADER_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderType {
    /// Graphics pipe (bit clear).
    Graphics,
    /// Compute pipe (bit set; the kernel's `PACKET3_COMPUTE`).
    Compute,
}

/// A PM4 header dword.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header(pub u32);

impl Header {
    /// Header bits \[31:30\].
    pub const fn packet_type(self) -> PacketType {
        match self.0 >> 30 {
            0 => PacketType::Type0,
            1 => PacketType::Type1,
            2 => PacketType::Type2,
            _ => PacketType::Type3,
        }
    }

    /// The raw 14-bit count field, bits \[29:16\]. For Type-0 and Type-3 the body is one
    /// dword longer than this.
    pub const fn count(self) -> u16 {
        ((self.0 >> 16) & 0x3FFF) as u16
    }

    /// Body length in dwords for Type-0 and Type-3 (`count + 1`).
    pub const fn body_len(self) -> usize {
        self.count() as usize + 1
    }

    /// Type-3 opcode, bits \[15:8\].
    pub const fn opcode(self) -> u8 {
        (self.0 >> 8) as u8
    }

    /// Type-3 predicate bit 0: the packet runs only while the predication condition holds.
    pub const fn predicate(self) -> bool {
        self.0 & 1 != 0
    }

    /// Type-3 shader-type bit 1.
    pub const fn shader_type(self) -> ShaderType {
        if self.0 & 2 != 0 {
            ShaderType::Compute
        } else {
            ShaderType::Graphics
        }
    }

    /// Type-3 bit 2 (`PKT3_RESET_FILTER_CAM`). Mesa sets it only on GFX10+ packets; it is
    /// reported, not interpreted.
    pub const fn reset_filter_cam(self) -> bool {
        self.0 & 4 != 0
    }

    /// Type-3 bits \[7:3\]. Zero in every packet Mesa or the kernel builds.
    pub const fn reserved_bits(self) -> u8 {
        (self.0 as u8) >> 3
    }

    /// Type-0 base register as a dword index, bits \[15:0\] (`CP_PACKET0_GET_REG` gives
    /// the byte address, which is this value times four).
    pub const fn type0_base(self) -> u32 {
        self.0 & 0xFFFF
    }

    /// `PKT3_NOP_PAD`: a NOP with the largest count is a header-only packet.
    pub const fn is_nop_pad(self) -> bool {
        self.0 == PKT3_NOP_PAD
    }
}

/// `PKT3(op, count, predicate)` from Mesa sid.h. `count` is the body length minus one.
pub const fn pkt3(opcode: u8, count: u16, predicate: bool) -> u32 {
    (3 << 30) | (((count as u32) & 0x3FFF) << 16) | ((opcode as u32) << 8) | predicate as u32
}

/// `PACKET0(reg, n)` from the kernel's cikd.h, with `index` as a dword index.
pub const fn pkt0(index: u16, count: u16) -> u32 {
    (((count as u32) & 0x3FFF) << 16) | index as u32
}

/// `PKT3_SHADER_TYPE_S(1)`: or this into a Type-3 header for the compute pipe.
pub const SHADER_TYPE_COMPUTE: u32 = 1 << 1;

/// `PKT2_NOP_PAD` from Mesa sid.h (the kernel's `CP_PACKET2`).
pub const PKT2_NOP_PAD: u32 = 2 << 30;

/// `PKT3_NOP_PAD` from Mesa sid.h: `PKT3(PKT3_NOP, 0x3fff, 0)`, a header-only NOP.
pub const PKT3_NOP_PAD: u32 = pkt3(crate::opcode::NOP, 0x3FFF, false);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_follow_sid_h() {
        // PKT3(DRAW_INDEX_AUTO, 1, 1) | PKT3_SHADER_TYPE_S(1)
        let h = Header(pkt3(0x2D, 1, true) | SHADER_TYPE_COMPUTE);
        assert_eq!(h.0, 0xC001_2D03);
        assert_eq!(h.packet_type(), PacketType::Type3);
        assert_eq!(h.count(), 1);
        assert_eq!(h.body_len(), 2);
        assert_eq!(h.opcode(), 0x2D);
        assert!(h.predicate());
        assert_eq!(h.shader_type(), ShaderType::Compute);
        assert!(!h.reset_filter_cam());
        assert_eq!(h.reserved_bits(), 0);
    }

    #[test]
    fn type0_and_pads() {
        let h = Header(pkt0(0xA0B4, 2));
        assert_eq!(h.packet_type(), PacketType::Type0);
        assert_eq!(h.type0_base(), 0xA0B4);
        assert_eq!(h.body_len(), 3);
        assert_eq!(PKT3_NOP_PAD, 0xFFFF_1000);
        assert!(Header(PKT3_NOP_PAD).is_nop_pad());
        assert_eq!(Header(PKT2_NOP_PAD).packet_type(), PacketType::Type2);
        assert_eq!(Header(0x4000_0009).packet_type(), PacketType::Type1);
    }
}
