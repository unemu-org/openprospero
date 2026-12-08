// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The GLCompute execution model for a host ABI that runs a GCN compute dispatch
//! (S35 GPU compute, phase 1; `docs/research/s35-gpu-compute.md`).
//!
//! One Vulkan workgroup is one GCN workgroup. The local size is
//! `COMPUTE_NUM_THREAD_X/Y/Z`, so `LocalInvocationId` is the GCN thread ID, and the linear
//! `LocalInvocationIndex` (X fastest, then Y, then Z) splits into 64-lane waves exactly as
//! the SPI launches them (and as `runtime::compute` launches the interpreter): wave
//! `index / 64`, lane `index % 64`. A partial last wave has fewer invocations; its EXEC
//! holds only its real lanes, and the lanes past the group's thread count do not exist.
//!
//! This module only declares the entry point, the builtins and the launch values derived
//! from them. Where user data, workgroup origins and guest memory come from stays with the
//! ABI, as everywhere else in this crate ([`crate::HostAbi`]).

use rspirv::dr::Operand;
use rspirv::spirv::{BuiltIn, Decoration, ExecutionMode, ExecutionModel, Op, StorageClass, Word};

use crate::abi::{AbiError, Half};
use crate::spv::Spv;

/// Lanes of a GCN wave.
pub const WAVE_LANES: u32 = 64;
/// The largest GCN workgroup (Sea Islands: 1024 threads, 16 waves).
pub const MAX_GROUP_THREADS: u32 = 1024;

/// The thread dimensions of one GCN workgroup (`COMPUTE_NUM_THREAD_X/Y/Z`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Group {
    threads: [u32; 3],
}

impl Group {
    /// A workgroup of `threads` (every dimension nonzero, at most
    /// [`MAX_GROUP_THREADS`] threads in all).
    pub fn new(threads: [u32; 3]) -> Result<Self, AbiError> {
        if threads.contains(&0) {
            return Err(AbiError::Unsupported(
                "compute workgroup with a zero dimension",
            ));
        }
        let count = threads
            .iter()
            .try_fold(1u32, |n, &t| n.checked_mul(t))
            .filter(|&n| n <= MAX_GROUP_THREADS);
        if count.is_none() {
            return Err(AbiError::Unsupported("compute workgroup over 1024 threads"));
        }
        Ok(Self { threads })
    }
    /// The thread dimensions: the Vulkan local size.
    pub fn threads(&self) -> [u32; 3] {
        self.threads
    }
    /// Threads in the group.
    pub fn count(&self) -> u32 {
        self.threads.iter().product()
    }
    /// Waves in the group, the last possibly partial.
    pub fn waves(&self) -> u32 {
        self.count().div_ceil(WAVE_LANES)
    }
    /// The initial EXEC half of the last wave (the only one that can be partial).
    fn last_exec(&self, half: Half) -> u32 {
        let lanes = self.count() - (self.waves() - 1) * WAVE_LANES;
        let (low, high) = (lanes.min(32), lanes.saturating_sub(32));
        let mask = |n: u32| if n >= 32 { u32::MAX } else { (1 << n) - 1 };
        match half {
            Half::Lo => mask(low),
            Half::Hi => mask(high),
        }
    }
}

/// The builtins one translation attempt declares. Declare them again in every
/// [`crate::HostAbi::begin`]: each attempt is a new module.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Builtins {
    local_id: Word,
    local_index: Word,
    workgroup_id: Word,
}

impl Builtins {
    /// Declare `LocalInvocationId`, `LocalInvocationIndex` and `WorkgroupId`.
    pub fn declare(s: &mut Spv) -> Self {
        let uvec3 = s.b.type_vector(s.t.u32, 3);
        let input = |s: &mut Spv, ty: Word, builtin: BuiltIn| {
            let v = s.global(ty, StorageClass::Input);
            s.b.decorate(v, Decoration::BuiltIn, [Operand::BuiltIn(builtin)]);
            v
        };
        let local_id = input(s, uvec3, BuiltIn::LocalInvocationId);
        let local_index = input(s, s.t.u32, BuiltIn::LocalInvocationIndex);
        let workgroup_id = input(s, uvec3, BuiltIn::WorkgroupId);
        Self {
            local_id,
            local_index,
            workgroup_id,
        }
    }
    /// The entry point's interface variables.
    pub fn interface(&self) -> [Word; 3] {
        [self.local_id, self.local_index, self.workgroup_id]
    }
    fn component(s: &mut Spv, var: Word, axis: usize) -> Result<Word, AbiError> {
        if axis > 2 {
            return Err(AbiError::Unsupported("compute axis"));
        }
        let uvec3 = s.b.type_vector(s.t.u32, 3);
        let v = s.load(uvec3, var)?;
        Ok(s.b.composite_extract(s.t.u32, None, v, [axis as u32])?)
    }
    /// The GCN thread ID along `axis` (0: X, 1: Y, 2: Z), group-relative (u32).
    pub fn thread_id(&self, s: &mut Spv, axis: usize) -> Result<Word, AbiError> {
        Self::component(s, self.local_id, axis)
    }
    /// The Vulkan workgroup ID along `axis` (u32); the ABI adds the dispatch origin
    /// (`COMPUTE_START_*`).
    pub fn workgroup_id(&self, s: &mut Spv, axis: usize) -> Result<Word, AbiError> {
        Self::component(s, self.workgroup_id, axis)
    }
    /// This invocation's lane in its wave, 0-63 ([`crate::HostAbi::lane`]).
    pub fn lane(&self, s: &mut Spv) -> Result<Word, AbiError> {
        let index = s.load(s.t.u32, self.local_index)?;
        let mask = s.u32c(WAVE_LANES - 1);
        Ok(s.and(s.t.u32, index, mask)?)
    }
    /// The initial EXEC half of this invocation's wave: every lane of a full wave, the
    /// real lanes of a partial last wave. The same value in every invocation of a wave.
    pub fn exec(&self, s: &mut Spv, group: Group, half: Half) -> Result<Word, AbiError> {
        let last = group.last_exec(half);
        if last == u32::MAX {
            return Ok(s.u32c(u32::MAX));
        }
        let index = s.load(s.t.u32, self.local_index)?;
        let start = s.u32c((group.waves() - 1) * WAVE_LANES);
        let in_last = s.cmp(Op::UGreaterThanEqual, index, start)?;
        let (partial, full) = (s.u32c(last), s.u32c(u32::MAX));
        Ok(s.select(s.t.u32, in_last, partial, full)?)
    }
}

/// Declare `main` the GLCompute entry point with the group's local size.
pub fn entry(s: &mut Spv, main: Word, group: Group, interface: &[Word]) {
    s.b.entry_point(ExecutionModel::GLCompute, main, "main", interface.to_vec());
    s.b.execution_mode(main, ExecutionMode::LocalSize, group.threads());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_split_into_waves_with_exact_last_exec() {
        for (threads, waves, lo, hi) in [
            ([1, 1, 1], 1, 1, 0),
            ([31, 1, 1], 1, 0x7fff_ffff, 0),
            ([32, 1, 1], 1, u32::MAX, 0),
            ([33, 1, 1], 1, u32::MAX, 1),
            ([8, 8, 1], 1, u32::MAX, u32::MAX),
            ([65, 1, 1], 2, 1, 0),
            ([16, 16, 1], 4, u32::MAX, u32::MAX),
            ([10, 10, 10], 16, u32::MAX, 0xff),
        ] {
            let g = Group::new(threads).unwrap();
            assert_eq!(g.waves(), waves, "{threads:?}");
            assert_eq!(g.last_exec(Half::Lo), lo, "{threads:?}");
            assert_eq!(g.last_exec(Half::Hi), hi, "{threads:?}");
        }
        assert!(Group::new([0, 1, 1]).is_err());
        assert!(Group::new([1025, 1, 1]).is_err());
        assert!(Group::new([32, 32, 2]).is_err());
        assert!(Group::new([u32::MAX, u32::MAX, 2]).is_err());
    }
}
