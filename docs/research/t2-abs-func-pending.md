# T2 absolute function imports (2026-10-25)

**MEASURED — retail:** [S25](../architecture/04-loader-dynlib.md), amendment
2026-10-25, and [TMPS10059 retail result](../../tests/experiments/npdeps-calibration/README.md#retail-result-2026-10-25):
R_X86_64_64 to a NpUtility function leaves NpUtility and its dependencies
unloaded at main; the slot is outside all providers. Its exact value is **OPEN**.
TMPS10056 measures arrival binding of pending imports in existing objects.
Applying that lifecycle to absolute function slots follows S25's amendment.

**IMPLEMENTED:** R_X86_64_64 and GLOB_DAT imports classified STT_FUNC bypass
object/TLS discovery. An explicit importer type wins; STT_NOTYPE can use the
matching NID's export type in a loaded, eligible provider with the declared
module/library identity. No file is opened to obtain a type, and no symbol
name is used as a heuristic. Unknown types remain conservative. Explicit
STT_OBJECT/STT_TLS and TLS relocation forms retain eager discovery and
unresolved-data refusal. Unresolved weak imports retain their refusal.

**ASSUMED:** pending absolute function values point directly to owned RX
thunks carrying the object's handle and private relocation ordinal. The
existing OPLT path logs lazy-miss and delivers SIGBUS on an early call. This
makes premature calls diagnosable without importing firmware code or guessing
retail's OPEN value. Pending thunks omit the addend; real R64 bindings apply
S+A, while GLOB_DAT uses S. Arrival and unload pin all affected private pages
before publication. Aligned slots retain atomic compare-and-swap; packed
unaligned absolute slots use byte copies, including across page boundaries.
Changed values observed before publication are preserved. Unaligned accesses
must be synchronized with load/unload by the caller: byte publication is not
atomic against concurrent user reads/writes. Initial resolved and pending
values use the existing `proc_writemem()` writer regardless of alignment.
The bounded slot metadata and thunks use the existing fork/free lifecycle.

**MEASURED — VM:** TMPS10059, unchanged staged eboot SHA-256
`a28a0b6790b2ce598aac3f4e27682b7fbd9274d19754f801d1a0a17dba99149f`,
ran via `tests/orbis/npdeps_calibration_guest.py` against a scratch image with
this worktree's rebuilt `orbis.ko` (SHA-256
`edfb04b8618296398c6f15e335365f0aabbdc4f51f201863b807fc9457c850de`).
Complete main-entry census: **eboot.bin, libkernel.sprx,
libSceLibcInternal.sprx, libSceSysmodule.sprx**. NpUtility is absent, its slot
is `other`; Net/NetCtl/Http/Ssl/Rtc are absent with resolver slots, and the
three runtime probes point to providers. These categories match retail.
This is direct-jexec kernel ABI calibration, not firmware launch acceptance.
Private artifacts: `/private/tmp/op-absfunc/calibration-vm/` (summary, manifest,
input hashes, PID-filtered diagnostics and serial/console logs).

**Validation:** 619 Orbis host tests and 117 contracts host tests pass;
`tools/contracts/contracts.py check` and `git diff --check` pass. All 44
Orbis module translation units compile with the real kernel flags and link.
The focused VM run passes **69/69 checks** (partial development gate,
exit 5 by design). The own guest fixtures cover R64/GLOB_DAT, R64 addends, existing-object
arrival, unload/reset/reload, early-call lazy-miss/SIGBUS, and eager OBJECT
loading/unload refusal. Existing sibling-library fixtures now use actual
OBJECT exports to exercise their data-pinning assertions. One scratch VM
disk was used in snapshot mode for both runs; its disk/rootfs images, ISO
media and installation tree were deleted. Logs and built modules remain
under `/private/tmp/op-absfunc/`.

**Review follow-up (2026-10-25):** removed the absolute FUNC alignment
refusal in both relocation-table passes and the pending path. Only JMP_SLOT
retains its existing alignment requirement. The late-binding transaction
pins up to two pages per slot before any publication, so a second-page fault
still leaves every slot unchanged and releases all earlier pins; it never
uses an unaligned atomic operation.

The executable and importer now contain a real packed `{ char tag;
int (*cb)(int, int); char tail; }`, aligned so the callback's R64 target is
1 modulo 8. Host inspection verifies its relocation type, offset and FUNC
symbol type. Guest checks call this pointer with a provider already present
and after pending arrival, and check adjacent sentinels through unload/reset
and reload. A copying fork inherits all four pending absolute slots in both
objects. The child loads the provider, verifies binding and calls its packed
pointer; a socket handshake holds the child with that provider loaded while
the parent verifies its own slots and module census are still pending.
The child then unloads, verifies reset, and exits; the parent checks again.
This directly exercises absolute-slot metadata and COW publication rather
than inferring coverage from a JMP_SLOT fork test.

**Review validation:** all 619 Orbis host tests pass (one skipped), including
inspection of the newly built packed fixture; all 117 contracts host tests
pass. The relocation harness covers pending/resolved unaligned R64 and
GLOB_DAT in JMPREL; the guest exercises packed R64 in RELA. The late-write
harness, under ASan/UBSan, covers in-page and split-page arrival/reset,
sentinel preservation, caller changes, and second-page pin failure rollback.
All 44 module translation units compile with the real kernel flags and link.
`tools/contracts/contracts.py check` and `git diff --check` pass.

The focused VM command was `IMAGE=/private/tmp/op-absfunc-review/openprospero.raw
python3 tests/orbis/run.py --out /private/tmp/op-absfunc-review/dynlib-vm
--no-build --no-image --typed --only dynlib`: **69/69 checks pass**, including
both S25 checks and the synchronized absolute-slot fork check. Exit 5 denotes
a successful partial run, not a full merge gate. The rebuilt guest module
SHA-256 is `b4faf69a0a73b8ca52e88506c651a9197c550ab5aa4ee635a0c68b6ca952cfba`;
the packed/fork executable is
`a16e15ed0a0be4348b426e2b298fb628a73ed5b59d98c896bfd6475e028d7b2a`.
One boot disk and its UFS intermediate (two image paths total) were used;
both images and the staging tree were deleted. Logs, manifests and built
fixtures/modules remain under `/private/tmp/op-absfunc-review/`.

## S24 re-run (r66, 2026-10-25)

Run `obj/s24/runs/r66`, branch commit before the unaligned-relocation follow-up. MEASURED: SysCore
launches ShellUI once (pid 1077) and it is not relaunched. libSceNpUtility is no longer loaded at
exec, and no lazy-miss or SIGBUS is logged. Its startup prints `SysPrxPreLoadStaticBlock`, `main : start`,
`InitializeFramework : start`, then `[PSM] PsmFramework::Initialize`, loads Mono, SysCore, Dipsw,
SystemService, AudioOut, Ajm and Audiodec (24 objects), and blocks in
`orbis_evf_wait(SceBootStatusFlags, 0x4, AND)`. Bit 0x4 is `SCE_BOOT_STAT_GNM_COMPOSITOR` (READ), set by
GnmCompositor after its own GPU|DISPLAY wait, which also stays blocked in r66. That is the next task.
