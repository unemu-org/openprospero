// SPDX-License-Identifier: BSD-2-Clause
//! Authored synthetic geometry and ISA encodings, assembled with LLVM gfx701.
//! No private shader/IB/image data. A half-screen triangle makes raster output nonuniform.
use opgpu_drawstate::{
    regs::reg,
    state::{self, DrawKind, DrawPacket, Missing, PacketState},
};
use opgpu_pm4::{header::pkt3, opcode, words::to_bytes, ShadowRegs, Window};
use opgpu_runtime::{
    dump::{self, Dump, Record},
    Ib, Map, Submit, GPU_READ, GPU_WRITE,
};
pub const CTX: u32 = 2;
pub const TARGET: u64 = 0x1_0002_0000;
#[allow(dead_code)]
pub fn fixture() -> Dump {
    fixture_with(16384, &[])
}
/// The same fixture with another TARGET mapping size (filled with 17), for
/// colour formats of other texel sizes, and authored register overrides.
#[allow(dead_code)]
pub fn fixture_with_target_bytes(target_bytes: usize) -> Dump {
    fixture_with(target_bytes, &[])
}
pub fn fixture_with(target_bytes: usize, overrides: &[(u32, u32)]) -> Dump {
    let vs_va = 0x1_0000_4000u64;
    let ps_va = vs_va + 256;
    let vertices = vs_va + 512;
    let ib_va = 0x1_0000_8000;
    // buffer_load_format_xyzw v[4:7],v0,s[0:3],0 idxen; wait; exp pos0; end.
    let vs = [
        0xe00c2000, 0x80000400, 0xbf8c0f70, 0xf80008cf, 0x07060504, 0xbf810000,
    ];
    // mov v0,.5; mov v1,1; mov v2,0; mov v3,1; exp mrt0; end.
    let ps = [
        0x7e0002f0, 0x7e0202f2, 0x7e040280, 0x7e0602f2, 0xf800180f, 0x03020100, 0xbf810000,
    ];
    let mut shader_page = vec![0; 16384];
    shader_page[..vs.len() * 4].copy_from_slice(&to_bytes(&vs));
    shader_page[256..256 + ps.len() * 4].copy_from_slice(&to_bytes(&ps));
    let positions: [f32; 12] = [-1., -1., 0., 1., 1., -1., 0., 1., -1., 1., 0., 1.];
    for (i, v) in positions.into_iter().enumerate() {
        shader_page[512 + i * 4..516 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    let mut regs = ShadowRegs::new();
    let mut put = |r, v| {
        regs.write(r, [v]).unwrap();
    };
    for (r, v) in [
        (0xa083, 0xffff),
        (reg::VGT_SHADER_STAGES_EN, 0),
        (reg::VGT_PRIMITIVE_TYPE, 4),
        (reg::SPI_SHADER_PGM_LO_VS, (vs_va >> 8) as u32),
        (reg::SPI_SHADER_PGM_HI_VS, 0),
        (reg::SPI_SHADER_PGM_RSRC1_VS, 0x002c0001),
        (reg::SPI_SHADER_PGM_RSRC2_VS, 8),
        (reg::SPI_SHADER_USER_DATA_VS_0, vertices as u32),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 1, 1 | (16 << 16)),
        (reg::SPI_SHADER_USER_DATA_VS_0 + 2, 3),
        (
            reg::SPI_SHADER_USER_DATA_VS_0 + 3,
            0x20000000 | (14 << 15) | (7 << 12) | 0xfac,
        ),
        (reg::SPI_SHADER_PGM_LO_PS, (ps_va >> 8) as u32),
        (reg::SPI_SHADER_PGM_HI_PS, 0),
        (reg::SPI_SHADER_PGM_RSRC1_PS, 0x002c0000),
        (reg::SPI_SHADER_PGM_RSRC2_PS, 0),
        (reg::SPI_SHADER_POS_FORMAT, 4),
        (reg::SPI_SHADER_COL_FORMAT, 9),
        (reg::CB_COLOR_CONTROL, 0xcc0010),
        (reg::CB_TARGET_MASK, 15),
        (reg::CB_SHADER_MASK, 15),
        (reg::CB_COLOR0_BASE, (TARGET >> 8) as u32),
        (reg::CB_COLOR0_PITCH, 7),
        (reg::CB_COLOR0_SLICE, 63),
        (reg::CB_COLOR0_INFO, 0x8828),
        (reg::CB_COLOR0_ATTRIB, 8),
        (reg::PA_CL_VPORT_XSCALE, 32f32.to_bits()),
        (reg::PA_CL_VPORT_XOFFSET, 32f32.to_bits()),
        (reg::PA_CL_VPORT_YSCALE, (-32f32).to_bits()),
        (reg::PA_CL_VPORT_YOFFSET, 32f32.to_bits()),
        (reg::PA_CL_VPORT_ZSCALE, 0.5f32.to_bits()),
        (reg::PA_CL_VPORT_ZOFFSET, 0.5f32.to_bits()),
        (reg::PA_CL_VTE_CNTL, 0x43f),
        (0xa2f9, 0x2d), // PIX_CENTER=1, ROUND_TO_EVEN, 1/256 quantization.
        (reg::PA_SC_VPORT_ZMAX_0, 1f32.to_bits()),
        (reg::PA_SC_SCREEN_SCISSOR_BR, 64 | (64 << 16)),
        (reg::PA_SC_WINDOW_SCISSOR_TL, 0x80000000),
        (reg::PA_SC_WINDOW_SCISSOR_BR, 64 | (64 << 16)),
        (reg::PA_SC_GENERIC_SCISSOR_TL, 0x80000000),
        (reg::PA_SC_GENERIC_SCISSOR_BR, 64 | (64 << 16)),
    ] {
        put(r, v);
    }
    for &(r, v) in overrides {
        put(r, v);
    }
    let packet = DrawPacket {
        kind: DrawKind::Auto,
        count: 3,
        initiator: 2,
        predicate: false,
    };
    // All remaining inputs are explicitly authored zeros in this synthetic fixture.
    for _ in 0..3 {
        let d = state::derive(
            &regs,
            &PacketState {
                num_instances: Some(1),
                ..Default::default()
            },
            packet,
        );
        for m in d.missing {
            if let Missing::Reg(r) = m {
                regs.write(r, [0]).unwrap();
            }
        }
    }
    let mut ib = vec![pkt3(opcode::NUM_INSTANCES, 0, false), 1];
    for window in Window::ALL {
        for (r, v) in regs.iter(window) {
            let (op, base) = match window {
                Window::Context => (opcode::SET_CONTEXT_REG, 0xa000),
                Window::Sh => (opcode::SET_SH_REG, 0x2c00),
                Window::Uconfig => (opcode::SET_UCONFIG_REG, 0xc000),
                Window::Config => (opcode::SET_CONFIG_REG, 0x2000),
            };
            ib.extend([pkt3(op, 1, false), r - base, v]);
        }
    }
    ib.extend([pkt3(opcode::DRAW_INDEX_AUTO, 1, false), 3, 2]);
    // EOP follows drawing and must not publish until all pixels are in guest memory.
    ib.extend([
        pkt3(opcode::EVENT_WRITE_EOP, 4, false),
        0x514,
        (ib_va + 8192) as u32,
        ((ib_va + 8192) >> 32) as u32 | (2 << 29) | (2 << 24),
        0x1234,
        0,
    ]);
    let submit = Submit {
        ctx: CTX,
        queue: 0,
        submit_id: 1,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: ib_va,
            dwords: ib.len() as u32,
            kind: 0,
        }],
    };
    let mut ib_page = vec![0; 16384];
    ib_page[..ib.len() * 4].copy_from_slice(&to_bytes(&ib));
    let mut records = vec![Record::Message(dump::create_message(CTX, 1, 1))];
    for (id, (va, bytes)) in [
        (vs_va, shader_page),
        (ib_va, ib_page),
        (TARGET, vec![17; target_bytes]),
    ]
    .into_iter()
    .enumerate()
    {
        records.push(Record::Message(dump::map_message(
            CTX,
            &Map {
                va,
                size: bytes.len() as u64,
                attr: GPU_READ | GPU_WRITE,
                backing: id as u32,
                backing_offset: 0,
            },
            2,
        )));
        records.push(Record::Page {
            id: id as u32,
            offset: 0,
            bytes,
        });
    }
    records.push(Record::Message(dump::submit_message(&submit, 3)));
    Dump { records }
}
