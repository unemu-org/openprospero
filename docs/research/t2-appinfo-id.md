# T2 — launch appId across exec (op-mol.70)

2026-10-25. Only decrypted 11.00 **userspace** modules and local orbdata
were inspected; no kernel image or console access. Addresses below are module
relative. Firmware root: `obj/ps4fw-11.00/11.00` outside the repository.

**READ — caller:** ShellUI `system_ex/app/NPXS20001/eboot.bin` +0x16f5d7
loads `"loginmgr"`; +0x16f5f7 calls `sceShellCoreUtilGetAppData` through
+0x7f6710 (NID `WISL-JH-6Ic`). Arguments are name, buffer, capacity 0x800,
and actual-length pointer. **No appId is supplied by LoginMgr.**
`libSceSystemService.sprx` +0xfb00 forwards to +0x15b60: synchronous
ShellCoreUtil method 0x23, two inputs (capacity, name), two outputs (data,
actual length), plus the separate method result.
The library's startup also caches its own appId from LNC `GetAppStatus`
0x30013 at +0x63df; that reply is derived from the same peer-PID appinfo
lookup ([S22](s22-ipmi.md)), rather than a different kernel id source.

**READ — receiver:** ShellCore dispatcher +0xd5fc0 selects +0xd6265 for
method 0x23, then +0xd4740 → +0x441740 → +0x441800. At +0x441850 the
session's virtual method +0x18 supplies its peer PID; +0x44185c calls
`_sceApplicationGetAppId(pid, out)`. At +0x44186f the returned id goes to
LNC +0x32e780 → +0x305c80 (`getAppTitleId`) → +0x32a560 (`findApp`).
The latter returns 0x80940004 when the registered app cannot be found.

**READ — kernel boundary:** `libSceSysCore.sprx` +0xf00 implements
`_sceApplicationGetAppId` (NID `e-ODUaoHXiY`): call `sceKernelGetAppInfo`,
then return the record's first u32 (+0xf2e). `libkernel.sprx` +0x1e060
gets, +0x1e0f0 sets the entire 0x48-byte record through syscall 202,
MIB `{1,14,35,pid}`. These are not separate get/set-appinfo syscalls.
Orbdata names: `external/ps4libdoc/system/common/lib/{libSceSysCore,libkernel}.sprx.json`;
setter provenance: [t2-appinfo-write](t2-appinfo-write.md).

**READ — producer:** SysCore's parent launch path copies its application id
from object+8 to appinfo+0 at +0x1713a / +0x17448, then sets the child's
record at +0x17234 / +0x1752e, before releasing the child to exec.
The service-spawn child also self-writes at +0x225c. See
[launch order](t2-app-spawn.md) for the application child callback.

**CONFIRMED IN CODE:** our sysctl stores and reads the correct target's
bytes; fork copies them independently. But `orbis_onexec_old` frees that
state, and `imgact_sce` previously installed a zero record. Capture the
opaque bytes before `exec_new_vmspace` and restore them into fresh Sony
state, as for sandbox launch identity. Native starts remain zero.
**INFERRED:** this explains the r74 LNC miss; the actual failing appId was
not captured. No claim of a successful ShellUI boot or console measurement.

**TRACE:** `sce: appinfo read|write caller ... target ... appId ... flags ... error ...`
prints kernel snapshots, capped at 64 reads and 64 writes per target/image.
It exposes the launch write, child's post-exec read, and ShellCore's peer-PID
lookup without decoding or answering the service protocol in the kernel.

**VALIDATION, host:** 633 Orbis tests pass (8 skips); 117 contract tests pass;
`tools/contracts/contracts.py check` and `git diff --check` pass. Exec lifecycle
runs under ASan/UBSan; the adapter suite also verifies trace values and caps.
Full kernel build succeeds with pinned sources/toolchains in `/private/tmp`.

**MEASURED, own VM:** the baseline module fails both new exec checks. The
updated boot-preloaded module passes `run.py --only authinfo --only sysctl`:
14/14, expected partial status 5. The launcher sets all 72 synthetic bytes for
both fork and rfork 0x1030; the child reads them after Sony exec, publishes a
different record, and its parent independently reads/acknowledges it while
retaining its own bytes. Logs show appId 0x60000201 surviving exec. Artifacts:
`/private/tmp/op-mol70/{fixed-vm.log,vm/results.log,vm/console.log}`. The private
image reuses staged base world, with rebuilt kernel/modules, current payloads
and command plan; relocated `installworld` could not reuse its old header links.
This is a focused check, not the full merge gate.

## S24 re-run (r75, 2026-10-25)

Run `obj/s24/runs/r75`. MEASURED: ShellUI no longer asserts in `initializeSystemAfterPsm`; the
LNC lookup by app id succeeds. The first ShellUI instance still spends ~57 s in PSM init (op-mol.71,
AV socket). Later in the run ShellCore's `SceLncIpcDispatch` thread dies with SIGBUS (self-sent,
trace ~100509) and SysCore starts its reboot path (`sceUmdReboot(0x4000)`), which waits for the
AV control server; that is the next task.
