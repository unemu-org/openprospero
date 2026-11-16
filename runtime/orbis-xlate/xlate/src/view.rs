// SPDX-License-Identifier: BSD-2-Clause
//! Guest region bounds, independent of the host's sparse identity backing.

pub fn guest_regions(
    lo: u64,
    hi: u64,
    hole: (u64, u64),
    band: (u64, u64),
) -> Result<[(u64, u64); 3], u64> {
    // ARM's native image/stack and allocation band are wholly above the
    // guest's 47-bit identity view. Keep one full guest interval there;
    // zero-length tail slots retain this helper's fixed-size interface.
    if lo < hi && hi <= 1 << 47 && hi <= hole.0 && hole.0 < hole.1
        && hole.1 <= band.0 && band.0 < band.1 {
        return Ok([(lo, hi), (hi, hi), (hi, hi)]);
    }
    if !(lo < hole.0
        && hole.0 < hole.1
        && hole.1 <= band.0
        && band.0 < band.1
        && band.1 <= hi
        && hi <= 1 << 47)
    {
        return Err(22);
    }
    Ok([(lo, hole.0), (hole.1, band.0), (band.1, hi)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use x86jit_core::{
        AccessKind, Exit, InterpreterBackend, MemError, Prot, Reg, RegionKind, Vm, VmConfig,
    };

    #[test]
    fn split_view_preserves_top_and_excludes_both_gaps() {
        for hi in [0x7f000, 0x80000] {
            let regions =
                guest_regions(0x10000, hi, (0x20000, 0x30000), (0x50000, 0x60000)).unwrap();
            assert_eq!(
                regions,
                [(0x10000, 0x20000), (0x30000, 0x50000), (0x60000, hi)]
            );
            let mut vm = Vm::with_backend(VmConfig::flat(hi), Box::new(InterpreterBackend));
            for (lo, end) in regions {
                vm.map(lo, (end - lo) as usize, Prot::RWX, RegionKind::Ram)
                    .unwrap();
            }
            for (addr, mapped) in [
                (0xffff, false),
                (0x10000, true),
                (0x1ffff, true),
                (0x20000, false),
                (0x2ffff, false),
                (0x30000, true),
                (0x4ffff, true),
                (0x50000, false),
                (0x5ffff, false),
                (0x60000, true),
                (hi - 1, true),
                (hi, false),
            ] {
                let write = vm.write_bytes(addr, &[0xa5]);
                let mut byte = [0];
                let read = vm.read_bytes(addr, &mut byte);
                if mapped {
                    assert!(write.is_ok(), "write {addr:#x}: {write:?}");
                    assert!(read.is_ok(), "read {addr:#x}: {read:?}");
                    assert_eq!(byte, [0xa5]);
                } else {
                    assert!(
                        matches!(write, Err(MemError::Unmapped)),
                        "write {addr:#x}: {write:?}"
                    );
                    assert!(
                        matches!(read, Err(MemError::Unmapped)),
                        "read {addr:#x}: {read:?}"
                    );
                }
            }
            for gap in [0x20000u64, 0x50000] {
                // Our own movabs rax, target; jmp rax, exercising fetch after a branch.
                let mut code = vec![0x48, 0xb8];
                code.extend_from_slice(&gap.to_le_bytes());
                code.extend_from_slice(&[0xff, 0xe0]);
                vm.write_bytes(0x10000, &code).unwrap();
                let mut vcpu = vm.new_vcpu();
                vcpu.set_reg(Reg::Rip, 0x10000);
                assert!(matches!(vcpu.run(&vm, Some(10)),
                    Exit::UnmappedMemory { addr, access: AccessKind::Execute, .. } if addr == gap));
                assert_eq!(vcpu.reg(Reg::Rip), gap);
            }
        }
    }

    #[test]
    fn arm_host_ranges_above_guest_span_do_not_remove_guest_pages() {
        assert_eq!(guest_regions(0x10000, 1 << 47,
            (0x800000000000, 0x800010000000),
            (0x810000000000, 0x820000000000)),
            Ok([(0x10000, 1 << 47), (1 << 47, 1 << 47), (1 << 47, 1 << 47)]));
        assert_eq!(guest_regions(0x10000, 1 << 47,
            (0x800000000000, 0x820000000000),
            (0x810000000000, 0x830000000000)), Err(22));
    }

    #[test]
    fn real_bounds_and_invalid_layouts() {
        use xi_abi::*;
        for hi in [0x7fff_ffff_f000, 1 << 47] {
            assert_eq!(
                guest_regions(
                    0x10000,
                    hi,
                    (XI_AMD64_HOLE_LO, XI_AMD64_HOLE_HI),
                    (XI_AMD64_BAND_LO, XI_AMD64_BAND_HI)
                )
                .unwrap()[2]
                    .1,
                hi
            );
        }
        for (lo, hi, hole, band) in [
            (2, 10, (2, 3), (5, 6)),
            (1, 10, (3, 3), (5, 6)),
            (1, 10, (2, 6), (5, 7)),
            (1, 10, (2, 3), (6, 5)),
            (1, 5, (2, 3), (4, 6)),
            (1, (1 << 47) + 1, (2, 3), (4, 5)),
        ] {
            assert_eq!(guest_regions(lo, hi, hole, band), Err(22));
        }
        assert_eq!(
            guest_regions(1, 5, (2, 3), (3, 5)),
            Ok([(1, 2), (3, 3), (5, 5)])
        );
    }
}
