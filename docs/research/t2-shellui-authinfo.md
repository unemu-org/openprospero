# T2 — ShellUI measured process identity

2026-10-25; `t2/shellui-auth`, based on main `144a15e`. No retail kernel
was read, no console was contacted, and no original firmware was launched.

## Evidence and scope

**MEASURED, supplied retail fixture:**
[`t2_authinfo_shellui.expected`](../../tests/experiments/t2_authinfo_shellui.expected)
records the running retail `SceShellUI`, pid 195. Its successful 587 record
provides these policy fields; successful 610 returns **ptype 2** (`failed 0`,
so 2 is a result, not errno). The read-only
[`t2_authinfo_shellui.c`](../../tests/experiments/t2_authinfo_shellui.c)
probe finds the process through kern.proc and queries 587/610 by pid.

| Offset / policy field | Measured u64 |
| --- | --- |
| +0x00 authid | `0x380000000000000f` |
| +0x08 caps[0] | `0x40001c0000000000` |
| +0x10 caps[1] | `0x850000000000ff00` |
| +0x18 caps[2] | `0x0` |
| +0x20 caps[3] | `0x0` |
| +0x28 attrs[0] | `0x4000400080000000` |
| +0x30 attrs[1] | `0x8000000000000000` |
| +0x38 attrs[2] | `0x0400000000000001` |
| +0x40 attrs[3] | `0xf0000000ffff4000` |

**READ:** [r61](t2-diag-r61.md) identifies the executed application as
`/system_ex/app/NPXS20001/eboot.bin`. Its title runtime lacks
`sceKernelGetHwSerialNumber`; `libkernel_sys` supplies that export. ShellUI
previously had no authinfo policy entry. [Sandbox preparation](t2-sandbox-path.md)
describes the firmware's app0 nullfs view under
`/mnt/sandbox/NPXS20001_<nnn>` and the child's inner chroot followed by
exec of `/app0/eboot.bin`.

**ASSUMED compatibility policy:** identify ShellUI by the exact backing path
`/system_ex/app/NPXS20001/eboot.bin` relative to the backing prison root.
This associates the observed process name with the firmware executable;
the retail probe itself does not measure a pathname. The entry cites both
`sce.uiauth SceShellUI pid 195 587` and `sce.uiauth SceShellUI pid 195 610`
through the existing `fixture:tests/experiments/t2_authinfo_shellui.expected#…`
source format. The comm alias is bound to this complete path, never to every
file named `eboot.bin`.

The fixture's +0x48..+0x80 words are opaque and outside this policy. The
checker validates all 17 offset records but compares only +0x00..+0x40.
No opaque tail is emitted into the generated header or the process reply;
the existing fill operation zeros the remainder of the 0x88-byte reply.
612 was not measured: `proc_type_flags` remains its default zero.

## Path and runtime selection

**READ, native implementation:** nullfs `null_vptocnp` wraps the lower parent
back into the view. The old vnode walk can therefore produce the transient
`/mnt/sandbox/…/app0/eboot.bin` policy path even though process chroot does
not change the prison root. Adding the backing-path entry alone would miss.

**ASSUMED implementation:** `sce_authinfo_policy` uses native
`VOP_GETLOWVNODE(..., FREAD)` on the executed vnode and the prison's
`pr_root`, then applies the existing exact path walk. Native nullfs resolves
stacked lower vnodes; the ordinary VOP returns the same referenced vnode.
Both returned references are released. Resolving the prison root as well
handles the lab's nullfs jail root. The walk still must reach that backing
root; resolution errors, missing lower vnodes and backing files outside it
receive the default title identity and a diagnostic. Inner chroot, argv,
comm, syscall-600 preparation and the randomized sandbox suffix do not
authorize a match. No pathname wildcard, title-ID prefix or basename rule
is introduced. The supervisor must protect the policy-bearing backing tree,
including `/system_ex`, just as it protects the existing `/system` entries.

**READ/ASSUMED:** the existing listed/system boundary sets `sp->title=false`
and selects `libkernel_sys.sprx` before 599; no loader predicate changes.
With the firmware launch word installed, this is selected inside
`/<word>/common/lib`. Policy ptype is 2 until an assigned budget supplies
the effective type, as for other profiles. This remains the compatibility
rule in [t2-libkernel-sys](t2-libkernel-sys.md), not a measured Sony loader
predicate on ptype or authinfo bits.

**ASSUMED, existing 607 rule:** file queries reuse exec profiles. Consequently
607 for ShellUI now returns this profile, with sandbox byte `attrs[2] & 0xff`
equal to 1. This is not a new retail 607 measurement; the guest file-profile
expectation is updated to make that consequence explicit.

## Validation

**MEASURED-HOST:** the production C harness covers nested backing vnodes,
a nullfs prison root, exact ShellUI identity, other eboot paths, an outside
backing file and lookup failures, including reference release. The production
dynamic-exec harness confirms the listed/system runtime boundary. Generator
tests check the supplied values, ptype, path-bound comm alias, policy drift
and exclusion of the opaque tail.

**MEASURED-VM:** `app_sandbox` stages only our synthetic executable at the
ShellUI backing path. A synthetic system launcher installs the firmware
word, creates app0/library/devfs views, calls 600/61, changes directory to
`/`, then execs `/app0/eboot.bin`. The child checks all policy words, zero
tail, reply canary and ptype 2. Its bound import, after 599, returns the
distinct cookie from our `libkernel_sys` double. The parent then remounts
the **same app0 destination** from `/system_ex/app/NPXS20002`, containing
the identical executable, and repeats the chroot/exec. That child must get
the default identity, ptype 0 and the title runtime's different cookie.
Both markers are required by the runner. The negative child also prepares
the ShellUI source with 600, proving preparation cannot confer its identity
on a different executed vnode.

Final validation (logs under `/private/tmp/op-shellui-authinfo/`):

- `TMPDIR=/private/tmp python3 -m unittest discover -s tests/orbis -p 'test_*.py'`:
  **609 tests, OK, five existing skips** (`host-tests.log`).
- Corresponding discovery in `tools/contracts`: **116 tests, OK**
  (`contract-tests.log`). Existing ResourceWarnings remain.
- `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls,
  34 structs, 10 binary policies and 11 fixture-backed profiles
  (`contracts-check.log`). `git diff --check`: **PASS**.
- All **43** Orbis module translation units compiled with the existing real
  kernel build flags and linked successfully (`module-build.log`,
  `module/compile.json`); no FreeBSD source or build patch edits.
- `TMPDIR=/private/tmp IMAGE=/private/tmp/op-shellui-authinfo/openprospero.qcow2
  QEMU=/private/tmp/op-shellui-authinfo/qemu-offline.py python3 tests/orbis/run.py
  --no-build --no-image --out /private/tmp/op-shellui-authinfo
  --only app_sandbox --only fs_sandbox_type --only authinfo`:
  **17/17 runner checks, 156 guest assertion lines, zero failures**,
  exit **5** (successful partial run, not a full merge gate). Both identity
  markers appear once in `results.log`; `console.log` ends in clean poweroff,
  with no panic. This uses the final module and synthetic executable.

| Final artifact | SHA-256 |
| --- | --- |
| Orbis module | `92773261407df8abb91bdbe02d8875b929824ba11f8c4970b45f2f34bf959c9d` |
| Synthetic dynamic executable | `2e6ec3e8047861d5b39c5bcc89e94445c3ce03e73ddeb1b5bf71374d4b213cd0` |

The base raw disk was read-only backing for a disposable qcow2 overlay;
networking was disabled. Payload staging, synthetic build intermediates and
scratch disk images were deleted after shutdown. Logs and the compiled module
remain in the scratch directory. Changes are uncommitted. No `bd`, commit,
push or sync commands were run; tools/pins, tools/build/patches, freebsd-src,
docs/architecture and docs/adr are unchanged.

## S24 re-run (r62, 2026-10-25)

Run `obj/s24/runs/r62`, image from branch commit 38bad14, 300 s. SysCore launches NPXS20001 three
times (pids 1080, 1213, 1399), as in r61. MEASURED: the r61 refusal of
`PgGve9EvhPE#Bp#B` (`sceKernelGetHwSerialNumber`) no longer appears, so the system runtime now
provides the libkernel imports. Each launch stops at the next relocation:
`unsupported unresolved-data: eboot: PDD7gmqbnKE#V#R relocation type 1`, then signal 10. Library
`V` = 21 (libSceNpSns) and module `R` = 17 (libSceNpManager) match the second loader barrier
predicted in `docs/research/t2-diag-r61.md` E4: the sibling provider `libSceNpSns.sprx` shares the
module identity of `libSceNpManager.sprx` and is never discovered. That is the next task.

## Redacted tail words

The retail record has two nonzero words at +0x48 and +0x50. They may identify the console, so the
fixture stores them as `redacted`. They are outside the policy and are never compared.
