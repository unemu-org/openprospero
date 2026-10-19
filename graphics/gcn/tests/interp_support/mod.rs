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

/// Memory made of 16 KiB pages; an access outside every page faults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Regions {
    /// Page VA -> its bytes.
    pub regions: BTreeMap<u64, Vec<u8>>,
}

/// The page size of the page table the recompiler reads guest memory through (port 8d):
/// the test memory maps whole pages, so that an access faults here exactly when the
/// table has no entry for it.
pub const PAGE: u64 = 16 * 1024;

impl Regions {
    /// Map the pages covering `[va, va + size)` (zero-filled; pages already mapped keep
    /// their bytes).
    pub fn map(&mut self, va: u64, size: u64) {
        let mut p = va & !(PAGE - 1);
        while p < va.saturating_add(size.max(1)) {
            self.regions
                .entry(p)
                .or_insert_with(|| vec![0; PAGE as usize]);
            p += PAGE;
        }
    }

    fn byte(&mut self, va: u64) -> Option<&mut u8> {
        let page = self.regions.get_mut(&(va & !(PAGE - 1)))?;
        page.get_mut((va & (PAGE - 1)) as usize)
    }
}

impl Memory for Regions {
    fn read(&mut self, va: u64, out: &mut [u8]) -> Result<(), MemFault> {
        for (k, o) in out.iter_mut().enumerate() {
            *o = *self.byte(va.wrapping_add(k as u64)).ok_or(MemFault)?;
        }
        Ok(())
    }
    fn write(&mut self, va: u64, data: &[u8]) -> Result<(), MemFault> {
        // All bytes or none: check first.
        for k in 0..data.len() {
            self.byte(va.wrapping_add(k as u64)).ok_or(MemFault)?;
        }
        for (k, d) in data.iter().enumerate() {
            if let Some(b) = self.byte(va.wrapping_add(k as u64)) {
                *b = *d;
            }
        }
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
