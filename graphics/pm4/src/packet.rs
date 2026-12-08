// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Typed views of the Type-3 packets GNM emits on GFX7.
//!
//! Body layouts come from Mesa (`src/amd/common/sid.h`, `ac_cmdbuf_cp.c`, radeonsi
//! `si_state_draw.cpp`/`si_cp_dma.c`/`si_state.c`, radv `radv_cmd_buffer.c`), the
//! generated `amdgfxregs.h` field macros (`S_371_*`, `S_3F3_*`, `S_501_*`, `S_415_*`), and
//! the Linux radeon `cikd.h` comments for the fields Mesa leaves implicit. Each struct
//! keeps the raw dwords and decodes fields on demand, so a field the docs do not name is
//! still visible to the caller. CE RAM/counter layouts additionally follow AMD's
//! SI Programming Guide v2 sections 2.3/2.5 and public PAL's CIK definitions in
//! `gfx6/chip/si_ci_vi_merged_pm4defs.h` (`PM4CMDCONSTRAM*`,
//! `PM4CMDWAITON*COUNTER*`, `PM4CMDDRAWPREAMBLE`).

use crate::header::Header;
use crate::opcode as op;
use crate::window::Window;
use crate::words::Words;

/// Join a low and a high dword into a 64-bit value.
const fn join(lo: u32, hi: u32) -> u64 {
    (hi as u64) << 32 | lo as u64
}

/// One decoded Type-3 packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op<'a> {
    /// `NOP`. The body is free-form; GNM puts marker dwords in it.
    Nop {
        /// The body dwords.
        body: Words<'a>,
    },
    /// `SET_CONFIG_REG`, `SET_SH_REG`, `SET_CONTEXT_REG` or `SET_UCONFIG_REG`.
    SetReg(SetReg<'a>),
    /// `CONTEXT_CONTROL`: raw load-control and shadow-control dwords.
    ContextControl {
        /// `LOAD_CONTROL` dword (`S_281_*` in Mesa).
        load: u32,
        /// `SHADOW_CONTROL` dword (`S_282_*` in Mesa).
        shadow: u32,
    },
    /// GFX7 predicate address/control; `PRED_OP=0` clears predication.
    SetPredication {
        /// Source address low word (ignored by clear-predicate form).
        addr_lo: u32,
        /// Address high bits and `S_201_*` controls.
        control: u32,
    },
    /// `CLEAR_STATE`: restore context registers to the clear-state image.
    ClearState,
    /// CIK draw setup: primitive type, IA multi-VGT parameters, LS/HS configuration.
    DrawPreamble {
        /// Register values in packet order.
        values: [u32; 3],
    },
    /// Memory to CE RAM; offset is in bytes and count in dwords.
    LoadConstRam {
        /// Source GPU VA.
        addr: u64,
        /// Number of dwords.
        dwords: u32,
        /// CE RAM byte offset.
        offset: u32,
    },
    /// Inline data to CE RAM.
    WriteConstRam {
        /// CE RAM byte offset.
        offset: u32,
        /// Inline dwords.
        data: Words<'a>,
    },
    /// CE RAM to memory (control includes offset and CIK cache policy).
    DumpConstRam {
        /// Offset/control word.
        control: u32,
        /// Number of dwords.
        dwords: u32,
        /// Destination GPU VA.
        addr: u64,
    },
    /// Increment the CE credit and comparison counters.
    IncrementCeCounter {
        /// Raw counter selection.
        control: u32,
    },
    /// Increment the completed DE draw counter (dummy body).
    IncrementDeCounter,
    /// Consume a CE credit after waiting for it.
    WaitOnCeCounter {
        /// Cache synchronization controls.
        control: u32,
    },
    /// CE waits until its lead over DE is strictly less than this value.
    WaitOnDeCounterDiff {
        /// Maximum exclusive lead.
        diff: u32,
    },
    /// `INDEX_TYPE`: the `VGT_DMA_INDEX_TYPE` value.
    IndexType {
        /// Raw value; bits \[1:0\] are the index size (0 = 16-bit, 1 = 32-bit).
        value: u32,
    },
    /// `INDEX_BASE`: index buffer address.
    IndexBase {
        /// GPU VA of the index buffer.
        addr: u64,
    },
    /// `INDEX_BUFFER_SIZE`: index buffer size in indices.
    IndexBufferSize {
        /// Number of indices.
        count: u32,
    },
    /// `NUM_INSTANCES`.
    NumInstances {
        /// Instance count.
        count: u32,
    },
    /// `SET_BASE`: base address for indirect draw/dispatch arguments.
    SetBase {
        /// Which base (1 = draw/dispatch indirect arguments in radeonsi).
        index: u32,
        /// GPU VA.
        addr: u64,
    },
    /// `DRAW_INDEX_2`.
    DrawIndex2 {
        /// Index buffer size in indices.
        max_size: u32,
        /// GPU VA of the first index.
        index_addr: u64,
        /// Index count.
        count: u32,
        /// `VGT_DRAW_INITIATOR`.
        initiator: u32,
    },
    /// `DRAW_INDEX_OFFSET_2`: indexed draw from the `INDEX_BASE` buffer.
    DrawIndexOffset2 {
        /// Index buffer size in indices.
        max_size: u32,
        /// First index, in indices from `INDEX_BASE`.
        offset: u32,
        /// Index count.
        count: u32,
        /// `VGT_DRAW_INITIATOR`.
        initiator: u32,
    },
    /// `DRAW_INDEX_AUTO`: non-indexed draw.
    DrawIndexAuto {
        /// Vertex count.
        count: u32,
        /// `VGT_DRAW_INITIATOR`.
        initiator: u32,
    },
    /// `DRAW_INDIRECT` or `DRAW_INDEX_INDIRECT`.
    DrawIndirect {
        /// `DRAW_INDEX_INDIRECT` when true.
        indexed: bool,
        /// Byte offset of the arguments from the `SET_BASE` address.
        data_offset: u32,
        /// SH register (dword offset from 0xB000) that receives the base vertex.
        base_vertex_reg: u32,
        /// SH register (dword offset from 0xB000) that receives the start instance.
        start_instance_reg: u32,
        /// `VGT_DRAW_INITIATOR`.
        initiator: u32,
    },
    /// `DISPATCH_DIRECT`.
    DispatchDirect {
        /// Thread groups in X.
        x: u32,
        /// Thread groups in Y.
        y: u32,
        /// Thread groups in Z.
        z: u32,
        /// `COMPUTE_DISPATCH_INITIATOR`.
        initiator: u32,
    },
    /// `DISPATCH_INDIRECT`.
    DispatchIndirect {
        /// Where the arguments are.
        args: DispatchArgs,
        /// `COMPUTE_DISPATCH_INITIATOR`.
        initiator: u32,
    },
    /// `WRITE_DATA`.
    WriteData(WriteData<'a>),
    /// `WAIT_REG_MEM`.
    WaitRegMem(WaitRegMem),
    /// `INDIRECT_BUFFER` or `INDIRECT_BUFFER_CONST`. The decoder never follows it; see
    /// [`crate::resolve()`].
    Jump(Jump),
    /// `EVENT_WRITE`.
    EventWrite {
        /// Bits outside `EVENT_TYPE` and `EVENT_INDEX`, including `INV_L2` bit 20.
        reserved: u32,
        /// `EVENT_TYPE`, bits \[5:0\] (`VGT_EVENT_TYPE`).
        event_type: u8,
        /// `EVENT_INDEX`, bits \[11:8\].
        event_index: u8,
        /// Address for the sampling events (body of three dwords), else `None`.
        addr: Option<u64>,
    },
    /// `EVENT_WRITE_EOP` (graphics) or `RELEASE_MEM` (compute on GFX7).
    EndOfPipe(EndOfPipe),
    /// `EVENT_WRITE_EOS`.
    EndOfShader(EndOfShader),
    /// `DMA_DATA`.
    DmaData(DmaData),
    /// `ACQUIRE_MEM`.
    AcquireMem(AcquireMem),
    /// `SURFACE_SYNC`: raw `CP_COHER_CNTL`, size, base and poll interval.
    SurfaceSync {
        /// `CP_COHER_CNTL`.
        coher_cntl: u32,
        /// `CP_COHER_SIZE` in 256-byte units.
        size_256b: u32,
        /// `CP_COHER_BASE` in 256-byte units.
        base_256b: u32,
        /// Poll interval.
        poll_interval: u32,
    },
    /// `PFP_SYNC_ME`.
    PfpSyncMe,
    /// A GFX7 opcode this crate names but does not give a typed layout.
    Other {
        /// The opcode.
        opcode: u8,
        /// The body dwords.
        body: Words<'a>,
    },
    /// An opcode GFX7 does not define.
    Unknown {
        /// The opcode.
        opcode: u8,
        /// The body dwords.
        body: Words<'a>,
    },
    /// A typed opcode whose body is shorter than its layout.
    Short {
        /// The opcode.
        opcode: u8,
        /// Dwords the layout needs.
        need: usize,
        /// The body dwords that were there.
        body: Words<'a>,
    },
}

/// A `SET_*_REG` packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetReg<'a> {
    /// Target window.
    pub window: Window,
    /// First register, as a dword offset from the window start (`body[0]` bits \[15:0\]).
    pub offset: u16,
    /// `INDEX` field, `body[0]` bits \[31:28\] (Mesa `__ac_cmdbuf_set_reg_seq`).
    pub index: u8,
    /// Bits \[27:16\] of `body[0]`. Zero in every packet Mesa builds.
    pub reserved: u16,
    /// Values for consecutive registers starting at `offset`.
    pub values: Words<'a>,
}

impl SetReg<'_> {
    /// Absolute dword index of the first register.
    pub fn first_dword(&self) -> u32 {
        self.window.first_dword() + self.offset as u32
    }

    /// Whether every written register lies inside the window.
    pub fn fits(&self) -> bool {
        self.offset as usize + self.values.len() <= self.window.dwords() as usize
    }
}

/// Where `DISPATCH_INDIRECT` finds its arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchArgs {
    /// Graphics-ring form (two body dwords): byte offset from the `SET_BASE` address.
    Offset(u32),
    /// Compute-ring form (three body dwords): GPU VA.
    Addr(u64),
}

/// A `WRITE_DATA` packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteData<'a> {
    /// Control dword.
    pub control: u32,
    /// Destination low dword (register index for `dst_sel` 0).
    pub dst_lo: u32,
    /// Destination high dword.
    pub dst_hi: u32,
    /// Data dwords.
    pub data: Words<'a>,
}

impl WriteData<'_> {
    /// `DST_SEL`, bits \[11:8\]: 0 register, 1 memory (GRBM sync), 2 TC/L2, 3 GDS,
    /// 5 memory (async) (cikd.h).
    pub fn dst_sel(&self) -> u8 {
        ((self.control >> 8) & 0xF) as u8
    }
    /// `WR_ONE_ADDR`, bit 16: every data dword goes to the same address.
    pub fn wr_one_addr(&self) -> bool {
        self.control & (1 << 16) != 0
    }
    /// `WR_CONFIRM`, bit 20.
    pub fn wr_confirm(&self) -> bool {
        self.control & (1 << 20) != 0
    }
    /// `ENGINE_SEL`, bits \[31:30\]: 0 ME, 1 PFP, 2 CE.
    pub fn engine_sel(&self) -> u8 {
        (self.control >> 30) as u8
    }
    /// Destination memory address (`dst_sel` other than 0).
    pub fn addr(&self) -> u64 {
        join(self.dst_lo, self.dst_hi)
    }
}

/// A `WAIT_REG_MEM` packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitRegMem {
    /// Control dword.
    pub control: u32,
    /// Address low dword, or register index when polling a register.
    pub addr_lo: u32,
    /// Address high dword.
    pub addr_hi: u32,
    /// Reference value.
    pub reference: u32,
    /// Mask applied to the polled value.
    pub mask: u32,
    /// Poll interval.
    pub poll_interval: u32,
}

/// `WAIT_REG_MEM` compare function, bits \[2:0\] (cikd.h).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    /// 0: always true.
    Always,
    /// 1: `<`.
    Less,
    /// 2: `<=`.
    LessEqual,
    /// 3: `==`.
    Equal,
    /// 4: `!=`.
    NotEqual,
    /// 5: `>=`.
    GreaterEqual,
    /// 6: `>`.
    Greater,
    /// 7: not defined.
    Reserved,
}

impl Compare {
    /// Evaluate `(value & mask) <op> reference`.
    pub fn holds(self, value: u32, mask: u32, reference: u32) -> Option<bool> {
        let v = value & mask;
        Some(match self {
            Compare::Always => true,
            Compare::Less => v < reference,
            Compare::LessEqual => v <= reference,
            Compare::Equal => v == reference,
            Compare::NotEqual => v != reference,
            Compare::GreaterEqual => v >= reference,
            Compare::Greater => v > reference,
            Compare::Reserved => return None,
        })
    }
}

impl WaitRegMem {
    /// `FUNCTION`, bits \[2:0\].
    pub fn function(&self) -> Compare {
        match self.control & 7 {
            0 => Compare::Always,
            1 => Compare::Less,
            2 => Compare::LessEqual,
            3 => Compare::Equal,
            4 => Compare::NotEqual,
            5 => Compare::GreaterEqual,
            6 => Compare::Greater,
            _ => Compare::Reserved,
        }
    }
    /// `MEM_SPACE`, bits \[5:4\]: 0 register, 1 memory.
    pub fn mem_space(&self) -> u8 {
        ((self.control >> 4) & 3) as u8
    }
    /// `OPERATION`, bits \[7:6\]: 0 wait, 1 write-wait-write register.
    pub fn operation(&self) -> u8 {
        ((self.control >> 6) & 3) as u8
    }
    /// `ENGINE`, bit 8: wait in the PFP instead of the ME.
    pub fn pfp(&self) -> bool {
        self.control & (1 << 8) != 0
    }
    /// Polled memory address (`mem_space` 1). The low two bits are not address bits.
    pub fn addr(&self) -> u64 {
        join(self.addr_lo & !3, self.addr_hi)
    }
}

/// Which engine an indirect buffer runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// `INDIRECT_BUFFER`: the draw engine (DE).
    Draw,
    /// `INDIRECT_BUFFER_CONST`: the constant engine (CE).
    Constant,
}

/// An `INDIRECT_BUFFER`/`INDIRECT_BUFFER_CONST`: a jump the caller resolves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Jump {
    /// Target engine.
    pub engine: Engine,
    /// `IB_BASE_LO` dword (bits \[1:0\] are the swap mode, not address bits).
    pub base_lo: u32,
    /// `IB_BASE_HI` dword (bits \[15:0\] are address bits).
    pub base_hi: u32,
    /// `IB_CONTROL` dword.
    pub control: u32,
}

impl Jump {
    /// GPU VA of the target buffer.
    pub fn target(&self) -> u64 {
        join(self.base_lo & !3, self.base_hi & 0xFFFF)
    }
    /// Target size in dwords, `IB_SIZE` bits \[19:0\].
    pub fn size_dw(&self) -> u32 {
        self.control & 0xF_FFFF
    }
    /// `CHAIN`, bit 20: the current buffer ends here and the CP continues in the target.
    /// Without it the target runs and the CP returns after this packet.
    pub fn chain(&self) -> bool {
        self.control & (1 << 20) != 0
    }
    /// `PRE_ENA`, bit 21.
    pub fn pre_ena(&self) -> bool {
        self.control & (1 << 21) != 0
    }
    /// `VALID`, bit 23. The kernel sets it on every CIK IB it emits.
    pub fn valid(&self) -> bool {
        self.control & (1 << 23) != 0
    }
    /// `SWAP`, `IB_BASE_LO` bits \[1:0\].
    pub fn swap(&self) -> u8 {
        (self.base_lo & 3) as u8
    }
}

/// `EVENT_WRITE_EOP` (graphics ring) or `RELEASE_MEM` (compute ring on GFX7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndOfPipe {
    /// Whether the packet was `RELEASE_MEM`.
    pub release_mem: bool,
    /// Event dword: `EVENT_TYPE` \[5:0\], `EVENT_INDEX` \[11:8\], cache actions \[17:12\],
    /// `TCL2_VOLATILE` 24, `CACHE_POLICY` \[26:25\].
    pub event: u32,
    /// Selection bits: `DST_SEL` \[17:16\], `INT_SEL` \[25:24\], `DATA_SEL` \[31:29\]. For
    /// `EVENT_WRITE_EOP` these share a dword with the address high bits \[15:0\].
    pub sel: u32,
    /// Destination address.
    pub addr: u64,
    /// Data dwords (low, high).
    pub data: u64,
}

impl EndOfPipe {
    /// `EVENT_TYPE`.
    pub fn event_type(&self) -> u8 {
        (self.event & 0x3F) as u8
    }
    /// `EVENT_INDEX` (5 for EOP events).
    pub fn event_index(&self) -> u8 {
        ((self.event >> 8) & 0xF) as u8
    }
    /// Cache action bits of the event dword (\[24:12\]), as Mesa's `EVENT_TC_*`/`EVENT_TCL1_*`.
    pub fn cache_actions(&self) -> u32 {
        self.event & 0x01FF_F000
    }
    /// `DST_SEL`: 0 memory controller, 1 TC/L2.
    pub fn dst_sel(&self) -> u8 {
        ((self.sel >> 16) & 3) as u8
    }
    /// `INT_SEL`, bits \[25:24\]: 0 none, 1 interrupt only, 2 interrupt after the data write
    /// (cikd.h); Mesa emits 3 (`EOP_INT_SEL_SEND_DATA_AFTER_WR_CONFIRM`).
    pub fn int_sel(&self) -> u8 {
        ((self.sel >> 24) & 3) as u8
    }
    /// `DATA_SEL`: 0 discard, 1 32-bit data, 2 64-bit data, 3 GPU clock, 4 system clock.
    pub fn data_sel(&self) -> u8 {
        (self.sel >> 29) as u8
    }
}

/// `EVENT_WRITE_EOS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndOfShader {
    /// Event dword (`EVENT_TYPE`, `EVENT_INDEX` = 6).
    pub event: u32,
    /// Destination address (high part is bits \[15:0\] of the third dword).
    pub addr: u64,
    /// Reserved bits \[28:16\] of the third dword, retained for validation.
    pub reserved: u32,
    /// `CMD` (also called `DATA_SEL`), bits \[31:29\]: 0 append count,
    /// 1 GDS, 2 32-bit packet data (Mesa `sid.h` `EOS_DATA_SEL_*`).
    pub data_sel: u8,
    /// Data dword (or GDS index and size for `data_sel` 1).
    pub data: u32,
}

impl EndOfShader {
    /// `EVENT_TYPE`.
    pub fn event_type(&self) -> u8 {
        (self.event & 0x3F) as u8
    }
    /// `EVENT_INDEX`.
    pub fn event_index(&self) -> u8 {
        ((self.event >> 8) & 0xF) as u8
    }
}

/// `DMA_DATA` (GFX7 layout).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaData {
    /// Control dword (`S_501_*`).
    pub control: u32,
    /// Source address low dword, or the fill value for `src_sel` 2.
    pub src_lo: u32,
    /// Source address high dword.
    pub src_hi: u32,
    /// Destination address low dword.
    pub dst_lo: u32,
    /// Destination address high dword.
    pub dst_hi: u32,
    /// Command dword (`S_415_*`).
    pub command: u32,
}

impl DmaData {
    /// `ENGINE`, bit 0: run in the PFP instead of the ME.
    pub fn pfp(&self) -> bool {
        self.control & 1 != 0
    }
    /// `SRC_CACHE_POLICY`, bits \[14:13\].
    pub fn src_cache_policy(&self) -> u8 {
        ((self.control >> 13) & 3) as u8
    }
    /// `DST_SEL`, bits \[21:20\]: 0 address, 1 GDS, 3 address through L2.
    pub fn dst_sel(&self) -> u8 {
        ((self.control >> 20) & 3) as u8
    }
    /// `DST_CACHE_POLICY`, bits \[26:25\].
    pub fn dst_cache_policy(&self) -> u8 {
        ((self.control >> 25) & 3) as u8
    }
    /// `SRC_SEL`, bits \[30:29\]: 0 address, 1 GDS, 2 immediate data, 3 address through L2.
    pub fn src_sel(&self) -> u8 {
        ((self.control >> 29) & 3) as u8
    }
    /// `CP_SYNC`, bit 31.
    pub fn cp_sync(&self) -> bool {
        self.control & (1 << 31) != 0
    }
    /// The fill value when `src_sel` is 2.
    pub fn fill(&self) -> Option<u32> {
        (self.src_sel() == 2).then_some(self.src_lo)
    }
    /// Source address (meaningless when `src_sel` is 2).
    pub fn src(&self) -> u64 {
        join(self.src_lo, self.src_hi)
    }
    /// Destination address.
    pub fn dst(&self) -> u64 {
        join(self.dst_lo, self.dst_hi)
    }
    /// `BYTE_COUNT`, command bits \[20:0\].
    pub fn byte_count(&self) -> u32 {
        self.command & 0x1F_FFFF
    }
    /// `DIS_WC`, command bit 21 (Mesa: `DISABLE_WR_CONFIRM`).
    pub fn dis_wc(&self) -> bool {
        self.command & (1 << 21) != 0
    }
    /// `SRC_SWAP`, command bits \[23:22\].
    pub fn src_swap(&self) -> u8 {
        ((self.command >> 22) & 3) as u8
    }
    /// `DST_SWAP`, command bits \[25:24\].
    pub fn dst_swap(&self) -> u8 {
        ((self.command >> 24) & 3) as u8
    }
    /// `SAS`, bit 26: register source when `SRC_SEL` is 0; L2 selection overrides it.
    pub fn sas(&self) -> bool {
        self.command & (1 << 26) != 0
    }
    /// `DAS`, bit 27: register destination when `DST_SEL` is 0.
    pub fn das(&self) -> bool {
        self.command & (1 << 27) != 0
    }
    /// `SAIC`, bit 28: do not increment the source address.
    pub fn saic(&self) -> bool {
        self.command & (1 << 28) != 0
    }
    /// `DAIC`, bit 29: do not increment the destination address.
    pub fn daic(&self) -> bool {
        self.command & (1 << 29) != 0
    }
    /// `RAW_WAIT`, bit 30.
    pub fn raw_wait(&self) -> bool {
        self.command & (1 << 30) != 0
    }
}

/// `ACQUIRE_MEM` (GFX7 layout, six body dwords).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcquireMem {
    /// `CP_COHER_CNTL`.
    pub coher_cntl: u32,
    /// `CP_COHER_SIZE` | `CP_COHER_SIZE_HI` \[7:0\] << 32, in 256-byte units.
    pub size_256b: u64,
    /// `CP_COHER_BASE` | `CP_COHER_BASE_HI` \[7:0\] << 32, in 256-byte units.
    pub base_256b: u64,
    /// Poll interval.
    pub poll_interval: u32,
}

impl AcquireMem {
    /// Whether the range is the whole address space (size 0xFF_FFFF_FFFF, Mesa's form).
    pub fn is_full_range(&self) -> bool {
        self.size_256b == 0xFF_FFFF_FFFF
    }
}

/// Minimum body length of each typed layout. `None` for opcodes without a typed layout.
fn min_body(opcode: u8) -> Option<usize> {
    Some(match opcode {
        op::NOP | op::CLEAR_STATE | op::PFP_SYNC_ME => 0,
        op::SET_CONFIG_REG | op::SET_SH_REG | op::SET_CONTEXT_REG | op::SET_UCONFIG_REG => 1,
        op::INDEX_TYPE
        | op::INDEX_BUFFER_SIZE
        | op::NUM_INSTANCES
        | op::INCREMENT_CE_COUNTER
        | op::INCREMENT_DE_COUNTER
        | op::WAIT_ON_CE_COUNTER
        | op::WAIT_ON_DE_COUNTER_DIFF => 1,
        op::WRITE_CONST_RAM => 2,
        op::DRAW_PREAMBLE => 3,
        op::LOAD_CONST_RAM | op::DUMP_CONST_RAM => 4,
        op::CONTEXT_CONTROL
        | op::SET_PREDICATION
        | op::INDEX_BASE
        | op::DRAW_INDEX_AUTO
        | op::DISPATCH_INDIRECT => 2,
        op::EVENT_WRITE => 1,
        op::SET_BASE | op::INDIRECT_BUFFER | op::INDIRECT_BUFFER_CONST => 3,
        op::WRITE_DATA => 3,
        op::DRAW_INDEX_OFFSET_2 | op::DRAW_INDIRECT | op::DRAW_INDEX_INDIRECT => 4,
        op::DISPATCH_DIRECT | op::EVENT_WRITE_EOS | op::SURFACE_SYNC => 4,
        op::DRAW_INDEX_2 => 5,
        op::EVENT_WRITE_EOP => 5,
        op::WAIT_REG_MEM | op::RELEASE_MEM | op::DMA_DATA | op::ACQUIRE_MEM => 6,
        _ => return None,
    })
}

/// Decode one Type-3 packet from its header and body.
pub fn decode_type3<'a>(header: Header, body: Words<'a>) -> Op<'a> {
    let opcode = header.opcode();
    let Some(need) = min_body(opcode) else {
        return match op::name(opcode) {
            Some(_) => Op::Other { opcode, body },
            None => Op::Unknown { opcode, body },
        };
    };
    if body.len() < need {
        return Op::Short { opcode, need, body };
    }
    let w = |i| body.at(i);
    match opcode {
        op::NOP => Op::Nop { body },
        op::SET_CONFIG_REG | op::SET_SH_REG | op::SET_CONTEXT_REG | op::SET_UCONFIG_REG => {
            let head = w(0);
            Op::SetReg(SetReg {
                window: Window::of_set_opcode(opcode)
                    .expect("of_set_opcode covers the four SET_*_REG opcodes"),
                offset: head as u16,
                index: (head >> 28) as u8,
                reserved: ((head >> 16) & 0xFFF) as u16,
                values: body.skip(1),
            })
        }
        op::CONTEXT_CONTROL => Op::ContextControl {
            load: w(0),
            shadow: w(1),
        },
        op::SET_PREDICATION => Op::SetPredication {
            addr_lo: w(0),
            control: w(1),
        },
        op::CLEAR_STATE => Op::ClearState,
        op::DRAW_PREAMBLE => Op::DrawPreamble {
            values: [w(0), w(1), w(2)],
        },
        op::LOAD_CONST_RAM => Op::LoadConstRam {
            addr: join(w(0), w(1)),
            dwords: w(2),
            offset: w(3),
        },
        op::WRITE_CONST_RAM => Op::WriteConstRam {
            offset: w(0),
            data: body.skip(1),
        },
        op::DUMP_CONST_RAM => Op::DumpConstRam {
            control: w(0),
            dwords: w(1),
            addr: join(w(2), w(3)),
        },
        op::INCREMENT_CE_COUNTER => Op::IncrementCeCounter { control: w(0) },
        op::INCREMENT_DE_COUNTER => Op::IncrementDeCounter,
        op::WAIT_ON_CE_COUNTER => Op::WaitOnCeCounter { control: w(0) },
        op::WAIT_ON_DE_COUNTER_DIFF => Op::WaitOnDeCounterDiff { diff: w(0) },
        op::INDEX_TYPE => Op::IndexType { value: w(0) },
        op::INDEX_BASE => Op::IndexBase {
            addr: join(w(0), w(1)),
        },
        op::INDEX_BUFFER_SIZE => Op::IndexBufferSize { count: w(0) },
        op::NUM_INSTANCES => Op::NumInstances { count: w(0) },
        op::SET_BASE => Op::SetBase {
            index: w(0),
            addr: join(w(1), w(2)),
        },
        op::DRAW_INDEX_2 => Op::DrawIndex2 {
            max_size: w(0),
            index_addr: join(w(1), w(2)),
            count: w(3),
            initiator: w(4),
        },
        op::DRAW_INDEX_OFFSET_2 => Op::DrawIndexOffset2 {
            max_size: w(0),
            offset: w(1),
            count: w(2),
            initiator: w(3),
        },
        op::DRAW_INDEX_AUTO => Op::DrawIndexAuto {
            count: w(0),
            initiator: w(1),
        },
        op::DRAW_INDIRECT | op::DRAW_INDEX_INDIRECT => Op::DrawIndirect {
            indexed: opcode == op::DRAW_INDEX_INDIRECT,
            data_offset: w(0),
            base_vertex_reg: w(1),
            start_instance_reg: w(2),
            initiator: w(3),
        },
        op::DISPATCH_DIRECT => Op::DispatchDirect {
            x: w(0),
            y: w(1),
            z: w(2),
            initiator: w(3),
        },
        op::DISPATCH_INDIRECT => {
            if body.len() >= 3 {
                Op::DispatchIndirect {
                    args: DispatchArgs::Addr(join(w(0), w(1))),
                    initiator: w(2),
                }
            } else {
                Op::DispatchIndirect {
                    args: DispatchArgs::Offset(w(0)),
                    initiator: w(1),
                }
            }
        }
        op::WRITE_DATA => Op::WriteData(WriteData {
            control: w(0),
            dst_lo: w(1),
            dst_hi: w(2),
            data: body.skip(3),
        }),
        op::WAIT_REG_MEM => Op::WaitRegMem(WaitRegMem {
            control: w(0),
            addr_lo: w(1),
            addr_hi: w(2),
            reference: w(3),
            mask: w(4),
            poll_interval: w(5),
        }),
        op::INDIRECT_BUFFER | op::INDIRECT_BUFFER_CONST => Op::Jump(Jump {
            engine: if opcode == op::INDIRECT_BUFFER {
                Engine::Draw
            } else {
                Engine::Constant
            },
            base_lo: w(0),
            base_hi: w(1),
            control: w(2),
        }),
        op::EVENT_WRITE => Op::EventWrite {
            reserved: w(0) & !0x0f3f,
            event_type: (w(0) & 0x3F) as u8,
            event_index: ((w(0) >> 8) & 0xF) as u8,
            addr: (body.len() >= 3).then(|| join(w(1), w(2))),
        },
        op::EVENT_WRITE_EOP => Op::EndOfPipe(EndOfPipe {
            release_mem: false,
            event: w(0),
            sel: w(2) & 0xFFFF_0000,
            addr: join(w(1), w(2) & 0xFFFF),
            data: join(w(3), w(4)),
        }),
        op::RELEASE_MEM => Op::EndOfPipe(EndOfPipe {
            release_mem: true,
            event: w(0),
            sel: w(1),
            addr: join(w(2), w(3)),
            data: join(w(4), w(5)),
        }),
        op::EVENT_WRITE_EOS => Op::EndOfShader(EndOfShader {
            event: w(0),
            addr: join(w(1), w(2) & 0xFFFF),
            reserved: w(2) & 0x1fff_0000,
            data_sel: (w(2) >> 29) as u8,
            data: w(3),
        }),
        op::DMA_DATA => Op::DmaData(DmaData {
            control: w(0),
            src_lo: w(1),
            src_hi: w(2),
            dst_lo: w(3),
            dst_hi: w(4),
            command: w(5),
        }),
        op::ACQUIRE_MEM => Op::AcquireMem(AcquireMem {
            coher_cntl: w(0),
            size_256b: join(w(1), w(2) & 0xFF),
            base_256b: join(w(3), w(4) & 0xFF),
            poll_interval: w(5),
        }),
        op::SURFACE_SYNC => Op::SurfaceSync {
            coher_cntl: w(0),
            size_256b: w(1),
            base_256b: w(2),
            poll_interval: w(3),
        },
        op::PFP_SYNC_ME => Op::PfpSyncMe,
        _ => Op::Other { opcode, body },
    }
}

impl Op<'_> {
    /// Whether the opcode is outside the GFX7 table.
    pub fn is_unknown(&self) -> bool {
        matches!(self, Op::Unknown { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::pkt3;
    use crate::words::to_bytes;

    fn dec(opcode: u8, body: &[u32]) -> Op<'static> {
        let bytes: &'static [u8] = Box::leak(to_bytes(body).into_boxed_slice());
        let h = Header(pkt3(opcode, body.len().saturating_sub(1) as u16, false));
        decode_type3(h, Words::new(bytes).unwrap())
    }

    #[test]
    fn set_reg_splits_offset_and_index() {
        let Op::SetReg(s) = dec(op::SET_CONTEXT_REG, &[0x2000_0201, 7, 8]) else {
            panic!()
        };
        assert_eq!(s.window, Window::Context);
        assert_eq!(s.offset, 0x201);
        assert_eq!(s.index, 2);
        assert_eq!(s.first_dword(), 0xA201);
        assert_eq!(s.values.to_vec(), vec![7, 8]);
        assert!(s.fits());
        let Op::SetReg(s) = dec(op::SET_SH_REG, &[0x3FF, 1, 2]) else {
            panic!()
        };
        assert!(!s.fits());
    }

    #[test]
    fn short_and_unknown() {
        assert_eq!(
            dec(op::DRAW_INDEX_2, &[1, 2]),
            Op::Short {
                opcode: op::DRAW_INDEX_2,
                need: 5,
                body: dec_body(&[1, 2])
            }
        );
        assert!(dec(0x2E, &[0]).is_unknown());
        assert!(matches!(
            dec(0x40, &[0, 0, 0, 0, 0]),
            Op::Other { opcode: 0x40, .. }
        ));
    }

    fn dec_body(body: &[u32]) -> Words<'static> {
        let bytes: &'static [u8] = Box::leak(to_bytes(body).into_boxed_slice());
        Words::new(bytes).unwrap()
    }

    #[test]
    fn jump_fields() {
        let Op::Jump(j) = dec(
            op::INDIRECT_BUFFER,
            &[0x1234_5678 | 2, 0xABCD_00FF, 0x0090_0040],
        ) else {
            panic!()
        };
        assert_eq!(j.engine, Engine::Draw);
        assert_eq!(j.target(), 0x00FF_1234_5678);
        assert_eq!(j.swap(), 2);
        assert_eq!(j.size_dw(), 0x40);
        assert!(j.chain());
        assert!(j.valid());
        assert!(!j.pre_ena());
    }

    #[test]
    fn eop_splits_address_and_selectors() {
        let Op::EndOfPipe(e) = dec(
            op::EVENT_WRITE_EOP,
            &[0x0002_0514, 0x1000, (2 << 29) | (2 << 24) | 0x00AB, 5, 6],
        ) else {
            panic!()
        };
        assert_eq!(e.event_type(), 0x14);
        assert_eq!(e.event_index(), 5);
        assert_eq!(e.cache_actions(), 1 << 17);
        assert_eq!(e.addr, 0xAB_0000_1000);
        assert_eq!(e.data_sel(), 2);
        assert_eq!(e.int_sel(), 2);
        assert_eq!(e.dst_sel(), 0);
        assert_eq!(e.data, 6 << 32 | 5);
    }

    #[test]
    fn dispatch_indirect_forms() {
        assert_eq!(
            dec(op::DISPATCH_INDIRECT, &[0x40, 1]),
            Op::DispatchIndirect {
                args: DispatchArgs::Offset(0x40),
                initiator: 1
            }
        );
        assert_eq!(
            dec(op::DISPATCH_INDIRECT, &[0x40, 2, 1]),
            Op::DispatchIndirect {
                args: DispatchArgs::Addr(0x2_0000_0040),
                initiator: 1
            }
        );
    }

    #[test]
    fn measured_cik_setup_packets() {
        assert_eq!(
            dec(op::LOAD_CONST_RAM, &[0xe0000c00, 15, 256, 0]),
            Op::LoadConstRam {
                addr: 0xfe0000c00,
                dwords: 256,
                offset: 0
            }
        );
        assert_eq!(
            dec(op::DRAW_PREAMBLE, &[1, 255, 0]),
            Op::DrawPreamble {
                values: [1, 255, 0]
            }
        );
        let Op::WriteConstRam { offset, data } = dec(op::WRITE_CONST_RAM, &[4, 7, 8]) else {
            panic!()
        };
        assert_eq!(offset, 4);
        assert_eq!(data.to_vec(), [7, 8]);
        assert_eq!(
            dec(op::DUMP_CONST_RAM, &[0x02000020, 8, 0x1000, 15]),
            Op::DumpConstRam {
                control: 0x02000020,
                dwords: 8,
                addr: 0xf00001000
            }
        );
        assert_eq!(
            dec(op::INCREMENT_CE_COUNTER, &[1]),
            Op::IncrementCeCounter { control: 1 }
        );
        assert_eq!(dec(op::INCREMENT_DE_COUNTER, &[0]), Op::IncrementDeCounter);
        assert_eq!(
            dec(op::WAIT_ON_CE_COUNTER, &[1]),
            Op::WaitOnCeCounter { control: 1 }
        );
        assert_eq!(
            dec(op::WAIT_ON_DE_COUNTER_DIFF, &[16]),
            Op::WaitOnDeCounterDiff { diff: 16 }
        );
    }

    #[test]
    fn synthetic_dma_memory_fields() {
        let Op::DmaData(d) = dec(
            op::DMA_DATA,
            &[0x60000000, 0x03400000, 8, 0x3022c, 0, 0x0403333c],
        ) else {
            panic!()
        };
        assert_eq!((d.src_sel(), d.dst_sel()), (3, 0));
        assert_eq!(
            (d.src(), d.dst(), d.byte_count()),
            (0x803400000, 0x3022c, 209724)
        );
        assert!(d.sas());
        assert!(!d.das());
        assert!(!d.saic());
        assert!(!d.daic());
        assert!(!d.pfp());
        assert!(!d.cp_sync());
        assert!(!d.dis_wc());
        assert!(!d.raw_wait());
        assert_eq!(
            (
                d.src_swap(),
                d.dst_swap(),
                d.src_cache_policy(),
                d.dst_cache_policy()
            ),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn measured_celeste_dma_read_tags_fields() {
        for (src_lo, command, count) in [
            (0x03400000, 0x2820005c, 92),
            (0x03400100, 0x28200064, 100),
            (0x0366f700, 0x282000ac, 172),
            (0x0366f800, 0x282000c4, 196),
            (0x04c47f00, 0x28200064, 100),
            (0x31ae5900, 0x282000b4, 180),
        ] {
            let Op::DmaData(d) = dec(op::DMA_DATA, &[0x60000000, src_lo, 8, 0x3022c, 0, command])
            else {
                panic!()
            };
            assert_eq!((d.src_sel(), d.dst_sel()), (3, 0));
            assert_eq!(d.src(), (8 << 32) | u64::from(src_lo));
            assert_eq!(d.dst(), 0x3022c);
            assert_eq!(d.byte_count(), count);
            assert!(d.das() && d.daic() && d.dis_wc());
            assert!(!d.sas() && !d.saic() && !d.raw_wait() && !d.cp_sync() && !d.pfp());
            assert_eq!((d.src_swap(), d.dst_swap()), (0, 0));
        }
    }

    #[test]
    fn public_clear_predicate_and_pipeline_statistics_layouts() {
        assert_eq!(
            dec(op::SET_PREDICATION, &[0, 0]),
            Op::SetPredication {
                addr_lo: 0,
                control: 0
            }
        );
        for event_type in [0x19, 0x1a] {
            // Mesa V_028A90_PIPELINESTAT_{START,STOP}.
            assert_eq!(
                dec(op::EVENT_WRITE, &[u32::from(event_type)]),
                Op::EventWrite {
                    reserved: 0,
                    event_type,
                    event_index: 0,
                    addr: None
                }
            );
        }
        assert!(matches!(
            dec(op::EVENT_WRITE, &[0x8000001a]),
            Op::EventWrite {
                reserved: 0x80000000,
                ..
            }
        ));
        assert!(matches!(dec(op::SET_PREDICATION, &[0]), Op::Short { .. }));
    }

    #[test]
    fn eos_and_flush_fields_preserve_controls_for_runtime_validation() {
        // Mesa sid.h EOS_DATA_SEL and Linux sid.h EVENT_TYPE/EVENT_INDEX.
        for event in [0x62f, 0x630] {
            for data_sel in 0..8 {
                let Op::EndOfShader(e) = dec(
                    op::EVENT_WRITE_EOS,
                    &[event, 0xabcd1234, (data_sel << 29) | 0x100ff, 1],
                ) else {
                    panic!()
                };
                assert_eq!(e.event, event);
                assert_eq!(e.event_type(), (event & 0x3f) as u8);
                assert_eq!(e.event_index(), 6);
                assert_eq!(e.addr, 0xff_abcd1234);
                assert_eq!(e.reserved, 1 << 16);
                assert_eq!(u32::from(e.data_sel), data_sel);
                assert_eq!(e.data, 1);
            }
        }
        for (word, event_type, event_index, reserved) in [
            (0x407, 0x07, 4, 0),
            (0x40f, 0x0f, 4, 0),
            (0x410, 0x10, 4, 0),
            (0x00100716, 0x16, 7, 1 << 20),
        ] {
            assert_eq!(
                dec(op::EVENT_WRITE, &[word]),
                Op::EventWrite {
                    reserved,
                    event_type,
                    event_index,
                    addr: None,
                }
            );
        }
        assert!(matches!(
            dec(op::EVENT_WRITE_EOS, &[0x62f; 3]),
            Op::Short { .. }
        ));
    }

    #[test]
    fn short_ce_and_preamble_packets_are_typed_errors() {
        for (code, words) in [
            (op::LOAD_CONST_RAM, vec![0; 3]),
            (op::DUMP_CONST_RAM, vec![0; 3]),
            (op::WRITE_CONST_RAM, vec![0]),
            (op::DRAW_PREAMBLE, vec![0; 2]),
            (op::INCREMENT_CE_COUNTER, vec![]),
            (op::INCREMENT_DE_COUNTER, vec![]),
            (op::WAIT_ON_CE_COUNTER, vec![]),
            (op::WAIT_ON_DE_COUNTER_DIFF, vec![]),
        ] {
            assert!(matches!(dec(code, &words), Op::Short { .. }), "{code:x}");
        }
    }

    #[test]
    fn compare_functions() {
        assert_eq!(Compare::Equal.holds(0x13, 0xF, 3), Some(true));
        assert_eq!(Compare::GreaterEqual.holds(2, !0, 3), Some(false));
        assert_eq!(Compare::Reserved.holds(0, 0, 0), None);
    }
}
