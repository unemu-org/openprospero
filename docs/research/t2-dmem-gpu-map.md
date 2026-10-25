# T2 private GPU-only direct mapping — op-mol.66

## Evidence

**READ (supplied diagnosis):** GnmCompositor calls libkernel_sys's private
direct-memory wrapper, NID `qtHOLtFWq7Y`, offset `0x1a6b0`, mmap call at
`0x1a75c`. It always injects flag `0x800000`. The observed inputs are
`mmap(0xffc000000, 0x1000000, 0x30, 0x15800011, dmem0_fd, allocation)`;
allocation comes from `sceKernelAllocateDirectMemory(0, 0x500000000,
0x1000000, 0x200000, 10)`. Flags split into SHARED (`1`), FIXED (`0x10`),
private mode (`0x800000`) and alignment exponent 21 (`0x15000000`).
This records caller/wrapper behavior, not a console kernel experiment.

**READ (local source):** the adapter rejected the unrecognized private bit
before reaching dmem. Existing GPU protection translation removes `0x30`
from CPU protection and records those bits in `sce_mmap_attr.gpu_prot`.
References: [mmap bits](m3-mmap-bits.md), [dmem design](m3-dmem-design.md),
[T1 memory](t1-memory.md), and chapter 05.

## Compatibility policy

**ASSUMED:** accept the private mode only for a dmem file mapping; its retail
meaning is unknown. Consume it without assigning cache, placement, GPU-engine
or other semantics. Anonymous, guard, stack and non-dmem mappings still fail
EINVAL. `kern_mmap`'s file-check callback examines the actual held file's
cdev driver before `fo_mmap`; no pathname or second descriptor lookup can
race admission, and an invalid target cannot replace an occupied FIXED range.
Dmem allocation coverage, SHARED-only admission and offset checks still apply.

`0x30` produces native CPU `PROT_NONE` and GPU metadata `0x30`, without
changing allocation accounting, backing objects, replacement, unmap or release.
Alignment is the existing unsigned top-byte exponent translation: 21 passes
through as `MAP_ALIGNED(21)`. Non-FIXED placement honors 2 MiB alignment;
FIXED retains native fixed-address rules (no new alignment constraint).
Out-of-range exponents remain available for native EINVAL validation.

## Validation

Guest `dmem_gpu.c` (group `dmem`) reproduces the exact allocation and mapping,
checks CPU permissions through native kinfo, and runs independent CPU read
and write probes whose armed marker plus SIGBUS/SIGSEGV status are required.
It covers anonymous, regular-file, other-device and blockpool rejection,
FIXED replacement/NO_OVERWRITE, alignment, charged allocation after unmap,
unmap/release and live-alias revocation. VirtualQuery (572) is unimplemented;
no guest GPU query result is claimed. Host tests inspect GPU metadata and
object/allocation lifetime directly using the production adapter and driver.

**MEASURED-HOST (2026-10-25):** Orbis suite: 630 tests, OK, eight skips;
contract suite: 117 tests, OK. Final focused host reruns: 25 dmem and 38 runner
tests, OK. `python3 tools/contracts/contracts.py check` and `git diff --check`
pass. All 44 Orbis module translation units compiled and linked against the
existing kernel build headers/options. Guest fixtures compiled and validated.

**MEASURED-VM:** `tests/orbis/run.py --no-build --no-image --out
/private/tmp/op-dmemgpu --only dmem --only mempool`, with scratch IMAGE and
offline QEMU wrapper: **20/20 runner checks, 119 guest assertion lines, no
failures**, exit 5 (successful partial gate). Both CPU probes died with SIGBUS
(shell status 138); direct allocation, exact mapping, alignment, rejection,
unmap/release and live-alias revocation passed. Allocation-type leak count
remained zero. Clean poweroff, no panic. The initial fixture reused AVAILABLE's
INOUT search start; resetting each query fixed its capacity assertions. The
runner now counts an absent, never-used malloc type as zero in a valid vmstat
table, while missing output still fails.

Logs and compiled artifacts remain under `/private/tmp/op-dmemgpu/`. Only a
scratch qcow2 overlay and UFS payload were used (two scratch image paths);
both are deleted, along with staging. The shared base image was read-only
backing. No bd, commit, push, pin/patch, FreeBSD source, architecture or ADR
changes were made.

## S24 re-run (r69, 2026-10-25)

Run `obj/s24/runs/r69`. MEASURED: GnmCompositor's GPU-only direct mapping no longer fails; the
compositor proceeds to `sceGnmSysOpen`, whose `open("/dev/gc", O_RDWR)` fails `ENOENT`. It then
reports through mdbg_service and dies with SIGILL, as before. ShellUI still waits for 0x4.
