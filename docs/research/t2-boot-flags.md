# T2 `SceBootStatusFlags` before the ShellCore spawn

Research note, 2026-10-22. It follows [t2-evf-named.md](t2-evf-named.md) (branch `t2/evf-named`)
after S24 run r25. No code changed. Evidence labels: **MEASURED** (a run), **READ** (static
reading of the PS4 11.00 modules in `$MAKEOBJDIRPREFIX/ps4fw-11.00/11.00`, read-only; offsets are
module virtual addresses, no bytes copied), **ASSUMED** (inference, still to be measured).

## Summary

- The bits have Sony names. `Sce.Vsh.KernelSysWrapper.dll.sprx` contains the managed enum
  `SCE_BOOT_STAT_*` (table below). orbdata does not hold these names yet.
- **SysCore waits on `SceBootStatusFlags` only once before it spawns ShellCore.** The wait is
  `SCE_BOOT_STAT_AV_SETTING` (`0x400`), made inside `sceAvSettingInit` on the main thread: AND,
  no clear, 1 s timeout, retried ten times. Afterwards it fails soft, as it did with ESRCH. Every
  other wait (`START_SYS_DAEMONS`, `VSH_READY`, `CPUSET`, `SPLASH`) comes **after** the spawn.
- `AV_SETTING` has no setter in the 11.00 module set. Its retail producer is outside the set. The
  most likely one is `SceSysAvControl.elf` (**ASSUMED**; evidence in §3).
- r25's sleep on `sceevf` at 3 s and 10 s is that 10 s AvSetting wait. After it, SysCore sleeps in
  `ipmi` on the single main thread. **The flag is not what stops the ShellCore spawn now; that
  IPMI wait is.**
- SysCore is single-threaded for two reasons. First, the eight `SceSysCoreApp` dispatcher threads
  are created after `sceAvSettingInit`. Second, the two threads that Mbus init creates before that
  point (`SceMbusKmodEventPolling`, `SceMbusIpcDispatcher`) are missing. Mbus init only runs now
  because the named open succeeds.
- Recommendation: keep the boot table at bits **0**. No bit has a justified preset for the spawn
  path. Presetting `AV_SETTING` without a `SceAvSettingIpc` server would turn a bounded wait into
  an unbounded IPMI connect.

## 1. Bit names (READ)

Source: the `Constant` rows of the .NET metadata in
`system/common/lib/Sce.Vsh.KernelSysWrapper.dll.sprx` (field names and values only).

| Bit | Name | Bit | Name |
|---|---|---|---|
| `0x1` | DECI | `0x400` | AV_SETTING |
| `0x2` | GPU | `0x800` | GLS |
| `0x4` | GNM_COMPOSITOR | `0x1000` | AV_CAPTURE |
| `0x8` | DISPLAY | `0x2000` | SPLASH |
| `0x10` | AUDIO | `0x4000` | START_SYS_DAEMONS |
| `0x20` | VIDEO | `0x8000` | VENC |
| `0x40` | MBUS | `0x10000` | VDEC |
| `0x80` | VSH_READY | `0x20000` | STOP_SPLASH |
| `0x100` | LOGIN_MGR | `0x40000` | REMOTEPLAY |
| `0x200` | MDBG | `0x80000` | CPUSET |

**MEASURED, retail** (`t2_budget.expected` on `t2/budgets`, `t2_evf_named.expected` on
`t2/evf-named`): a booted console reads `0x7fffde`. Every named bit is set except `DECI` (`0x1`,
a devkit bit) and `VIDEO` (`0x20`). Three bits the enum does not name, `0x100000`, `0x200000` and
`0x400000`, are also set. Their producers are not identified.

## 2. SysCore's boot order up to the ShellCore spawn (READ, MEASURED where noted)

All steps run on the main thread. In r23 every event-flag call came from tid 100088, the main
thread.

| # | Site | Action on `SceBootStatusFlags` | Bits | Wait mode / timeout |
|---|---|---|---|---|
| 1 | SceSysCore +0x94c | open; the handle is kept in a global | — | — |
| 2 | +0x31ea4 → +0x465d0 (`sceMbusCoreInit`) → +0x31eca | open, Mbus init, **set**, close | MBUS `0x40` | — |
| 3 | +0xb5d `sceAvSettingInit` → libSceAvSetting +0x494, +0x5a9…+0x7dc | open, **wait**, close | AV_SETTING `0x400` | AND (`1`), no clear, 1 s × 10, then error `0x8002003c` |
| 4 | +0xb62 `syscoreAppInitialize` (+0xf200) | — | — | creates the `SceSysCoreApp`/`App2` servers and their 8 dispatcher threads (S24 §10) |
| 5 | +0xba5 (+0x9880) | — | — | UMD launch of `orbis_audiod`, then `GnmCompositor` (`[UMD MAIN] launching …`) |
| 6 | +0xbca | **set** | GPU `0x2` | — |
| 7 | +0xcb7 (+0x2110) | — | — | **spawn ShellCore** |
| 8 | +0xd55, +0xd86 (only when ShellCore did not start) | set STOP_SPLASH; wait | `0x20000`; SPLASH `0x2000` | AND, 1 s |
| 9 | +0xe36 | wait | START_SYS_DAEMONS `0x4000` | AND, 40 s |
| 10 | +0xe4f (+0x1180) | — | — | spawns fs_cleaner, then VdecProxy/VencProxy (+0x99a0) |
| 11 | +0xe74 | wait | VSH_READY `0x80` | AND, 10 s |
| 12 | +0xeaa | wait | CPUSET `0x80000` | AND, **infinite** |

If AV_SETTING arrives in step 3, libSceAvSetting creates an IPMI client and connects to
`SceAvSettingIpc` (+0x90f, +0x930). If it never arrives, `sceAvSettingInit` prints
`AvSetting prx:105/165`, resets its state to "not initialised" and returns the error. So every
later caller waits another 10 s (**READ**, the state word at +0x10068). Other open/set/close sites
(+0x2921, +0x360b: bit `0x2` after DEVIP/DHCP set-up; +0x37ef9: MDBG `0x200`) belong to the devkit
network and mdbg paths. They are not on the retail spawn path (**ASSUMED** for +0x2921/+0x360b).

**MEASURED, r23** (`s24/runs/r23-loader/terminal.txt`, `trace.txt`; open ESRCH): Audiod and
GnmCompositor launch fail `0x8002004e` before the spawn. ShellCore is spawned at 1860 ms. The
SYS_DAEMONS wait follows at 1911 ms, then fs_cleaner, then Vdec/Venc, VSH_READY and CPUSET. This
is the order of the table.

### Setters of the bits that are waited on, by when they run

| Bit | Who waits before the spawn | Setter before the spawn | Setter after the spawn | No setter in the set |
|---|---|---|---|---|
| AV_SETTING `0x400` | SysCore (via libSceAvSetting), 10 s, soft | — | — | **yes** (retail: set) |
| GPU `0x2` | — (GnmCompositor waits `GPU\|DISPLAY`, AND, infinite) | SysCore +0xbca | — | — |
| DISPLAY `0x8` | — (GnmCompositor, as above) | — | — | **yes** (retail: set) |
| GNM_COMPOSITOR `0x4` | — (ShellCore polls; libSceComposite(Ext) waits, infinite) | GnmCompositor +0x8021, after its `GPU\|DISPLAY` wait | — | — |
| MBUS `0x40` | — | SysCore +0x31eca | — | — |
| SPLASH `0x2000` | — (SysCore step 8, only on a failed spawn; poll at +0x56b8) | — | — | **yes** (retail: set) |
| START_SYS_DAEMONS / VSH_READY / CPUSET | — | — | ShellCore (t2-evf-named §1) | — |

Audiod sets AUDIO (`0x10`). Vdec/VencProxy set VDEC/VENC, and they start after SYS_DAEMONS. None
of the daemons that start before the spawn produces a bit that SysCore waits for before the spawn.

## 3. Who produces the bits that no module in the set sets (ASSUMED)

Retail process order (`tests/experiments/t2_syscore_threads.expected`): `mini-syscore.elf` 1,
kernel processes 2–35 (including `SceHdmiEvent` 6), `SceSysAvControl.elf` 36, SysCore 38,
`orbis_audiod` 39, `GnmCompositor` 40, `SceShellCore` 41.

- **AV_SETTING `0x400` → SceSysAvControl.** The bit is the gate in front of an IPMI connect to
  `SceAvSettingIpc`. No module in the 11.00 set publishes that server; only the client library
  contains the name. SysAvControl starts before SysCore, and its name matches AV settings. The
  likely contract is: SysAvControl publishes `SceAvSettingIpc`, then sets `AV_SETTING`.
- **DISPLAY `0x8` → SceSysAvControl or the kernel** (HDMI, `SceHdmiEvent`). It is needed only by
  GnmCompositor, which starts after SysCore.
- **SPLASH `0x2000` → mini-syscore or SceSysAvControl** (boot splash). It matters only on a failed
  spawn.
- `0x100000`–`0x400000`: unknown.

## 4. Why SysCore is single-threaded in r25

**MEASURED** (r24 and r25, `final.txt`/`results.log`): NLWP 1. The wait channel is `sceevf` at
3 s and 10 s and `ipmi` at 30 s and at the end. No trace exists: the guest script timed out, so
the DTrace and `procstat -kk` output was not collected. In r23 the eight dispatchers were created
at ~1850 ms, after AvSetting (~1826 ms).

- **The wait comes before the dispatchers. READ:** `syscoreAppInitialize` (+0xf200), which creates
  them, runs after `sceAvSettingInit`. The `sceevf` snapshots fall within the 10 × 1 s AV_SETTING
  wait, which starts ~1.2 s after exec.
- **The Mbus threads are missing (READ + ASSUMED).** Mbus init is reached only now that the open
  succeeds (+0x31ea9). It creates `SceMbusKmodEventPolling` (+0x6f343) and an IPMI server with
  the dispatcher `SceMbusIpcDispatcher` (+0x7f098). The dispatcher's attributes (+0x7bc50) set
  explicit inheritsched and a schedparam priority. NLWP 1 means neither thread exists. The
  likely cause is the known jailed `thr_new` EPERM (S24 §9.2 row 2): FreeBSD `kern_thr.c` returns
  EPERM for an RTP_PRIO_REALTIME/FIFO request without `PRIV_SCHED_SETPOLICY`, which a jail does
  not grant.
- **The `ipmi` sleep (ASSUMED).** `sce_ipmi.c` sleeps on `ipmi` only in connect, await or
  receive. SysCore's own code has no IPMI client, so a library on the main thread is connecting.
  Two candidates:
  - a connect to the published `SceMbus` IPC server whose dispatcher thread does not exist, so the
    handshake is never answered;
  - a connect to a name nobody publishes.

  A trace decides between them.

## 5. Recommendation

1. **Keep `{"SceBootStatusFlags", 0x120, 0}`; preset nothing.**
   - AV_SETTING, the only bit SysCore waits for before the spawn, has a bounded wait that fails
     soft.
   - Its producer (SysAvControl, ASSUMED) is absent, so the faithful state is "not set".
   - Presetting it without a `SceAvSettingIpc` server would send libSceAvSetting into a connect.
     That connect is untimed (**ASSUMED**: the connect call passes no timeout), and our
     `ipmi_connect` waits for the name until the deadline, which is worse than 10 s.
   - Record the 10 s per `sceAvSettingInit` caller as an accepted gap until an AV-settings
     service exists (an owner decision: the real SysAvControl or a replacement, ADR-010).
2. **DISPLAY `0x8`** gates GnmCompositor (`GPU|DISPLAY`, infinite) and with it `GNM_COMPOSITOR`
   (libSceComposite waits without a timeout). Decide it together with the display path (T5) once
   the budget work lets GnmCompositor launch. If a kernel bit is chosen, it needs a kernel
   producer (a display/HDMI attach), not a boot preset. Not needed for the ShellCore spawn.
3. **Never preset** START_SYS_DAEMONS, VSH_READY, CPUSET, GLS or LOGIN_MGR: ShellCore and
   ShellUI produce them. **Never preset** GPU, MBUS or MDBG: SysCore produces them itself.
4. **Next blocker: the `ipmi` sleep.**
   - Re-run S24 so that the trace is collected (DTrace, `procstat -kk` for the main thread's
     stack).
   - Fix the jailed `thr_new` EPERM for explicit-sched threads (S24 §9.2 row 2). It also removes
     the missing Mbus threads.
   - Expected after both: SysCore spends ~10 s in AvSetting, creates its dispatchers and spawns
     ShellCore as in r23. Then it waits on SYS_DAEMONS (40 s), VSH_READY (10 s) and CPUSET
     (infinite) until ShellCore sets them.

## Sources

- `$MAKEOBJDIRPREFIX/s24/runs/{r23-loader,r24-evf,r25-evf}`.
- `tests/experiments/t2_syscore_threads.expected` (main); `t2_budget.expected` (`t2/budgets`);
  `t2_evf_named.expected` (`t2/evf-named`).
- 11.00 modules: SceSysCore.elf, libSceAvSetting.sprx, libSceComposite.sprx,
  libSceCompositeExt.sprx, libmdbg_syscore.sprx, GnmCompositor.elf, orbis_audiod.elf,
  SceShellCore.elf, Sce.Vsh.KernelSysWrapper.dll.sprx. Imports were resolved through the Sony
  dynamic table and the NID names in `orbdata/external/ps4libdoc/known-names.json`.
- [t2-evf-named.md](t2-evf-named.md), [s24-syscore-blockers.md](s24-syscore-blockers.md)
  §9–10, `kernel/sys/compat/sce/sce_ipmi.c` (`ipmi_connect`), FreeBSD `sys/kern/kern_thr.c`
  (`thr_new` rtp check).
