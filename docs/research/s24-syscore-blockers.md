# S24 — the original SceSysCore 11.00 in the VM: how far it gets and what stops it

Spike `op-mol.3` (target T2), branch `spike/s24`, base `main` at `fa1b002`, 2026-10-21.
Owner decision: run the Sony firmware early and record where it fails (as for the host app eboot in
[S98.17](s98-17-eboot-blockers.md) sections 19–21), instead of building every prerequisite of the
[S23](s23-syscore-boot.md) plan first.

Labels: **MEASURED** (seen in a VM run of this spike), **READ** (static reading of a local firmware
file, given as module+offset only, ADR-000), **ASSUMED**. No Sony bytes, dumps or decompiled code are
in this note or in the repository; the firmware and all run artifacts stay under
`~/src/orbkit-dev/obj` (ADR-012 item 4: reports, never binaries).

## 1. Result

**SysCore never reaches its own `main`.** It dies about 0.9 s after exec, inside the process start
of libkernel: Sysmodule's internal preload loads ~20 system libraries one by one (594 plus each
module's start function), and **any library whose start fails is fatal**: Sysmodule logs
`[Sysmodule(<pid>) 846] <lib> cannot be loaded (0x80020064)`, raises an exception through
`mdbg_service` op 3 with code `0xa0020104` and executes `ud2` (SIGILL, core dumped).
No child process, no IPMI call, no event flag and no SysCore-specific step of S23 §2 was reached.

Blockers in the order the process hits them (sections 4 and 5):

| # | What fails | Fatal for | Component | Size |
|---|---|---|---|---|
| 1 | sysctl name2oid `kern.rng_pseudo` → `ENOENT` | `libSceSsl2` start | Sony sysctl (202 adapter) | S + measurement |
| 2 | Sony semaphores 549–556 → `ENOSYS` | `libSceHttp2` start | sema (named kernel objects) | M |
| 3 | 113 `socketex` → `ENOSYS` (99 `netcontrol` too) | libSceNet init → `libSceHttp2` start | Sony networking syscalls | M–L |
| 4 | the loader always maps the game `libkernel.sprx` | SysCore's 29 libkernel_sys-only imports | loader / process profile | S |

Rows 1 and 2 were passed with spike-only kernel workarounds and row 4 with a driver workaround
(section 3); row 3 is where all runs end today. Everything after it is unknown from runs; section 6
lists what S23 predicts from there.

## 2. Setup and driver

- **Firmware:** the decrypted 11.00 dump `~/src/orbkit-dev/obj/ps4fw-11.00/11.00`, whole `system/`
  and `system_ex/` trees (1,752 files), staged as `/system` and `/system_ex` of a separate image.
  SHA-256 of the modules this note names (MEASURED):

  | File | SHA-256 |
  |---|---|
  | `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
  | `common/lib/libkernel.sprx` | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
  | `common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
  | `common/lib/libSceSysmodule.sprx` | `43c456e00b59b2bd1303023cbcb463f50c0647854b4837468f8fc6c290b55c23` |
  | `common/lib/libSceSsl2.sprx` | `d9b634ceede4051e9dc03aab8ea5b63122bde7a637e506d0dbcf7a1183e8d91e` |
  | `common/lib/libSceHttp2.sprx` | `e476214cf94b788ef3fc96963a2347aaf7744ddf79b3186650a3e80b489fff5f` |
  | `common/lib/libSceNet.sprx` | `43f8e3411acdcf5fe21f51aa770586a05e76471c9fc8200dd4422017e110a8ae` |

- **VM:** TCG, the default `tools/qemu/run.sh` machine (EPYC-Rome, 4 CPUs, 4 GiB), snapshot mode.
- **Driver (not part of the gate):** `tests/orbis/syscore_explore.py` with the guest script
  `tests/orbis/syscore_guest.sh`. `tools/check.sh` and `tests/orbis/run.py` never call them.

  ```sh
  tests/orbis/syscore_explore.py image [--kernel]     # stage firmware, (build.sh kernel,) mkimage
  tests/orbis/syscore_explore.py run --label r9 [--wait 60] [--workaround kernelsys ...]
  ```

  `image` hard-links the firmware into `<out>/extra` (default `<out>` = `$MAKEOBJDIRPREFIX/s24`) and
  builds `<out>/image` with `IMAGE_SIZE=8g`; it holds `$MAKEOBJDIRPREFIX/image.lock` in the format of
  `tools/check.sh` while building and waits while a check runs. The image has no test `/system`, so
  there is nothing to swap. `run` puts the guest script and its configuration on a small ISO
  (second virtio disk), boots, logs in, runs the script with its output on the result port, and
  splits it into `<out>/runs/<label>/{setup,final,stdout,klog,trace,cores,files}.txt`.
  The guest script starts the program with `jexec -d /tmp/s24w sony <prog>` as root, waits a bounded
  time, snapshots the jail's processes with `procstat -kk` at 3/10/30 s and at the end, then kills
  the jail's processes. DTrace records: every Orbis call that fails, with its entry arguments;
  `orbis:::nosys`; path/name arguments of open/stat/mkdir/shm/evf/namedobj/594 calls with results;
  the MIB and name of failed sysctls; semaphore calls (register arguments); `sce:::dynlib-map`
  (module bases, for module+offset); `proc:::` create/exec/exit/signal-send; `sce:::mdbg-out-text`;
  per-call counts. Cores are read with `procstat -v` and `lldb` (registers, backtrace).
- **Workarounds** are named in the run configuration and printed in `setup.txt`.

## 3. Workarounds used to see further

| Id | Kind | What | Hides blocker |
|---|---|---|---|
| W1 | spike-only kernel patch (not committed) | 202 name2oid `kern.rng_pseudo` answers with the MIB of native `kern.arandom` | 1 |
| W2 | spike-only kernel patch (not committed) | a minimal global counting semaphore for 549–556 (create/delete/open/close/wait with µs timeout/trywait/post/cancel), installed into `orbis_sysent` at module load; no per-jail namespace, no owner cleanup, semantics ASSUMED | 2 |
| W3 | driver (`--workaround kernelsys`) | copies `libkernel_sys.sprx` over `/system/common/lib/libkernel.sprx` in the snapshot image | 4 |

W1 and W2 were kept as an uncommitted patch outside the repository
(`$MAKEOBJDIRPREFIX/s24/workarounds-w1-w2.patch`) and reverted from the worktree; they are probes, not
proposals: the value of `kern.rng_pseudo` and the semaphore semantics are unmeasured. The driver also
has `console` (unhide `/dev/console` in the jail's devfs) and `userdirs` (create `/user/...`,
`/system_data/...`, `/data`); no run reached a point where they matter.

## 4. Runs

All runs: kernel `main` `fa1b002` (+W1 from run 5, +W2 from run 6; module obj per worktree), firmware
as above, SysCore started as root in the jail `sony` with cwd `/tmp/s24w`, no arguments.
The process gets the listed authinfo profile of `/system/sys/SceSysCore.elf` (process type 2).

### Runs 1–4: baseline — `libSceSsl2` start fails

MEASURED. Run 1's DTrace script did not compile (a `psinfo` member name); kernel log, stdout and the
core were complete. Runs 2–4 have the full trace (run 3 and 4 added sysctl names and 4-level MIBs).

- exec at ~0.18 s; the kernel maps `SceSysCore.elf` at `0x400000` and `libkernel.sprx`
  (handle 8193); 599 loads 23 DT_NEEDED modules (Ipmi, AudioIn/Out, Pad, Mbus, RegMgr, Rtc,
  Sysmodule, Keyboard, HidControl, Camera, AvSetting, Net, priv `libSceDipsw`, priv
  `libSceComposite`, Hmd, VideoOut, BluetoothHid, SysUtil, GnmDriver, priv `libSceGnmDriver_sys`,
  Usbd, plus LibcInternal).
- libc/libkernel init: namedobj 557 for the libc mutexes succeeds; `/dev/console` open fails
  `ENOENT` (the jail devfs hides it); then Sysmodule's preload through 594: Sysmodule, Fios2
  (+DiscMap), libc, Net, Ipmi, Mbus, RegMgr, Rtc, RazorCpu, AvSetting, VideoOut, AudioOut, AudioIn,
  Ajm, Pad, Camera, NetCtl, Http (+Ssl), **Ssl2**.
- `libSceSsl2` start: creates the named mutex `SceSslCtx`, then name2oid `kern.rng_pseudo` →
  `ENOENT` (runs 3/4: `sysctl name kern.rng_pseudo`). This name is not in the 202 adapter's lists
  and has no native node. Next: `mdbg_service(3, 0xa0020104)` → `ENOSYS`, SIGILL.
- Core (MEASURED): `rip` = libSceSysmodule+0x100b (`ud2`), caller libSceSysmodule+0x33d9,
  then libkernel+0x2a406 (process start, before `main`); `rbx` = `0x80020064`.
- READ, libSceSysmodule: +0x33ca logs "cannot be loaded", +0x33cf loads `0xa0020104` and calls
  +0x1000, which calls a libkernel import and then `ud2`. A failed preload is fatal by design.

Run 3 trace, selected lines in order (ms since the trace start; "…" is `1288 SceSysCore.elf`;
run 4 shows the same sequence 89 ms earlier):

```
  1053 … path dynlib_load_prx("/system/common/lib/libSceSsl2.sprx", 0x10000) = 0 errno 0
  1054 … path orbis_namedobj_create("SceSslCtx", 0x880001320) = 34 errno 0
  1054 … sysctl mib 0.3 len 2 = errno 2
  1054 … sysctl name kern.rng_pseudo
  1055 … fail orbis_mdbg_service(0x3, 0xffffffffa0020104, 0x0, 0x0) = -1 errno 78
  1056 … signal-send 4 to 1288 (SceSysCore.elf)
```

### Run 5 (+W1): `libSceHttp2` start needs semaphores

MEASURED. Ssl2 starts. The next preloaded module, `libSceHttp2`, creates the named mutex
`SceHttp2Lock`, then calls 549, 555, 553, 550 — all `ENOSYS` — and Sysmodule aborts the same way
(`libSceHttp2 cannot be loaded (0x80020064)`).

### Runs 6–7 (+W1, +W2): `libSceHttp2` still fails, without a failing syscall

MEASURED, run 7 (semaphore calls traced from registers): `549("SceHttp2PrxUnloadable", attr 1)`
returns id 1, `555(1, 1)`, `553(1, 1, NULL)` and `550(1)` succeed; then, with no failing syscall in
between, the fatal `mdbg_service` op 3 follows.

READ, explaining the silent failure:

- libSceHttp2 module start (entry +0x0 runs the constructors and jumps to +0x150d0): mutex setup,
  an internal init at +0x4770 (the semaphore exchange above), then +0x151e3 calls the PLT import
  NID `SF47kB2MNTo` (`sceNetEpollCreate` in orbdata `external/ps4libdoc/known-names.json`); a
  negative result is the start result.
- libSceNet `sceNetEpollCreate` (export +0x4740 → +0x7e70) returns `0x804101c8` without a syscall
  when the library's init flag (data +0x3c100) is 0.
- libSceNet init (+0x7c1 onwards) creates the `SceNet*Sync` mutexes (seen in the trace), sets the
  flag (+0x8c1), calls +0xa2a0 (`netcontrol(-1, 0x14, …)`, result ignored) and later the internal
  socket creation +0x71e0 (family 2, type 6); its failure takes the cleanup path that clears the
  flag (+0xa9a). In the trace these are the single `99` and `113` `ENOSYS` right after the
  `SceNet*Sync` mutexes. The init does not report the failure, so the first visible victim is the
  next library that uses the network: Http2.

### Run 8 (+W1, +W2, +W3): the system libkernel changes nothing on this path

MEASURED. `libkernel_sys` is mapped as handle 8193 (its module name is also `libkernel`, so all
bindings resolve to it), the process runs the same preload and fails at the same place
(`libSceHttp2 cannot be loaded`, core caller libkernel_sys+0x2af76). The preload list is therefore
not chosen by the libkernel variant; READ: it lives in libSceSysmodule (the module names are its
strings), and the hello601 title's list differs after Ssl2 (S98.17 §18: NpCommon, NpManager,
NpWebApi, SaveData, SystemService instead of Http2), so it depends on the process.

## 5. Ordered blocker list

"Order" is the order a start hits them; rows 5–10 are the next ones S23 predicts once the preload
completes (not measured here). Sizes: S < 1 day, M 2–5 days, L more than a week, each with tests.

1. **Sysctl `kern.rng_pseudo`.** Evidence: run 3/4 trace, libSceSsl2 start fails right after it,
   and the fault stack. Component: Sony sysctl (202 adapter; `docs/research/m3-sysctl-sony.md`).
   Needs a PS4 11.00 measurement of the MIB, type, width and value semantics before an
   implementation (ADR-010: no invented value). Size S plus one console measurement.
2. **Sony semaphores 549–556.** Evidence: run 5 (four `ENOSYS`, then the fatal path); W2 gets past
   it. Component: sema, the counterpart of the event flags in `sce_evf.c` (named objects, per-jail
   scope as in chapter 08, waits with µs timeout and `EINTR`, cancel, delete with waiters, open by
   name). S23 already lists `SceSysCoreProcSpawnSema`, `SceTraceMemorySem`,
   `SceSysCoreProcSema`, `SceSysCoreEventSemaphore` for later stages. Size M.
3. **Sony networking init (113 `socketex`, 99 `netcontrol`) and the epoll family.** Evidence: run
   6–8 and the READ chain in section 4. Component: Sony networking syscalls (chapter 07/08
   transport question; S98.17 already lists 97/99/113 on the title path). After `socketex`, Http2's
   start calls `sceNetEpollCreate`, whose own syscall is not yet identified. Size M–L.
4. **libkernel variant for system processes.** Evidence: the loader maps `SCE_LIBKERNEL_PATH`
   (`/system/common/lib/libkernel.sprx`) for every Sony exec (`imgact_sce.c`); MEASURED by a local
   comparison of export tables: 29 of SysCore's 390 libkernel imports (22 of ShellCore's) are
   exported only by `libkernel_sys.sprx`, among them the budget/suspend wrappers named in S23
   (`BVafm-M0GNw` → 568, `OX9wtyjVAJY` → 609, `5ifAYsFspMM` → 614). With the game libkernel they
   stay unresolved (`0xeffffffe…` slots, `m2-unresolved-imports.md`) and fault when called.
   Component: loader plus the process profile (the authinfo policy could name the variant). Size S.
   Follow-up `op-mol.6`: [T2 libkernel_sys](t2-libkernel-sys.md) selects the system runtime for
   listed system profiles, with host checks and a guest regression in the normal gate. All
   29/22 missing providers match statically; an updated S24 runtime trace and the full VM/title
   gate remain pending outside the implementation sandbox. Sony's exact exec selector remains
   a console question, distinct from the implemented profile assumption.
5. **Process identity for the preload and libraries: 612 `get_proc_type_info` and 532
   `regmgr_call`.** Evidence: 612 is called 7 times and 532 5 times before any fatal error, all
   `ENOSYS`, all tolerated so far. ASSUMED: they steer what libraries and Sysmodule do for a system
   process (the preload list differs between SysCore and a title). Component: identity (S16/authinfo)
   and RegMgr. Size: 612 S after a measurement; RegMgr M (S23 §3: SysCore's start keys).
6. **Rest of the preload list (unknown).** After Http2 more libraries may follow; each start
   failure is fatal. Component: whatever they need. Size unknown; one re-run after 1–3.
7. **Budgets 568/569/571/609 and SysCore `main`'s first steps** (S23 §2 step 3: GetBudget,
   `SceBootStatusFlags` open — producer unknown, `SceTraceMemorySem`). Size M.
8. **Jail file tree and devices** (S23 §3, observed partly here): `/dev/console` is hidden by
   devfs ruleset 100 (libc's open fails `ENOENT`; S23: the spawned child exits without it), no
   `/user`, `/system_data`, `/data`; 378 `nmount` is missing. Component: supervisor tree
   (op-gf6.20) and devfs rules. Size S–M.
9. **Spawn of ShellCore and helpers:** 251 `rfork`, 59 `execve`, 7 `wait4` are `missing` in the
   contract; kqueue `EVFILT_PROC` with Sony flags. Size M.
10. **SysCore's own servers and Mbus:** IPMI server side (`SceSysCoreApp`, `SceSysCoreApp2`,
    `SceMbusIpc` through 622), `/dev/mbus`, the boot-flag producer and AvSetting's bit `0x400`.
    Size L.

**Failures on the path that were tolerated** (MEASURED, not blockers today): `/dev/dipsw` (13
opens; `isDevelopmentMode dipsw open failed`), `/dev/camera`, `/dev/hmd_cmd`, `/dev/gc` (Gnm then
issues four ioctls on fd 0 → `ENOTTY`; `Get CU Mask Fails`), `/dev/notification0/1` (then
`write(-1)` → `EBADF`), 653 `blockpool_open`, 605, `kern.proc.ptc` and `vm.ps4dev.trcmem_total`
(`ENOENT`), sysctl `{1,14,44,pid}` (`ENOTTY`, native `KERN_PROC_SIGFASTBLK`), `mprotect` with prot
bit `0x10` (`EINVAL`, as in S98.17 run 15), `shm_open` `ENOENT`, and `mdbg_service` op 3 itself
(`ENOSYS`; the process aborts with `ud2` right after it anyway).

## 6. What changes in the S23 plan

- **A new first stage before S23 step 4:** "a system process completes its libkernel start",
  i.e. libkernel_sys is selected and Sysmodule's internal preload completes. S23 step 2 named the
  libkernel variant; it did not foresee that the preload runs ~20 library starts, each fatal on
  failure, before `main`. That stage pulls **semaphores, a Sony sysctl and Sony networking** ahead
  of everything SysCore-specific (flags, budgets, IPMI servers, spawn).
- **Semaphores move from S23 step 3 ("verify separately") to the very first prerequisite**, before
  SysCore's own `SceTraceMemorySem`.
- **Networking becomes a SysCore prerequisite.** S23 §5 treated hardware and helper processes as
  candidates for omission; library starts cannot be omitted the same way: there is no tolerance at
  the Sysmodule level, so "omit by error branch" only applies after `main`.
- **The PID 1 question (S23 §6) stays open:** `main` never ran, so nothing about init, PID, or
  `tentativeppid` was observed.
- **Method:** the early-run approach works here as it did for the eboot. Each run costs ~3 minutes
  (image ~2.5 minutes when the kernel changes), and each run named the next blocker exactly. The next
  re-run is worth doing after blockers 1–3 have real implementations (and 4 is fixed in the loader),
  to read the rest of the preload list and SysCore's first steps in `main`.

## 7. Limits

- The trace shows only syscalls, kernel log lines, Sony debug text and module maps; library-internal
  reasons (row 3) come from READ, not a user-space trace. Entry arguments of `missing` syscalls are
  not decoded by systrace (shown as zeros); semaphore arguments were read from registers.
- W1/W2 are probes with unmeasured semantics; what happens after them could differ with correct
  implementations (for example Ssl2 may later need a different `kern.rng_pseudo` value).
- Runs were in TCG with the jail of step 1b (nullfs of `/`, devfs ruleset 100), not the supervisor
  tree of op-gf6.20.
- No console run: the list of libraries Sysmodule preloads for SysCore on a PS4 is not measured.

## 8. Re-run 2026-10-21 (op-mol.7): after rows 1–4 were implemented

Branch `spike/s24-rerun`, kernel and image built from `bc04ce5` (on `main` `611933d`): with
`kern.rng_pseudo` (op-mol.4), semaphores 549–556 (op-gf6.18), libSceNet init 99/113/114/141
(op-mol.5) and libkernel_sys for listed system processes (op-mol.6). Run **r9**, no workarounds,
`--wait 60`, otherwise the setup of section 2. Results stay in `$MAKEOBJDIRPREFIX/s24/runs/r9`.

### 8.1 Result

MEASURED. **SysCore still does not reach `main`.** It dies at ~1.36 s, again inside Sysmodule's
preload, now at the 23rd library: `libSceNpManager`.

- Rows 1–4 are passed on this path without workarounds: `libSceSsl2` and `libSceHttp2` start;
  `netcontrol`, `socketex` and `kqueueex` are called once each and none fails; no semaphore call
  fails; the system libkernel is selected by the loader (W3 not needed). 612
  `get_proc_type_info` is now answered (7 calls, none failing).
- Preload order (594 loads): Sysmodule, Fios2, libc, Net, Ipmi, Mbus, RegMgr, Rtc, RazorCpu,
  AvSetting, VideoOut, GnmDriver, AudioOut, AudioIn, Ajm, Pad, Camera, NetCtl, Http, Ssl2, Http2,
  **NpCommon, NpManager**. Loading NpManager also maps `libSceSystemService.sprx` and
  `libSceSysCore.sprx` as its dependencies.
- `libSceNpManager` start creates the named objects `SceNpManagerPrx`, `SceNpGlobalHeap`,
  `SceNpMgrPRX`, `SceNpMgrIpcClient`, `SceNpMgrIpcCCb`, `SceNpMgrIpcCReq`, `SceNpMgrIpcCEvCb` and
  the event flag `SceNpMgrIpcC00000509`, then makes an IPMI client:

```
  1360 … ipmi op 0x2 kid 0x0
  1360 … ipmi op 0x400 kid 0x1
  1360 … fail orbis_ipmimgr_call(0x400, 0x1, 0x7fffffffa22c, 0x7fffffffa208) = -1 errno 35
  1361 … ipmi op 0x310 kid 0x1
  1361 … fail orbis_ipmimgr_call(0x310, 0x1, 0x7fffffffa24c, 0x7fffffffa240) = -1 errno 57
  1361 … ipmi op 0x3 kid 0x1
  1364 … fail orbis_mdbg_service(0x3, 0xffffffffa0020104, 0x0, 0x0) = -1 errno 78
  1364 … signal-send 4 to 1289 (SceSysCore.elf)
```

  ("…" is `1289 SceSysCore.elf`.) Create (0x2) succeeds; connect (0x400) fails `EAGAIN` within
  ~1 ms: in `sce_ipmi.c` `ipmi_connect` waits for a server registered under the client's name
  until the caller's deadline, and none exists in the jail domain. Disconnect (0x310) then fails
  `ENOTCONN` and the client is destroyed (0x3). Sony debug output:

```
[NpMgrIpcCli   	] _sceNpManagerIpcClientCreateClient() IPMI::Client::connect failed. ret = 0x8002003c
[NpMgrSdkInit  	] sceNpManagerPrxStart() sceNpManagerIntInit failed. ret = 0x8002003c
[Sysmodule(1289) 846] libSceNpManager cannot be loaded (0x80020064)
```

  Then the fatal path of section 4 (`mdbg_service` op 3, `ud2`, SIGILL).
- The client's server name is not in the trace (the driver does not decode the op 0x2
  configuration).
- Tolerated on the way (as in section 5): `regmgr_call` op 0x19 → `ENOENT` ×5, sysctl
  `kern.proc.ptc` and `vm.ps4dev.trcmem_total` → `ENOENT`, `{1,14,44,pid}` → `ENOTTY`,
  `/dev/hmd_cmd` open, four Gnm ioctls on fd 0 → `ENOTTY`, `shm_open` → `ENOENT`, `write(-1)` →
  `EBADF` ×2, `workaround8849(0x78028a00)` → `EINVAL`.
- Not reached: SysCore `main`, budgets, the jail tree's writable paths, spawn.

### 8.2 Interpretation

ASSUMED, not verified (no static reading of the selection logic was done in this re-run).
SysCore's preload list is now the title's list (S98.17 §18: NpCommon, NpManager, …) plus Http2.
612 answers every process with flags 0, the "ordinary title" answer (`sce_start.c`), and the
comment there records that libSceSysmodule (READ +0x27d0) tests flag bits 0x02, 0x10, 0x20, 0x40,
0x80 that pick system-process paths. On a console SysCore cannot depend on an NpManager IPMI
server at its own start, because that server lives in a process SysCore starts later (ASSUMED:
the ShellCore side). The likely blocker is therefore **612 returning title flags for a system
process**, so Sysmodule picks the title preload list; the missing NpManager server is the
symptom. This moves row 5 of section 5 (process identity, 612) to the head of the list.

### 8.3 Ordered blockers after this run

1. **612 `get_proc_type_info` flags for listed system processes.** Evidence: r9 preload order and
   the NpManager failure above; component: process identity (authinfo profile → 612 flags),
   `sce_start.c`. Needs a READ of which flag bits select the system preload in libSceSysmodule,
   or a console measurement of 612 in SysCore, before any value is chosen (ADR-010).
2. **Only if (1) does not remove Np\* from the preload:** an NpManager IPMI server present before
   ShellCore (stub, or a different preload). Component: IPMI services. Unknown size.
3. Everything after section 5 row 5 (budgets and `main`'s first steps, jail tree, spawn, SysCore's
   servers) is still unmeasured.

### 8.4 Proposed follow-ups (for the supervisor)

| Title | Scope | Priority |
|---|---|---|
| 612 get_proc_type_info: flags for system processes (SysCore, ShellCore) | READ the flag bits libSceSysmodule (+0x27d0 caller) uses to choose the preload list; answer listed system profiles from `runtime/policies/authinfo.toml` with them; host test plus an S24 re-run | P1, S + READ |
| NpManager IPMI server before ShellCore | only if the 612 fix keeps Np\* in SysCore's preload: decide between a stub server and another preload | P2, after the 612 bead |
| S24 driver: decode the IPMI client name | DTrace the name from the op 0x2 create configuration in `syscore_guest.sh` | P3, S |

## 9. Re-run 2026-10-21 (op-mol.8): 612 flags for system processes

Branch `t2/proc-type-flags` (on `spike/s24-rerun` `6e579bc`), kernel and image from `80e82e3`,
runs r10–r13 with the setup of section 8 plus a temporary knob that sets the 612 word of listed
system profiles. Experiment table, method and the chosen value:
[T2 612 flags](t2-proc-type-flags.md). Results stay in `$MAKEOBJDIRPREFIX/s24/runs/`.

### 9.1 Result

MEASURED. **612 bit `0x20` makes Sysmodule take the system preload, and SysCore reaches `main`.**
With the word `0x20` (alone or with 0x02, 0x10, 0x40, 0x80) the preload is 13 libraries:
Sysmodule, Ipmi, RegMgr, Mbus, AudioOut, AudioIn, AvSetting, Rtc, Pad, Net, VideoOut, SysUtil,
Dipsw; Ssl2, Http, Http2, NetCtl, NpCommon and NpManager are not loaded. Bits 0x02, 0x10, 0x40,
0x80 alone leave r9's title list and its NpManager death unchanged. Section 8.3 row 1 is therefore
solved by `proc_type_flags = "0x20"` in the authinfo policy (ASSUMED value, chosen by experiment);
row 2 (an NpManager server before ShellCore) is not needed for SysCore's start.

SysCore's start then runs (r11-f20, times in ms since the trace started, exec at ~1050):

- ~1740–1760: the preload above, all starts succeed; `[Syscore Umd] failed to get backup restore
  mode : 0x80020002` (sysctl `kern.backup_restore_mode` `ENOENT`, tolerated).
- ~1758–2216: SysCore reads `/system_ex/app/NPXS20001/vsh_prefetch_list.dat` and opens the listed
  modules and ShellCore (prefetch, no loads); `/preinst/common/font/*` do not exist (tolerated).
  Sony output: `Load libSwDiag.sprx`, **`[SceSysCore] launched`**.
- ~2217: `sceKernelGetBudget failed 8002004e` (609 `nosys`), `SceBootStatusFlags` event flag
  open `ESRCH` (`Boot evf opening failed 80020003`, also from AvSetting twice), the
  `SceDtlMtx:State` object, `/user/data/sce_logs/log.bin` created (the jail's `/` is writable).
- ~2226: two of eight `thr_new` calls fail `EPERM` (not fatal yet).
- ~2227: sysctl `debug.tentativeppid` `ENOENT`, 378 `nmount` `nosys` (`nmount /data to
  /user/data failed 78`), `/dev/icc_power`, `/dev/da0x6x0(.crypt)`, `/dev/geom.ctl` missing,
  syscall 85 `nosys`, `machdep.rcmgr_intdev` `ENOENT`; all tolerated.
- ~2230–2240: SysCore's application-manager objects (`SceSysCoreProcessSpawn`, `AppIdGen`,
  `PackageInfoManager`, many `AppInfoLock`/`AppStateLock`/`AddProcLock`), `ExpandCpuSetMode :
  enable`.
- ~2247: **fatal.** IPMI op 0x0 (server create; the preceding named object is
  `SceIpmi00_SceSysCoreApp`) succeeds; then two threads call **op `0x10` with kid `0x1f00`**,
  which is not implemented (`sce_ipmi.c` logs `unsupported ipmimgr_call: op 0x10`, `ENOSYS`).
  Corrected 2026-10-21 (op-mol.10): `0x1f00` is op 0x10's `kid` argument, the diagnostic event
  identifier of S22 §2, not the KID that create returned; the trace shows create as
  `ipmi op 0x0 kid 0x0`. libSceIpmi asserts (`[IPMI(pid) 372] [ASSERT_EQ] Actual -2147352498
  Expect 0`, i.e. `0x8002004e`), raises `mdbg_service` op 3 with `0xa002031e` and executes
  `ud2` in two threads (SIGILL, core dumped).

### 9.2 Ordered blockers after this run

1. **IPMI op `0x10`** (a diagnostic event after server create; see the correction in 9.1).
   Evidence: r11-f20 and every r12 run; fatal. Component: `sce_ipmi.c` (server side, chapter 08). Its arguments are not
   decoded by the driver; a READ of the libSceIpmi caller or the 11.00 IPMI ABI notes is needed
   before an implementation. Size S–M. **Solved by op-mol.10 (section 10).**
2. **`thr_new` `EPERM` for two SysCore threads.** Evidence: r11-f20 (not yet fatal; the threads
   are missing afterwards). ASSUMED cause: a scheduling or priority request that a jailed process
   may not make. Component: threads (Sony priorities in the jail). Size S after the cause is
   traced.
3. **Budgets (609 `nosys` → `sceKernelGetBudget failed`) and `SceBootStatusFlags`** (no producer;
   S23 §2 step 3). Tolerated in this run; section 5 row 7. Size M.
4. **Jail tree and devices** (section 5 row 8): 378 `nmount`, syscall 85, `debug.tentativeppid`,
   `kern.backup_restore_mode`, `machdep.rcmgr_intdev`, `/dev/geom.ctl`, `/dev/icc_power`,
   `/dev/da0x6x0*`, `/preinst`. All tolerated so far.
5. **ShellCore's needed `libScePlayGoDev`.** Evidence: r13-shell-f20 (ShellCore started
   directly): exec-time dependency processing fails `SceShellCore needs libScePlayGoDev: error 2`,
   SIGBUS, before Sysmodule or 612. Fatal for ShellCore once SysCore spawns it. Whether the
   library is in the 11.00 firmware is open (not read). Component: loader/firmware staging. Size S.
6. Spawn of ShellCore and SysCore's other servers: not reached (section 5 rows 9–10).

## 10. Re-run 2026-10-21 (op-mol.10): IPMI op 0x10

Branch `t2/ipmi-op10`, kernel and image from `c6f1092` (on `main` `7b03f92`). Op 0x10 is
implemented as a traced diagnostic event ([T2 IPMI op 0x10](t2-ipmi-op10.md)). Run
**r14-op10-decode**, `--wait 40`, no workarounds, otherwise the setup of section 8. The driver's
DTrace now also prints every 622 call's argument size, cookie, thread and `result32`, and the op
0x10 block as raw words. Results are in `$MAKEOBJDIRPREFIX/s24/runs/r14-op10-decode`.

### 10.1 Result

MEASURED.

- **Op 0x10 no longer stops SysCore.** After each server create (`SceSysCoreApp` KID 1,
  `SceSysCoreApp2` KID 2), eight dispatcher threads each send op 0x10. Each call has kid
  `0x1f00` and a 64-byte record (server KID, a per-thread local address, `0x7100`, zeros). Each
  call gets result 0, and then each thread blocks in `201`. The layout is in the T2 note, §3.
- Then, about 2362–2370 ms:
  - `nosys` 122, 609 (repeated), 251 ×2, 22, 454 and 7;
  - `evf_set`/`evf_wait` on the missing boot flags fail `ESRCH`, and `/dev/dipsw` ioctls fail
    `EPERM`/`ENXIO`;
  - Sony output: `launching Audiod/GnmCompositor/VdecProxy/VencProxy failed ret=0x8002004e`,
    **`[SceSysCore] ___: Couldn't start Shell Core.`**, `spawn /system/sys/fs_cleaner.elf
    failed 78`, `cpuset_setaffinity : errno = 1`;
  - the `SceMdbg:*` objects and `SceIpmi00_SceMDBG0SRV` are created.
- ~2370 ms: **fatal SIGBUS** in the main thread, inside libSceLibcInternal (+0x35954), called
  from SceSysCore +0x1175/+0x34f8f; the core is dumped. All dispatchers return `EINTR` from `201`
  as the process dies.
- Unchanged from section 9: two `thr_new` `EPERM`, 378 `nmount`, 85 `swapon`,
  `kern.backup_restore_mode` and the other tolerated items.

### 10.2 Ordered blockers after this run

1. **SIGBUS in SysCore's main thread after the spawn failures.** Evidence: r14 core. Fatal.
   The cause is not known (ASSUMED: a consequence of an earlier failure, not a library bug).
   Next step: trace the main thread's last calls before the fault, and the faulting address
   and mapping from the core (`procstat -v`, `lldb` registers: `rdi` is in libc data). Do not
   read the binaries. Size S to trace; the fix is unknown.
2. **Process spawn: budgets 609 `budget_getid` (and the 568/569/571 family), `rfork` 251 and
   `wait4` 7.** Evidence: `sceKernelGetBudget failed`, `launching … failed 0x8002004e`, `Couldn't
   start Shell Core`, `spawn fs_cleaner failed 78`. This is section 5 rows 7 and 9: SysCore
   cannot start any child. Size M–L.
3. **`cpuset_setaffinity` `EPERM` and `thr_new` `EPERM`** in the jail (section 9.2 row 2).
   Evidence: `ERROR : cpuset_setaffinity : errno = 1` right before the fault. Size S once traced.
4. **`SceBootStatusFlags` and the other missing event flags** (`evf_set`/`evf_wait` `ESRCH`)
   and `/dev/dipsw` ioctls (`EPERM`/`ENXIO`). Size M.
5. Section 9.2 rows 4–5 (jail tree and devices; ShellCore's `libScePlayGoDev`) are unchanged;
   a missing 122 `settimeofday`, 22 `unmount` and 454 were added.
