// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! GCN float arithmetic for host ABIs that compute a float result themselves, such as the
//! test ABI's `v_interp_*` ([`HostAbi::interpolate`](crate::HostAbi::interpolate)): the
//! recompiler's own lowering (`valu/fp.rs`), so that the result follows MODE and the NaN
//! policy exactly as a VALU instruction would, whatever the host's float behaviour.

use rspirv::spirv::Word;

use crate::abi::AbiError;
use crate::spv::Spv;
use crate::valu::fp::{self, Env, Mode};
use crate::NanMode;

/// The float environment of an instruction: the MODE float fields known when the module
/// is built, and the NaN policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloatEnv {
    /// MODE bits 9:0 (FP_ROUND, FP_DENORM, DX10_CLAMP, IEEE); round to nearest even and
    /// IEEE clear, as the recompiler checks before it hands one out.
    pub mode: u32,
    /// The NaN policy.
    pub nan: NanMode,
}

impl FloatEnv {
    pub(crate) fn of(e: Env, mode: u32) -> FloatEnv {
        FloatEnv { mode, nan: e.nan }
    }

    fn env(self) -> Env {
        Env {
            m: Mode::of(self.mode),
            nan: self.nan,
        }
    }
}

/// `v_mad_f32` on bits (u32 words): `a * b` rounded, then `+ c`, both as GCN computes
/// them under `env` (`gcn::interp`): denormals per FP_DENORM, the NaN rule over `a, b, c`.
pub fn mad(spv: &mut Spv, env: FloatEnv, a: Word, b: Word, c: Word) -> Result<Word, AbiError> {
    Ok(fp::mad(spv, env.env(), a, b, c)?)
}
