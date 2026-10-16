//! `opgpu-replay make-triangle`: a synthetic but complete GPU dump — memory pages holding a GCN
//! vertex shader, a GCN pixel shader, a vertex buffer and its V#, plus a DCB that binds them and
//! draws one triangle, then flips. The shader binaries are unemups4's self-authored corpus blobs
//! (crates/gcn/tests/corpus/{passthrough_vs,flat_color_ps}.sb), read at run time from the linked
//! checkout, never copied into this repository. The PM4 and the layout are OpenProspero's own.

use crate::protocol::{attr, DumpWriter, Ib, Message};
use std::io;
use std::path::Path;

pub const BASE: u64 = 0xf0_0000_0000; // below 2^40 (PGM_LO/HI address width), above what macOS arm64 normally places
const SIZE: u64 = 0x5_0000; // code, data, DCB and a 256x256 BGRA8 display buffer at +0x10000
pub const FB_OFF: u64 = 0x1_0000;
pub const FB_W: u32 = 256;
pub const FB_H: u32 = 256;

// PM4 type-3 header and the registers this frame programs (GFX7 SH window base 0x2C00).
const IT_SET_SH_REG: u32 = 0x76;
const IT_SET_CONTEXT_REG: u32 = 0x69;
const CTX_BASE: u32 = 0xA000;
const CB_TARGET_MASK: u32 = 0xA08E;
const PA_SC_SCREEN_SCISSOR_TL: u32 = 0xA00C;
const PA_CL_VPORT_XSCALE: u32 = 0xA10F; // XSCALE, XOFFSET, YSCALE, YOFFSET, ZSCALE, ZOFFSET
const CB_COLOR0_BASE: u32 = 0xA318; // BASE, PITCH, SLICE, VIEW, INFO, ATTRIB
const IT_DRAW_INDEX_AUTO: u32 = 0x2D;
const SH_BASE: u32 = 0x2C00;
const SPI_SHADER_PGM_LO_PS: u32 = 0x2C08;
const SPI_SHADER_PGM_LO_VS: u32 = 0x2C48;
const SPI_SHADER_USER_DATA_VS_0: u32 = 0x2C4C;

fn type3(op: u32, body: &[u32]) -> Vec<u32> {
    let mut v = vec![(3 << 30) | (((body.len() as u32) - 1) << 16) | (op << 8)];
    v.extend_from_slice(body);
    v
}
fn set_ctx(reg: u32, vals: &[u32]) -> Vec<u32> {
    let mut b = vec![reg - CTX_BASE];
    b.extend_from_slice(vals);
    type3(IT_SET_CONTEXT_REG, &b)
}
fn set_sh(reg: u32, vals: &[u32]) -> Vec<u32> {
    let mut b = vec![reg - SH_BASE];
    b.extend_from_slice(vals);
    type3(IT_SET_SH_REG, &b)
}

/// A vec4 float vertex-buffer V# (dfmt 14 _32_32_32_32, nfmt 7 float, identity swizzle).
fn vsharp(base: u64, stride: u32, records: u32) -> [u32; 4] {
    [
        base as u32,
        ((base >> 32) as u32 & 0xffff) | ((stride & 0x3fff) << 16),
        records,
        4 | (5 << 3) | (6 << 6) | (7 << 9) | (7 << 12) | (14 << 15),
    ]
}

pub fn make_triangle(corpus: &Path, out: impl io::Write) -> io::Result<()> {
    let vs = std::fs::read(corpus.join("passthrough_vs.sb"))?;
    let ps = std::fs::read(corpus.join("flat_color_ps.sb"))?;
    let mut mem = vec![0u8; SIZE as usize];
    let mut put = |off: usize, b: &[u8], mem: &mut Vec<u8>| mem[off..off + b.len()].copy_from_slice(b);
    let (vs_off, ps_off, vtx_off, desc_off, dcb_off) = (0x1000usize, 0x2000usize, 0x3000usize, 0x3100usize, 0x4000usize);
    put(vs_off, &vs, &mut mem);
    put(ps_off, &ps, &mut mem);
    // Three clip-space vertices (x, y, z, w).
    let verts: [f32; 12] = [0.0, -0.8, 0.0, 1.0, 0.8, 0.8, 0.0, 1.0, -0.8, 0.8, 0.0, 1.0];
    let vb: Vec<u8> = verts.iter().flat_map(|f| f.to_le_bytes()).collect();
    put(vtx_off, &vb, &mut mem);
    let d: Vec<u8> = vsharp(BASE + vtx_off as u64, 16, 3).iter().flat_map(|w| w.to_le_bytes()).collect();
    put(desc_off, &d, &mut mem);

    let addr = |off: usize| BASE + off as u64;
    let mut dcb = Vec::new();
    let vs_a = addr(vs_off) >> 8;
    let ps_a = addr(ps_off) >> 8;
    dcb.extend(set_sh(SPI_SHADER_PGM_LO_VS, &[vs_a as u32, (vs_a >> 32) as u32]));
    dcb.extend(set_sh(SPI_SHADER_PGM_LO_PS, &[ps_a as u32, (ps_a >> 32) as u32]));
    let dp = addr(desc_off);
    dcb.extend(set_sh(SPI_SHADER_USER_DATA_VS_0 + 2, &[dp as u32, (dp >> 32) as u32]));
    // Colour target 0 = the display buffer: BGRA8 unorm (FORMAT 0x0A, COMP_SWAP ALT), linear.
    let fb = addr(FB_OFF as usize);
    dcb.extend(set_ctx(CB_COLOR0_BASE, &[
        (fb >> 8) as u32,
        FB_W / 8 - 1,                       // PITCH.TILE_MAX
        FB_W * FB_H / 64 - 1,               // SLICE.TILE_MAX
        0,                                  // VIEW
        (0x0A << 2) | (1 << 11),            // INFO
        0,                                  // ATTRIB: linear
    ]));
    dcb.extend(set_ctx(CB_TARGET_MASK, &[0xF]));
    dcb.extend(set_ctx(PA_SC_SCREEN_SCISSOR_TL, &[0, FB_W | (FB_H << 16)]));
    let half = |v: u32| (v as f32 / 2.0).to_bits();
    dcb.extend(set_ctx(PA_CL_VPORT_XSCALE, &[half(FB_W), half(FB_W), half(FB_H), half(FB_H), 1.0f32.to_bits(), 0]));
    dcb.extend(type3(IT_DRAW_INDEX_AUTO, &[3, 0])); // index count, VGT_DRAW_INITIATOR
    let dcb_bytes: Vec<u8> = dcb.iter().flat_map(|w| w.to_le_bytes()).collect();
    put(dcb_off, &dcb_bytes, &mut mem);

    let mut w = DumpWriter::new(out)?;
    w.message(&Message::Hello { min: 0, max: 0, features: 0 })?;
    w.message(&Message::ContextCreate { ctx: 1, pid: 0, platform: 0 })?;
    w.message(&Message::Map { ctx: 1, va: BASE, size: SIZE, attr: attr::CPU_R | attr::CPU_W | attr::GPU_R | attr::GPU_W, backing: 1, backing_offset: 0 })?;
    w.pages(1, 0, &mem)?;
    w.message(&Message::VideoOutRegister { ctx: 1, videoout: 0, index: 0, va: BASE + FB_OFF, width: FB_W, height: FB_H, pitch: FB_W, format: 0x8000_0000, tiling: 0 })?;
    w.message(&Message::Submit { ctx: 1, queue: 0, submit_id: 1, flags: 1, ibs: vec![Ib { va: addr(dcb_off), dwords: dcb.len() as u32, kind: 0 }] })?;
    w.message(&Message::Flip { ctx: 1, videoout: 0, buffer_index: 0, flip_arg: 1, submit_id: 1 })?;
    w.message(&Message::ContextDestroy { ctx: 1 })?;
    Ok(())
}
