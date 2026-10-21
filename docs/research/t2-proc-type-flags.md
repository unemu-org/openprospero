# T2 — 612 `get_proc_type_info` flags for system processes (op-mol.8)

2026-10-21, PS4 11.00 firmware in the VM, target T2. Labels as in
[S24](s24-syscore-blockers.md): **MEASURED** (seen in a VM run of this task), **READ** (an earlier
static reading, given as module+address only), **ASSUMED**. No Sony binaries, bytes, disassembly or
decompiled code are in this note (ADR-000). No firmware file was read for this task except by the
S24 driver runs, and no console was contacted.

## 1. Question

S24 re-run r9 ([S24 §8](s24-syscore-blockers.md)): 612 answered every process with flags 0, the
title answer, and SysCore died in `libSceNpManager` start inside Sysmodule's preload. Which flag
word makes libSceSysmodule choose the system preload for SysCore, and how far does SysCore get
with it?

Known before this task (READ, `sce_start.c`): libSceSysmodule 11.00 (+0x27d0 caller) sets the size
to 0x10 and tests bits 0x02, 0x10, 0x20, 0x40 and 0x80 of the 32-bit word at +0xc. No source says
which bits SysCore has on a console.

## 2. Method

Experiment, not reading. A temporary sysctl `kern.sce.exp_proc_type_flags` (not merged) replaced
the 612 word of the listed system profiles at exec; titles kept 0. The S24 driver
(`tests/orbis/syscore_explore.py`) set it per run through a temporary `ptflags=<value>` workaround,
and a DTrace clause recorded the word 612 actually returned. Kernel and image from `80e82e3`
(branch `t2/proc-type-flags`, on `spike/s24-rerun` `6e579bc`), otherwise the setup of S24 §2 and
§8 (`--wait 60`, no other workaround). One single-bit run per tested bit, then combinations with
the bit that worked. Results stay in `$MAKEOBJDIRPREFIX/s24/runs/<label>`.

## 3. Runs

MEASURED. "Preload" is the sequence of 594 `dynlib_load_prx` calls of SceSysCore's process start.

| Label | 612 word | Preload (594 loads) | Np\* preloaded | How far SysCore got | Fatal error |
|---|---|---|---|---|---|
| r9 (S24 §8) | 0x0 | 23: title list + Http2 (… NetCtl, Http, Ssl2, Http2, NpCommon, NpManager) | yes | Sysmodule preload, library 23 | `libSceNpManager` start: IPMI connect `EAGAIN` → `0x80020064`, `ud2` |
| r10-f02 | 0x02 | as r9 | yes | as r9 | as r9 |
| r11-f10 | 0x10 | as r9 | yes | as r9 | as r9 |
| r11-f20 | **0x20** | **13**: Sysmodule, Ipmi, RegMgr, Mbus, AudioOut, AudioIn, AvSetting, Rtc, Pad, Net, VideoOut, SysUtil, Dipsw | **no** | **SysCore `main`** (`[SceSysCore] launched`), its first service objects, ~0.5 s of `main` | IPMI op 0x10 on a freshly created server → `ENOSYS`; libSceIpmi `ASSERT_EQ` (`0x8002004e`), `mdbg_service` op 3 `0xa002031e`, `ud2` |
| r11-f40 | 0x40 | as r9 | yes | as r9 | as r9 |
| r11-f80 | 0x80 | as r9 | yes | as r9 | as r9 |
| r12-f22 | 0x22 | as r11-f20 | no | as r11-f20 | as r11-f20 |
| r12-f30 | 0x30 | as r11-f20 | no | as r11-f20 | as r11-f20 |
| r12-f60 | 0x60 | as r11-f20 | no | as r11-f20 | as r11-f20 |
| r12-fa0 | 0xa0 | as r11-f20 | no | as r11-f20 | as r11-f20 |

## 4. Result

**`0x20` alone selects the system preload** (MEASURED): Sysmodule loads 13 libraries instead of
23, none of Ssl2, Http, Http2, NetCtl, NpCommon or NpManager, and SysCore reaches its own `main`
for the first time. Bits 0x02, 0x10, 0x40 and 0x80 alone change nothing visible on SysCore's path;
combined with 0x20 they change nothing visible either (section 3). What they mean on a console is
unknown.

**Chosen value: `proc_type_flags = "0x20"`** for `/system/sys/SceSysCore.elf` and
`/system/vsh/SceShellCore.elf` in `runtime/policies/authinfo.toml`. It is the smallest word that
takes the system list and gets furthest; no tested bit gets further. It is an **ASSUMED** value
chosen by experiment, not read from Sony code and not measured on a console: SysCore's real word
may hold more bits whose effect lies beyond the point where SysCore now stops. ShellCore gets the
same value by the same assumption as its process type (spawned by SysCore, S23); section 5 explains
why it is untested.

## 5. ShellCore

MEASURED (r13-shell-f20, ShellCore started directly with the word 0x20): ShellCore dies at exec,
during dependency processing, before libSceSysmodule runs and before any 612 call. The kernel logs
`SceShellCore needs libScePlayGoDev: error 2` (`/system/priv/lib/libScePlayGoDev.sprx` does not open in
the image; SysCore's prefetch of the same path also fails `ENOENT` in r11-f20), and the process
gets SIGBUS. The flag word therefore cannot be tested for ShellCore on this path; its 0x20 is the
SysCore assumption carried over. Whether that library exists in the 11.00 firmware (a dev-only
module missing on retail, or an incomplete dump) is an open question; this task did not read the
firmware tree to answer it. The run without flags (r13-shell-f00) was not evaluated.

## 6. Implementation

- `runtime/policies/authinfo.toml`: optional `proc_type_flags` (u32 hex string) per `[[binary]]`;
  `[default]` cannot set it (titles have none, ASSUMED in `sce_start.c`); a non-zero value needs an
  `assumed:` source (`tools/contracts/authinfo.py`), because neither the store nor the console
  fixtures vouch for it. `contracts.py gen` writes it into `sce_authinfo_policy.h`.
- `sce_authinfo.c` copies it into the process table at exec (`sp->proc_type_flags`, beside
  `ptype`); `sce_start.c` 612 answers it at +0xc through `sce_authinfo_proc_type_flags()`.
- Tests: `tools/contracts/test_authinfo.py` (parsing, limits, the source rule, the generated
  initialiser), `tests/orbis/test_sce_authinfo.py` (exec of a listed path gives its flags, a title
  0, a native caller `ESRCH`), `tests/orbis/test_start_stubs.py` (612 writes the profile's word,
  an error writes nothing), and the guest image `tests/orbis/images/authinfo.c` in the gate checks
  612 for the title profile (0) and for the listed SysCore path (the table's value).
- The experiment sysctl and the driver's `ptflags=` workaround were removed before the merge; the
  driver keeps the DTrace clause that prints the 612 word.

## 7. Limits and console questions

- The VM shows only that 0x20 is sufficient for the system list on this path, not that it is
  SysCore's console value, nor what 0x02/0x10/0x40/0x80 select.
- Console question (for the PS5/PS4 harness): 612's word in SysCore and ShellCore. A title cannot
  read another process's 612, so this needs a privileged payload; until then the value stays
  `assumed:`.

## 8. Sysmodule preload lists (READ, owner, 2026-10-21)

A static reading of libSceSysmodule 11.00 by the owner, after the merge of this task. Module and
address only (ADR-000); the measured runs above are unchanged.

**612 flag bits.** The caller at +0x27d0 reads the word from its 612 buffer and turns bits into
globals that the preload routine +0x2c70 tests later:

| Bit | What it does (READ) | Tested in +0x2c70 |
|---|---|---|
| 0x02 | takes a path that checks the name of the executable module | — |
| 0x10 | gates further module-name comparisons (`web_core` among them) | — |
| 0x20 | sets the global at +0x189c9 | +0x303a, +0x3239 |
| 0x40 | sets the global at +0x189ca; adds a ProcParam check | +0x304c, +0x324b |
| 0x80 | sets the global at +0x1885f | +0x3043, +0x3242 |

This agrees with section 4: only 0x20 changed SysCore's preload in the VM.

**Two lists.** +0x89c0 and +0x8a60 are each 40 u32 module indices ending with two zeros; the
names come from the 64-byte module table at +0x107d0 (name at +0x10, read through +0x1b70). Both
lists hold the same 38 modules. They differ only in the position of index 0x25,
`libSceRazorCpu`: +0x8a60 places it right after `libSceRtc` (0x9), before AvSetting, VideoOut,
GnmDriver, AudioOut, Pad, NetCtl, Http, Np\* and SaveData; +0x89c0 places it after `libSceSysUtil`
(0x1d), just before `libSceRazorCpu_debug` (0x26).

**Choice** (+0x2c70 at +0x2f80, when +0x26d0 returns false): +0x8a60 when the process's compiled
SDK version (+0xf40, saved during init at +0xcc0) is above 0x04ffffff or the development-mode
switch is 1; +0x89c0 otherwise. The development-mode check (+0xf70) is Sysmodule's private copy of
`isDevelopmentMode`: `/dev/dipsw` ioctl 0x40048806 ([t1-dipsw](t1-dipsw.md)). The same command is
issued by libkernel (PS4 0x19810 `sceKernelEnableDmemAliasing`, 0x2d1b0; PS5 0x1a650, 0x34b50),
libkernel_devtoollog, libkernel_web and, on PS4, libSceOrbisCompatForVideoService.

**Walk.** Entries 1 and 2 (libkernel, libSceLibcInternal) are skipped, ASSUMED because they are
already loaded. A first loop takes the four entries from offset 8 (Mat, DiscMap, Fios2, libc), a
second loop the next 32 from offset 0x18; the 612 call sits in the second loop (+0x31ea). Each
entry passes filters (+0x2600, +0x1b60, +0x1b90, +0x3970 with the pid, the flag globals, the
development-mode switch) before +0x1530 loads it; a failure prints the module's name. +0x37c0
tests whether an index is on +0x89c0.

**Consequences for OpenProspero.**

- MEASURED agreement: in r9 (SysCore, SDK 11.00) RazorCpu loads right after Rtc and before
  AvSetting, i.e. list +0x8a60.
- The list choice does not decide whether Np\* load; the per-entry filters do (13 modules with
  0x20, 23 with 0). Mat and DiscMap are on both lists but SysCore does not load them; which filter
  drops them is open and matters for titles (T3, T6).
- `/dev/dipsw` answers development mode 0 (retail, ASSUMED in [t1-dipsw](t1-dipsw.md)), so a title
  built with SDK 4.xx or older takes +0x89c0, RazorCpu late, as on a retail console. No change
  needed.
- The owner's interpretation, not measured: from SDK 5.00 (or on a development unit) the CPU
  profiler loads before graphics, audio and network so it can observe them from the start.
