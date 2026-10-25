# T2 compiled SDK and fs_cleaner (op-mol.73)

**MEASURED:** S05 `s05_init_values.expected:9` gives four bytes for
`{1,14,36,pid}`. **MEASURED-VM (reported S24):** r75 trace 204482–204487,
`terminal.txt:1670`, records the native AUXV collision at libkernel +0x1b5a0.

**READ:** libkernel_sys 11.00 `sceKernelGetCompiledSdkVersion` (+0x1b4d3)
validates ProcParam's size >= 0x14, ORBI magic, and nonzero version, then reads
the u32 at +0x10. Previously the loader retained only the parameter address
and size; `kern.sdk_version` supplies the firmware constant 0x11008001.
`sce_image_open` now snapshots the validated executable word, and `sce_obj`
retains it for dynamic and plain static execs. Existing object copying/sharing
preserves it across fork; exec loads a fresh snapshot. Modules cannot replace
the executable's version.

**IMPLEMENTED:** Sony leaf 36 returns that u32 after the adjacent leaves'
Sony-sysvec, exit-state, and `p_cansee` checks. Missing/non-Sony targets return
ESRCH; visibility errors propagate. Reads copy at most the supplied length;
short slots return ENOMEM without overwriting the following byte. Writes and
malformed descendants cannot reach AUXV. Native callers retain AUXV.
**ASSUMED:** absent ProcParam means zero (unknown compiled SDK).
`kern.proc.sdk_version` is an adapter metadata name, not a measured Sony name.

**READ:** contracts/orbdata `f35563c2bf5f`, libkernel export `EARPL-r8jf0`,
identifies getfsstat as syscall **395**. Existing 396/397 contracts retain the
FreeBSD-11 statfs inheritance assumption. fs_cleaner independently confirms
stride 0x1d8 (472), f_fstypename +0x118 (280), and f_mntonname +0x180 (384).
FreeBSD 15's native record is 2344 bytes; its mount source/destination strings
are 1024 bytes each versus Orbis's 88. The adapter converts scalar fields,
sets the inherited 0x20030518 version, zeroes spare fields, and terminates
truncated strings. **ASSUMED:** unobserved fields retain the inherited ABI.
The upstream COMPAT11 helper divides capacity by `sizeof(ostatfs)` while
copying larger records; it is deliberately bypassed.

**IMPLEMENTED:** 395 calls `kern_getfsstat` with checked native capacity,
preserving jail/MAC filtering, fsid policy, and jail-relative path rewriting.
NULL queries count visible mounts; non-NULL buffers receive only whole records.
Negative/overflowing sizes and invalid modes fail EINVAL. Existing Sony jail
`enforce_statfs=2` exposes only its root mount as `/`.

**READ (userspace only):** decrypted 11.00 `system/sys/fs_cleaner.elf`, SHA256
`51e66d1dbfacdd00efe6c2e7aeb476b7b91cac347ac8310233ebd1139f35ffef`.
Main +0x80 lowers priority and opens/duplicates `/dev/console`; +0x10f counts
mounts with NOWAIT, allocates count*472, then fetches with WAIT at +0x150.
+0x190 selects exfatfs/pfs; nullfs is ignored. Callback +0x380 opens
`mountpoint/.`; both ioctl request slots (+0x4040/+0x4068) are zero in this
image, so the ioctl loops are skipped. After logging/freeing the list,
+0xfc calls NID `ku7D4q1Y9PI` (poll/209) with `(NULL,0,-1)`: indefinite sleep.
It keeps the spawned pid, with no periodic timer or IPC subscription. A returning poll checks the
zero-initialized +0x80b0 word and exits. It is expected to remain alive while
idle. Existing console, allocator, file calls, and native poll provide this
path; exfatfs/pfs maintenance is outside the currently exposed nullfs view.

**MEASURED-VM:** focused `sysctl` + `freebsd` run: 14/14 checks pass, including
distinct self/other compiled versions, invisible/native targets, guarded short
slots, native AUXV, and jail-filtered bounded 395 records. Artifacts:
`/tmp/t2-sdkfs-build/orbis/`, `focused.log`. Host: 636 tests, no failures (8 skips);
the production 395 harness covers every capacity 0..1417 plus faults/overflow.
Contracts check and `git diff --check` pass. Kernel modules compiled/linked
against existing pinned build headers; isolated image/artifacts live in /tmp.

**MEASURED-VM (original daemon):** an additional isolated boot mounted original
11.00 userspace libraries into the jail (libkernel_sys/libc SHA256s verified
inside it). Unmodified fs_cleaner pid 1043 executed 395 `(NULL,0,2)`, then
395 `(buf,472,1)`, then 209 `(NULL,0,-1)`. After three seconds it remained
alive, `ps` state `SNJ`, wait channel `select`; explicit cleanup killed it.
`daemon-vm.log` and `daemon-{console,results}.log` under the same /tmp directory
retain the evidence. No further dependency blocked idle operation.
`kern.proc.ptc` still logs unsupported during startup, nonfatally. The ordinary
test image's synthetic libc must be replaced/mounted with the original for
this probe. The 117 contract-tool tests also pass.

## S24 re-run (r76, 2026-10-25)

Run `obj/s24/runs/r76`. MEASURED: ShellCore no longer dies in `__stack_chk_fail`; fs_cleaner logs
`fs_clean(172) * cleaned mountpoints=0/1, files=0` and stays alive until the harness kills it.
SysCore's daemon watchdog still requests shutdown (`sceUmdReboot(0x4000)`), now because the UMD
process VdecProxy is missing (`UMD process 0x4b2(VdecProxy) not found`): VdecProxy and VencProxy
dump cores without `/dev/uvd` (op-mol.30).
