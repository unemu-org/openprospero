// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Type-3 opcodes (IT_*) the GFX7 command processor accepts.
//!
//! The table is the `PACKET3_*` list of the Linux radeon `cikd.h` (Sea Islands), with the
//! names Mesa `src/amd/common/sid.h` uses where both define one (they agree on every
//! value; the kernel spells 0x58 `AQUIRE_MEM`). Opcodes that sid.h marks GFX6-only
//! (`DRAW_INDEX_IMMD`, `INDIRECT_BUFFER_SI`, `MPEG_INDEX`, `MEM_WRITE`, `CP_DMA`,
//! `ME_INITIALIZE`, `ONE_REG_WRITE`) or GFX8+ are not in the table, so a GFX7 decode
//! reports them as unknown.

/// `IT_NOP`.
pub const NOP: u8 = 0x10;
/// `IT_SET_BASE`.
pub const SET_BASE: u8 = 0x11;
/// `IT_CLEAR_STATE`.
pub const CLEAR_STATE: u8 = 0x12;
/// `IT_INDEX_BUFFER_SIZE`.
pub const INDEX_BUFFER_SIZE: u8 = 0x13;
/// `IT_DISPATCH_DIRECT`.
pub const DISPATCH_DIRECT: u8 = 0x15;
/// `IT_DISPATCH_INDIRECT`.
pub const DISPATCH_INDIRECT: u8 = 0x16;
/// `IT_SET_PREDICATION`.
pub const SET_PREDICATION: u8 = 0x20;
/// `IT_DRAW_INDIRECT`.
pub const DRAW_INDIRECT: u8 = 0x24;
/// `IT_DRAW_INDEX_INDIRECT`.
pub const DRAW_INDEX_INDIRECT: u8 = 0x25;
/// `IT_INDEX_BASE`.
pub const INDEX_BASE: u8 = 0x26;
/// `IT_DRAW_INDEX_2`.
pub const DRAW_INDEX_2: u8 = 0x27;
/// `IT_CONTEXT_CONTROL`.
pub const CONTEXT_CONTROL: u8 = 0x28;
/// `IT_INDEX_TYPE`.
pub const INDEX_TYPE: u8 = 0x2A;
/// `IT_DRAW_INDEX_AUTO`.
pub const DRAW_INDEX_AUTO: u8 = 0x2D;
/// `IT_NUM_INSTANCES`.
pub const NUM_INSTANCES: u8 = 0x2F;
/// `IT_INDIRECT_BUFFER_CONST` (an IB for the constant engine).
pub const INDIRECT_BUFFER_CONST: u8 = 0x33;
/// `IT_DRAW_INDEX_OFFSET_2`.
pub const DRAW_INDEX_OFFSET_2: u8 = 0x35;
/// `IT_WRITE_DATA`.
pub const WRITE_DATA: u8 = 0x37;
/// `IT_WAIT_REG_MEM`.
pub const WAIT_REG_MEM: u8 = 0x3C;
/// `IT_INDIRECT_BUFFER`.
pub const INDIRECT_BUFFER: u8 = 0x3F;
/// `IT_PFP_SYNC_ME`.
pub const PFP_SYNC_ME: u8 = 0x42;
/// `IT_SURFACE_SYNC`.
pub const SURFACE_SYNC: u8 = 0x43;
/// `IT_EVENT_WRITE`.
pub const EVENT_WRITE: u8 = 0x46;
/// `IT_EVENT_WRITE_EOP`.
pub const EVENT_WRITE_EOP: u8 = 0x47;
/// `IT_EVENT_WRITE_EOS`.
pub const EVENT_WRITE_EOS: u8 = 0x48;
/// `IT_RELEASE_MEM` (compute rings on GFX7).
pub const RELEASE_MEM: u8 = 0x49;
/// `IT_DMA_DATA`.
pub const DMA_DATA: u8 = 0x50;
/// `IT_ACQUIRE_MEM`.
pub const ACQUIRE_MEM: u8 = 0x58;
/// `IT_SET_CONFIG_REG`.
pub const SET_CONFIG_REG: u8 = 0x68;
/// `IT_SET_CONTEXT_REG`.
pub const SET_CONTEXT_REG: u8 = 0x69;
/// `IT_SET_SH_REG`.
pub const SET_SH_REG: u8 = 0x76;
/// `IT_SET_UCONFIG_REG`.
pub const SET_UCONFIG_REG: u8 = 0x79;

/// `IT_DRAW_PREAMBLE`.
pub const DRAW_PREAMBLE: u8 = 0x36;
/// `IT_LOAD_CONST_RAM`.
pub const LOAD_CONST_RAM: u8 = 0x80;
/// `IT_WRITE_CONST_RAM`.
pub const WRITE_CONST_RAM: u8 = 0x81;
/// `IT_DUMP_CONST_RAM`.
pub const DUMP_CONST_RAM: u8 = 0x83;
/// `IT_INCREMENT_CE_COUNTER`.
pub const INCREMENT_CE_COUNTER: u8 = 0x84;
/// `IT_INCREMENT_DE_COUNTER`.
pub const INCREMENT_DE_COUNTER: u8 = 0x85;
/// `IT_WAIT_ON_CE_COUNTER`.
pub const WAIT_ON_CE_COUNTER: u8 = 0x86;
/// `IT_WAIT_ON_DE_COUNTER_DIFF`.
pub const WAIT_ON_DE_COUNTER_DIFF: u8 = 0x88;

/// Every GFX7 opcode with its name, sorted by value.
pub const TABLE: &[(u8, &str)] = &[
    (0x10, "NOP"),
    (0x11, "SET_BASE"),
    (0x12, "CLEAR_STATE"),
    (0x13, "INDEX_BUFFER_SIZE"),
    (0x15, "DISPATCH_DIRECT"),
    (0x16, "DISPATCH_INDIRECT"),
    (0x1d, "ATOMIC_GDS"),
    (0x1e, "ATOMIC_MEM"),
    (0x1f, "OCCLUSION_QUERY"),
    (0x20, "SET_PREDICATION"),
    (0x21, "REG_RMW"),
    (0x22, "COND_EXEC"),
    (0x23, "PRED_EXEC"),
    (0x24, "DRAW_INDIRECT"),
    (0x25, "DRAW_INDEX_INDIRECT"),
    (0x26, "INDEX_BASE"),
    (0x27, "DRAW_INDEX_2"),
    (0x28, "CONTEXT_CONTROL"),
    (0x2a, "INDEX_TYPE"),
    (0x2c, "DRAW_INDIRECT_MULTI"),
    (0x2d, "DRAW_INDEX_AUTO"),
    (0x2f, "NUM_INSTANCES"),
    (0x30, "DRAW_INDEX_MULTI_AUTO"),
    (0x33, "INDIRECT_BUFFER_CONST"),
    (0x34, "STRMOUT_BUFFER_UPDATE"),
    (0x35, "DRAW_INDEX_OFFSET_2"),
    (0x36, "DRAW_PREAMBLE"),
    (0x37, "WRITE_DATA"),
    (0x38, "DRAW_INDEX_INDIRECT_MULTI"),
    (0x39, "MEM_SEMAPHORE"),
    (0x3b, "COPY_DW"),
    (0x3c, "WAIT_REG_MEM"),
    (0x3f, "INDIRECT_BUFFER"),
    (0x40, "COPY_DATA"),
    (0x42, "PFP_SYNC_ME"),
    (0x43, "SURFACE_SYNC"),
    (0x45, "COND_WRITE"),
    (0x46, "EVENT_WRITE"),
    (0x47, "EVENT_WRITE_EOP"),
    (0x48, "EVENT_WRITE_EOS"),
    (0x49, "RELEASE_MEM"),
    (0x4a, "PREAMBLE_CNTL"),
    (0x50, "DMA_DATA"),
    (0x58, "ACQUIRE_MEM"),
    (0x59, "REWIND"),
    (0x5e, "LOAD_UCONFIG_REG"),
    (0x5f, "LOAD_SH_REG"),
    (0x60, "LOAD_CONFIG_REG"),
    (0x61, "LOAD_CONTEXT_REG"),
    (0x68, "SET_CONFIG_REG"),
    (0x69, "SET_CONTEXT_REG"),
    (0x73, "SET_CONTEXT_REG_INDIRECT"),
    (0x76, "SET_SH_REG"),
    (0x77, "SET_SH_REG_OFFSET"),
    (0x78, "SET_QUEUE_REG"),
    (0x79, "SET_UCONFIG_REG"),
    (0x7d, "SCRATCH_RAM_WRITE"),
    (0x7e, "SCRATCH_RAM_READ"),
    (0x80, "LOAD_CONST_RAM"),
    (0x81, "WRITE_CONST_RAM"),
    (0x83, "DUMP_CONST_RAM"),
    (0x84, "INCREMENT_CE_COUNTER"),
    (0x85, "INCREMENT_DE_COUNTER"),
    (0x86, "WAIT_ON_CE_COUNTER"),
    (0x88, "WAIT_ON_DE_COUNTER_DIFF"),
    (0x8b, "SWITCH_BUFFER"),
];

/// The name of a GFX7 opcode, or `None` when the CP does not define it.
pub fn name(opcode: u8) -> Option<&'static str> {
    TABLE
        .binary_search_by_key(&opcode, |&(v, _)| v)
        .ok()
        .map(|i| TABLE[i].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_unique() {
        assert!(TABLE.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(TABLE.len(), 66);
    }

    #[test]
    fn named_constants_match_the_table() {
        for (v, n) in [
            (NOP, "NOP"),
            (SET_BASE, "SET_BASE"),
            (CLEAR_STATE, "CLEAR_STATE"),
            (INDEX_BUFFER_SIZE, "INDEX_BUFFER_SIZE"),
            (DISPATCH_DIRECT, "DISPATCH_DIRECT"),
            (DISPATCH_INDIRECT, "DISPATCH_INDIRECT"),
            (DRAW_INDIRECT, "DRAW_INDIRECT"),
            (DRAW_INDEX_INDIRECT, "DRAW_INDEX_INDIRECT"),
            (INDEX_BASE, "INDEX_BASE"),
            (DRAW_INDEX_2, "DRAW_INDEX_2"),
            (CONTEXT_CONTROL, "CONTEXT_CONTROL"),
            (INDEX_TYPE, "INDEX_TYPE"),
            (DRAW_INDEX_AUTO, "DRAW_INDEX_AUTO"),
            (NUM_INSTANCES, "NUM_INSTANCES"),
            (INDIRECT_BUFFER_CONST, "INDIRECT_BUFFER_CONST"),
            (DRAW_INDEX_OFFSET_2, "DRAW_INDEX_OFFSET_2"),
            (WRITE_DATA, "WRITE_DATA"),
            (WAIT_REG_MEM, "WAIT_REG_MEM"),
            (INDIRECT_BUFFER, "INDIRECT_BUFFER"),
            (PFP_SYNC_ME, "PFP_SYNC_ME"),
            (SURFACE_SYNC, "SURFACE_SYNC"),
            (EVENT_WRITE, "EVENT_WRITE"),
            (EVENT_WRITE_EOP, "EVENT_WRITE_EOP"),
            (EVENT_WRITE_EOS, "EVENT_WRITE_EOS"),
            (RELEASE_MEM, "RELEASE_MEM"),
            (DMA_DATA, "DMA_DATA"),
            (ACQUIRE_MEM, "ACQUIRE_MEM"),
            (SET_CONFIG_REG, "SET_CONFIG_REG"),
            (SET_CONTEXT_REG, "SET_CONTEXT_REG"),
            (SET_SH_REG, "SET_SH_REG"),
            (SET_UCONFIG_REG, "SET_UCONFIG_REG"),
        ] {
            assert_eq!(name(v), Some(n), "{v:#04x}");
        }
    }

    #[test]
    fn gfx6_only_and_unassigned_are_unknown() {
        for v in [0x00, 0x2E, 0x32, 0x3A, 0x3D, 0x41, 0x44, 0x57, 0xFF] {
            assert_eq!(name(v), None, "{v:#04x}");
        }
    }
}
