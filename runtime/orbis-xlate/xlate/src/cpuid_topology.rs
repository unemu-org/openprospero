// SPDX-License-Identifier: BSD-2-Clause
//! Shared, portable expansion of the bounded CPUID.0BH/1FH topology tail.

/// Entries after the captured terminator, within the table's 8-bit index range.
/// Inputs above 255 still use the sampled fixed invalid reply (XI.md, N3).
pub fn topology_tail(terminator: u32, x2apic_id: u32) -> impl Iterator<Item = (u32, [u32; 4])> {
    (terminator + 1..=u32::from(u8::MAX)).map(move |subleaf| (subleaf, [0, 0, subleaf, x2apic_id]))
}
