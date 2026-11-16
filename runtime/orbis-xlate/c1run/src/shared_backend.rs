// SPDX-License-Identifier: BSD-2-Clause
use std::sync::{atomic::AtomicU64, Arc};
use x86jit_core::{
    ir::{IrBlock, IrRegion},
    vm::{TierUpFinished, TierUpRequest, TierUpSubmit},
    Backend, CachedBlock, MemConsistency, RegionCaps,
};
use x86jit_cranelift::JitBackend;
// Vm owns a trait object; the runner retains the same concrete backend for snapshots.
pub struct SharedBackend(pub Arc<JitBackend>);
macro_rules! forward_backend {
    ($(fn $name:ident(&self $(, $arg:ident: $ty:ty)*) -> $ret:ty;)+) => {
        $(fn $name(&self $(, $arg: $ty)*) -> $ret {
            self.0.$name($($arg),*)
        })+
    };
}
impl Backend for SharedBackend {
    forward_backend! {
        fn code_space_exhausted(&self) -> bool;
        fn register_dispatch_word(&self, word: &Arc<AtomicU64>) -> ();
        fn materialize(&self, ir: &IrBlock, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64) -> CachedBlock;
        fn materialize_with_mxcsr(&self, ir: &IrBlock, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64, mxcsr_mode: u32) -> CachedBlock;
        fn materialize_region(&self, region: &IrRegion, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64) -> CachedBlock;
        fn materialize_region_with_mxcsr(&self, region: &IrRegion, consistency: MemConsistency, mmio: Option<(u64, u64)>, guest_base: u64, mxcsr_mode: u32) -> CachedBlock;
        fn region_caps(&self) -> Option<RegionCaps>;
        fn invalidate_links(&self) -> ();
        fn tier_up_async(&self, req: TierUpRequest) -> TierUpSubmit;
        fn tier_up_async_with_fetch_permit(&self, req: TierUpRequest, permit: x86jit_core::FetchPermit) -> TierUpSubmit;
        fn tier_up_finished(&self) -> Vec<TierUpFinished>;
        fn compile_ns(&self) -> u64;
        fn set_tiering(&self, tiered: bool) -> ();
        fn codegen_description(&self) -> String;
        fn helper_calls(&self) -> Vec<(&'static str, u64)>;
    }
}
