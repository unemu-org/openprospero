// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Shared pieces of the interpreter tests: a sparse test memory, a texture unit that
//! returns zeros, and the single-instruction probe that decides whether an opcode is
//! implemented.

#![allow(dead_code)]

use std::collections::BTreeMap;

use opgpu_gcn::cfg::{Kind, Program};
use opgpu_gcn::interp::{self, Env, ImageRequest, Images, InterpError, MemFault, Memory, Wave};
use opgpu_gcn::Instruction;

/// Memory made of regions; an access outside every region faults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Regions {
    /// `va -> bytes`.
    pub regions: BTreeMap<u64, Vec<u8>>,
}

impl Regions {
    fn find(&mut self, va: u64, len: usize) -> Option<(&mut Vec<u8>, usize)> {
        let (&base, buf) = self.regions.range_mut(..=va).next_back()?;
        let off = (va - base) as usize;
        (off + len <= buf.len()).then_some((buf, off))
    }
}

impl Memory for Regions {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        let n = out.len();
        let (buf, off) = self.find(va, n).ok_or(MemFault)?;
        out.copy_from_slice(&buf[off..off + n]);
        Ok(())
    }
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), MemFault> {
        let (buf, off) = self.find(va, data.len()).ok_or(MemFault)?;
        buf[off..off + data.len()].copy_from_slice(data);
        Ok(())
    }
}

/// Memory where every address reads zero and accepts writes.
pub struct Zeros;

impl Memory for Zeros {
    fn read(&mut self, _va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        out.fill(0);
        Ok(())
    }
    fn write(&mut self, _va: u64, _data: &[u8]) -> Result<(), MemFault> {
        Ok(())
    }
}

/// A texture unit returning zeros.
pub struct ZeroImages;

impl Images for ZeroImages {
    fn image(&mut self, _req: &ImageRequest) -> Result<[u32; 4], &'static str> {
        Ok([0; 4])
    }
}

/// Run `code` as one shader in a permissive environment (zero memory, zero texels, 64 KiB
/// of LDS, M0 = all ones, EXEC = all ones).
pub fn probe(code: &[u32]) -> Result<(), InterpError> {
    let p = Program::build(code, Kind::Shader).expect("probe program builds");
    let mut w = Wave {
        exec: u64::MAX,
        m0: u32::MAX,
        lds: vec![0; 65536],
        ..Wave::default()
    };
    let subs = BTreeMap::new();
    let mut mem = Zeros;
    let mut img = ZeroImages;
    let mut env = Env {
        code_va: 0x1000_0000,
        subroutines: &subs,
        memory: &mut mem,
        images: Some(&mut img),
        max_instructions: 10_000,
        memtime: 0,
    };
    interp::run(&mut w, &p, &mut env).map(|_| ())
}

/// The encoding of one instruction followed by `s_endpgm`, if it is not itself control
/// flow (the CFG handles that).
pub fn alone(i: &Instruction, words: &[u32]) -> Option<Vec<u32>> {
    if matches!(i.format, opgpu_gcn::Format::Sopp)
        && (i.name().starts_with("s_cbranch")
            || matches!(i.name(), "s_branch" | "s_endpgm" | "s_trap"))
    {
        return None;
    }
    if matches!(
        i.name(),
        "s_setpc_b64"
            | "s_swappc_b64"
            | "s_rfe_b64"
            | "s_cbranch_join"
            | "s_cbranch_g_fork"
            | "s_cbranch_i_fork"
    ) {
        return None;
    }
    let mut v = words[..usize::from(i.dwords)].to_vec();
    v.push(0xbf81_0000);
    Some(v)
}

/// Whether a probe result says the opcode is not implemented.
pub fn unimplemented(r: &Result<(), InterpError>) -> bool {
    matches!(r, Err(InterpError::Unimplemented { .. }))
}
