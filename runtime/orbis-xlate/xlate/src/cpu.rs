// SPDX-License-Identifier: BSD-2-Clause
//! Immutable oracle CPUID data and per-context modeled processor identity.
use std::collections::BTreeMap;
use x86jit_core::{
    CpuState, CpuidLeaf, CpuidOutOfRange, CpuidOverride, CpuidRegisters, CpuidTable,
};

#[path = "../../profiles/overlay.rs"]
mod overlay;
#[path = "../../profiles/reader.rs"]
pub mod profile;
#[path = "../../c1run/src/sha256.rs"]
mod sha256;

#[cfg(test)]
#[path = "cpuid_topology.rs"]
mod topology;

#[cfg(test)]
const SUBLEAF_LIMIT: u32 = 64;

pub const CPU_SLOTS: u64 = 8;

/// Round-robin modeled processors, with explicit reuse at the ninth context.
/// This is an oracle policy, not the native scheduler's processor assignment.
pub fn processor_slot(source_id: u64) -> u32 {
    (source_id % CPU_SLOTS) as u32
}

pub struct ReferenceCpu {
    pub table: CpuidTable,
    pub xcr0: u64,
}

impl ReferenceCpu {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let profile = profile::Profile::parse(text)?;
        let registers = |r: [u32; 4]| CpuidRegisters::new(r[0], r[1], r[2], r[3]);
        let mut table = CpuidTable::new(if profile.highest_basic {
            CpuidOutOfRange::HighestBasicLeaf
        } else {
            CpuidOutOfRange::Fixed(registers(profile.fallback))
        });
        for (leaf, regs) in profile.constants {
            table
                .leaves
                .insert(leaf, CpuidLeaf::Constant(registers(regs)));
        }
        for (leaf, indexed) in profile.indexed {
            table.leaves.insert(
                leaf,
                CpuidLeaf::Indexed {
                    subleaves: indexed
                        .subleaves
                        .into_iter()
                        .map(|(s, r)| (s, registers(r)))
                        .collect(),
                    invalid_subleaf: registers(indexed.invalid),
                },
            );
        }
        let leaf1 = table.query(1, 0);
        let xstate = table.query(0xd, 0);
        let supported = u64::from(xstate.eax) | (u64::from(xstate.edx) << 32);
        if leaf1.ecx & ((1 << 26) | (1 << 27)) != (1 << 26) | (1 << 27)
            || profile.xcr0 & !supported != 0
            || (leaf1.ebx >> 16) & 0xff != CPU_SLOTS as u32
        {
            return Err("reference XCR0/XSAVE/OSXSAVE or eight-processor count mismatch");
        }
        // This policy models one package of eight cores, one thread per core.
        // Require captured topology rather than inventing it from a feature bit.
        let topology = table.query(0xb, 1);
        if topology.eax != 3 || topology.ebx != 8 || topology.ecx != 0x201 {
            return Err("reference is not the captured eight-core topology");
        }
        let max_basic = table.query(0, 0).eax;
        let max_extended = table.query(0x8000_0000, 0).eax;
        if max_basic > 255
            || !(0x8000_0000..=0x8000_00ff).contains(&max_extended)
            || (0..=max_basic)
                .chain(0x8000_0000..=max_extended)
                .any(|leaf| !table.leaves.contains_key(&leaf))
        {
            return Err("reference has incomplete or unbounded leaf ranges");
        }
        Ok(Self {
            table,
            xcr0: profile.xcr0,
        })
    }

    pub fn embedded() -> Result<Self, &'static str> {
        Self::verified(
            include_str!("../../profiles/reference.cpuid"),
            include_str!("../../profiles/reference.meta"),
        )
    }

    pub fn verified(text: &str, metadata: &str) -> Result<Self, &'static str> {
        let mut fields = BTreeMap::new();
        for line in metadata
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let (key, value) = line.split_once('=').ok_or("invalid reference provenance")?;
            if value.is_empty() || fields.insert(key, value).is_some() {
                return Err("empty/duplicate reference provenance");
            }
        }
        if fields.get("status") != Some(&"derived-assumed") {
            return Err("reference must label its O6 capture and ASSUMED S24 signature overlay");
        }
        for key in [
            "source",
            "cpu",
            "qemu_version",
            "machine",
            "topology",
            "xcr0",
            "missing_leaf",
            "out_of_range",
            "capture_run",
            "capture_sha256",
            "overlay",
            "overlay_1_eax",
            "overlay_80000001_eax",
        ] {
            if !fields.contains_key(key) {
                return Err("incomplete reference provenance");
            }
        }
        if fields.get("sha256").copied() != Some(sha256::digest(text.as_bytes()).as_str()) {
            return Err("reference CPUID SHA-256 mismatch");
        }
        if sha256::digest(overlay::CAPTURE.as_bytes()) != overlay::CAPTURE_SHA256
            || fields["capture_sha256"] != overlay::CAPTURE_SHA256
            || fields["capture_run"] != "20261106-pilot5 tcg-preflight"
            || fields["overlay"] != overlay::SUFFIX
            || fields["overlay_1_eax"] != "ASSUMED"
            || fields["overlay_80000001_eax"] != "ASSUMED"
            || fields["qemu_version"] != "11.1.2"
            || fields["machine"] != "pc-q35-11.1"
            || fields["cpu"]
                != format!(
                    "{}{}",
                    include_str!("../../../../tools/qemu/amd64-cpu.txt").trim(),
                    overlay::SUFFIX
                )
        {
            return Err("reference capture/overlay provenance mismatch");
        }
        // Independently of the hash, refuse any changed non-overlay leaf,
        // XCR0, invalid reply or range policy relative to our supplied capture.
        overlay::validate(text)?;
        let reference = Self::parse(text)?;
        if fields["xcr0"] != format!("0x{:x}", reference.xcr0)
            || fields["topology"] != "1 socket, 8 cores, 1 thread"
            || fields["missing_leaf"] != "zero"
            || fields["out_of_range"]
                != match reference.table.out_of_range {
                    CpuidOutOfRange::Fixed(_) => "fixed captured fallback",
                    CpuidOutOfRange::HighestBasicLeaf => {
                        "highest-basic redirect (input ECX preserved)"
                    }
                }
        {
            return Err("reference provenance disagrees with data/policy");
        }
        Ok(reference)
    }

    /// Compare all captured non-identity bits, including sparse/invalid replies.
    /// No arbitrary host identity becomes guest data on a mismatch.
    pub fn validate_host(
        &self,
        mut cpuid: impl FnMut(u32, u32) -> CpuidRegisters,
        xcr0: u64,
    ) -> Result<(), String> {
        if self.xcr0 != xcr0 {
            return Err(format!(
                "reference CPU XCR0 mismatch: expected {:#x}, got {xcr0:#x}",
                self.xcr0
            ));
        }
        let mut queries = Vec::new();
        for (&leaf, entry) in &self.table.leaves {
            match entry {
                CpuidLeaf::Constant(_) => queries.push((leaf, 0)),
                CpuidLeaf::Indexed { subleaves, .. } => {
                    queries.extend(subleaves.keys().map(|&sub| (leaf, sub)));
                    // N3: topology inputs >255 retain a sampled fixed reply.
                    if !matches!(leaf, 0xb | 0x1f) {
                        queries.push((leaf, subleaves.keys().next_back().unwrap() + 1));
                    }
                }
            }
        }
        let basic = self.table.query(0, 0).eax;
        let extended = self.table.query(0x8000_0000, 0).eax;
        // QEMU 11.1.2 cpu.c:8624-8641 uses separate range limits but the
        // same highest-basic redirect for every overflow, preserving ECX.
        for leaf in [
            basic + 1,
            0x1f,
            extended + 1,
            0xbfff_ffff,
            0x4000_0000,
            0x4000_0002,
            0x7fff_ffff,
            0xc000_0000,
            u32::MAX,
        ] {
            for sub in [0, 1, 2, 3, 63, 255, 256, u32::MAX] {
                queries.push((leaf, sub));
            }
        }
        for (leaf, subleaf) in queries {
            let expected = normalize_identity(&self.table, leaf, self.table.query(leaf, subleaf));
            let actual = normalize_identity(&self.table, leaf, cpuid(leaf, subleaf));
            if actual != expected {
                return Err(format!("reference CPU mismatch at leaf {leaf:#x}/{subleaf:#x}: expected {expected:?}, got {actual:?}"));
            }
        }
        Ok(())
    }
}

fn topology_present(table: &CpuidTable, leaf: u32) -> bool {
    matches!(leaf, 0xb | 0x1f)
        && matches!(table.leaves.get(&leaf), Some(CpuidLeaf::Indexed { subleaves, .. })
        if subleaves.values().any(|r| r.ecx & 0xff00 != 0))
}

fn amd_topology_present(table: &CpuidTable) -> bool {
    table.query(0x8000_0000, 0).eax >= 0x8000_001e
        && table.query(0x8000_0001, 0).ecx & (1 << 22) != 0
}

fn normalize_identity(table: &CpuidTable, leaf: u32, mut r: CpuidRegisters) -> CpuidRegisters {
    match leaf {
        1 => r.ebx &= 0x00ff_ffff,
        0xb | 0x1f if topology_present(table, leaf) => r.edx = 0,
        // QEMU cpu.c dispatches this in-range leaf even with -topoext.
        // EAX is extended APIC ID, EBX[7:0] core/compute-unit ID, and
        // ECX[7:0] node ID. Keep threads/core, nodes/package and reserved bits.
        // This comparison mask does not change the guest's reference table or
        // assign_context's policy for unadvertised AMD topology.
        0x8000_001e if table.leaves.contains_key(&leaf) => {
            r.eax = 0;
            r.ebx &= !0xff;
            r.ecx &= !0xff;
        }
        _ => (),
    }
    r
}

pub fn assign_context(cpu: &mut CpuState) {
    let Some(table) = &cpu.cpuid_table else {
        return;
    };
    let slot = processor_slot(cpu.source_id);
    let mut put = |leaf, sub, mask: CpuidRegisters, value: CpuidRegisters| {
        // Keep runtime feature masks sharing a leaf with processor identity.
        let previous = cpu
            .cpuid_overrides
            .leaves
            .get(&(leaf, sub))
            .copied()
            .unwrap_or(CpuidOverride {
                mask: CpuidRegisters::ZERO,
                value: CpuidRegisters::ZERO,
            });
        let merge = |old_mask: u32, old_value: u32, new_mask: u32, new_value: u32| {
            (
                old_mask | new_mask,
                (old_value & !new_mask) | (new_value & new_mask),
            )
        };
        let (ma, va) = merge(previous.mask.eax, previous.value.eax, mask.eax, value.eax);
        let (mb, vb) = merge(previous.mask.ebx, previous.value.ebx, mask.ebx, value.ebx);
        let (mc, vc) = merge(previous.mask.ecx, previous.value.ecx, mask.ecx, value.ecx);
        let (md, vd) = merge(previous.mask.edx, previous.value.edx, mask.edx, value.edx);
        cpu.cpuid_overrides.leaves.insert(
            (leaf, sub),
            CpuidOverride {
                mask: CpuidRegisters::new(ma, mb, mc, md),
                value: CpuidRegisters::new(va, vb, vc, vd),
            },
        );
    };
    put(
        1,
        0,
        CpuidRegisters::new(0, 0xff00_0000, 0, 0),
        CpuidRegisters::new(0, slot << 24, 0, 0),
    );
    for leaf in [0xb, 0x1f] {
        if topology_present(table, leaf) {
            if let CpuidLeaf::Indexed { subleaves, .. } = &table.leaves[&leaf] {
                for &sub in subleaves.keys() {
                    put(
                        leaf,
                        sub,
                        CpuidRegisters::new(0, 0, 0, u32::MAX),
                        CpuidRegisters::new(0, 0, 0, slot),
                    );
                }
            }
        }
    }
    if amd_topology_present(table) {
        put(
            0x8000_001e,
            0,
            CpuidRegisters::new(u32::MAX, 0xff, 0, 0),
            CpuidRegisters::new(slot, slot, 0, 0),
        );
    }
}

/// Intel SDM Vol. 2A, CPUID; AMD APM Vol. 3, Appendix E.
/// Keep sparse indexed leaves: a zero subleaf need not end an enumeration.
#[cfg(test)]
fn snapshot_leaf(
    cpuid: &mut impl FnMut(u32, u32) -> CpuidRegisters,
    leaf: u32,
) -> Result<CpuidLeaf, u64> {
    let first = cpuid(leaf, 0);
    let mut subleaves = BTreeMap::from([(0, first)]);
    let last = match leaf {
        7 | 0x14 | 0x17 | 0x18 => Some(first.eax),
        0xf => Some(31 - (first.edx | 1).leading_zeros()),
        0x10 | 0x8000_0020 => Some(31 - (first.ebx | 1).leading_zeros()),
        0xd => {
            let second = cpuid(leaf, 1);
            subleaves.insert(1, second);
            let bitmap =
                u64::from(first.eax | second.ecx) | (u64::from(first.edx | second.edx) << 32);
            Some(63 - (bitmap | 3).leading_zeros())
        }
        4 | 0xb | 0x12 | 0x1f | 0x8000_001d => None,
        _ => return Ok(CpuidLeaf::Constant(first)),
    };
    let last = if let Some(last) = last {
        if last >= SUBLEAF_LIMIT {
            return Err(22);
        }
        for subleaf in 1..=last {
            subleaves
                .entry(subleaf)
                .or_insert_with(|| cpuid(leaf, subleaf));
        }
        last
    } else {
        let mut subleaf = 0;
        loop {
            let regs = *subleaves
                .entry(subleaf)
                .or_insert_with(|| cpuid(leaf, subleaf));
            let terminal = match leaf {
                4 | 0x8000_001d => regs.eax & 0x1f == 0,
                0xb | 0x1f => regs.ecx & 0xff00 == 0,
                // SGX capability and attribute leaves precede EPC section types.
                0x12 => subleaf >= 2 && regs.eax & 0xf == 0,
                _ => unreachable!(),
            };
            if terminal {
                break subleaf;
            }
            subleaf += 1;
            if subleaf == SUBLEAF_LIMIT {
                return Err(22);
            }
        }
    };
    let invalid_subleaf = cpuid(leaf, last + 1);
    if matches!(leaf, 0xb | 0x1f) && invalid_subleaf.ecx & 0xff == last + 1 {
        // SDM CPUID.0BH/1FH: invalid levels retain the snapshot's x2APIC
        // ID, clear EAX/EBX and level type, and echo input ECX[7:0]. The
        // extra probe distinguishes an absent leaf (all zero) from topology.
        // The pinned table API only has a fixed fallback, so materialize the
        // 8-bit index range. Inputs above 255 need an upstream dynamic policy.
        let terminal = subleaves[&last];
        for (subleaf, [eax, ebx, ecx, edx]) in topology::topology_tail(last, terminal.edx) {
            subleaves.insert(subleaf, CpuidRegisters::new(eax, ebx, ecx, edx));
        }
    }
    // Cache leaves 4/8000001D, feature leaf 7 and xstate leaf D have no
    // input-echo field in invalid subleaves; retain their sampled fixed reply.
    Ok(CpuidLeaf::Indexed {
        subleaves,
        invalid_subleaf,
    })
}

/// Snapshot once, before creating any vCPU. Oversized indexed enumerations fail
/// initialization instead of silently advertising state the snapshot omitted.
#[cfg(test)]
pub fn cpuid_table(mut cpuid: impl FnMut(u32, u32) -> CpuidRegisters) -> Result<CpuidTable, u64> {
    let max_basic = cpuid(0, 0).eax;
    // Basic and software ranges must remain disjoint; host maxima are trusted
    // within their architectural ranges.
    if max_basic >= 0x4000_0000 {
        return Err(22);
    }
    let invalid = cpuid(max_basic + 1, 0);
    let out_of_range = if invalid == cpuid(max_basic, 0) {
        CpuidOutOfRange::HighestBasicLeaf
    } else {
        CpuidOutOfRange::Fixed(invalid)
    };
    let mut table = CpuidTable::new(out_of_range);
    for leaf in 0..=max_basic {
        table.leaves.insert(leaf, snapshot_leaf(&mut cpuid, leaf)?);
    }
    let max_extended = cpuid(0x8000_0000, 0).eax;
    for leaf in 0x8000_0000..=max_extended {
        table.leaves.insert(leaf, snapshot_leaf(&mut cpuid, leaf)?);
    }
    if max_basic >= 1 && cpuid(1, 0).ecx & (1 << 31) != 0 {
        let max_software = cpuid(0x4000_0000, 0).eax;
        if (0x4000_0000..=0x4fff_ffff).contains(&max_software) {
            for leaf in 0x4000_0000..=max_software {
                // Hypervisor-defined leaves are independent of the basic indexed leaves.
                table
                    .leaves
                    .insert(leaf, CpuidLeaf::Constant(cpuid(leaf, 0)));
            }
        }
    }
    Ok(table)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TscRead {
    Rdtscp,
    LfenceRdtsc,
}

#[derive(Clone, Copy, Debug)]
pub struct HostFeatures {
    pub tsc: TscRead,
    pub rdrand: bool,
    pub rdseed: bool,
    pub xgetbv: bool,
}

impl HostFeatures {
    pub fn detect(mut cpuid: impl FnMut(u32, u32) -> CpuidRegisters) -> Self {
        let basic = cpuid(0, 0).eax;
        let extended = cpuid(0x8000_0000, 0).eax;
        let leaf1 = if basic >= 1 {
            cpuid(1, 0)
        } else {
            CpuidRegisters::ZERO
        };
        let rdtscp = extended >= 0x8000_0001 && cpuid(0x8000_0001, 0).edx & (1 << 27) != 0;
        Self {
            tsc: if rdtscp {
                TscRead::Rdtscp
            } else {
                TscRead::LfenceRdtsc
            },
            rdrand: leaf1.ecx & (1 << 30) != 0,
            rdseed: basic >= 7 && cpuid(7, 0).ebx & (1 << 18) != 0,
            xgetbv: leaf1.ecx & ((1 << 26) | (1 << 27)) == (1 << 26) | (1 << 27),
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod host {
    use super::*;
    use core::arch::{asm, x86_64::*};
    use x86jit_core::{CpuSource, CpuState, RandomKind, TscSample};

    pub fn host_cpuid(leaf: u32, subleaf: u32) -> CpuidRegisters {
        let regs = __cpuid_count(leaf, subleaf);
        CpuidRegisters::new(regs.eax, regs.ebx, regs.ecx, regs.edx)
    }

    #[derive(Debug)]
    pub struct HostCpuSource {
        features: HostFeatures,
    }

    impl Default for HostCpuSource {
        fn default() -> Self {
            Self {
                features: HostFeatures::detect(host_cpuid),
            }
        }
    }

    impl HostCpuSource {
        pub fn xcr0(&self) -> Option<u64> {
            // XGETBV is #UD unless XSAVE and OSXSAVE are both set. Refuse an
            // unsupported oracle host instead of inventing its runtime state.
            if self.features.xgetbv {
                Some(unsafe { _xgetbv(0) })
            } else {
                None
            }
        }
    }

    impl CpuSource for HostCpuSource {
        fn read_tsc(&self, vcpu_id: u64) -> TscSample {
            let (lo, hi, _native_aux): (u32, u32, u32);
            unsafe {
                match self.features.tsc {
                    TscRead::Rdtscp => asm!("rdtscp", out("eax") lo, out("edx") hi,
                        out("ecx") _native_aux, options(nostack, preserves_flags)),
                    TscRead::LfenceRdtsc => {
                        asm!("lfence", "rdtsc", out("eax") lo, out("edx") hi,
                            options(nostack, preserves_flags));
                        _native_aux = 0;
                    }
                }
            }
            TscSample {
                counter: (u64::from(hi) << 32) | u64::from(lo),
                // The counter stays in the VM's native TSC domain. AUX names
                // the same modeled processor as this context's CPUID overrides.
                aux: processor_slot(vcpu_id),
            }
        }

        fn read_random(&self, _vcpu_id: u64, kind: RandomKind, size: u8) -> Option<u64> {
            if !match kind {
                RandomKind::Rdrand => self.features.rdrand,
                RandomKind::Rdseed => self.features.rdseed,
            } {
                return None;
            }
            // Each intrinsic issues exactly one instruction and reports its CF.
            macro_rules! sample {
                ($instruction:ident, $ty:ty) => {{
                    let mut value: $ty = 0;
                    (unsafe { $instruction(&mut value) } != 0).then_some(u64::from(value))
                }};
            }
            match (kind, size) {
                (RandomKind::Rdrand, 2) => sample!(_rdrand16_step, u16),
                (RandomKind::Rdrand, 4) => sample!(_rdrand32_step, u32),
                (RandomKind::Rdrand, 8) => sample!(_rdrand64_step, u64),
                (RandomKind::Rdseed, 2) => sample!(_rdseed16_step, u16),
                (RandomKind::Rdseed, 4) => sample!(_rdseed32_step, u32),
                (RandomKind::Rdseed, 8) => sample!(_rdseed64_step, u64),
                _ => None,
            }
        }
    }

    pub fn seed_selectors(cpu: &mut CpuState) {
        unsafe {
            asm!("mov {0:x}, cs", out(reg) cpu.cs, options(nomem, nostack, preserves_flags));
            asm!("mov {0:x}, ds", out(reg) cpu.ds, options(nomem, nostack, preserves_flags));
            asm!("mov {0:x}, es", out(reg) cpu.es, options(nomem, nostack, preserves_flags));
            asm!("mov {0:x}, ss", out(reg) cpu.ss, options(nomem, nostack, preserves_flags));
            asm!("mov {0:x}, fs", out(reg) cpu.fs, options(nomem, nostack, preserves_flags));
            asm!("mov {0:x}, gs", out(reg) cpu.gs, options(nomem, nostack, preserves_flags));
        }
    }
}

#[cfg(target_arch = "x86_64")]
pub use host::*;

/// ARM has no RDRAND/RDSEED instruction. Use the native OS entropy source for
/// each requested operand; CpuSource's Some/None still determines guest CF,
/// while x86jit owns register-width and status-flag semantics on both hosts.
#[cfg(target_arch = "aarch64")]
fn host_random(size: u8) -> Option<u64> {
    if !matches!(size, 2 | 4 | 8) {
        return None;
    }
    extern "C" {
        fn arc4random_buf(buf: *mut core::ffi::c_void, len: usize);
    }
    let mut bytes = [0u8; 8];
    // FreeBSD and Darwin arc4random_buf fill the entire buffer or terminate;
    // there is no short read, errno or deterministic fallback to misreport as
    // success. Called during guest execution, never from the host callback.
    unsafe { arc4random_buf(bytes.as_mut_ptr().cast(), usize::from(size)) };
    Some(u64::from_le_bytes(bytes))
}

#[cfg(target_arch = "aarch64")]
mod arm_host {
    use super::*;
    use x86jit_core::{CpuSource, RandomKind, TscSample};
    #[derive(Debug, Default)]
    pub struct HostCpuSource;
    impl CpuSource for HostCpuSource {
        fn read_tsc(&self, vcpu_id: u64) -> TscSample {
            let counter: u64;
            unsafe { core::arch::asm!("mrs {}, cntvct_el0", out(reg) counter,
                options(nomem, nostack, preserves_flags)); }
            // A1 uses the host virtual-counter domain. Clock equivalence at
            // an x86 TSC frequency remains an explicit later milestone.
            TscSample { counter, aux: processor_slot(vcpu_id) }
        }
        fn read_random(&self, _: u64, _: RandomKind, size: u8) -> Option<u64> {
            super::host_random(size)
        }
    }
    pub fn seed_selectors(cpu: &mut CpuState) {
        cpu.cs = 0x43; cpu.ss = 0x3b; cpu.ds = 0x3b; cpu.es = 0x3b;
        cpu.fs = 0x13; cpu.gs = 0x1b;
    }
}
#[cfg(target_arch = "aarch64")]
pub use arm_host::*;

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: &str = include_str!("../../profiles/reference.cpuid");

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn arm_entropy_supports_both_instructions_and_operand_widths() {
        use x86jit_core::{CpuSource, RandomKind};
        let source = HostCpuSource::default();
        for kind in [RandomKind::Rdrand, RandomKind::Rdseed] {
            for size in [2, 4, 8] {
                let value = source.read_random(7, kind, size).expect("host entropy");
                if size < 8 {
                    assert_eq!(value >> (size * 8), 0);
                }
            }
            for size in [0, 1, 3, 16, 255] {
                assert_eq!(source.read_random(7, kind, size), None);
            }
        }
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn arm_entropy_sets_guest_success_and_keeps_x86_width_and_flag_semantics() {
        use std::sync::Arc;
        use x86jit_core::{Backend, Exit, InterpreterBackend, Prot, Reg, RegionKind, Vm, VmConfig};
        for jit in [false, true] {
            for opcode in [0xf0, 0xf8] { // RDRAND /6, RDSEED /7, destination RAX
                for (size, prefix) in [(2, &[0x66][..]), (4, &[][..]), (8, &[0x48][..])] {
                    let backend: Box<dyn Backend> = if jit {
                        Box::new(x86jit_cranelift::JitBackend::new())
                    } else {
                        Box::new(InterpreterBackend)
                    };
                    let mut vm = Vm::with_backend(VmConfig::flat(0x3000), backend);
                    vm.set_cpu_source(Some(Arc::new(HostCpuSource::default())));
                    vm.map(0x1000, 0x1000, Prot::RX, RegionKind::Ram).unwrap();
                    let code = [prefix, &[0x0f, 0xc7, opcode, 0xf4]].concat();
                    vm.write_bytes(0x1000, &code).unwrap();
                    let mut cpu = vm.new_vcpu();
                    cpu.set_reg(Reg::Rip, 0x1000);
                    cpu.set_reg(Reg::Rax, u64::MAX);
                    cpu.cpu.flags.set_flags16(0x8d5); // all six status flags
                    assert!(matches!(cpu.run(&vm, None), Exit::Hlt));
                    assert!(cpu.cpu.flags.cf);
                    assert!(!cpu.cpu.flags.pf() && !cpu.cpu.flags.af() && !cpu.cpu.flags.zf
                        && !cpu.cpu.flags.sf && !cpu.cpu.flags.of);
                    if size == 2 {
                        assert_eq!(cpu.reg(Reg::Rax) >> 16, u64::MAX >> 16);
                    } else if size == 4 {
                        assert_eq!(cpu.reg(Reg::Rax) >> 32, 0);
                    }
                }
            }
        }
    }

    /// Model QEMU's dispatch, independently of ReferenceCpu/CpuidTable. Valid
    /// replies come from the original own O6 probe, with the S24 signatures.
    /// Range selection/redirect is cpu.c:8624-8643; count is never changed.
    fn qemu_o6_s24(
        capture: &profile::Profile,
        mut leaf: u32,
        sub: u32,
        cpu: u32,
    ) -> CpuidRegisters {
        let limit = match leaf {
            0xc000_0000.. => 0, // O6 has no Centaur range (cpuid_xlevel2).
            0x8000_0000.. => capture.constants[&0x8000_0000][0],
            0x4000_0000.. => 0x4000_0001,
            _ => capture.constants[&0][0],
        };
        if leaf > limit {
            leaf = capture.constants[&0][0];
        }
        let mut r = if let Some(r) = capture.constants.get(&leaf) {
            *r
        } else if let Some(indexed) = capture.indexed.get(&leaf) {
            *indexed.subleaves.get(&sub).unwrap_or(&indexed.invalid)
        } else {
            [0; 4]
        };
        if matches!(leaf, 1 | 0x8000_0001) {
            r[0] = 0x0071_0f31;
        }
        // cpu.c: leaf 1 uses APIC ID in EBX[31:24]; B uses EDX even
        // for terminal levels; 8000001E is generated despite -topoext.
        // The reference machine has eight cores/package, one thread/core.
        match leaf {
            1 => r[1] = (r[1] & 0x00ff_ffff) | (cpu << 24),
            0xb => r[3] = cpu,
            0x8000_001e => r = [cpu, cpu & 7, cpu >> 3, 0],
            _ => (),
        }
        regs(r[0], r[1], r[2], r[3])
    }

    #[test]
    fn startup_accepts_qemu_range_dispatch_and_rejects_legacy_fixed_fallback() {
        let capture = profile::Profile::parse(overlay::CAPTURE).unwrap();
        let host = |leaf, sub| qemu_o6_s24(&capture, leaf, sub, 0);
        assert_eq!(host(0xe, 0), regs(7, 0x340, 0x340, 0));
        assert_eq!(host(0xe, 1), regs(5, 0x340, 0, 0));
        assert_eq!(host(0xe, 2), regs(0x100, 0x240, 0, 0));
        for leaf in [
            0xe,
            0x1f,
            0x4000_0002,
            0x7fff_ffff,
            0x8000_001f,
            0xbfff_ffff,
            0xc000_0000,
            u32::MAX,
        ] {
            assert_eq!(host(leaf, 1), regs(5, 0x340, 0, 0));
            assert_eq!(host(leaf, 256), CpuidRegisters::ZERO);
        }
        // In-range hypervisor/extended replies must not redirect.
        assert_eq!(host(0x4000_0001, 1), CpuidRegisters::ZERO);
        assert_eq!(host(0x8000_001e, 1), CpuidRegisters::ZERO);
        let reference = ReferenceCpu::embedded().unwrap();
        reference.validate_host(host, 7).unwrap();
        let legacy =
            ReferenceCpu::parse(&SEED.replace("out_of_range=highest-basic", "out_of_range=fixed"))
                .unwrap();
        assert!(legacy
            .validate_host(host, 7)
            .unwrap_err()
            .contains("leaf 0xe/0x1"));
    }

    #[test]
    fn startup_accepts_all_eight_qemu_cpus_without_changing_guest_data() {
        let capture = profile::Profile::parse(overlay::CAPTURE).unwrap();
        let reference = ReferenceCpu::embedded().unwrap();
        assert!(!amd_topology_present(&reference.table)); // Effective -topoext.
        for cpu in 0..8 {
            reference
                .validate_host(|l, s| qemu_o6_s24(&capture, l, s, cpu), reference.xcr0)
                .unwrap_or_else(|error| panic!("CPU {cpu}: {error}"));
            assert_eq!(reference.table.query(1, 0).ebx, 0x0008_0800);
            assert_eq!(reference.table.query(0xb, 1).edx, 0);
            assert_eq!(reference.table.query(0x8000_001e, 0), CpuidRegisters::ZERO);
            assert_eq!(
                qemu_o6_s24(&capture, 0x8000_0008, 0, cpu),
                reference.table.query(0x8000_0008, 0)
            );
        }
        // Node ID is also identity (constant zero on this one-package VM).
        reference
            .validate_host(
                |l, s| {
                    let mut r = qemu_o6_s24(&capture, l, s, 7);
                    if l == 0x8000_001e {
                        r.ecx |= 0xab;
                    }
                    r
                },
                reference.xcr0,
            )
            .unwrap();
    }

    #[test]
    fn startup_keeps_every_non_identity_topology_bit_checked() {
        let capture = profile::Profile::parse(overlay::CAPTURE).unwrap();
        let reference = ReferenceCpu::embedded().unwrap();
        // Leaf 1's low EBX bits are counts/CLFLUSH/brand, not APIC ID.
        // Leaf 80000008 is counts/widths/features, with no per-CPU identity.
        // For 8000001E only EAX and the two low ID bytes may differ.
        for (leaf, masks) in [
            (1, [u32::MAX, 0x00ff_ffff, u32::MAX, u32::MAX]),
            (0x8000_0008, [u32::MAX; 4]),
            (0x8000_001e, [0, 0xffff_ff00, 0xffff_ff00, u32::MAX]),
            (0xb, [u32::MAX, u32::MAX, u32::MAX, 0]),
        ] {
            for (register, mask) in masks.into_iter().enumerate() {
                for bit in 0..32 {
                    if mask & (1 << bit) == 0 {
                        continue;
                    }
                    let error = reference
                        .validate_host(
                            |l, s| {
                                let mut r = qemu_o6_s24(&capture, l, s, 7);
                                if (l, s) == (leaf, 0) {
                                    match register {
                                        0 => r.eax ^= 1 << bit,
                                        1 => r.ebx ^= 1 << bit,
                                        2 => r.ecx ^= 1 << bit,
                                        3 => r.edx ^= 1 << bit,
                                        _ => unreachable!(),
                                    }
                                }
                                r
                            },
                            reference.xcr0,
                        )
                        .unwrap_err();
                    assert!(error.contains(&format!("leaf {leaf:#x}/0x0")), "{error}");
                }
            }
        }
    }

    #[test]
    fn provenance_hash_and_startup_mismatch_fail_closed() {
        let seed = ReferenceCpu::parse(SEED).unwrap();
        seed.validate_host(|l, s| seed.table.query(l, s), seed.xcr0)
            .unwrap();
        assert!(seed
            .validate_host(|l, s| seed.table.query(l, s), 3)
            .unwrap_err()
            .contains("XCR0"));
        for (leaf, sub) in [
            (1, 0),
            (7, 9),
            (0xd, 3),
            (0xb, 255),
            (0x8000_0001, 0),
            (0xffff_ffff, 0),
        ] {
            let error = seed
                .validate_host(
                    |l, s| {
                        let mut r = seed.table.query(l, s);
                        if (l, s) == (leaf, sub) {
                            r.ecx ^= 1;
                        }
                        r
                    },
                    seed.xcr0,
                )
                .unwrap_err();
            assert!(error.contains("reference CPU mismatch"), "{error}");
        }
        // Normalize only architectural per-processor fields, not feature bits.
        seed.validate_host(
            |l, s| {
                let mut r = seed.table.query(l, s);
                if l == 1 {
                    r.ebx |= 7 << 24;
                }
                if l == 0xb {
                    r.edx = 7;
                }
                r
            },
            seed.xcr0,
        )
        .unwrap();
        // The own O6 capture is attested; only the two S24 EAX fields remain
        // ASSUMED. Hash and overlay verification are independent checks.
        let metadata = include_str!("../../profiles/reference.meta");
        let unavailable = metadata.replace("status=derived-assumed", "status=seed-not-effective");
        assert!(ReferenceCpu::verified(SEED, &unavailable)
            .err()
            .unwrap()
            .contains("ASSUMED"));
        ReferenceCpu::embedded().unwrap();
        assert!(ReferenceCpu::verified(&(SEED.to_owned() + "\n"), metadata)
            .err()
            .unwrap()
            .contains("SHA-256"));
        assert!(ReferenceCpu::verified(SEED, &(metadata.to_owned() + "cpu=duplicate\n")).is_err());
        for (from, to) in [
            ("qemu_version=11.1.2", "qemu_version=unknown"),
            ("overlay_1_eax=ASSUMED", "overlay_1_eax=MEASURED"),
            ("machine=pc-q35-11.1", "machine=pc"),
        ] {
            assert!(ReferenceCpu::verified(SEED, &metadata.replace(from, to)).is_err());
        }
        let bad = SEED.replace("0x219c01a9", "0x219c01a8");
        let rehashed = metadata.replace(
            &sha256::digest(SEED.as_bytes()),
            &sha256::digest(bad.as_bytes()),
        );
        assert!(ReferenceCpu::verified(&bad, &rehashed)
            .err()
            .unwrap()
            .contains("exactly"));
    }

    #[test]
    fn table_preserves_all_captured_replies_and_policy() {
        let reference = ReferenceCpu::embedded().unwrap();
        let profile = profile::Profile::parse(SEED).unwrap();
        for (leaf, r) in profile.constants {
            for sub in [0, 1, 255, u32::MAX] {
                assert_eq!(
                    reference.table.query(leaf, sub),
                    regs(r[0], r[1], r[2], r[3])
                );
            }
        }
        for (leaf, indexed) in profile.indexed {
            for (sub, r) in indexed.subleaves {
                assert_eq!(
                    reference.table.query(leaf, sub),
                    regs(r[0], r[1], r[2], r[3])
                );
            }
            let r = indexed.invalid;
            for sub in [256, u32::MAX] {
                assert_eq!(
                    reference.table.query(leaf, sub),
                    regs(r[0], r[1], r[2], r[3])
                );
            }
        }
        assert_eq!(
            reference.table.out_of_range,
            CpuidOutOfRange::HighestBasicLeaf
        );
        for leaf in [14, 0x1f, 0x4000_0002, 0x8000_001f, u32::MAX] {
            for sub in (0..=256).chain([u32::MAX]) {
                assert_eq!(
                    reference.table.query(leaf, sub),
                    reference.table.query(0xd, sub)
                );
            }
        }
        assert!(!reference.table.leaves.contains_key(&0x1f));
        assert_eq!(reference.table.query(0x8000_0007, 0).edx & (1 << 8), 0);
    }

    #[test]
    fn all_eight_slots_preserve_every_non_identity_bit_and_reuse_explicitly() {
        let reference = ReferenceCpu::parse(SEED).unwrap();
        let mut cpu = CpuState::new();
        cpu.cpuid_table = Some(std::sync::Arc::new(reference.table.clone()));
        cpu.cpuid_overrides.xcr0 = Some(reference.xcr0);
        cpu.cpuid_overrides.leaves.insert(
            (1, 0),
            CpuidOverride {
                mask: regs(0, 0, 1 << 27, 0),
                value: regs(0, 0, 1 << 27, 0),
            },
        );
        for id in 0..24 {
            cpu.source_id = id;
            assign_context(&mut cpu);
            let slot = (id % 8) as u32;
            assert_eq!(cpu.cpuid(1, 0).ebx >> 24, slot);
            assert_eq!(cpu.cpuid_overrides.xcr0, Some(reference.xcr0));
            assert_ne!(cpu.cpuid_overrides.leaves[&(1, 0)].mask.ecx & (1 << 27), 0);
            for (&leaf, entry) in &reference.table.leaves {
                let subs: Vec<u32> = match entry {
                    CpuidLeaf::Constant(_) => vec![0, 99],
                    CpuidLeaf::Indexed { subleaves, .. } => subleaves.keys().copied().collect(),
                };
                for sub in subs {
                    let expected = reference.table.query(leaf, sub);
                    let actual = cpu.cpuid(leaf, sub);
                    assert_eq!(
                        normalize_identity(&reference.table, leaf, actual),
                        normalize_identity(&reference.table, leaf, expected)
                    );
                    if topology_present(&reference.table, leaf) {
                        assert_eq!(actual.edx, slot);
                    }
                }
            }
            // TopoExt is disabled by O6: do not rewrite unadvertised AMD fields.
            assert!(!cpu.cpuid_overrides.leaves.contains_key(&(0x8000_001e, 0)));
            assert!(!cpu.cpuid_overrides.leaves.contains_key(&(0x1f, 0)));
        }
        assert_eq!(processor_slot(u64::MAX), 7);
    }

    #[test]
    fn advertised_amd_fields_and_both_topology_tails_follow_the_slot() {
        let mut table = ReferenceCpu::parse(SEED).unwrap().table;
        // This authored CPU advertises 1F; otherwise QEMU's corrected range
        // policy would redirect that out-of-range request to leaf D.
        let mut basic = table.query(0, 0);
        basic.eax = 0x1f;
        table.leaves.insert(0, CpuidLeaf::Constant(basic));
        table.leaves.insert(0x1f, table.leaves[&0xb].clone());
        let mut ext = table.query(0x8000_0001, 0);
        ext.ecx |= 1 << 22;
        table.leaves.insert(0x8000_0001, CpuidLeaf::Constant(ext));
        table
            .leaves
            .insert(0x8000_001e, CpuidLeaf::Constant(regs(0, 0x100, 0x200, 0)));
        let mut cpu = CpuState::new();
        cpu.cpuid_table = Some(std::sync::Arc::new(table));
        cpu.source_id = 3;
        assign_context(&mut cpu);
        for leaf in [0xb, 0x1f] {
            for sub in 0..=255 {
                assert_eq!(cpu.cpuid(leaf, sub).edx, 3);
            }
            // N3 also applies to identity on inputs above the materialized tail.
            assert_eq!(cpu.cpuid(leaf, 256).edx, 0);
        }
        assert_eq!(cpu.cpuid(0x8000_001e, 0), regs(3, 0x103, 0x200, 0));
    }

    fn regs(eax: u32, ebx: u32, ecx: u32, edx: u32) -> CpuidRegisters {
        CpuidRegisters::new(eax, ebx, ecx, edx)
    }

    #[test]
    fn topology_subleaves_past_terminator_echo_the_requested_level() {
        for leaf in [0xb, 0x1f] {
            for terminator in [0, 2, 5] {
                let apic_id = 0x1234_5678 + terminator;
                let topology = |subleaf| {
                    if subleaf < terminator {
                        regs(subleaf + 1, 2u32 << subleaf, 0x100 | subleaf, apic_id)
                    } else {
                        regs(0, 0, subleaf & 0xff, apic_id)
                    }
                };
                let mut calls = Vec::new();
                let table = cpuid_table(|input_leaf, subleaf| {
                    if input_leaf == leaf + 1 {
                        topology(subleaf) // Highest-basic-leaf redirection.
                    } else if input_leaf == leaf {
                        calls.push(subleaf);
                        topology(subleaf)
                    } else if input_leaf == 0 {
                        regs(leaf, 0, 0, 0)
                    } else {
                        CpuidRegisters::ZERO
                    }
                })
                .unwrap();
                assert_eq!(table.out_of_range, CpuidOutOfRange::HighestBasicLeaf);
                for subleaf in 0..=255 {
                    assert_eq!(
                        table.query(leaf, subleaf),
                        topology(subleaf),
                        "leaf {leaf:#x}, terminator {terminator}, subleaf {subleaf}"
                    );
                    assert_eq!(table.query(leaf + 1, subleaf), topology(subleaf));
                }
                // Only the first invalid index is probed; the rest are derived.
                assert_eq!(
                    calls,
                    std::iter::once(0) // Out-of-range-policy comparison.
                        .chain(0..=terminator + 1)
                        .collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn synthesized_topology_apic_id_comes_from_the_terminator() {
        for leaf in [0xb, 0x1f] {
            let snapshot = snapshot_leaf(
                &mut |_, subleaf| match subleaf {
                    0 | 1 => regs(1, 2, 0x100 | subleaf, 0x1234),
                    2 => regs(0, 0, 2, 0x1234),
                    // Simulate migration before the extra invalid-subleaf probe.
                    _ => regs(0, 0, subleaf, 0x5678),
                },
                leaf,
            )
            .unwrap();
            let CpuidLeaf::Indexed { subleaves, .. } = snapshot else {
                panic!("not indexed")
            };
            for subleaf in 3..=255 {
                assert_eq!(subleaves[&subleaf], regs(0, 0, subleaf, 0x1234));
            }
        }
    }

    #[test]
    fn absent_topology_and_other_indexed_leaves_keep_fixed_invalid_replies() {
        for leaf in [0xb, 0x1f, 4, 7, 0xd, 0x8000_001d] {
            let probe = |subleaf| match (leaf, subleaf) {
                (4 | 0x8000_001d, 0) => regs(1, 63, 127, 0),
                (7, 0) => regs(1, 0x1234, 0, 0),
                (7, 1) => regs(0, 0x5678, 0, 0),
                (0xd, 0) => regs(1 << 5, 512, 1024, 0),
                (0xd, 5) => regs(256, 512, 0, 0),
                _ => CpuidRegisters::ZERO,
            };
            let mut table = CpuidTable::new(CpuidOutOfRange::HighestBasicLeaf);
            table
                .leaves
                .insert(0, CpuidLeaf::Constant(regs(leaf, 0, 0, 0)));
            table
                .leaves
                .insert(leaf, snapshot_leaf(&mut |_, sub| probe(sub), leaf).unwrap());
            for subleaf in [6, 63, 64, 99, 255, 256, u32::MAX] {
                assert_eq!(
                    table.query(leaf, subleaf),
                    probe(subleaf),
                    "leaf {leaf:#x}, subleaf {subleaf}"
                );
            }
            // Preserve populated entries and sparse xstate holes too.
            for subleaf in 0..6 {
                assert_eq!(table.query(leaf, subleaf), probe(subleaf));
            }
        }
    }

    #[test]
    fn indexed_enumeration_uses_types_maxima_and_sparse_bitmaps() {
        for leaf in [
            4,
            0x8000_001d,
            0xb,
            0x1f,
            0x12,
            7,
            0x14,
            0x17,
            0x18,
            0xf,
            0x10,
            0x8000_0020,
            0xd,
        ] {
            let last = match leaf {
                0xd => 35,
                0x12 => 3,
                _ => 2,
            };
            let mut calls = Vec::new();
            let mut probe = |input_leaf, subleaf| {
                assert_eq!(input_leaf, leaf);
                calls.push(subleaf);
                // The invalid reply deliberately differs from the terminator.
                if subleaf > last {
                    return regs(0, 0, 0, 0xbeef);
                }
                match (leaf, subleaf) {
                    (4 | 0x8000_001d, 0..=1) => regs(1, 0, 0, 0),
                    (0xb | 0x1f, 0..=1) => regs(0, 1, 0x100, 0),
                    (0x12, 0 | 2) => regs(1, 0, 0, 0),
                    (7 | 0x14 | 0x17 | 0x18, 0) => regs(2, 0, 0, 0),
                    (0xf, 0) => regs(0, 0, 0, 1 << 2),
                    (0x10 | 0x8000_0020, 0) => regs(0, 1 << 2, 0, 0),
                    (0xd, 0) => regs((1 << 2) | (1 << 5), 0, 0, 1 << 3),
                    (0xd, 1) => regs(0, 0, 1 << 9, 0),
                    // Holes before later populated entries cannot terminate enumeration.
                    (0xd, 5 | 9 | 35) => regs(256, 512, 0, 0),
                    (7 | 0x14 | 0x17 | 0x18 | 0xf | 0x10 | 0x8000_0020, 2) => regs(123, 456, 0, 0),
                    _ => CpuidRegisters::ZERO,
                }
            };
            let snapshot = snapshot_leaf(&mut probe, leaf).unwrap();
            let CpuidLeaf::Indexed {
                subleaves,
                invalid_subleaf,
            } = snapshot
            else {
                panic!("not indexed");
            };
            assert_eq!(subleaves.len(), last as usize + 1, "leaf {leaf:#x}");
            assert_eq!(invalid_subleaf, regs(0, 0, 0, 0xbeef));
            assert_eq!(calls.last(), Some(&(last + 1)));
            assert!(calls.iter().all(|&index| index <= last + 1));
            if leaf == 0xd {
                assert_eq!(subleaves[&3], CpuidRegisters::ZERO);
                assert_eq!(subleaves[&35].eax, 256);
                assert_eq!(calls.iter().filter(|&&index| index == 1).count(), 1);
            }
        }
    }

    #[test]
    fn enumerations_are_bounded_without_silent_truncation() {
        for leaf in [4, 0xb, 0x12, 0x8000_001d] {
            let mut calls = 0;
            assert_eq!(
                snapshot_leaf(
                    &mut |_, _| {
                        calls += 1;
                        regs(1, 1, 0x100, 0)
                    },
                    leaf
                ),
                Err(22)
            );
            assert_eq!(calls, 64);
        }
        for leaf in [7, 0x14, 0x17, 0x18] {
            assert!(snapshot_leaf(&mut |_, _| regs(63, 0, 0, 0), leaf).is_ok());
            assert_eq!(snapshot_leaf(&mut |_, _| regs(64, 0, 0, 0), leaf), Err(22));
        }
        // Bit 63 is an actual xstate component, not a count or terminator.
        let result = snapshot_leaf(
            &mut |_, sub| {
                if sub == 0 {
                    regs(0, 0, 0, 1 << 31)
                } else {
                    CpuidRegisters::ZERO
                }
            },
            0xd,
        )
        .unwrap();
        let CpuidLeaf::Indexed { subleaves, .. } = result else {
            panic!("not indexed")
        };
        assert_eq!(subleaves.len(), 64);
    }

    fn fake_host(leaf: u32, subleaf: u32) -> CpuidRegisters {
        match (leaf, subleaf) {
            (0, _) => regs(7, 0x1234, 0, 0),
            (1, _) => regs(0, 0, 1 << 31, 0),
            (7, 0) => regs(1, 0, 0, 0),
            (7, 1) => regs(0, 0x4567, 0, 0),
            (7, _) => regs(0, 0, 0, 0x9876),
            (0x8000_0000, _) => regs(0x8000_0001, 0, 0, 0),
            (0x8000_0001, _) => regs(0x1111, 0, 0, 0),
            (0x4000_0000, _) => regs(0x4000_0001, 1, 2, 3),
            (0x4000_0001, _) => regs(123, 456, 789, 0),
            _ => CpuidRegisters::ZERO,
        }
    }

    #[test]
    fn ranges_subleaf_fallback_and_fixed_out_of_range_are_snapshotted() {
        let table = cpuid_table(fake_host).unwrap();
        assert_eq!(table.query(0, 19), fake_host(0, 0)); // Constant leaf ignores ECX.
        assert_eq!(table.query(7, 1), fake_host(7, 1));
        assert_eq!(table.query(7, 99), fake_host(7, 2));
        assert_eq!(table.query(0x8000_0001, 0), fake_host(0x8000_0001, 0));
        assert_eq!(table.query(0x4000_0001, 0), fake_host(0x4000_0001, 0));
        assert_eq!(
            table.out_of_range,
            CpuidOutOfRange::Fixed(CpuidRegisters::ZERO)
        );
        for leaf in [8, 0x4000_0002, 0x8000_0002] {
            assert_eq!(table.query(leaf, 0), CpuidRegisters::ZERO);
        }
    }

    #[test]
    fn highest_basic_redirect_retains_subleaf_and_software_range_is_conditional() {
        let table = cpuid_table(|leaf, sub| {
            if leaf == 8 {
                fake_host(7, sub)
            } else {
                fake_host(leaf, sub)
            }
        })
        .unwrap();
        assert_eq!(table.out_of_range, CpuidOutOfRange::HighestBasicLeaf);
        assert_eq!(table.query(8, 1), fake_host(7, 1));
        for mode in 0..3 {
            let table = cpuid_table(|leaf, sub| match (mode, leaf) {
                (0, 1) => CpuidRegisters::ZERO,           // Hypervisor bit absent.
                (1, 0x4000_0000) => CpuidRegisters::ZERO, // No software answer.
                (2, 0x4000_0000) => regs(0x5000_0000, 0, 0, 0), // Wrong range.
                _ => fake_host(leaf, sub),
            })
            .unwrap();
            assert!(!table.leaves.contains_key(&0x4000_0000));
        }
    }

    #[test]
    fn tsc_and_optional_instruction_paths_follow_advertised_host_features() {
        let features = HostFeatures::detect(|leaf, _| match leaf {
            0 => regs(7, 0, 0, 0),
            1 => regs(0, 0, (1 << 26) | (1 << 27) | (1 << 30), 0),
            7 => regs(0, 1 << 18, 0, 0),
            0x8000_0000 => regs(0x8000_0001, 0, 0, 0),
            0x8000_0001 => regs(0, 0, 0, 1 << 27),
            _ => panic!("unexpected feature leaf"),
        });
        assert_eq!(features.tsc, TscRead::Rdtscp);
        assert!(features.rdrand && features.rdseed && features.xgetbv);
        let features = HostFeatures::detect(|leaf, _| {
            assert!(leaf == 0 || leaf == 0x8000_0000);
            CpuidRegisters::ZERO
        });
        assert_eq!(features.tsc, TscRead::LfenceRdtsc);
        assert!(!features.rdrand && !features.rdseed && !features.xgetbv);
        for ecx in [1 << 26, 1 << 27] {
            assert!(
                !HostFeatures::detect(|leaf, _| match leaf {
                    0 => regs(1, 0, 0, 0),
                    1 => regs(0, 0, ecx, 0),
                    _ => CpuidRegisters::ZERO,
                })
                .xgetbv
            );
        }
    }
}
