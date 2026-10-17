// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Whether a subroutine fits a call site.

use super::exec::scalar_writes;
use super::{BlockId, CallMismatch, CfgError, Kind, Program, Terminator};

/// Check that `callee` can be the subroutine the call at the end of block `call` of
/// `caller` runs: `callee` is a [`Kind::Subroutine`] (so it neither calls nor ends the wave),
/// every return reads the pair the call saved the return address in, and no instruction of
/// the callee writes that pair. Then the call returns to the block after it, and a backend
/// may run the callee in place of the call.
pub fn check_call(caller: &Program, call: BlockId, callee: &Program) -> Result<(), CfgError> {
    let at = caller.blocks[call].end.saturating_sub(1);
    let fail = |offset, why| Err(CfgError::Call { offset, why });
    let Terminator::Call { ret, .. } = caller.blocks[call].term else {
        return fail(at, CallMismatch::NotACall);
    };
    if callee.kind != Kind::Subroutine {
        return fail(at, CallMismatch::NotASubroutine);
    }
    for b in &callee.blocks {
        if let Terminator::Return { pair } = b.term {
            if pair != ret {
                return fail(
                    b.end - 1,
                    CallMismatch::ReturnPair {
                        expected: ret,
                        found: pair,
                    },
                );
            }
        }
    }
    let pair = 0b11u128 << ret;
    for (o, i) in &callee.insts {
        if scalar_writes(i).regs & pair != 0 {
            return fail(*o, CallMismatch::Clobbered);
        }
    }
    Ok(())
}
