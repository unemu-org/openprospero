op-s98.17 A: done

# S98.17 A — blockers for starting the host `hello601`

Static analysis from 2026-10-19, branch `spike/s98-17-eboot`, code
`5c2c35e43b1cf74d2a324861d8fe58482615864d`. The goal is **this existing build**, run
from `/data/opexp.cfg` containing `hello601`, and the six lines of
[`hello601.app.expected`](../../tests/experiments/hello601.app.expected), after substituting
`{commit}`. Additional `ps4-abi:` notes and initialisation logs must be filtered out as in S54;
a byte-by-byte comparison of the whole console stream is not this contract.

## Result and the first ten obstacles

The order is the order of unblocking the start, not a promise of the exact place of the next
fault. The detailed M2/M3 backlog and sizes are in section 6.

1. **SELF entry:** `eboot.bin` is not an ELF at offset 0. The current activator does not recognise it.
   The shortest diagnostic attempt B will use the existing `exp_host.oelf`; handling the original
   `eboot.bin` requires a separate boundary for unwrapping the fake SELF.
2. **Entry through libkernel:** exec must map libkernel and start at its `e_entry`,
   with the application's `AT_ENTRY`. Today it jumps straight to the unrelocated crt of the application.
3. **Full 599 and binding:** cover the dependencies of libkernel loaded by exec; resolve
   the ten strong libc imports that libkernel does not export. Today each gives `ENOENT`.
4. **Basic start-up syscalls:** among others `getpid`, signals, `thr_self`, `rtprio_thread`,
   `open`/`read`/`ioctl` are still `missing`. The number and FreeBSD classification alone do not make them live.
5. **Start-up sysctls and firmware identification:** appinfo `{1,14,35,pid}`, `{1,14,41}` and
   `kern.sdk_version`; today's adapter specialises only `hw.pagesize`.
6. **557/558 namedobj:** libc creates named mutexes. S05 stopped on the missing 557.
7. **477 with `MAP_SYSTEM`:** libc needs the system heap; bit 0x2000 is rejected today.
8. **588 mname:** naming of heap/stack mappings. The lack was critical in S05.
9. **Direct memory during init:** 586, `/dev/dmem0..2`, size/allocation ioctl,
   mapping and protection with GPU bits. S05 ended before `main` without this.
10. **OpenOrbis crt and the path to the result:** native auxv with type 23 forces, in the static musl,
    a call to `poll(209)`, which is not live today, even before `main`. Further on, init/preload modules,
    a consistent sandbox, `/app0`, writable `/data`, I/O of the configuration and the log, and
    592/659 → 591 for the firmware stamp are needed. 601 op 7 alone is already enough to write the text.

**There is no evidence that GPU, all of HTTP/NP or all 77 imported functions must be implemented
before this experiment.** All relocations have to be bound, but many functions are not called by `hello601`.
Loading Gnm/VideoOut results from libkernel dependencies, not from rendering by the host.

## 0. What was measured and what remains an assumption

- **MEASURED (static)** means reading a local file: headers, dynamic tables,
  symbols, relocations and OpenProspero code. It does not mean a new run on PS4 or in the VM.
- **MEASURED (earlier run)** has an explicit source: S05/VM, the console of 2026-10-19 or a
  `.expected` file. S05 ran **a different, empty orbsdk program**, not this OpenOrbis build.
- **ASSUMED** means transferring that run to this title, a guess about the execution condition,
  or an undetermined Sony semantics. A static closure of imports is not a trace of execution.

Read: the architecture README, chapters 03, 04, 05 and 14 (14 describes Prospero, not a separate PS4 format),
CLAUDE.md, ADR-000/004, S04, S05, the console session, S54, and the sources of the host and loader.
The source of statuses is only `contracts/orbis/syscalls.toml` of this revision. Facts from orbdata were read
**only** via `git -C ~/src/orbkit-dev/orbdata show
f35563c2bf5ff4bf8baf0e474a01c445674bab7f:<path>` — the commit from `contracts/orbdata.lock`.
Paths used: `measured/ps4/libkernel/{core,kernel,values}.json`.

Nothing was run: no `bd`, network, console contact, VM, build or `tools/check.sh`. In this worktree
there is **no `.beads/issues.jsonl`**. It is therefore not possible to verify the current titles/statuses of
`op-s98`, `.1`, `.2`, `.3` or `op-gf6.*`. The assignments below are references from existing
documents, not the result of `bd show`; the task state in Beads was not changed.

Examined artifacts (outside the repository):

| File in `~/src/orbkit-dev/obj/exp-host` | Size | SHA-256 |
|---|---:|---|
| `eboot.bin` | 787776 | `072fe9765d84e9df4761a9702c7a56efd5b7567d2475e37d8e0d07af84e39d0e` |
| `exp_host.oelf` | 1141672 | `e2c444955afedd257dfa6ce2ac34205ff86ed63b1a48cffe5fe7225f31b93d96` |

The build `stamp.h` contains `e53bd78+op430fce5`; this is the value to substitute into `{commit}`, not the
HEAD of the current worktree. Reading `CMakeFiles/exp_host.dir/link.txt` confirms the static archives of
libc/C++ and `orbis-compat` and the SDK `crt1.o`. The host table covers 24 experiments.

## 1. Container and executable image

### Fake SELF from the owner's kit

MEASURED: `cmake/ps4-openorbis.cmake:ps4_create_eboot` of the local kit calls the SDK
`bin/macos/create-fself-macos`, with input `exp_host`, outputs `exp_host.oelf` and `eboot.bin`
and PAID `0x3800000000000011`. The sources of **this binary create-fself** are not supplied in the local SDK or kit.
Available and read are the SDK documentation `docs/MD/OELF Specification/` and the reference
`scripts/make_fself.py`.
That script explains the SELF layout; the compliance of this particular file was checked independently of it,
by parsing the headers and comparing the segments with `.oelf`. I do not assume the identity of the implementation
of the old script and of the tool used.

| SELF offset | Field and size | Reading of this file |
|---|---|---|
| 0x00 | magic u32 | `0x1d3d154f` |
| 0x04–0x07 | version, mode, endian, attributes: u8 each | 0, 1, 1, 0x12 |
| 0x08 | key type u32 | 0x101 |
| 0x0c / 0x0e | header size / metadata size: u16 | 0x400 / 0x3d0 |
| 0x10 | file size u64 | 787776 |
| 0x18 / 0x1a | number of entries / flags: u16 | 8 / 0x22 |
| 0x1c | reserved field u32 | 0 |
| 0x20 | 8 entries of 0x20: properties, offset, filesz, memsz, u64 each | four pairs of metadata + data |
| 0x120 | ELF header + 10 program headers | consistent with the first 0x270 B of `.oelf` |
| 0x390 | extended info: PAID, type, app version, fw version, digest | PAID as above; type 1; versions 0 |

In `properties`, bit 1 means encryption, bit 3 compression, bit 11 block data, bit 16 digests,
and the field from bit 20 gives the PHDR index for the data entry. In this file the data are plain,
uncompressed; signed/digest metadata is not evidence of Sony authenticity.

| PHDR indicated by the data entry | Data offset in SELF | Size | Relation to `.oelf` |
|---:|---:|---:|---|
| 0, code | 0xd10 | 0xa8000 | identical whole segment |
| 1, RELRO | 0xa8d70 | 0xc000 | identical whole segment |
| 2, data | 0xb4d90 | 0x750 | identical whole segment |
| 9, DYNLIBDATA | 0xb5540 | 0xb000 | identical whole segment |

This is **not** an ELF appended as one continuous file after a fixed prefix. Merely cutting off
0x120 bytes will not recreate the file offsets. The reader must translate the PHDR/ELF range to the corresponding
SELF entry, and the sub-headers (procparam, TLS, INTERP, EH_FRAME, DYNAMIC) to a range in the
parent segment. `PT_DYNAMIC` lies inside DYNLIBDATA, although no memory segment covers it.
There is no need to recreate section headers or debug data; the current loader does not use them.

### ELF after unpacking

MEASURED: ELF64 LE, AMD64, OSABI FreeBSD, `ET_SCE_EXEC_ASLR=0xfe10`, entry `0x6f168`,
`e_phoff=0x40`, 10 PHDRs of 0x38 B each. All file ranges fit inside `.oelf`.

| # | PHDR | ELF offset | VA relative to image | filesz / memsz | Rights / align |
|---:|---|---:|---:|---:|---|
| 0 | PT_LOAD | 0x4000 | 0 | 0xa8000 / 0xa8000 | RX / 0x4000 |
| 1 | PT_SCE_RELRO | 0xac000 | 0xa8000 | 0xc000 / 0xc000 | R / 0x4000 |
| 2 | PT_LOAD | 0xb8000 | 0xb4000 | 0x750 / 0x733f0 | RW / 0x4000 |
| 3 | PT_SCE_PROCPARAM | 0xb8000 | 0xb4000 | 0x50 / 0x50 | R / 8 |
| 4 | PT_DYNAMIC | 0x1169c8 | 0x1169c8 | 0x1e0 / 0x1e0 | RW / 8 |
| 5 | PT_INTERP | 0x738f0 | 0x6f8f0 | 0x15 / 0x15 | R / 1 |
| 6 | PT_INTERP | 0x4000 | 0 | 0x15 / 0x15 | R / 1 |
| 7 | PT_TLS | 0xaf918 | 0xab918 | 0 / 8 | R / 0x20 |
| 8 | PT_GNU_EH_FRAME | 0xa5d50 | 0xa1d50 | 0x516c / 0x516c | R / 4 |
| 9 | PT_SCE_DYNLIBDATA | 0x10bba8 | 0 | 0xb000 / 0 | R / 0x10 |

Both INTERP entries contain the path `/libexec/ld-elf.so.1`; `imgact_sce`/dynlib do not interpret them.
The FreeBSD native rtld must not be run for this image. The SCE headers define a different contract.

Procparam: 0x50 B, magic ORBI, 3 entries, SDK `0x01000051` (reading of **this artifact**).
The pointers to libc/mem/fs are at +0x38/+0x40/+0x48, with RELATIVE relocations with addends
`0xab5c8`, `0xab658`, `0xab688`. After the current mapping at `B=0x400000` these will be
`0x4ab5c8`, `0x4ab658`, `0x4ab688`. They are not missing: zeros on disk are the places for relocations.
The libc block has size 0x90. 598 already returns the address/size of the procparam PHDR; the kernel should not
convert it into a 0x60 B procparam from the GoldHEN process, nor write the firmware version into the title's SDK field.

### What the kernel accepts now

MEASURED from `imgact_sce.c:imgact_sce` and `sce_dynlib.c:sce_dynlib_load`:

- The activator requires an ELF at offset 0, of type `0xfe00` or `0xfe10`, and the presence of PROCPARAM;
  the PHDRs must fit within the first 4 KiB. This `.oelf` meets the recognition conditions.
- The loader already maps LOAD and SCE_RELRO, zeroes the rest of the anonymous reservation, reads DYNAMIC
  and DYNLIBDATA from the file, writes procparam/TLS/EH_FRAME, and enforces the bounds and 16 KiB pages.
  The layout of this `.oelf` does not require a new PHDR type or relaxed alignment.
- For an image whose lowest VA is 0, it chooses the constant `B=0x400000`, also for the ASLR type.
  The entry of this file will be `0x46f168`. Randomising the base is not a condition for printing hello,
  although the name ET_SCE_EXEC_ASLR does not mean that the current implementation of ASLR already exists.
- Exec does not load libkernel, does not relocate the application and sets `entry_addr=obj->entry`;
  `AT_ENTRY` points to the application, `AT_BASE` stays 0.

Architecture document 04 explicitly limits the input to a decrypted ELF and excludes the SELF parser.
Options for decision in M2: unwrap **only an explicit fake SELF** at the boundary of the runtime tool
outside the repo, or add a restricted container reader to the loader. The second option requires a change to
this architecture decision; decrypting original SELF files is not needed. Part A does not change anything here.

## 2. Imports and module closure

### Direct imports of the title

MEASURED from the **SCE** tables, not from the other sections of an ordinary ELF:

| Table | Entry |
|---|---|
| DT_NEEDED | `libkernel.prx` |
| DT_SCE_MODULE_INFO | `exp_host`, id 0, version 0x0101 |
| DT_SCE_NEEDED_MODULE | `libkernel`, id 1 (`B`), version 0x0101 |
| DT_SCE_IMPORT_LIB | `libkernel`, id 1 (`B`), version 1 |
| DT_SCE_SYMTAB | 79 entries: zero, local and **77 named imports** |
| Binding | 76 GLOBAL, 1 WEAK; all 77 have JUMP_SLOT |

Each name has the form `NID#B#B`. The only WEAK one is
`sceKernelInternalMemoryGetAvailableSize` / `rjEuM0nb8xg` — the export exists in the local libkernel.
All 77 imports can be found in the export of the correct library of this libkernel.
The title directly imports **0** symbols from the other modules. There is no dynamic dependency
on OpenOrbis `libc.prx`, `libSceFios2.prx` or a separate libc++; the packaging script may include them,
but the list of files in the PKG is not the list of imports.

| Title symbol (provider of each: libkernel) | NID |
|---|---|
| `sceKernelDebugOutText` | `9JYNqN6jAKI` |
| `raise` | `0t0-MxQNwK4` |
| `write` | `FN4gaPmuFV8` |
| `pthread_mutex_lock` | `7H0iTOciTLo` |
| `pthread_cond_wait` | `Op8TBGY5KHg` |
| `pthread_mutex_unlock` | `2Z+PpY6CaJg` |
| `pthread_cond_broadcast` | `mkx2fVhNMsg` |
| `pthread_once` | `Z4QosVuAsA0` |
| `pthread_getspecific` | `0-KXaS70xy4` |
| `pthread_setspecific` | `WrOLvHU0yQM` |
| `pthread_key_create` | `mqULNdimTn0` |
| `sceKernelGettimeofday` | `ejekcaNQNq0` |
| `sceKernelGetProcessTimeCounter` | `fgxnMeTNUtY` |
| `sceKernelGetProcessTime` | `4J2sUJmuHZQ` |
| `sceKernelGetProcessTimeCounterFrequency` | `BNowx2l588E` |
| `sceKernelUsleep` | `1jfXLRVzisc` |
| `pthread_cond_signal` | `2MOy+rUfuhQ` |
| `pthread_cond_timedwait` | `27bAgiJmOh0` |
| `sceKernelAvailableFlexibleMemorySize` | `aNz11fnnzi4` |
| `sceKernelGetDirectMemorySize` | `pO96TwzOm5E` |
| `sceKernelAvailableDirectMemorySize` | `C0f7TJcbfac` |
| `sceKernelInternalMemoryGetAvailableSize` (WEAK) | `rjEuM0nb8xg` |
| `mmap` | `BPE9s9vQQXo` |
| `munmap` | `UqDGjXA5yUM` |
| `sceKernelAllocateDirectMemory` | `rTXw65xmLIA` |
| `sceKernelMapDirectMemory` | `L-Q3LEjIbgA` |
| `sceKernelMunmap` | `cQke9UuBQOk` |
| `sceKernelReleaseDirectMemory` | `MBuItvba6z8` |
| `madvise` | `Jahsnh4KKkg` |
| `getpid` | `HoLVWNanBBc` |
| `sceKernelGetAppInfo` | `G-MYv5erXaU` |
| `mkdir` | `JGMio+21L4c` |
| `_open` | `6c3rCVE-fTU` |
| `sceKernelUnlink` | `AUXVxWeJU-A` |
| `sceKernelRename` | `52NcYU9+lEo` |
| `sceKernelRmdir` | `naInUjYt3so` |
| `ktimer_create` | `SFjw4+HOVOQ` |
| `ktimer_delete` | `Uyss1eAFtWo` |
| `ktimer_settime` | `ZWNwgNgglzA` |
| `ktimer_gettime` | `mZlElqorITk` |
| `ktimer_getoverrun` | `tj-nUlJCp-8` |
| `pthread_join` | `h9CcP3J0oVM` |
| `_fstat` | `A0O5kF5x4LQ` |
| `sceKernelStat` | `eV9wAD2riIA` |
| `pthread_attr_getstacksize` | `0qOtCR-ZHck` |
| `pthread_attr_init` | `wtkt-teR1so` |
| `scePthreadCreate` | `6UgtwV+0zb4` |
| `pthread_attr_getdetachstate` | `VUT1ZSrHT0I` |
| `pthread_attr_setdetachstate` | `E+tyo3lp5Lw` |
| `pthread_attr_getguardsize` | `JNkVVsVDmOk` |
| `pthread_attr_setguardsize` | `JKyG3SWyA10` |
| `pthread_attr_setstacksize` | `2Q0z6rnBrTE` |
| `pthread_attr_destroy` | `zHchY8ft5pk` |
| `pthread_self` | `EotR8a3ASf4` |
| `pthread_attr_get_np` | `Ucsu-OK+els` |
| `sigaltstack` | `sHziAegVp74` |
| `read` | `AqBioC2vF3I` |
| `close` | `bY-PO6JhzhQ` |
| `fsync` | `juWbTNM+8hw` |
| `sceKernelGetModuleList` | `IuxnUuXk6Bg` |
| `sceKernelDlsym` | `LwG8g3niqwA` |
| `getrlimit` | `Wh7HbV7JFqc` |
| `cpuset_getaffinity` | `Pdgml4rbxYk` |
| `__error` | `9BcDykPmo1I` |
| `_exit` | `6Z83sYWFlA8` |
| `_fcntl` | `t0fXUzq61Z4` |
| `_ioctl` | `wW+k21cmbwQ` |
| `_readv` | `+WRlkKjZvag` |
| `_read` | `DRuBt2pvICk` |
| `_writev` | `YSHRBRLn2pI` |
| `_write` | `FxVZqBAA7ks` |
| `_nanosleep` | `NhpspxdjEKU` |
| `lseek` | `Oy6IpwgtYOk` |
| `pthread_rwlock_wrlock` | `sIlRvQqsN2Y` |
| `pthread_rwlock_rdlock` | `iGjsr1WAtI0` |
| `poll` | `ku7D4q1Y9PI` |
| `pthread_rwlock_unlock` | `EgmLo6EWgso` |

The names were obtained from the undefined symbols preceding the conversion of `exp_host`; for each one
the NID hash and presence in the `.oelf` table were checked. The list covers the whole host and `--whole-archive`
orbis-compat, **not** the 77 functions called in the hello run.

### Static closure of 599

Each row was read from its own `DT_SCE_NEEDED_MODULE` table of the module in the read-only store of 11.00;
`DT_NEEDED` contains the same names from the `.prx`. Below, the abbreviations `K=libkernel`, `C=libSceLibcInternal`;
other names also have the prefix `libSce`. The order of entries in the file is kept, not the init order.

| Module | Own needed (order) | Role | Imports of this module by provider |
|---|---|---|---|
| `libkernel` | C, GnmDriver | process entry, userspace rtld, syscall wrappers and pthread | GnmDriver: 2, C: 60 |
| `libSceLibcInternal` | K, C | system libc and its init, also for K | K: 140 |
| `libSceGnmDriver` | VideoOut, K, C | GNM interface initialisation, dependency of K | C: 10, VideoOut: 2, K: 23 |
| `libSceVideoOut` | AvSetting, Mbus, K, RegMgr, Sysmodule, C | video output, GNM dependency | AvSetting: 16, C: 10, RegMgr: 1, Sysmodule: 1, K: 50 |
| `libSceAvSetting` | Ipmi, Mbus, K, C | audio/video settings | Ipmi: 4, C: 11, K: 34 |
| `libSceMbus` | Ipmi, K, C | communication with system services | Ipmi: 4, C: 8, K: 33 |
| `libSceRegMgr` | K, C | system settings | C: 5, K: 5 |
| `libSceSysmodule` | K, C | loading policy and module preload | C: 12, K: 43 |
| `libSceIpmi` | K, C | IPC to system services | C: 9, K: 18 |

This closure is **9 Sony modules + the executable = 10 objects**, not 10 Sony modules.
In this set all files are available. There is a cycle K ↔ C and C needing itself through C;
the algorithm must recognise objects already in the graph. S05 gives "10 modules" — here the number is
recalculated from the files, with the distinction of handle 0.

Ten imports C → K have no export in the corresponding K library (all GLOBAL):
`Qsxbb+aty0U` (S05 identifies it as `fork`), `cjt-4ySmYTs`, `t6haf4s-eE0`,
`Pd7KtJ1gybk`, `oc98+zOImus`, `pd02UI9TbOA`, `8fryvN6BDtY`, `edJoqV2FIWs`,
`ngZnQWyUvGI`, `9jJTRrWCWK0`. The remaining imports of this closure find their provider.
S05 bound the missing symbols to 0; **the console behaviour for such imports is not measured**.
This workaround must not be replaced by an unconditional "success" of the production loader.

### Modules loaded after 599

This is the second graph. K loads Sysmodule through 594, then runs its preload policy.
The title's own `DT_NEEDED` does not describe it. I read the existing, local trace
`~/src/orbkit-dev/obj/s05-r4/s05.txt` (VM S05, 18 October): it has **27 requests 594**, counting
Sysmodule and repeated requests for objects already loaded. The S05 wording "27 preload modules"
does not prove 27 new modules. The order of requests:

`Sysmodule, DiscMap, Fios2, libc, Net, Ipmi, Mbus, RegMgr, Rtc, AvSetting, VideoOut,
AudioOut, AudioIn, Ajm, Pad, Camera, NetCtl, Http, Ssl2, NpCommon, NpManager, NpWebApi,
SaveData, SystemService, UserService, CommonDialog, SysUtil`.

`libc` here means Sony's `libc.sprx`, not the static musl of the title. Below are the full needed lists of the
**additional** modules of this variant and its closure (the rows of the earlier table apply
here too). The roles describe the API functions, not proof that a given service is actively used.

| Additional module | Own needed (order) | Role |
|---|---|---|
| `libSceDiscMap.sprx` | K, C | mapping of title files/medium |
| `libSceFios2.sprx` | DiscMap, Sysmodule, K, C | FIOS file-operations layer |
| `libc.sprx` | K, Fios2, C, Sysmodule | system libc variant |
| `libSceNet.sprx` | K, C | network |
| `libSceRtc.sprx` | K, C | clock and calendar |
| `libSceAudioOut.sprx` | Ipmi, Mbus, AvSetting, SysUtil, K, C | audio output |
| `libSceAudioIn.sprx` | Ipmi, AudioOut, Mbus, K, C | audio input |
| `libSceAjm.sprx` | K, C | audio decoder jobs |
| `libScePad.sprx` | Mbus, K, C | controllers |
| `libSceCamera.sprx` | Mbus, RegMgr, K, C | camera |
| `libSceNetCtl.sprx` | Ipmi, K, C | network state and configuration |
| `libSceHttp.sprx` | Net, NetCtl, Rtc, K, C, Ssl, RegMgr, Sysmodule | HTTP |
| `libSceSsl2.sprx` | Rtc, K, Net, RegMgr, Sysmodule, C | TLS/SSL |
| `libSceNpCommon.sprx` | K, C, Dipsw, Ipmi, RegMgr, Rtc, Net, NetCtl, Http, Ssl, UserService, SysUtil | common mechanisms of NP services |
| `libSceNpManager.sprx` | K, C, Ipmi, Rtc, Net, NetCtl, Ssl, Http, Http2, NpCommon, SysUtil, UserService, SystemService, RegMgr | management of NP services |
| `libSceNpWebApi.sprx` | SystemService, K, C, Rtc, Net, Http, Ssl, NpCommon, NpManager, SysUtil, RegMgr | network NP API |
| `libSceSaveData.sprx` | Ipmi, Rtc, UserService, SystemService, SysUtil, K, C, NpManager | game saves |
| `libSceSystemService.sprx` | Ipmi, K, C, RegMgr, Rtc, Mbus, SysCore, VideoOut, Hmd, SysUtil | application life-cycle services |
| `libSceUserService.sprx` | Ipmi, K, C, RegMgr | users |
| `libSceCommonDialog.sprx` | K, C, SystemService, RegMgr, UserService | common dialogs |
| `libSceSysUtil.sprx` | RegMgr, K, C | system utilities/services |
| `libSceSsl.sprx` | Rtc, K, C, Net, RegMgr, Sysmodule | TLS/SSL |
| `libSceDipsw.sprx` | no file — undetermined | diagnostic switches; dependency of NpCommon |
| `libSceHttp2.sprx` | Rtc, K, Http, Net, NetCtl, Ssl, RegMgr, Sysmodule, C | HTTP, newer interface |
| `libSceSysCore.sprx` | Ipmi, K, C | system core services |
| `libSceHmd.sprx` | Usbd, Sysmodule, GnmDriver, Mbus, VideoOut, RegMgr, SysUtil, K, C | VR kit |
| `libSceUsbd.sprx` | K, C | USB |

This variant covers 35 available module files and the missing `libSceDipsw.sprx`; its own
needed list cannot be read. S05 recorded an NpCommon loading error and still reached
`main`. **ASSUMED:** a similar set will be attempted for this SDK/procparam/appinfo; the exact
set and the success of init require B. They are not direct imports of the title, nor are they all
absolute conditions of hello. For B, a local directory of system libraries outside the repo has to be provided,
not selectively nine files, and preload errors must be logged.

Important for choosing the provider: `libSceSsl.sprx` has MODULE_INFO `libSceSsl` v0x0101, while
`libSceSsl2.sprx` has the same name with v0x0201. Both export the library `libSceSsl` v1.
Http and NpCommon need the module `libSceSsl` **v0x0201**. Therefore the simple graph of name→file
describes all the needed lists that were read, but does not decide the correct version of the file.
The current name lookup with an appended `.sprx` may choose the older variant; a later explicit
594 of Ssl2 may leave both providers. This is a measured case of an identity collision in preload,
not only a hypothetical future versioning gap. Without B it is not known whether a preload error
will stop this start, or will be handled like the NpCommon error in S05.

## 3. Dynlib: real gaps and mechanisms already present

| Image | RELATIVE (8) | 64 (1) | GLOB_DAT (6) | JUMP_SLOT (7) | DTPMOD64 (16) |
|---|---:|---:|---:|---:|---:|
| `exp_host.oelf` | 1629 | 0 | 2 | 77 | 0 |
| `libkernel.sprx` | 195 | 10 | 0 | 58 | 0 |
| `libSceLibcInternal.sprx` | 702 | 1169 | 0 | 136 | 3 |
| `libSceGnmDriver.sprx` | 7 | 4 | 0 | 32 | 0 |
| `libSceVideoOut.sprx` | 26 | 3 | 0 | 76 | 0 |
| `libSceAvSetting.sprx` | 3 | 3 | 0 | 47 | 0 |
| `libSceMbus.sprx` | 3 | 3 | 0 | 43 | 0 |
| `libSceRegMgr.sprx` | 3 | 3 | 0 | 8 | 0 |
| `libSceSysmodule.sprx` | 589 | 3 | 0 | 53 | 0 |
| `libSceIpmi.sprx` | 5 | 102 | 0 | 25 | 0 |

MEASURED: the set of types in the static closure is `64(1), GLOB_DAT(6), JUMP_SLOT(7),
RELATIVE(8), DTPMOD64(16)`. The additional preload graph above uses 1/7/8/16.
The current `sce_apply` handles all these types, and also NONE, DTPOFF64 and TPOFF64.
**No COPY, IRELATIVE, TLSDESC or PC32 were found** in these sets; their lack of implementation
is not a demonstrated blocker of this title. 596 returns success without copying and for these tables
it needs no additional work. An SCE hash instead of a linear scan, and COW, are M2 improvements,
not the first condition of hello.

Requirements and state:

| Element | MEASURED: implementation / lack | Meaning for the goal |
|---|---|---|
| 599 after the change to exec | today `sce_load_needed` only from handle 0; an already found module is skipped together with its recursion | the current graph from the title loads K and further its dependencies; **after** K is preloaded by exec this path will skip its dependencies. All roots of exec must be walked, not only find K |
| Unresolved import | `sce_resolve`/`sce_apply` ends with an error also for WEAK without an export | ten strong imports of C block relocation; policy in op-s98.6 |
| Symbol identification | decodes `NID#lib#module`, translates local ids to names and searches in the correct module/library | the mechanism already exists; a global search for the first NID must not replace it |
| SCE versions and attributes | `sce_libref` reads the version, but the resolver compares only names, not versions/attributes | in the 599 graph module versions 0x0101, exception VideoOut 0; imported libraries v1. In preload the Ssl/Ssl2 collision described above occurs; selection of a compatible provider is needed, the effect on hello to be checked |
| TLS of handle 0 | PT_TLS 8 B, align 32, init size 0; the kernel will compute `tls_offset=0x20` | 608 and relocations already have the mechanism; libkernel must allocate the TCB/DTV and set FS through 165 |
| TLS of C | init 0x180, mem 0x560, align 0x10, three DTPMOD64 | dynamic TLS is handled by the userspace of libkernel; the kernel gives the index and metadata. Do not add a second TLS allocator in the kernel |
| Empty PT_TLS of modules | K and the seven others have filesz=memsz=0, align 1 | the current code gives an index also to such PHDRs; the compatibility of the flags/indexes of 608 is to be checked in B, no proof of a blocker |
| Init/fini | the parser distinguishes the absence of DT_INIT from the value 0; 608/649 return addresses | all nine modules have init at offset 0; zero must not be treated as the absence of init |
| Order of 592 | currently the insertion order into the TAILQ, before the recursion of dependencies | libkernel runs init in this order, skips handle 0; there is no proof that sorting from leaves must be imposed. Cycles exclude a naive topological sort |
| Init convention | S04: libkernel calls `init(args,argp,module_start)`; fini on unload/exit in reverse | the kernel maps and exposes addresses; it does not run constructors itself |
| Application constructors | DT_INIT=DT_FINI=0x6f194, DT_INIT_ARRAY=0xab7b0, size 8 B | run by crt/static musl, not by the kernel nor by call_preloaded_init skipping handle 0 |
| 591 | hashes the name; fixed in op-s98.10 | the correct form for `sceKernelGetSystemSwVersion`; do not add a fallback on NID text against the console measurement |
| 608/649 | size 0x1a8 and output size=0; indexes 1/2/8 are present; unwind/flags incomplete | the fields needed for the start are mostly already present; missing fields are not in themselves evidence of a hello blocker |
| 659 | today returns the same list as 592, the console has a narrower one | the `sceKernelGetModuleList` wrapper uses both (orbdata `IuxnUuXk6Bg.stub_calls`); B must check whether the host sees K and finds the export |

S04 contains an older claim about dlsym also by NID text; the console measurement
of 19 October and the current code after op-s98.10 take precedence. Similarly, the general chapters already describe
the target MAP_SYSTEM/appinfo, which are **not yet present** in the read `sce_vm.c`.

## 4. Syscalls from start to result

The orbdata facts confirm **up to which number the export/stub reaches on the measured paths**;
they do not prove that init will always call it. `core.json.functions.<NID>.syscalls` and `.stub_calls.calls`
must be read together. Example: `IuxnUuXk6Bg` has stub calls 659 and 592 despite the empty list
`syscalls`; the memory ioctl path is sometimes in stub calls despite an abort/log trace in `syscalls`.
Therefore the init syscalls were not extracted from the union of exports alone.

Example anchors from the pinned revision:

- `9JYNqN6jAKI` → 601, stub 0x1dd0, call 0x22d8c; op 7 confirmed by the console.
- `6c3rCVE-fTU` → 5, `AqBioC2vF3I`/`DRuBt2pvICk` → 3,
  `FN4gaPmuFV8`/`FxVZqBAA7ks` → 4, `t0fXUzq61Z4` → 92,
  `juWbTNM+8hw` → 95, `HoLVWNanBBc` → 20.
- `Mv1zUObHvXI` → 202; `kernel.json.kernel.calls.found` at 0x1a88c gives
  `kern.sdk_version`. Reading the function 0x1a850–0x1a90f confirms a 4 B read, formatting of the version
  into a buffer and writing the number at +0x24 (own description, without a Sony listing).
- `959qrazPIrg` and `WB66evu8bsU` → 598; `cmo1RIYva9o` (mutex init) → 557,
  additionally the paths 598/20/587; `xeu-pV8wkKs` → 585, `JGfTMBOdUJo` → 602.
- The first 599 and 596 need no export: stubs from `kernel.json.kernel.stubs.found`
  at 0x1d90 and 0x1d50; their place in init comes from S05, not from guessing the syscall name.

The table below distinguishes the certainty of entering the path:

- **P** — certain from the host code or from unconditional init steps described in S05, after
  unblocking the earlier stages. It does not mean every call must succeed.
- **S** — recorded in the S05 VM, but for this title/configuration still **ASSUMED**.
- **M** — possible: the import exists or there is a conditional/error path; no proof of execution.
- **E** — exit/finalisation along the lines of the target; does not block printing the six lines itself.

The status **missing** means a non-live slot and ENOSYS. `withheld` in the contracts is a policy;
454 is a different case: it is in `undecided`, **has no record with status=withheld**, and is not
live either. None of the 18 politically withheld syscalls is a demonstrated condition of hello.

| No. | Name | Certainty | Why needed / possible | Status today | Known behaviour and limit of evidence |
|---:|---|:---:|---|---|---|
| 1 | exit | E | termination of crt | implemented | the S05 application ended with 7; not a new measurement of this host |
| 3 | read | P | host: configuration, possibly overlay files | missing | no separate measurement of errors of an ordinary game |
| 4 | write | P | host: copy of each log line; init logs | implemented | 601 is the second channel, it does not replace the write of the file |
| 5 | open | P | host: cfg and log; init: devices | missing | S05/VM the lack of open stopped dmem |
| 6 | close | P | closing cfg; finalising the log | implemented | live |
| 10 | unlink | M | sceKernelUnlink in overlay | missing | the import does not prove the call |
| 20 | getpid | P | init: pid, appinfo, pthread | missing | S05/VM ENOSYS led to a wrong pid and a trap |
| 53 | sigaltstack | M | sigaltstack from overlay/failure path | missing | import, no proof of execution in hello |
| 54 | ioctl | P | dmem init: size and allocation via ioctl | missing | dmem contract in S02/S05; not the native device semantics |
| 73 | munmap | S | releasing mappings in init | implemented | console pages16k_unmap confirms the 16 KiB granularity |
| 74 | mprotect | S | protection of the dmem mapping | implemented | basic 16 KiB present; GPU prot missing |
| 75 | madvise | M | release of flexible memory, libc/overlay | missing | no proof for hello |
| 92 | fcntl | P | host: F_DUPFD, overlay: FD_CLOEXEC | missing | host comment: ordinary game, F_DUPFD attempts EINVAL; the host tolerates the error |
| 95 | fsync | E | host fsync after run.end | missing | failure gives a note; not a condition for printing |
| 99 | netcontrol | S | network init attempt from preload | missing | S05/VM ENOSYS tolerated |
| 113 | socketex | S | socketex init attempt | missing | S05/VM ENOSYS tolerated |
| 116 | gettimeofday | M | real time for overlay | missing | export ejekcaNQNq0; the import does not mean a call |
| 120 | readv | M | readv of static libc | missing | buffered reading may choose this path |
| 121 | writev | S | writev of libc/logging | missing | S05 indicates it as needed for FreeBSD; not in the final trace of 838 entries |
| 128 | rename | M | rename in overlay | missing | no call in hello itself |
| 136 | mkdir | M | mkdir, preparation of relative overlay paths | missing | cfg/log use absolute paths |
| 137 | rmdir | M | rmdir in overlay | missing | no call in hello itself |
| 165 | sysarch | P | TLS of the main thread: SET_FSBASE | implemented | S04/S05; the adapter is limited to FSBASE |
| 188 | stat | M | sceKernelStat/overlay | missing | requires the layout from before ino64 |
| 189 | fstat | M | _fstat of static libc | missing | possible with buffered I/O; COMPAT11 |
| 194 | getrlimit | M | reading of limits in libc/overlay | missing | import; the 2 MiB stack is already described by the contract |
| 202 | __sysctl | P | arandom, appinfo, MIB 41, pagesize, firmware | partial | console: 64 B, 72 B, MIB41=0; kern.sdk_version needed for the exact stamp |
| 209 | poll | P | static musl: check of fd 0–2 through interpretation of auxv[23] as AT_SECURE | missing | reading of this ELF and the FreeBSD writer: with the present auxv the call happens before main; the error leads to a halting instruction |
| 232 | clock_gettime | S | init time and overlay | partial | console confirms id 15 for process time; the adapter is partial |
| 235 | ktimer_create | M | ktimer_create, remaining experiments/overlay | missing | not a demonstrated condition of hello |
| 236 | ktimer_delete | M | ktimer_delete | missing | ditto |
| 237 | ktimer_settime | M | ktimer_settime | missing | ditto |
| 238 | ktimer_gettime | M | ktimer_gettime | missing | ditto |
| 239 | ktimer_getoverrun | M | ktimer_getoverrun | missing | ditto |
| 240 | nanosleep | M | usleep/nanosleep, waiting | missing | no proof that hello must sleep |
| 253 | issetugid | S | issetugid during libc/preload init | missing | S05/VM ENOSYS tolerated |
| 331 | sched_yield | M | sched_yield during synchronisation | missing | S05 lists it in the set, not in the final trace |
| 340 | sigprocmask | P | signal masking around init/pthread/dynlib | missing | console: how=99 gave 0; no general proof of identity with FreeBSD |
| 362 | kqueue | S | queue initialisation by the libraries | implemented | S05/VM two entries; live |
| 416 | sigaction | P | setting signal handling during init | missing | S05/VM one entry |
| 431 | thr_exit | M | termination of an additional thread | missing | not in the final trace of S05 |
| 432 | thr_self | P | identifier of the main thread | missing | S05/VM one entry |
| 433 | thr_kill | M | raise → thr_kill, error path | missing | console: a wrong tid gave 0; hello without an error does not call raise |
| 454 | _umtx_op | M | slow path mutex/cond, init and constructors | no record; undecided | undecided; the export experiment hung/crashed; a direct ENOSYS does not determine the ABI of the wrapper |
| 455 | thr_new | M | creation of an additional thread through scePthreadCreate | missing | the import does not prove thread creation by hello |
| 464 | thr_set_name | M | process/thread name in the S05 path | missing | S05 reading; console wrong tid: 0; not in the final trace |
| 466 | rtprio_thread | P | priority of the main thread | missing | S05/VM one entry |
| 477 | mmap | P | libc heap and TLS/stack; later dmem | partial | S05/VM MAP_SYSTEM 0x2000 was critical; basic 16 KiB present |
| 478 | lseek | M | lseek of static libc/overlay | missing | import; cfg is read sequentially |
| 482 | shm_open | S | shm_open in init | missing | S05/VM ENOSYS tolerated; in stable/15 COMPAT12 |
| 487 | cpuset_getaffinity | S | affinity of the libc constructor | missing | S05/VM ENOSYS tolerated |
| 532 | regmgr_call | S | regmgr in init/preload | missing | S05/VM ENOSYS tolerated |
| 538 | evf_create | S | evf_create from preload | missing | S05/VM ENOSYS tolerated |
| 557 | namedobj_create | P | namedobj mutexes of libc/K | missing | S05/VM ENOSYS critical; the prototype id was ASSUMED |
| 558 | namedobj_delete | S | namedobj cleanup in init and later | missing | S05/VM 20 entries; the full console semantics not determined here |
| 585 | is_in_sandbox | P | choice of the system path variant | missing | console GoldHEN 0; not a measurement of this game |
| 586 | dmem_container | P | choice of the dmem container | missing | console GoldHEN 0; S02 a different run 0x30000000 — not one universal constant |
| 587 | get_authinfo | S | authinfo, choices of modes and permissions | missing | S05/VM 147 ENOSYS, the start passed |
| 588 | mname | P | names of system mappings | missing | S05/VM ENOSYS critical |
| 591 | dynlib_dlsym | P | init of modules and host: lookup of the firmware version | partial | console: by name; not NID text; module_start may give ESRCH |
| 592 | dynlib_get_list | P | list for init and the fallback GetModuleList of the host | partial | console GoldHEN 33 entries; not the expected number for this game |
| 593 | dynlib_get_info | S | module query from initialisation | missing | S05/VM ENOSYS tolerated; console writes 0x160 B |
| 594 | dynlib_load_prx | P | Sysmodule and later preload | partial | console Random: export works before DT_INIT |
| 595 | dynlib_unload_prx | M | rollback/init failure or unload | partial | console: the same handle after the second load, refs 2, two unloads |
| 596 | dynlib_do_copy_relocations | P | copy relocations stage in init | partial | no COPY in the examined images; no-op suffices for these tables |
| 598 | dynlib_get_proc_param | P | procparam and compiled SDK | implemented | 598 exists; do not confuse the SDK of the title with the firmware |
| 599 | dynlib_process_needed_and_relocate | P | first action of the K entry | partial | an error causes a trap; S05/VM SIGBUS |
| 601 | mdbg_service | P | each line: DebugOutText, op 7 | partial | console and hello.app.expected; the needed subset already works |
| 602 | randomized_path | S | randomized_path, dependent on sandbox/path choice | missing | console GoldHEN success, empty text; S05/VM ENOSYS tolerated |
| 605 | workaround8849 | P | probe of workaround8849 in init | missing | console EINVAL; S05 used ASSUMED 0; success is not a proven condition |
| 608 | dynlib_get_info_ex | P | list of info/TLS/init for modules | partial | console size=0x1a8, output size=0; current code consistent in this scope |
| 610 | budget_get_ptype | S | ptype in libc/init | missing | S05/VM ENOSYS tolerated |
| 612 | get_proc_type_info | S | process type in Sysmodule choices | missing | console EINVAL for the probe; S05/VM ENOSYS tolerated |
| 649 | dynlib_get_obj_member | P | init/fini address and moduleparam | partial | console supports more indexes; 1/2/8 needed here already exist |
| 652 | process_terminate | M | emergency termination on init error | missing | not a number requiring success on the healthy path |
| 653 | blockpool_open | S | attempt to open blockpool in dmem init | missing | S05/VM ENOSYS tolerated |
| 659 | dynlib_get_list2 | P | host's GetModuleList selects the variant and the 592 fallback | partial | console GoldHEN 1 entry versus 33 from 592; selection still undetermined |

Do not copy the whole list of numbers from S05 into NOPROTO without contracts/tests. In particular
188/189 need the stat ABI from before ino64 (`COMPAT_FREEBSD11`), 482 COMPAT12, and 454 a separate
decision on ABI. The bare `_umtx_op` from the payload gave ENOSYS; this does not prove
that mutex handling performed by the original `scePthread*` can be skipped.

The local S05 trace has 838 entries and 43 distinct names/numbers. The table also covers additional
host operations and possible imports; **it is not a new measurement of the 43 numbers of this eboot**.
Calls 235–239 and the direct memory functions of other experiments are imported, but the choice of
`hello601` does not run their experiments. They are not a certain part of the path merely by import.

## 5. Process environment and the required result

| Element | Requirement / fact | What the kernel gives today |
|---|---|---|
| Input stack | K gets `rdi=&argc`, then argv, NULL, envp, NULL, auxv; K passes to the application `rdi=ap`, `rsi=cleanup` | sysvec inherits the FreeBSD amd64 stack format; there is a fixed 2 MiB stack and 16 KiB guard. The entry through K is missing |
| AT_ENTRY | address of the **application's** entry, K requires a non-zero value | currently the correct obj->entry, but the process starts at the same address instead of in K |
| AT_BASE | base of the mapped K; not the entry of K | 0 today; S05: among the collected types 0–23 K directly consumes only AT_ENTRY |
| AT_PAGESZ / AT_PAGESIZES | 16384 / first value 16384 | present in `imgact_sce` and `orbis_copyout_auxargs`; also hw.pagesize=16384 |
| AT_PHDR/PHENT/PHNUM | a faithful description, if a consumer uses it | phent/phnum set, phdr not set in aa; the native writer emits AT_PHDR=0. Own PHDR is outside the mapped image. According to S05, K does not read it; do not declare a complete Sony auxv |
| Auxv of static musl | an additional consumer after the jump to the application; the types of the OpenOrbis SDK are not entirely FreeBSD types | type 23 is AT_STACKPROT=3 in the kernel, and AT_SECURE in musl; it forces a check of the standard fds through poll. Type 16 is a canary instead of HWCAP, 32 is PS_STRINGS instead of SYSINFO; the meaning of later uses requires a separate check |
| Procparam | the PHDR address of the title through 598, after RELATIVE correct pointers to the libc/mem/fs parameters | retrieval supported; the success of 599 must precede consumption of the pointers |
| Appinfo | 72 B for `{1,14,35,pid}`; K uses flags among others, the overlay may ask for TitleId | today the MIB goes to native FreeBSD, where 35 means the process environment. No Sony adapter |
| `{1,14,41}` | 4 B; in the console run 0 | today the native meaning of SIGTRAMP, not the Sony value |
| Entropy | `{1,37}`, exactly 64 B; otherwise K aborts | passed to FreeBSD; no lack found, verify the length in B |
| Firmware | `kern.sdk_version` must give 0x11008001, so that K creates the text `11.008.001` | no Sony name in the adapter; the native FreeBSD version does not replace this value |
| Other sysctls | kern.smp.cpus, kern.sched.cpusetsize, machdep.tsc_freq; ptc and trcmem had tolerated errors in S05 | today, apart from pagesize, a native passthrough; availability/format of the response depends on the base kernel |
| `/system/common/lib` | the nine modules of the graph and the later preload requests, the original decrypted ELFs of 11.00 | the loader has a fallback for this path, it does not install the contents; the modules must be in the VM image outside the repo |
| `/app0` | the title directory, executable and possibly sce_module; DiscMap tries sce_discmap*.plt | no exec in the code read mounts or remaps /app0. An image/jail layout is needed; a missing discmap may be tolerated |
| `/data` | readable opexp.cfg, writable opexp.log; the log is opened O_WRONLY\|O_CREAT\|O_TRUNC\|O_APPEND before run.begin | no directory creation at exec; VFS will work only with live open/read and rights. Failure of the log open ends the host before the experiment |
| Sandbox | K asks 585/602; chooses `/system/common/lib` or `/<random>/common/lib` | both syscalls missing; the loader creates no randomized alias or sandbox. A consistent non-sandboxed variant is the first candidate for B, consistent with the S05/GoldHEN measurement; it is not a measurement of an ordinary game |
| `/dev` | dmem mandatory in S05; console at libc init; null if musl finds an invalid fd 0–2; gc/dipsw/notification/camera/rng may return an error | no sce_dmem in the current directory; console/null can be provided by devfs. GPU is not needed for the text |
| VM CPU | init and the K stamp contain AVX and BMI1 operations; the correct model and the state of the extensions are required | run.sh defaults to EPYC-Rome, architecture 13 describes the profile; no reason to use qemu64. The actual settings and XCR0 will be checked only by B |

MEASURED earlier on the console through `s05_init_values.expected` (GoldHEN process, elevated
privileges): arandom success 64 B; appinfo success 72 B; MIB 41 success 4 B, value 0;
585=0; 602 success with empty text; 586(-1)=0; 612 and 605 gave EINVAL. The procparam of the GoldHEN host
had 0x60 B and compiled SDK 0x11008001. The raw V5/598 returned EFAULT with the output address preserved;
do not derive from this the rule "598 always fails" — the export
and the current contract have two output pointers. These values **do not describe the appinfo/procparam
of TMPS10054**. In particular, the process identifier of GoldHEN must not be copied into the new game.

**An additional stage of this build, certain statically, which the empty S05 program does not cover:**
`_start`/`__init_libc`/`libc_start_init` were read from its own `exp_host` (0x6f168–0x6f3b3),
the SDK `include/elf.h` and the local FreeBSD base `03d26200a`,
`sys/{sys/elf_common.h,kern/imgact_elf.c}`. Musl collects the auxv up to index 37 and treats a non-zero
type 23 as a signal to check fds 0,1,2 through `poll(...,3,0)`. The inherited FreeBSD writer
always writes type 23 with stack rights; Orbis sets RW, which is 3. With today's 209=ENOSYS
musl stops the process before the constructor and `main`. This is no longer only an "import of poll".
The smallest candidate for B is a correct contract/slot of poll and available fd 0–2 or `/dev/null`,
with error checking preserved. Removing AT_STACKPROT or arbitrarily zeroing type 23 requires
establishing the Sony auxv, because the same stack also reaches the Sony modules.

The only entry of `.init_array` initialises an empty overlay `std::string` and registers its destructor
(function 0x8a20); it is not proof of creating an additional thread. The crt of this build passes
a zero cleanup argument to musl, so the general fini rule of libkernel from S04 does not prove the call of
this callback by this crt on exit. The printout may be counted before full finalisation.

MEASURED from the host code: success requires the following sequence after reaching `main`:
reading the configuration up to EOF → finding hello → opening the log → F_DUPFD attempts (failure
allowed) → run.begin and the build stamp → module list/dlsym → firmware → two experiment
lines (formatting and SHA-1 of the NID in static code) → run.end. All lines go
through `sceKernelDebugOutText` and separately `write` to the file. A failed write before entry into the
experiment blocks its execution. `fsync` and close come later.

The NID printed in hello is `9JYNqN6jAKI`, computed locally; the experiment itself does no lookup
of this symbol. The already completed binding of the DebugOutText import and 601 op 7 are sufficient for this part.
S54 and `tests/orbis/klog.py` describe removing the kernel prefix before `<118>`; the expected six
lines omit the host notes. The conformance of the firmware content is a separate condition, not an effect of
log normalisation.

## 6. Backlog by M2 and M3

Sizes: **S** — small, local change; **M** — several cooperating paths and compatibility checks; **L** — a subsystem or significant ABI semantics. These are engineering estimates (ASSUMED),
without time commitments. The beads assignments are read from S05/harden-dynlib/architecture; the lack
of the Beads export prevents confirming the current scope. For `op-s98.3` no description was found in the
available files — I do not assign it an invented title.

| Priority | M2 — loader/dynlib | Size | Existing bead / basis |
|---:|---|:---:|---|
| 1 | Input boundary of the fake SELF: explicit unwrapping with validation of ranges; decision tool vs activator. B first `.oelf` | M | op-s98.17 as the spike's finding; realisation under op-s98.1, exact sub-bead unknown |
| 2 | Exec maps K, entry K, AT_ENTRY of the application, AT_BASE of K, correct stack and rollback | M | op-s98.1, S05 p. 5 |
| 3a | 599 covers all roots from exec, their dependencies and cycles; keep idempotence | M | op-s98.2, S05/harden-dynlib |
| 3b | Establish and implement the policy for the ten unresolved GLOBAL and missing WEAK imports; diagnostics with NID and provider | M | op-s98.6, harden-dynlib (older S05 still points to .2) |
| 10a | Access to the full set of local modules, selection of the Ssl/Ssl2 version and observation of preload errors, a list enabling dlsym of the firmware | M | op-s98.2; sandbox paths shared with M3 |
| 10c | Auxv shared by K and the static musl: resolve type collisions and check secure start, without removing Sony data that is needed | M | op-s98.1; no separate confirmed sub-bead |
| after hello | Validation of module/library versions/attributes, init order against the console, flags 608/659, unload/COW/hash | L in total | epic op-s98; no confirmed assignment of further subtasks; not everything is a blocker of hello |

| Priority | M3 — libkernel and host init | Size | Existing bead / basis |
|---:|---|:---:|---|
| 4 | Contracts and live FreeBSD slots actually used at start-up: pid, signals, main thread, I/O; compatible COMPAT layouts | M | M3.1 indicated in S05; sub-bead id not verified |
| 5 | Adapter 202: appinfo, MIB 41, kern.sdk_version=11.00, other required reads; do not turn the passthrough into a false success | M | op-gf6.5 for appinfo; kern.sdk_version/41 need clarification of the scope. Protection of 202 writes: op-s98.11 |
| 6 | 557/558 namedobj, linkage with mutexes and correct errors | M | op-gf6.6 |
| 7 | MAP_SYSTEM and the other mmap bits actually reached, keeping the isolation of 16 KiB pages | M | op-gf6.7, S02/S05 |
| 8 | 588 mname, correct handling of ranges | S | op-gf6.8 |
| 9 | 586 + dmem devices + size/allocation ioctl + mmap/mprotect with GPU prot | L | op-gf6.7 |
| 10b | Poll 209 for the current auxv, fd 0–2 or devfs null; consistent 585/602, layout of /app0 and /data, cfg and log | M | M3.1 for poll, op-gf6.3 for /app0; no separate id for 585/602 in the available documents |
| conditional | 454 and thread context, if trace B shows the slow mutex path; 558/finalisation | L | S06/undecided; op-gf6.6 for namedobj is not evidence of covering all of umtx |
| after diagnosis B | 587/610, regmgr, blockpool, IPC and the other init attempts with tolerated errors | M–L | op-gf6.5, .8; S05 did not require these calls to succeed before main |

This closes no milestone. The lack of COPY/full unload, incomplete versioning or the lack of
NP services remain compatibility gaps, but this analysis does not automatically raise them to conditions of
this one printout.

## 7. What part B should do first

**First attempt: the existing `exp_host.oelf` on the current kernel, without changing the title**,
in an isolated image with modules outside the repo and `/data/opexp.cfg=hello601`. The goal of the first run
is to capture the recognition of the image, entry/AT_ENTRY and the first stop, not to expect hello.
Static prognosis: `.oelf` will pass the parser, the process will enter crt without a performed 599 and without
libkernel. A separate negative exec of the original `eboot.bin` should show the lack of SELF
recognition. Do not treat the `.oelf` attempt as a pass of running the original container.

Afterwards B should first add/use the correct entry through libkernel and the coverage of its
dependencies by 599, recording the list of objects, the first unresolved relocation and RIP. Without
this, syscall tracing of the further init does not measure the correct path. After resolving the unresolved
imports, proceed through barriers 4–10, reproducing the S05 evidence, but with this build and its
procparam. Keep all ENOSYS/errors; do not implement collectively the returning of zero from stubs.

The capture should distinguish: an exec/parser error, 599 and relocations, init before AT_ENTRY,
entry into `main`, configuration/log and the firmware stamp. The final criterion: six lines of
`.app.expected` after normalising the prefix and `{commit}`, a matching `/data/opexp.log`, and then a
separate check of the output. To complete the full task one must return from `.oelf` to the unchanged
`eboot.bin` through the agreed fake SELF boundary.

## 8. Verification of part A and limitations

The `.oelf` headers were also checked with `llvm-readelf -h -l`, and the import names with `llvm-nm --undefined-only`
on the input ELF. An independent Python read of the structs/offsets counted the SCE symbols
and RELA/JMPREL, reconstructed the maps of local ids, closed the module graph and checked the NID providers.
The headers and the four **whole** data segments of the SELF were compared with `.oelf`; no copy of them
was saved to the repo. The own reader and the working results remain in `/tmp`; the document contains only numbers,
addresses/NIDs as references and descriptions of behaviour. No Sony code, listing or bytes were saved.

The runtime state of this title, the exact preload selection for its SDK and appinfo, the init order
required by the console, the contract of unresolved GLOBAL imports and the behaviour of 454 still require measurement.
These are explicit limits of the static analysis, not results of part B. No kernel or VM tests were run.

Sources in the repo: [S04](s04-dynlib.md), [S05](s05-init-libkernel.md),
[console session](console-2026-10-19.md), [S54](s54-experiment-host.md),
[dynlib hardening](harden-dynlib.md), [loader architecture](../architecture/04-loader-dynlib.md),
[ADR-000](../adr/ADR-000-sony-binary-provenance.md),
[imgact_sce](../../kernel/sys/compat/sce/imgact_sce.c),
[dynlib](../../kernel/sys/compat/sce/sce_dynlib.c),
[dynlib syscalls](../../kernel/sys/compat/sce/sce_dynlib_sys.c),
[VM/sysctl adapters](../../kernel/sys/compat/sce/sce_vm.c),
[contracts](../../contracts/orbis/syscalls.toml).

## 9. Part B, run 1

Host diagnostics 2026-10-19, branch `spike/s98-17-b`, base `cff49d0`.
Source of the VM observation: supervisor report `/tmp/op-s98.17-partB-run1.txt`; in this session
no VM or console was run, no network was used and no commits were made.
The **own homebrew** `obj/exp-host/{exp_host.oelf,eboot.bin}` was read again;
the sizes and both SHA-256 values are identical to the table of part A. No Sony modules were read
and no bytes of them were added to the repository.

### Run reported by the supervisor

VM TCG, declared sources `main cff49d0`, `orbis.ko` loaded at start.
In the guest `/system/common/lib` contained decrypted 11.00 modules from outside the repo,
`/app0` both homebrew files, and `/data/opexp.cfg` selected `hello601`.

- `.oelf`: SIGSEGV, rc 139, sysvec `Orbis ELF64`, no Orbis entries in DTrace.
  Application maps: RX `0x400000–0x4a8000`, R `0x4a8000–0x4b4000`,
  RW `0x4b4000–0x528000`; fixed stack and shared page; no libkernel.
  Core: RIP `0x6f8d6`, RSP `0x7fffffffb998`, RDI `0x7fffffffb9a0`, RSI 3, RDX 0.
- `eboot.bin`: `Exec format error`, rc 126, without sce/imgact lines in the kernel log.
- `/data/opexp.log` was not created.

### 1. The image is dynamic; the lack of libkernel does not prove the static path

In `cff49d0` the activator recognises FE00/FE10 and PROCPARAM, and the format decision is taken
by `sce_dynlib_load`, **not by the tags scanned by `imgact_sce`**:
`dyn == NULL && obj->dynlib == NULL && is_exec` sets `relocated=true`
for a static image. The lack of just one of the segments gives ENOEXEC.
With both segments `sce_parse_dynamic` is run, the object remains unrelocated/pending, and `imgact_sce` loads libkernel when `!obj->relocated`.
The type FE10 alone does not decide dynamism; `PT_INTERP` does not select the FreeBSD rtld.

**This `.oelf` does not meet the static condition.** It has FE10, entry `0x6f168`,
10 PHDRs, `PT_DYNAMIC` (#4) at offset `0x1169c8`, filesz `0x1e0`, and
`PT_SCE_DYNLIBDATA` (#9) at `0x10bba8`, filesz `0xb000`, memsz 0.
The first range ends exactly at the end of the second. There are two LOADs, SCE_RELRO,
PROCPARAM, two INTERPs, TLS and EH_FRAME — the full table in section 1 remains current.
The memsz 0 of DYNLIBDATA does not remove its data: the loader reads them from the file according to filesz.
The SCE string/symbol/RELA/JMPREL and the module identity pass through the existing parser.

A harness compiling the real C of the image parser and the table analysis functions and the static/dynamic
decision block from `sce_dynlib.c` confirmed for **both files**, on the code of
`cff49d0` and after the fixes: preflight 0, dynamic parsing 0, static 0.
Each non-empty PHDR read by the SELF reader gives the same data as `.oelf`.
This is a correct input for our loader; the SELF wrapper does not repair or rebuild its tables. The general
suspicion about an intermediate form of OpenOrbis does not explain this particular file. The recommendation of part A "first `.oelf`"
was correct as an attempt isolating the container; it did not yet promise passing initialisation.

The RIP can be explained without guessing a read of an instruction from the auxv: crt reads argc from RDI,
determines argv, and musl in `__init_libc` interprets auxv[23] as AT_SECURE.
The FreeBSD writer gives AT_STACKPROT=3 at index 23; hence the call `poll(fds,3,0)` from
offset `0x6f2cb`. `poll@plt` is at `0x6f8d0`; its indirect jump reads the GOT
at VA `0xb0270` (file offset `0xb4270`). The on-disk value is **`0x6f8d6`**,
the unrelocated address of the next PLT instruction. With base `0x400000` the call
from `0x46f8d0` thus jumps to the unmapped `0x6f8d6`. RSI=3, RDX=0 and
RDI=RSP+8 match the poll buffer and the return address on the stack. The syscall poll is never reached,
which explains the empty DTrace. This is strong static agreement with the report;
the core file itself and the contents of the auxv from the guest were not analysed.

### 2. SELF fails no profile check in `cff49d0`

The header was parsed again independently with `struct`: magic `0x1d3d154f`,
version/mode/endian/attributes `0/1/1/0x12`, key `0x101`, header `0x400`,
metadata `0x3d0`, filesize `787776`, entries `8`, flags `0x22`, reserved `0`.
The ELF is at `0x120`, extended info at `0x390`, ptype 1. Table of entries:

| # | Properties | SELF offset | filesz = memsz | Link |
|---:|---:|---:|---:|---|
| 0 | `0x110004` | `0x7d0` | `0x540` | metadata → SELF 1 |
| 1 | `0x2804` | `0xd10` | `0xa8000` | PHDR 0 |
| 2 | `0x310004` | `0xa8d10` | `0x60` | metadata → SELF 3 |
| 3 | `0x102804` | `0xa8d70` | `0xc000` | PHDR 1 |
| 4 | `0x510004` | `0xb4d70` | `0x20` | metadata → SELF 5 |
| 5 | `0x202804` | `0xb4d90` | `0x750` | PHDR 2 |
| 6 | `0x710004` | `0xb54e0` | `0x60` | metadata → SELF 7 |
| 7 | `0x902804` | `0xb5540` | `0xb000` | PHDR 9 |

**The list of unmet checks is empty.** All groups of conditions were checked:
profile and file length; the even number of entries and the envelope
(`8*0x50+0x150=0x3d0`, `exinfo+0x70=0x400`); ELF64 LE AMD64 and the PHDR bounds;
ptype; no encrypted/compressed/unknown bits; physical alignment 16 B,
disjointness and bounds of all ranges; equality filesz/memsz; metadata links
and sizes `ceil(filesz/0x4000)*0x20`; indexes, types and sizes of providers;
the limit and disjointness of logical ranges; coverage of all PHDRs, including DYNAMIC
inside DYNLIBDATA; alignment of 16 KiB mappings, filesz≤memsz, VA bounds and the entry in the text.
Do not change the properties masks, do not expect alignment of the SELF payload to 16 KiB,
and do not treat a DYNLIBDATA memsz of 0 as a missing segment.

Together, both symptoms fit a run of **an orbis.ko from before M2**: there even a dynamic
executable started directly, and the SELF was not recognised (fallthrough −1, final ENOEXEC without an SCE log). This is a hypothesis about the deployment, not proof of
the module's identity in the guest. The host HEAD and the string `Orbis ELF64` do not identify
the loaded `.ko`. The alternative is different bytes of the files in the guest. The report contains no
hashes of the guest module/files, so the refusal cannot honestly be assigned to a specific
parser condition. Before the next run the supervisor should compare the hash
of the built, installed and actually loaded module and of both inputs in the guest.

### Fixes and host validation

There is no justified format fix for these two correct files. Minimal fixes of diagnostics and of the
transparency of the path choice were introduced:

- `imgact_sce` chooses libkernel by the presence of `obj->dynlib`, independently of the lifecycle
  of the `relocated` flag. For the examined files the decision is the same as in M2.
- `sce_image_structure` before `exec_new_vmspace` rejects an incomplete pair of dynamic
  segments, duplicates, empty tables and a partial Elf64_Dyn entry. Both segments
  absent still allow running our own static fixture.
- In `sce_image_open` all ENOEXEC pass through one logging exit.
  Previously there was no log for an irregular file or for short/bad reads
  of the SELF, ELF, PHDR and extended-info tables (`goto out` bypassed `bad`). The initial
  short header already had diagnostics. `sce_image_read` now also logs
  an uncovered logical range and a bad/short physical read. Each refusal gives
  one named line through the existing `sce_dynlib_refused` (limit 50/s);
  original I/O errors, e.g. EIO, remain preserved.

The tests `tests/orbis/test_sce_image.py` and the adapter `host/sce_image_shim.h` compile the
production C on the host, build their own freestanding executable from `images/`,
add the OpenOrbis layout described above and generate a SELF with the `fake_self` algorithm
from `build.py` (separate headers and metadata/data pairs as in create-fself).
They do not copy the host binary into the fixture. They cover FE00/FE10, static/dynamic,
both containers, reading of each PHDR, missing/empty/repeated headers, rejection of
encrypted/compressed and faulty metadata, and forced short reads,
ENOEXEC/EIO at each I/O exit of the parser; they count exactly one call of the logger.
The adapter does not test vnode locks, the time limiter, VM mapping or the execution of crt.

Results: 7 new host tests and 5 existing `test_run.py` tests — success
(`python3 -m unittest discover -s tests/orbis -p 'test_*.py' -v`). The reader also passed
the earlier 30 negative and 3 positive fixtures of its own builds
from `/tmp/op-s98-round3`. The harness of the original parser `cff49d0` reproduced ENOEXEC
without a log after forcing a short read of the SELF table; the fixed one logs once.
Cross-compilation of 14 units of the module by Clang 21 and linking `ld.lld -r` into
`/tmp/op-s98-B-kmod-qdgh41c1/orbis.ko` — success with the existing OPENPROSPERO headers; this is not a full kernel build nor an attempt to load the module.
The first manual call stopped at the existing pointer-sign in SHA1
in the unchanged `sce_dynlib.c`; the rerun used
`-Wno-pointer-sign` for this unit, in line with `sys/conf/kern.mk` of FreeBSD. The changed units
passed the full `-Werror`. Beads: `bd prime/show/update op-s98.17 --claim`
reported `openat LOCK: operation not permitted` (update/show also the workspace gate
outside the worktree); the task state remained unchanged. No sync or push was performed.
## 10. Part B, run 2

Source: the read supervisor report `/tmp/op-s98.17-partB-run2.txt`, 2026-10-19,
branch `spike/s98-17-b`, commit `5204346` built in its worktree.
The observations of the execution below come from that report; in this session
only host checks were run, without VM, `check.sh`, console, network and commits.
No bytes of Sony modules were read or added.

### Result of the execution and correction of run 1

The real OpenOrbis fake SELF `./eboot.bin` and `./exp_host.oelf` now pass
exec and entry through the **real libkernel**. The executable is mapped
at `0x400000`, libkernel and eight further modules from `0x800000000`
(27 references); the fixed stack and shared page are consistent with the assumptions.

The first Orbis syscall is **599 `dynlib_process_needed_and_relocate`**.
It returns errno 2 (`ENOENT`); the kernel reports:

```text
sce: pid N (eboot.bin): unsupported dynlib: libSceLibcInternal: cannot bind cjt-4ySmYTs#A#B (error 2)
```

Then libkernel ends with `SIGBUS` (signal 10), RIP `0x800028742`,
inside the first module mapped at `0x800000000`, RSP about
`0x7fffffffbb20`. `/data/opexp.log` is not created. Exec, the fake SELF container
and entry through libkernel work; the next blocker is **3b: unresolved
import in libSceLibcInternal (`op-s98.6`)**, and then the handling of the 599 error
by libkernel, which in this run leads to SIGBUS.

The report confirms the hypothesis from run 1: at that time the **old `orbis.ko`
from an earlier build of the main tree** was used. Trap: the object path under
`MAKEOBJDIRPREFIX` mirrors the path of the source tree; a build from the
worktree has a different output directory for the module than a build of the main tree. Copying the `.ko`
from the old path may therefore deploy the old module despite a successful new build.
The path and hash of the specific built, installed and loaded artifact must be checked. The results of run 1
must not be attributed to the parser of `5204346`.

### Fixes after independent review

- The shared `sce_dynlib_refused` limits the reading and length of each text field:
  `p_comm`, paths/names and the refusal reason. Control bytes below `0x20` and `0x7f`,
  including newline and ESC, are written as `\xHH`;
  truncation of a field does not split an escape sequence. This covers all callers of the helper,
  including refusals of `sce_image_open/read`.
- A mutex protects the shared `last/curpps` for the whole of `ppsratecheck`; the limit remains
  50/s for all processes together. The logging itself is done after the mutex is released.
- The host classifier now also compiles the production cases of
  `PT_DYNAMIC` and `PT_SCE_DYNLIBDATA` from `sce_dynlib_load`, together with validation
  and reading, instead of its own copy of the reading loop. Own ELF and SELF fixtures
  cover DYNAMIC 65520/65536/65552 B (full `Elf64_Dyn` entries) and
  DYNLIBDATA 16777215/16777216/16777217 B. All pass the image preflight;
  values above the limit are rejected by the correct loader code.

Host validation: `python3 -m unittest discover -s tests/orbis -p 'test_*.py' -v`
— 17 tests, success. The logger harness compiles the real helper; it checks
all non-zero control ASCII bytes in each field, long fields and truncation of escapes. The pthread adapter and a constant clock check the protection of the limiter
and the 50 admitted logs with 1600 refusals from 16 threads, in two consecutive
time windows. This is a test of the lock and limit contract on the host, not a measurement of the time
or execution of locks in the kernel. The host harnesses compile C with `-Wall -Werror`.
The changed `sce_dynlib.c` also passed a host cross-compilation for FreeBSD
amd64 with the real OPENPROSPERO headers and `-Wall -Werror`, with the existing
exception `-Wno-pointer-sign` for SHA1. Result:
`/tmp/op-s98-B-run2-kmod-ic2elb05/sce_dynlib.o`; it was not loaded into the kernel.
`git diff --check` — success. Beads still unavailable: `bd prime`,
`bd show op-s98.17` and `bd update op-s98.17 --claim` report
`openat LOCK: operation not permitted`; the task state remains unchanged.

## 11. Part B, run 3

2026-10-20, `main` at `9ff938c` (after op-s98.6), image built from the same tree as the kernel
(`tools/check.sh all`, then `IMAGE_EXTRA=… tools/build/mkimage.sh`). Sony modules only in the VM image.

- 599 ends with success: the missing `libSceLibcInternal` imports get a sentinel (op-s98.6).
- Further, libkernel calls in turn: sysctl, 608 for each module, 600 (`get_proc_param`), 340, 592
  (`get_list`), again 340 and 608, then **20 (`getpid`)**. 20 and 340 (`sigprocmask`) are not in the
  Orbis table: they return `ENOSYS` (errno 78), and the kernel logs `unknown syscall`. Sysctl before and after 599 returns
  errno 3 once (to be checked which MIB).
- After 20 libkernel calls a function with the `getpid` result as argument; this returns a negative value,
  and libkernel ends with its own assertion (message with line 1488, then `int $0x44`). `int $0x44`
  without a gate in the IDT gives #GP, so the process dies with SIGBUS: `rip 0x800029962` in libkernel, the same
  in `eboot.bin` and `exp_host.oelf`. `/data/opexp.log` is not created; `main` is not reached.
- Conclusion: the next obstacle is the FreeBSD syscalls from the libkernel start (list from S05, bead
  `op-gf6.10`), beginning with 20 and 340. Loading of modules (31 in the game versus 9 for us) has not
  been reached yet.

## 12. Part B, run 4

2026-10-20, `main` at `7f18ea9` (after op-gf6.10). 20 (`getpid`) and 340 (`sigprocmask`) work.
Start now stops at the first sysctl after `getpid`: `{1,14,35,pid}` (appinfo) with a 72 B buffer
returns `ENOMEM`. The MIB goes to native FreeBSD, where `{1,14,35}` is `KERN_PROC_ENV`
(process environment), so the buffer is too small. libkernel ends with the same assertion
(`int $0x44`, `rip 0x800029962`, SIGBUS) in `eboot.bin` and `exp_host.oelf`. The sysctl with `namelen` 4 before
599 is the same MIB with `pid` (earlier −1, hence `ESRCH` in run 3).

The next obstacle: adapter 202 for appinfo and the other Sony sysctls at start-up (`op-gf6.9`,
part of the read from `op-gf6.5`).

## 13. Part B, run 5

2026-10-20, `main` at `6c8c5ab` (after op-gf6.9). Both appinfo sysctls `{1,14,35,pid}` end
with success. Further, libkernel calls 600, **610** (`ENOSYS`), 600, **532** `regmgr_call` (`ENOSYS`), 600,
`getpid`, **587** `get_authinfo` (`ENOSYS`), and the last call before the error is **557**
`namedobj_create` (`ENOSYS`). The process dies with SIGBUS in `libSceLibcInternal` at `rip 0x8000c5954`
(offset 0x35954 of this module: a function with just `int $0x44`, i.e. a libc trap), in `eboot.bin` and
`exp_host.oelf` in the same way. This agrees with S05: the lack of 557 is critical (libc mutex), and 532 was
tolerated.

The next obstacle: 557/558 (`op-gf6.6`). 587 and 610 (`op-gf6.5`) come right after it.

## 14. Part B, run 6

2026-10-20, `main` at `06ce4ce` (after op-gf6.6). 557 returns id 1 (name from libc, type 0x101). The next
call is 477 `mmap(0x880000000, 16 MiB, RW, 0x3000)`: 0x3000 = `MAP_SYSTEM` (0x2000) |
`MAP_ANON` (0x1000), the address as a hint. The adapter rejects bit 0x2000 with `EINVAL` (`unsupported
mmap`). Then libc calls 601 `mdbg_service` with op 3 (`ENOSYS`, `unsupported mdbg_service: op 3`)
and ends with an illegal instruction: SIGILL at `rip 0x8000bf383` in `libSceLibcInternal`
(offset 0x2f383), in `eboot.bin` and `exp_host.oelf` in the same way. 610, 532 and 587 still return `ENOSYS`
without effect on this path.

The next obstacle: translation of the `MAP_SYSTEM` bit in adapter 477 (chapter 05; part of
`op-gf6.7`). Op 3 in 601 is most likely a report of a heap error before the interrupt, to be confirmed
after the `mmap` fix.

## 15. Part B, run 7

2026-10-20, `main` at `38c8c6c` (after op-gf6.14). `mmap(0x880000000, 16 MiB, RW, MAP_SYSTEM|MAP_ANON)`
ends with success at the hint address 0x880000000 (dtrace prints the lower 32 bits of the result as
-2147483648). The next libc call is **588** (`mname`, name of a memory range), `ENOSYS`; right after
it libc calls 601 op 3 (`sceKernelDebugRaiseException`) and ends with SIGILL at the same
`rip 0x8000bf383` as in run 6. Libc therefore treats the failure of 588 for its heap as a critical error.

The next obstacle: 588 (part of `op-gf6.8`).

## 16. Part B, run 8 — `main` reached

2026-10-20, `main` at `270fbb4` (after op-gf6.15). **The start of libkernel and libc now runs to the end, and the host application enters `main`:** it writes to stdout `**** Base Mode ****` and
`Gnm Initialize() error:0`, and then to stderr
`eboot.bin: failed to choose direct memory pool: Function not implemented` and ends with
`exit(1)` (no signal, no core). The same in `exp_host.oelf`. The error text comes from
the application itself: choosing the direct memory pool calls **586** (`ENOSYS`).

Along the way, `ENOSYS` is also returned, with no effect on the start, by: 610, 532, 587, 585, 602, **5** (`open`),
**54** (`ioctl`); 591 (`dlsym`) returns `ESRCH` for two symbols, and the sysctls
`kern.proc.ptc` and `vm.ps4dev.trcmem_total` give `ENOENT` (the values are not measured). libc creates further
named objects (ids 2–14).

The next obstacle: direct memory, that is 586 and `/dev/dmem*` (`op-gf6.7`); right after it 5 and 54
(`open`/`ioctl` of the devices Gnm uses), and up to the experiment result `/data/opexp.cfg`.

## 17. Part B, run 9

2026-10-20, `main` at `192b5dd` (after step 1 of direct memory, op-gf6.7; the first run with the new result channel op-57b). Choosing the direct memory pool now passes (586, `open` of `/dev/dmem*`, ioctl
of size). The application keeps writing until the error of the Sysmodule system heap:

```
**** Base Mode ****
Gnm Initialize() error:0
eboot.bin: failed to initialize blockpool: Function not implemented
sce::Gnm::Initialize Error: Get CU Mask Fails (0)
dipsw [0x06]: open failed, err = 0x80020002
[Sysmodule(1263) 1080] sceKernelGetModuleInfo() fails (80020000)
[Sysmodule(1263) 414] ps4GetProcessInfo() fails (ffffffff)
Bus error (core dumped)
```

Syscall trace after the start: 653 `blockpool_open` (`ENOSYS`, log only), `/dev/dipsw` does not exist
(`ENOENT`), **593** (`ENOSYS`; in the console session 593 writes 0x160 B, i.e. `sceKernelGetModuleInfo`),
605 (`ENOSYS`), sysctl with `namelen` 3, and then **594 `dynlib_load_prx`** returns `ENOENT` (the path
of the module to read in the next run). The process dies with SIGBUS at `rip 0x80002a1fa`
in libkernel (most likely an assertion after a failed module load), in `eboot.bin` and `exp_host.oelf`
in the same way. "Get CU Mask Fails" is Gnm without `/dev/gc` — it does not stop the start.

The next obstacles: 593 (`get_module_info`) and module loading through Sysmodule (594 with modules
from outside the image, preload of 31 game modules, part A §2); then `/dev/dipsw`, blockpool 653 and GPU.

### Finding from the image of branch `m2/module-info` (593)

With a working 593 the Sysmodule messages about `sceKernelGetModuleInfo` disappear. dtrace with `copyinstr`
shows the path of the failed 594: **`/(null)/common/lib/libSceSysmodule.sprx`**. libkernel builds it
from the template `/%s/common/lib/...` (sandbox variant, S05 step 10), because 585 `is_in_sandbox` gives `ENOSYS`,
and 602 `randomized_path` is also `ENOSYS`, so the sandbox word is `NULL`. The GoldHEN host process on
the console got 585 = 0 and 602 = success with empty text (`s05_init_values.expected`), i.e. the variant
`/system/common/lib`. The next obstacle: 585 and 602 for Sony processes (`op-gf6.11`), consistently
with the non-sandboxed file layout.

## 18. Part B, run 10 — module preload works

2026-10-20, `main` at `32a7b07` (after 593 and 585/602). libkernel loads Sysmodule from
`/system/common/lib`, and Sysmodule preloads **24 modules** through 594 (list from dtrace `copyinstr`:
libc, DiscMap, Fios2, Net, Ipmi, Mbus, RegMgr, Rtc, AvSetting, VideoOut, AudioOut, AudioIn, Ajm, Pad,
Camera, NetCtl, Http, Ssl2, NpCommon, NpManager, NpWebApi, SaveData, SystemService, Sysmodule),
in the order of S05 (§2). The only failure: `libSceNpCommon` needs `libSceDipsw`, which is not
in the image or in the local store (the store has only `system/common/lib`; Dipsw lies on the console
in `system/priv/lib`).

The application goes on and logs further gaps (none of them alone stops the start):
`/dev/dipsw` does not exist (`isDevelopmentMode dipsw open failed`, many times),
`[DiskMap BitmapInfo] socket() failed` (97 `socket` is not live), 653 blockpool, Gnm without `/dev/gc`.
The last ones before the error:

```
[IPMI(1263) 153] sceIpmiMgrCreateClient, pServiceName[SceLncService], pClient=…, m_clientKid=0x8002004E
[IPMI(1263) 115] ClientImpl::~ClientImpl(), m_clientKid(0x8002004e:) has not been destroyed.
Illegal instruction (core dumped)
```

The IPMI client for the service `SceLncService` (launcher) is not created: 622 (IPMI call) returns `ENOSYS`
(0x8002004E = `ENOSYS`), and the module ends with SIGILL at `rip 0x80026c318`. This is the first point where
the title needs a **system service** through IPC — the area of chapter 08 (S15, `op-5ry.19`).

Next obstacles, from the largest: IPMI 622 and the `SceLncService` service (design, chapter 08);
`libSceDipsw` and other modules from `system/priv/lib` (data from the owner); `/dev/dipsw`; 97 `socket`.

## 19. Part B, run 11

2026-10-20, `main` at `55c3b83` (after op-s98.20), image with the modules `system/priv/lib` from the 11.00 dump
(outside the repo). `libSceDipsw` loads (no `NpCommon needs libSceDipsw` error). The start reaches
the first calls of services through IPMI and stops on them:

```
[NpMgrSdkInit   ] sceNpManagerPrxStart() sceNpManagerIntInit failed. ret = 0x8002004e
[SceLncUtil] …lnc_util_ipc_client.cpp(418) getAppStatus: LNC_ISOK::0x80940001
Bus error (core dumped)
```

Both errors are the lack of 622 (`ENOSYS`): NpManager does not connect to `SceNpMgrIpc`, and LncUtil does not get
the application status from `SceLncService` (`0x30013`, S22 §5). Further progress requires IPMI (`op-gf6.16`,
waiting for the measurement `op-5ry.58`) and the original services SysCore/ShellCore (`op-gf6.19`, chapter 08).

## 20. Part B, runs 12 and 13

2026-10-21. Run 12, `main` at `a55fae8` (after IPMI step 1): since op-gf6.5 the process gets the
measured profile of the title, so Sysmodule loads `libSceFios2` and `libc` from `/app0/sce_module`
(as on the console), not from `/system/common/lib`. The VM image did not have this directory; after adding
modules from the OpenOrbis package (outside the repo) the loader rejected them as `overlapping SELF logical
ranges`. Fixed in op-s98.22 (`7602195`, `docs/research/m2-self-overlap.md`).

Run 13, `main` at `7602195`: the preload of 26 modules ends with success, and the start reaches the same
place as run 11 (NpMgr messages `0x8002004e` and LncUtil `0x80940001`, then
SIGBUS in `eboot.bin` at `rip 0x46f2d4`). The dtrace trace pairing each `ENOSYS` with its number
shows that **eboot does not call 622 even once**; the conclusion from run 11 (lack of 622) was wrong.
`ENOSYS` is returned in turn by: 532 `regmgr_call`, 653 `blockpool_open`, 612, 605, **97 `socket`**,
99 `netcontrol`, 113 `socketex`, **538 `evf_create`**, **480 `ftruncate`**, **209 `poll`**.

- The NpMgr message comes right after 538 (`evf_create`): `0x8002004e` is `ENOSYS` from the event flag,
  not from IPMI (`op-gf6.17`).
- The LncUtil message has no `ENOSYS` from 538 before it; its cause is to be determined when the IPMI client reaches 622.
- The last calls before SIGBUS: `shm_open` (success), 480 `ftruncate` (`ENOSYS`), 209 `poll`
  (`ENOSYS`). The shared memory object stays with size 0, and access to its mapping
  gives SIGBUS.

Next obstacles: the syscalls of the `freebsd` class from the contract that are still `missing` (189 of 364,
among them 97, 209, 480), and 538 and the rest of the event flags (`op-gf6.17`).

## 21. Part B, runs 14 to 16 — hello601 runs like on the PS4

2026-10-21. Every run starts the app inside the jail: `jexec -d /app0 sony /app0/eboot.bin`.

- **Run 14** (`main` at `afcb79e`, event flags merged, freebsd-class not yet): NpMgr's error changes
  from `0x8002004e` (ENOSYS) to `0x80020016` (EINVAL); SIGBUS from 480 `ftruncate` remains.
- **Run 15** (same tree, full failure trace): the EINVAL is 538 `evf_create(name, attr=0x121, 0)`;
  the kernel accepted only attr bits 0x33 (fixed in op-gf6.28). Other failures noted for later:
  477 `mprotect(0xfe0000000, 0x10000, 0x10)` gives EINVAL (Sony protection bit 0x10), and several
  `open` calls give ENOENT.
- **Run 16** (`main` at `4f1490b` plus op-gf6.28, i.e. `3cc1b08`): no crash and no core dump. The
  app reaches `main`, runs hello601 and writes to `/data/opexp.log`:

  ```
  <118>run.begin hello601
  <118>stamp    commit e53bd78+op430fce5   package IV0000-TMPS10054_00-OPEXPHOST0000000.pkg   title TMPS10054
  <118>stamp    firmware 11.008.001 (0x11008001), rc 0
  <118>sce.hello mdbg_service op 7 reached the log
  <118>sce.hello nid sceKernelDebugOutText 9JYNqN6jAKI
  <118>run.end hello601
  <118>ps4-abi: host: done; close the title with the PS button
  ```

  Apart from the resolver diagnostics (`ps4-abi: ... linked symbol`, `asked by name`), the lines
  equal `tests/experiments/hello601.app.expected`. Then the app idles waiting for the PS button, as
  on the console. **This is the demo goal of op-s98.17.**

The services are still missing and their errors are not fatal for this start: NpMgr and LncUtil
(`getAppStatus` `0x80940001`) report errors and the app continues. Still ENOSYS on the start path:
532 `regmgr_call`, 653 `blockpool_open`, 612, 605, 99 and 113 (Sony networking). Next: the original
services (SysCore/ShellCore, chapter 08), named open of shared event flags (op-gf6.30), and a
driver for this run inside the repository so that the demo becomes a gate check.

**Gate check (op-gf6.31, 2026-10-21):** run 16 is now the runner group `title`
(`tests/orbis/title_guest.py`); its inputs, SKIP policy and oracle are in chapter 12, "The title
check (T1)".
