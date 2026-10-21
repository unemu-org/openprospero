# T2 — appinfo writes through sysctl 202 (op-mol.16)

2026-10-22. Implementation on `t2/appinfo-write`. No console access or new
console measurement. No Sony code or binary data is included here.

## Question

What does SysCore write to `kern.proc.appinfo.<pid>` while spawning services,
and which callers should be allowed to replace the process-owned record?
S24 r16 reaches the write after a successful `rfork(0x1030)` but receives
`EPERM`. This change implements that write without interpreting the blob.

## Evidence

**READ, orbdata at `contracts/orbdata.lock`**
(`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`; chapter 11):

- `measured/ps4/libkernel/core.json#functions.CkomU+GYCQ8` identifies the
  setter and its route to syscall 202; `other_images.libkernel_sys.sprx`
  relates the system variant. The record is not a measurement of permissions.
- `measured/ps4/libkernel/kernel.json#kernel.calls.found[222]` records the
  setter's sysctl call, four-component MIB, and unresolved pid argument.
  It does not establish all six sysctl argument values.
- `external/ps4libdoc/system/sys/SceSysCore.elf.json`, the
  `libraries` entry for `module=libkernel`, `library=libkernel`,
  `export=false`, symbol `CkomU+GYCQ8`, records the importer. A search of
  all JSON records under `external/ps4libdoc/` at the lock finds no other
  importer of this NID. The corresponding `libkernel.sprx.json`,
  `libkernel_sys.sprx.json`, and `libkernel_web.sprx.json` under
  `external/ps4libdoc/system/common/lib/` record exports, not callers.
  This imported corpus has firmware ranges through 9.00: it is neither a
  complete title corpus nor a measurement of a PS4 11.00 kernel check.

**READ, PS4 11.00 images**, as in
[m3-authinfo section 5.4](m3-authinfo.md#54-appinfo-kernprocappinfo-0x48-b)
and [S23 section 3](s23-syscore-boot.md#3-mechanisms-and-file-tree-with-error-tolerance):

- `libkernel.sprx` setter at `0x1e0f0`, sysctl call at `0x1e13e`:
  `{1,14,35,pid}`, `namelen=4`, `old=NULL`, `oldlenp=NULL`, `new` is
  the setter's caller-supplied buffer, `newlen=0x48`. It writes only; it
  does not request an old value. The wrapper rejects a NULL buffer before
  issuing the syscall. Raw syscall NULL-buffer behavior is our assumption.
- SysCore calls the setter in the spawn path at `+0x225c`, after getting
  the child's own pid at `+0x2250`; the other spawn path has a setter call
  at `+0x17234`. “SysCore writes the child's appinfo” describes the image
  and target, and does not establish that the parent executes the write.
- A dynamic-symbol-table scan of the 541 Sony dynamic ELF images in the
  local 11.00 firmware dump finds the same single static importer, SysCore,
  and three exporting libkernel variants. It cannot exclude dynamic lookup,
  direct sysctl calls, or titles absent from the dump.

**MEASURED, OpenProspero VM, not console:**
`$MAKEOBJDIRPREFIX/s24/runs/r16-fork/trace.txt`, lines 708–760
(`MAKEOBJDIRPREFIX=/Users/mikolajmikolajczyk/src/orbkit-dev/obj`), as reported
in [S24 r16](t2-fork-exec-wait.md#s24-re-run-r16-supervisor): children 1296
and 1297 issue the MIB write targeting 1296 and 1297 respectively, and get
errno 1. Both old-value arguments are zero in the trace. The trace does
not capture the fifth/sixth arguments or new-buffer contents; its exact
new length comes from the static wrapper read, not this trace. Both writes
occur before exec while still running the SysCore image in the shared VM.

**MEASURED, console read only:** S05 V2 establishes the 72-byte read size;
see [m3-sysctl-sony](m3-sysctl-sony.md#appinfo-lifetime-contents-and-access).
Neither S05 nor r16 measures console write acceptance, permission, error
precedence, or combined read/write behavior.

## Adopted rule

**ASSUMED, supervisor decision:** only a process with a listed/system
profile from `runtime/policies/authinfo.toml` may write, to itself or to
another visible Orbis process. A default/title process gets `EPERM` even
for its own pid. This uses the existing `sce_proc.title` boundary, under
its lock, rather than inventing an authinfo bit or a numerical ptype
predicate. A SysCore child inherits this identity through fork (ADR-013).
There is no executable-name exception in the sysctl handler.

The write shape follows the **READ** setter; rejection rules are
**ASSUMED**: a non-NULL `new` or nonzero `newlen` requests a write, whose
length must be exactly `SCE_APPINFO_SIZE` (0x48), otherwise `EINVAL`.
Then the writer profile is checked (`EPERM` for titles), then `copyin`
validates the input (`EFAULT` for NULL/inaccessible memory). No locks span
user memory access. A NULL `new` with zero length retains read semantics.

Target checks are the existing **ASSUMED** read policy: positive pid,
`pfind`, Sony sysvec, not `P_WEXIT`, `p_cansee`, and attached Sony state.
Missing/nonpositive/non-Orbis/exiting/detached targets give `ESRCH`;
visibility errors pass through, including jail `ESRCH`. A state reference
is acquired under `PROC_LOCK` before dropping that lock. No native ABI's
`p_emuldata` is read as Sony state.

The handler snapshots the old bytes under `sp->lock` and copies them out
without locks. If requested, the old value uses the existing read rules;
a short/faulting old buffer prevents the write. It replaces all 72 bytes
under the target's **exclusive** `sp->lock`, then releases the reference.
The old snapshot and replacement are separate operations, not an atomic
exchange. Concurrent exec/exit cannot free the held state; a detached old
image's state cannot become the new image's state. Exec still creates a
zero record, and the blob never changes authinfo, ptype, or privileges.
Combined read/write semantics and their error ordering are **ASSUMED**;
the observed setter does not use them.

The Sony MIB is intercepted before native write dispatch, including
malformed subtree shapes, so it cannot become a FreeBSD `KERN_PROC_ENV`
write. Existing read bytes, lengths, errors, and metadata are retained,
including the existing `CTLFLAG_RD` metadata: no console write flags are
inferred. Syscall 202 stays `partial`; its orbdata fact and read-test
anchor remain unchanged. There is no sysctl-MIB contract schema to extend.

## Jail and lifetime boundary

Chapter 03's native sysctl-write rule remains in force: every Sony image
runs in a jail, and other writes still reach `sys___sysctl` with native
`CTLFLAG_PRISON`/`CTLFLAG_ANYBODY` checks. This Sony adapter registers no
native writable OID and changes only the selected visible process's Sony
record. `p_cansee` retains FreeBSD's prison visibility checks; a system
profile does not bypass them or grant `PRIV_SYSCTL_WRITE`.

The existing assumption that `/system` profiles are trustworthy requires
the supervisor's read-only system tree. The staging paths in the test image
deliberately exercise profile selection. Remaining jail isolation work is
P4 as in chapter 03; no global native sysctl is made writable here.

## Tests and checks

- `tests/orbis/test_sysctl_sony.py` executes the production adapter with
  process, lock, reference and user-copy doubles. New cases cover exact
  size and malformed MIBs, system self/other writes, title rejection
  including self, native/missing/exiting/detached targets, visibility
  `EPERM` and jail `ESRCH`, byte-for-byte readback, combined old/new values,
  and no mutation on input/output faults or short output. It checks lock
  and reference balance, exclusive replacement locking, no user copy under
  locks, and no native delegation for Sony appinfo. Existing read and
  metadata tests remain enabled.
- `tests/orbis/images/appinfo_write.c` is built with the existing
  `fork_child.S` trampoline and runs in the `authinfo` guest group. The
  unlisted/title run must fail its self write with `EPERM`. Staged at the
  listed SysCore path, it verifies system self write/readback and invalid
  lengths, then writes a waiting child's record. Both copying fork and
  `rfork(0x1030)` children read it back and successfully write their own
  record using inherited system identity; the parent's bytes stay intact.
  The shared-VM child has no descriptors, so its exit status carries the
  result. No Sony binary is used by the fixture.
- The host compilation check covers the adapter against real stable/15
  headers and the guest fixture with warnings as errors. The new guest
  image is also linked with the pinned toolchain locally. Guest execution
  is reserved for the supervisor; compilation is not a guest pass.

Local validation: `python3 tools/contracts/contracts.py check` and
`git diff --check` pass. With `PYTHONDONTWRITEBYTECODE=1`, unittest
discovery under `tools/contracts` passes 98 tests; discovery under
`tests/orbis` passes 340 tests with three existing fixture-dependent skips.
The focused adapter suite passes 17 tests, including real-header
compilation. The pinned LLVM toolchain builds and links the guest image.

Supervisor: build the kernel, run the full VM gate (including `sysctl`,
`authinfo`, fork and jail checks), then re-run S24 with trace of the new
buffer/length if desired. The independent deci-open failure remains out
of scope.

## Console question

Does a title's `kern.proc.appinfo.<self pid>` write fail with `EPERM`?
Also measure system-to-self versus system-to-child authorization, exact
size errors, combined old/new behavior, metadata flags and exec lifetime.
No console write behavior is claimed as measured by this change.

## S24 re-run r17 (supervisor)

MEASURED, run `r17-appinfo` (kernel and image from `a2ce001`, `--wait 60`): both SysCore spawns
(rfork `0x1030`) create children 1296 and 1297, and their appinfo write no longer fails: no
failing `sysctl` remains in either child. Each child then opens `/dev/deci_stdin`, gets `ENOENT`
and exits before `execve` (op-mol.17). SysCore itself already failed to open `/dev/console`
(`ENOENT`, twice) earlier in its start. `wait4` still returns `ECHILD`, and SysCore again ends
with `SIGBUS` (op-mol.15). Full gate on the same commit: PASS, 218 orbis checks.
