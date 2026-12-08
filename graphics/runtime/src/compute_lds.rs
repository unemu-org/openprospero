// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! S35 batches 8a/8b: LDS and `s_barrier` for interpreter-backed compute workgroups.
//!
//! Scheduling model: the waves of one workgroup share one LDS allocation of
//! `COMPUTE_PGM_RSRC2.LDS_SIZE * 512` bytes, zeroed when the group starts. They run
//! cooperatively in rounds: every live wave, in wave order, runs until `s_endpgm` or its
//! next `s_barrier`. When the round is over, every live wave waits at a barrier or has
//! ended, so the barrier is satisfied and the next round starts. "Any wavefront can
//! terminate early using S_ENDPGM, and the barrier is considered satisfied when the
//! remaining live waves reach their barrier instruction" (CI ISA 4.3). One wave runs at a
//! time, so each DS instruction (every lane's read-modify-write) is atomic within the group.
//! Waves of one round that wait at different `s_barrier` instructions are a named fault
//! ("divergent s_barrier"). Every round executes at least one instruction of every live
//! wave, and the dispatch-wide instruction budget bounds all of them, so no schedule can
//! hang. See docs/research/s35-lds-workgroups.md.
use crate::Fault;
use opgpu_gcn::{
    decode::{Body, Format, Instruction},
    interp::{Resume, Stop, Wave},
    operand::Operand,
};

/// Most LDS bytes one dispatch may allocate and clear, summed over its workgroups.
pub(crate) const MAX_LDS_CLEARED: u64 = 256 << 20;

/// Refuse a dispatch whose per-group LDS clears would exceed [`MAX_LDS_CLEARED`].
pub(crate) fn budget(groups: u64, lds_bytes: u32, at: u64) -> Result<(), Fault> {
    if groups
        .checked_mul(u64::from(lds_bytes))
        .is_none_or(|n| n > MAX_LDS_CLEARED)
    {
        return Err(Fault::packet(at, "compute LDS budget exhausted"));
    }
    Ok(())
}

/// Run all waves of one workgroup to `s_endpgm`. `segment` runs one wave from a position
/// until its next stop (it owns budgets and memory faults). `lds` is a reusable buffer.
pub(crate) fn run_group(
    waves: &mut [Wave],
    lds_bytes: u32,
    lds: &mut Vec<u8>,
    at: u64,
    mut segment: impl FnMut(&mut Wave, Resume) -> Result<Stop, Fault>,
) -> Result<(), Fault> {
    // The initial contents of a hardware LDS allocation are not defined; zero is the
    // deterministic choice here (no launch input supplies LDS data on this path).
    lds.clear();
    lds.resize(lds_bytes as usize, 0);
    let mut live: Vec<Option<Resume>> = vec![Some(Resume::ENTRY); waves.len()];
    loop {
        // (wave, dword offset) of the first wave of this round that waits at a barrier.
        let mut waiting: Option<(usize, usize)> = None;
        for (k, wave) in waves.iter_mut().enumerate() {
            let Some(from) = live[k] else { continue };
            // Hand the group's allocation to the running wave and take it back.
            wave.lds = std::mem::take(lds);
            let stop = segment(wave, from);
            *lds = std::mem::take(&mut wave.lds);
            match stop? {
                Stop::End => live[k] = None,
                Stop::Barrier { offset, resume } => {
                    if let Some((first, expected)) = waiting {
                        if expected != offset {
                            return Err(Fault::packet(
                                at,
                                format!(
                                    "compute divergent s_barrier: wave {first} waits at dword \
                                     {expected}, wave {k} at dword {offset}"
                                ),
                            ));
                        }
                    } else {
                        waiting = Some((k, offset));
                    }
                    live[k] = Some(resume);
                }
            }
        }
        if waiting.is_none() {
            return Ok(());
        }
    }
}

/// VGPR dwords of an admitted LDS instruction: `(address, data0, data1, destination)`.
/// Names are without the `ds_` prefix. Everything else in the DS family is refused.
fn form(name: &str) -> Option<(u8, u8, u8, u8)> {
    const ATOMIC1: &[&str] = &[
        "add_u32", "sub_u32", "rsub_u32", "inc_u32", "dec_u32", "min_i32", "max_i32", "min_u32",
        "max_u32", "and_b32", "or_b32", "xor_b32",
    ];
    if ATOMIC1.contains(&name) {
        return Some((1, 1, 0, 0));
    }
    if let Some((op, ty)) = name.split_once("_rtn_") {
        let base = format!("{op}_{ty}");
        if ATOMIC1.contains(&base.as_str()) || base == "wrxchg_b32" {
            return Some((1, 1, 0, 1));
        }
        if matches!(base.as_str(), "mskor_b32" | "cmpst_b32" | "wrap_b32") {
            return Some((1, 1, 1, 1));
        }
        if matches!(base.as_str(), "wrxchg2_b32" | "wrxchg2st64_b32") {
            return Some((1, 1, 1, 2));
        }
        return None;
    }
    Some(match name {
        "nop" => (0, 0, 0, 0),
        "mskor_b32" | "cmpst_b32" => (1, 1, 1, 0),
        "write_b8" | "write_b16" | "write_b32" => (1, 1, 0, 0),
        "write_b64" => (1, 2, 0, 0),
        "write_b96" => (1, 3, 0, 0),
        "write_b128" => (1, 4, 0, 0),
        "write2_b32" | "write2st64_b32" => (1, 1, 1, 0),
        "write2_b64" | "write2st64_b64" => (1, 2, 2, 0),
        "read_b32" | "read_u8" | "read_i8" | "read_u16" | "read_i16" => (1, 0, 0, 1),
        "read_b64" | "read2_b32" | "read2st64_b32" => (1, 0, 0, 2),
        "read_b96" => (1, 0, 0, 3),
        "read_b128" | "read2_b64" | "read2st64_b64" => (1, 0, 0, 4),
        _ => return None,
    })
}

/// Why compute admission refuses a DS instruction, if it does.
pub(crate) fn refusal(i: &Instruction) -> Option<&'static str> {
    let Body::Ds { gds, .. } = i.body else {
        unreachable!("DS instructions only")
    };
    let name = &i.name()[3..];
    if gds {
        return Some("GDS is unsupported");
    }
    if name == "swizzle_b32" {
        return Some("DS_SWIZZLE cross-lane access is unsupported");
    }
    if form(name).is_none() {
        return Some("LDS opcode outside batches 8a/8b (64-bit, float, src2, GWS, append)");
    }
    None
}

/// Register operands of an admitted DS instruction: `(operand, dwords, read)`. Every LDS
/// access reads M0, which bounds its addresses (CI ISA 10.3: "the size sent to LDS is
/// MIN(M0, LDS_SIZE)").
pub(crate) fn operands(i: &Instruction) -> Vec<(Operand, u8, bool)> {
    debug_assert_eq!(i.format, Format::Ds);
    let Body::Ds {
        addr,
        data0,
        data1,
        vdst,
        ..
    } = i.body
    else {
        unreachable!("DS instructions only")
    };
    let (a, d0, d1, d) = form(&i.name()[3..]).expect("refusal() admitted the opcode");
    let mut out = Vec::new();
    if a == 0 {
        return out;
    }
    out.push((Operand::M0, 1, true));
    out.push((Operand::Vgpr(addr), a, true));
    for (r, n, read) in [(data0, d0, true), (data1, d1, true), (vdst, d, false)] {
        if n != 0 {
            out.push((Operand::Vgpr(r), n, read));
        }
    }
    out
}
