# S31 — VM console identity (op-q8o.15)

2026-11-03. **Static READ and design only.** Recommend **synthetic testkit,
assist mode**: IDPS product `0x0182`, dipswitch 2 on, switch 0 off. This removes
the genuine-CEX trophy signature requirement, admits the development/assist PKG
header path, and preserves the retail ESFM key selection. It does **not** prove
that Celeste will register trophies: binding, configuration installation and
VM-local trophy storage remain separate requirements.

## Evidence and scope

**READ** = original decrypted PS4 11.00 **userspace**, inspected statically;
**REPO** = current OpenProspero implementation; **ASSUMED** = proposed VM policy
or an unmeasured consequence. No retail kernel, content/key dump files, key
values, decryption, build, VM/console execution, commit or bead mutation.
Only this note is added. `bd show op-q8o.15` failed opening the shared Dolt
database (`openat LOCK: operation not permitted`); no passive issue export was
available. Scope follows the owner's full request in this session.

Addresses are ELF virtual offsets, not file offsets or runtime addresses:
**L** = `system/common/lib/libkernel.sprx`; **K** = `libkernel_sys.sprx` in that
directory; **D** = `system/priv/lib/libSceDipsw.sprx`; **C** =
`system/vsh/SceShellCore.elf`; **S** = `system/common/lib/libSceSysmodule.sprx`;
**N** = `system/common/lib/libSceNpCommon.sprx`. All are under the owner's
`~/ps4-abi-store/ps4/firmware/11.00/`, outside the repository.

| READ image | SHA-256 |
|---|---|
| L | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| K | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| D | `ab03496f21b6406a5ddda796bad10bf206313204721f12b1156b94ef08e6fafa` |
| C | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| S | `43c456e00b59b2bd1303023cbcb463f50c0647854b4837468f8fc6c290b55c23` |
| N | `e287986bcbd019553f913215d8ffb1f5bc05b2113e5c6326ac688745a4b509f3` |

READ method: SCE dynamic symbol/relocation tables, NID names from orbdata's
`external/ps4libdoc`, bounded instruction reads and call references. The actual
11.00 exports, rather than historical libdoc presence alone, determine the
census. Existing ABI references: orbdata `measured/ps4/libkernel/{core,kernel}.json`;
[m3-authinfo](m3-authinfo.md), [t1-dipsw](t1-dipsw.md),
[t2-preload-param](t2-preload-param.md). New results below are prose and
addresses; no Sony code/disassembly or key bytes are reproduced.

## 1. Product predicates and independent mode sources

### IDPS family — READ

Every product predicate below reads **16 bytes** from `machdep.idps` through
`sysctlbyname` (L+`0x11300`, K+`0x11e70`). Let **P** be the big-endian u16 at
IDPS bytes 4–5. Raw little-endian comparisons `0x8101/0x8201/0xa001` mean
products `0x0181/0x0182/0x01a0`; they are not additional product codes.
Values in this table assume successful reads.

| Export | L / K address | Exact true condition |
|---|---|---|
| `sceKernelIsDevKit` | `0x1ba10` / `0x1c580` | P = `0x0181` |
| `sceKernelIsGenuineDevKit` | `0x1ba80` / `0x1c5f0` | P = `0x0181`; identical product test |
| `sceKernelIsTestKit` | `0x1baf0` / `0x1c660` | P = `0x0182` |
| `sceKernelIsGenuineTestKit` | `0x1bb60` / `0x1c6d0` | P = `0x0182`; identical product test |
| `sceKernelIsCEX` | `0x1bbd0` / `0x1c740` | `0x0183 <= P < 0x0192`, **or** P = `0x01a0` |
| `sceKernelIsGenuineCEX` | `0x1bc90` / `0x1c800` | `0x0183 <= P < 0x0192` only |
| `sceKernelIsGenuineKratosCex` | `0x1bd10` / `0x1c880` | P = `0x01a0` |
| `sceKernelIsKratos` | `0x1bd80` / `0x1c8f0` | P = `0x01a0`, or P = `0x0181` **and** dipswitch `0x61` reads exactly 1 |
| `sceKernelIsGenuineN` | `0x1bea0` / `0x1ca10` | `(P & 0xffc0) == 0x0180` **and** IDPS byte 6 bit 1 set |
| `sceKernelGetProductCode` | `0x1bf90` / `0x1cb00` | Returns P, not a Boolean |
| `sceKernelGetIdPs` | `0x1bff0` / `0x1cb60` | Returns the 16-byte object |
| `sceKernelGetProductStr` | `0x1c180` / `0x1ccf0` | Formats product/model classification; also reads `machdep.rcmgr_intdev` |
| `sceKernelIsAllowedToSelectDvdRegion` | `0x1c040` / `0x1cbb0` | Model-dependent exception described below; false for both kit products |

For the DVD predicate, let R be the **raw little-endian** u16 at bytes 6–7.
On P=`0x0184`, it returns 1 except when
`rol16((R - 0x100) & 0xffff, 8)` is 0–6 or `0x0f`. On P=`0x018f`, it returns
1 except for R in `{0x100,0x104,0x200,0x204,0x300,0x304,0x400,0x500,0x600,
0x700,0x1000,0x1100}`. Other products return 0. This model field must not be
confused with the byte-6 flag used by `IsGenuineN`.

Most predicates propagate a failed sysctl as an error, not false. In particular
`IsCEX` returns **1 on a failed read**; `IsKratos` also treats the first failed
product test as nonzero. Do not emulate development by failing IDPS reads.
The decisive genuine-CEX range checks are K+`0x1c83c–0x1c85a`.

| Successful synthetic input | Genuine CEX / CEX | DevKit / TestKit | Kratos / GenuineN |
|---|---|---|---|
| Retail P=`0x0183..0x0191`, other fields/switches zero | 1 / 1 | 0 / 0 | 0 / 0 |
| Testkit P=`0x0182`, other fields/switches zero | 0 / 0 | 0 / 1 | 0 / 0 |
| Devkit P=`0x0181`, other fields/switches zero | 0 / 0 | 1 / 0 | 0 / 0 |
| Kratos P=`0x01a0`, byte 6 zero | 0 / 1 | 0 / 0 | 1 / 0 |

### Dipswitch family — READ

**Neither L nor K exports `sceKernelIsDevelopmentMode` or
`sceKernelIsAssistMode`.** The similarly named public exports are in **D**;
ShellCore's imports bind to that library. L/K instead contain private ioctl
helpers and export the distinct raw syscall `__sys_is_development_mode`.

| Source / address | Exact interface and interpretation |
|---|---|
| D+`0x820` `sceKernelIsDevelopmentMode` | D+`0x3f0` CheckDipsw, switch **0** |
| D+`0x830` `sceKernelIsAssistMode` | CheckDipsw, switch **2** |
| D+`0x840` `sceKernelIsDisableRazor` | CheckDipsw, switch **0x18** |
| D+`0x850` unnamed `LLKjFBEhTrc` | CheckDipsw, switch **0x1e**; no stronger semantic name established |
| D+`0x3f0` / ioctl site `0x441` | `/dev/dipsw`, `0xc0088803`, `{u16 index,u16 pad,u32 value}`; switches 0–255; fallback to cached bitmap on device failure |
| D module start `0x710` / ioctl site `0x75c` | `0x8010880a`, `{u64 buffer,u64 size}`, size **32**; fills cached 256-bit bitmap; Initialize also reads it at D+`0x196` |
| Private L+`0x2d1b0`, K+`0x2dd20` | `/dev/dipsw` **`0x40048806`**, output int; successful result cached for module lifetime, failure gives 0. K ioctl site `0x2dd53` |
| L+`0x19810`, K+`0x1a380` dmem aliasing | Same `0x40048806`, nonzero enables the mode; module loader compares the private result with **1** |
| Private S+`0x4d10/0x4df0` | `0x40048806/07`, each output int; S+`0xf70/0xf90` compares each with **1** (development/debug-assist helpers) |
| Private S+`0x4ed0/0x4fb0` | **`0x40088808/09`**, output two u32s; uses the second. Development-only runtime/graphics selectors; not established as aliases of individual bitmap bits |
| L loader `0x2bb20` (VALUE9 site `0x2bc94`) | Development mode 1 opens additional selection logic using `0x40088809`; see t1-dipsw/t2-preload-param |
| L+`0x1e70`, K+`0x28e0` `__sys_is_development_mode` | Raw syscall **606**, independent of these userspace ioctl helpers; its relation to the switches is not established by this stub |

The bitmap uses byte `index/8`, bit `index%8`. Development/assist are independent
of P: setting only switch 0 cannot change `IsGenuineCEX`; changing only P cannot
turn on either D mode. **ASSUMED:** treating scalar ioctl 07 as the same assist
state as switch 2 is a coherent VM policy, not a recovered retail-kernel formula.
The corresponding relation for scalar 06/switch 0 is likewise a VM policy.
No physical testkit/devkit switch bitmap or VALUE8/9 values were measured here.

### Other exported policy and hardware queries — READ

There is no named `sceKernelGetDebugMode` export in L/K. The debug-menu and
system-debugger getters below are independent sysctls, **not IDPS tests**.
All source names in the last column have prefix `machdep.`. Integer getters
read four bytes and return the value on success, the sysctl error otherwise;
the four expiration getters read eight bytes through an output pointer, QAF
generation four, and QAF name `0x1e`. No retail/testkit/devkit value range is
encoded in these wrappers: assigning one would require another source.

| Export | L / K address | Sysctl suffix |
|---|---|---|
| `sysKernelGetIntdevModeForRcmgr` | `0x1c360` / `0x1ced0` | `rcmgr_intdev` |
| `sceKernelGetPsmIntdevModeForRcmgr` | `0x1c4d0` / `0x1d040` | `rcmgr_psm_intdev` |
| `sceKernelGetSystemLevelDebuggerModeForRcmgr` | `0x1c530` / `0x1d0a0` | `rcmgr_sl_debugger` |
| `sceKernelGetDebugMenuModeForRcmgr` | `0x1c590` / `0x1d100` | `rcmgr_debug_menu` |
| `sceKernelGetDebugMenuModeForPsmForRcmgr` | `0x1c5f0` / `0x1d160` | `rcmgr_debug_menu_for_psm` |
| `sceKernelGetDebugMenuMiniModeForRcmgr` | `0x1c650` / `0x1d1c0` | `rcmgr_debug_menu_mini` |
| `sceKernelGetFlagedUpdaterForRcmgr` | `0x1c6b0` / `0x1d220` | `rcmgr_flaged_updater` |
| `sceKernelGetForceUpdateModeForRcmgr` | `0x1c710` / `0x1d280` | `rcmgr_force_update` |
| `sceKernelGetSpecialIForRcmgr` | `0x1c770` / `0x1d2e0` | `rcmgr_special_i` |
| `sceKernelGetFakeFinalizeMenuForRcmgr` | `0x1c7d0` / `0x1d340` | `rcmgr_fake_finalize` |
| `sceKernelGetPsnAccessTraceLogForRcmgr` | `0x1c830` / `0x1d3a0` | `rcmgr_psn_access_trace_log` |
| `sceKernelGetBetaUpdateTestForRcmgr` | `0x1c890` / `0x1d400` | `rcmgr_beta_update_test` |
| `sceKernelGetUtokenStoreModeForRcmgr` | `0x1c8f0` / `0x1d460` | `rcmgr_utoken_store_mode` |
| `sceKernelGetUtokenDataExecutionForRcmgr` | `0x1c950` / `0x1d4c0` | `rcmgr_utoken_data_execution` |
| `sceKernelGetUtokenWeakenedPortRestrictionForRcmgr` | `0x1c9b0` / `0x1d520` | `rcmgr_utoken_weakened_port_restriction` |
| `sceKernelGetUtokenFlagedUpdaterForRcmgr` | `0x1ca10` / `0x1d580` | `rcmgr_utoken_flaged_updater` |
| `sceKernelGetUtokenNpEnvSwitchingForRcmgr` | `0x1ca70` / `0x1d5e0` | `rcmgr_utoken_np_env_switching` |
| `sceKernelGetUtokenSaveDataRepairForRcmgr` | `0x1cad0` / `0x1d640` | `rcmgr_utoken_save_data_repair` |
| `sceKernelGetUtokenFakeSharefactoryForRcmgr` | `0x1cb30` / `0x1d6a0` | `rcmgr_utoken_fake_sharefactory` |
| `sceKernelGetUtokenUseSoftwagnerForAcmgr` | `0x1cb90` / `0x1d700` | `rcmgr_utoken_use_softwagner` |
| `sceKernelGetUtokenUseSoftwagnerForRcmgr` | `0x1cbf0` / `0x1d760` | `rcmgr_utoken_use_softwagner` |
| `sceKernelGetUtokenExpirationTimeNotbeforeForRcmgr` | `0x1cc50` / `0x1d7c0` | `rcmgr_utoken_notbefore` |
| `sceKernelGetUtokenExpirationTimeNotafterForRcmgr` | `0x1cca0` / `0x1d810` | `rcmgr_utoken_notafter` |
| `sceKernelGetQafExpirationTimeNotbeforeForRcmgr` | `0x1ccf0` / `0x1d860` | `rcmgr_qaf_notbefore` |
| `sceKernelGetQafExpirationTimeNotafterForRcmgr` | `0x1cd40` / `0x1d8b0` | `rcmgr_qaf_notafter` |
| `sceKernelGetQafGenerationForRcmgr` | `0x1cd90` / `0x1d900` | `rcmgr_qaf_generation` |
| `sceKernelGetQafNameForRcmgr` | `0x1cde0` / `0x1d950` | `rcmgr_qaf_name` |

| Adjacent query | L / K address | Independent source |
|---|---|---|
| `sysKernelGetManufacturingMode` | `0x1bf20` / `0x1ca90` | `machdep.curr_manumode`, int; error gives -1 |
| `sceKernelIsExperimentalBeta` | `0x1d090` / `0x1dc00` | `machdep.experimental_beta`, nonzero int |
| `sceKernelIsAuthenticNeo` | `0x1d1f0` / `0x1dd60` | CPUID leaf 1: `(EAX & 0xffffff80) == 0x740f00` after cached stepping removal |
| `sceKernelHasNeoMode` | `0x1d160` / `0x1dcd0` | Same CPU family/model test, then `machdep.bootparams.base_ps4_mode == 0` |
| `sceKernelIsNeoMode` | `0x1ddc0` / `0x1e930` | HasNeoMode, then `kern.neomode` int (otherwise 0) |
| `sceKernelIsProspero` | `0x1d330` / `0x1dea0` | `machdep.cpumode_platform`, raw int; failure gives 0 |
| `sceKernelGetMainSocId` | `0x1ceb0` / `0x1da20` | CPUID leaf 1 EAX with low four bits cleared |
| `sceKernelGetSubsysId` | `0x1ce30` / `0x1d9a0` | `hw.sce_subsys_subid` |
| `sceKernelGetBasicProductShape` | `0x1d220` / `0x1dd90` | `hw.config.product_shape` |
| `sceKernelHwHasOpticalOut` | `0x1d0f0` / `0x1dc60` | `hw.config.optical_out` |
| `sceKernelGetHwFeatureInfoForDecid` | `0x1c480` / `0x1cff0` | `machdep.hwfeature_for_decid`, eight bytes |
| `sceKernelGetSystemExVersion` | `0x1d000` / `0x1db70` | `machdep.system_ex_version` |
| `sceKernelIsMainOnStandbyMode` (also misspelled `Stanby`) | `0x1dc50/0x1dcc0` / `0x1e7c0/0x1e830` | `machdep.bootparams.is_main_on_standby`; boot state, not product |
| `sceKernelIsDebuggerAttached` | `0x22ce0` / `0x23850` | `mdbg_service` syscall **601**, op 0, output bit 0; process debugger state, not console type |

`IsInSandbox`, `IsStack`, `IsModuleLoaded` and sanitizer/debug-event helpers
describe process/address/runtime state, not further retail/tool classifiers.
No IDPS-family predicate calls `/dev/sbl_srv`, `npdrm` or a secure-processor
device. `IsKratos`'s additional source is the dipsw ioctl above.

## 2. Current VM answers — REPO

| Decision point | Current answer / limitation |
|---|---|
| `sce_sysctl.c`: `sce_idps`, IDPS leaf and metadata | Synthetic 16 bytes, `[4]=0x01,[5]=0x83`, all others zero; description also says retail CEX. Name maps to adapter MIB `{CTL_MACHDEP,0x53434502}` (`sce_sysctl.h`). This is the only supplied **console product**. |
| `sce_sysctl.c`: `sce_sysctl_title()` at IDPS read | Default title profile receives SIGSYS + ENOSYS; listed system profiles can read. Changing console product must not silently remove this independent admission rule. |
| `sce_dipsw.c`: `sce_dipsw_retail[32]` | All 256 switches off; CHECK and SWITCHES share this bitmap. Index >=256 / bitmap size !=32 fail EINVAL. |
| `sce_dipsw_command`: DEVMODE / VALUE7 | Both hard-coded int 0, independently of the bitmap. |
| Same: VALUE8 / VALUE9 | Both dwords zero, independently of the bitmap. Other commands, including set/unset/initialize, fail ENOTTY. |
| `sce_sysctl.c`: boot-mode leaves | `machdep.curr_manumode`, `kern.init_safe_mode`, `kern.backup_restore_mode` return int 0; writes EOPNOTSUPP. Manufacturing is a separate decision, not derived from IDPS. |
| Other sysctls listed above | No Sony adapters for `machdep.rcmgr_*`, hardware/model/Neo/platform leaves; normal name2oid/native fallback. Missing names fail lookup, **not successful zero**. CPUID comes directly from the VM CPU presented to userspace. |
| `orbis/syscalls.master`, `orbis_sysent.c`: 606 | `nosys` / ENOSYS, not a successful development-mode answer. L/K's ioctl helper does not invoke it. |
| `sce_mdbg.c`: syscall 601 op 0 | Unsupported / ENOSYS. Only text output and the VM lazy-miss extension are handled. Product selection does not imply an attached debugger. |
| `sce_devact.c` | Only NOT_EXPIRED query implemented: four words `{1,0,0,0}`; other activation operations unsupported. This is an independent provisional development-expiry policy. |
| `sce_metadbg.c` | Empty sleeping event queue; no debugger event producer. Assist/development startup may expose these missing operations. |
| `sce_sbl_srv.c`, `sce_npdrm.c` | No console-classifier answer. SBL save generation/conversion and keystone operations follow VM policy; trophy generation `0x40845301` remains unsupported. Foreign sealed records are refused. |
| `sce_authinfo.c`, `runtime/policies/authinfo.toml`; RegMgr policy | Per-process authinfo/title admission and per-key registry state are separate. Neither inherits extra privileges nor changes NP environment merely because P changes. |

Thus today system callers see genuine CEX=1, CEX=1, both kit predicates=0,
GenuineN=0, Kratos=0, development=0, assist=0. The two **duplicated mode
surfaces** (bitmap versus scalar ioctls) must be addressed together. IDPS,
boot/manufacturing state, CPUID, Rcmgr/sysctl availability, process authinfo,
RegMgr state and debugger/activation device support are distinct boundaries;
there is no existing universal “retail” knob.

## 3. ShellCore branches on the relevant paths — READ

ShellCore imports GenuineCEX at PLT C+`0xe1df00`, DevelopmentMode at
`0xe1df10`, AssistMode at `0xe1df20`. C+`0x7456e0` converts a successful
GenuineCEX result to a Boolean output and propagates a negative result.

| Path | Genuine CEX today | Successful non-CEX query |
|---|---|---|
| PKG header C+`0x16b5e0` | For header byte +4 bit 7 clear, call at `0x16b664`; nonzero returns **`0x80f00000`** via `0x16b66b/0x16b672`. | Passes this gate. Development **or assist** at `0x16b689/0x16b692` selects `0x16b69f`: SHA-256 over first `0xfe0` bytes, compare its 32-byte digest with header+`0xfe0`; failure `0x80f00101`. With both modes off, goes to `0x16b7fa`'s signed-header verification path. |
| Other PKG header class | Byte +4 bit 7 set enters `0x16b700/0x16b707` directly. | Same: development identity does not turn every header into an unchecked input. Magic, size, flags/version checks also remain. |
| Trophy entry C+`0x745d00` | `0x745d2f` queries GenuineCEX; signature pointer object+`0x18` NULL gives **`0x805516f9`** at `0x745d5c`. | `0x745d3c -> 0x745d45`: returns the available communication-ID/signature pointers, including NULL. |
| RegisterContext binding C+`0x745d80` | Same check at `0x745db4/0x745dc7`; NULL signature gives **`0x805516f9`** at `0x745e54`. | `0x745dc5 -> 0x745dd2`: constructs binding from the supplied communication ID, or original fallback at `0x745e09/0x745e1e` when absent. It does not synthesize a signature. |

Equivalent PKG gates also occur at C+`0x249ddb/0x249e03/0x249e0c`,
`0x86bd24/0x86bd49/0x86bd52` and `0xa1d6c4/0xa1d6e9/0xa1d6f2`.
For these inspected paths, testkit and devkit give the same required non-CEX
answer; **assist alone suffices for the digest-based PKG branch**.

The binding call chain and loose-launch class 2/3 behavior are established in
[Celeste Blocker 7](t6-celeste-boot.md#blocker-7-trophy-registration-after-the-owners-install-decision):
C+`0x7f05b8 -> 0x81bb20 -> 0x745d80`. Entry promotion separately reaches
`0x818939 -> 0x745d00`. This profile changes both checks through their original
predicate; it does not change launch class or make appmeta binding appear.

### ESFM: retail key remains selected on either kit

C+`0x742df0` queries GenuineCEX at `0x742f07`, then obtains a tag through
`0x743580`. That helper returns **parsed parent/TRP header +`0x24`** via
`0x7445c0`; this is not a claim about a raw-file offset. The tag strings and
key **locations** below were identified without inspecting, extracting or
logging their contents.

| Tag | Branch / key-slot address | Genuine CEX | Testkit or devkit |
|---|---|---|---|
| `"01"` (retail-compatible) | Compare `0x742f21–0x742f44`; `0x742f8c` passes slot **C+`0x13e63c8`** | Same primary built-in key | **Same primary built-in key** |
| `"00"` (additional non-CEX format) | After primary mismatch, `0x742f46–0x742f4f` rejects genuine CEX; comparison `0x742f51–0x742f73`, then `0x742f75` passes slot **C+`0x13e63e8`** | `0x805516cb` | Alternate built-in key |
| Other tag | No supported match | `0x805516cb` | `0x805516cb` |

**READ conclusion:** a development identity does **not** unconditionally
select the development key. The `"01"` match reaches the primary key before
testing the genuine-CEX Boolean. Both kit identities can therefore decrypt
retail-format ESFM through the original reader, provided its normal inputs
(including the matching communication ID and valid content) are available.
This establishes code-path compatibility, not a successful Celeste decryption.
The owner's TRP contents were not inspected.

Both selections call C+`0x7527a0` at `0x742fa3`, then the existing userspace
stream implementation (`0x7523c0`, reads `0x7525f0`). This is not an SBL/NPDRM
request and no VM crypto implementation is proposed. Key bytes, key hashes and
derivation details are intentionally absent. The later 2026-11-03
[ADR-016 amendment](../adr/ADR-016-save-and-package-images.md#amendments)
permits original userspace to process the owner's content in this way.

### Other notable side effects

These are READ branches, **not evidence they execute or succeed in a new VM
run**. ASSUMED: typical startup/launch will exercise at least some of them.

| Area | Evidence and consequence |
|---|---|
| Debugger startup | C+`0x609d36/0x609d3f` loads `libmdbg_syscore.sprx` when development **or assist** is nonzero; `0x608d26/0x608d2f` initializes ShellCore Mdbg, `0x330072/0x33007b` creates the LNC Mdbg event handler. Existing unsupported 601/device operations can become new blockers. |
| Development-only modules | C+`0x609ebb` loads `libScePlayGoDev.sprx` only in development mode. Assist avoids this branch. L/K loader/dmem paths and Sysmodule have their own scalar-mode decisions. |
| Sandbox/mount layout | C+`0x31f070/0x31f080`, `0x32791b/0x327924` enable `/user/data -> /data`, `/host` and `/hostapp` mounts for development **or assist**. Development-only selection also occurs at `0x31ed74/0x31fe2b`; additional user-home handling at `0x32099b/0x3209a4`. VM mount allowlists may reject newly attempted layouts. |
| Loose launch source | C+`0x3df7fc`: assist skips a source-path stat and forces the associated presence Boolean false (`0x3df805`), unlike development with assist off. This can change the loose app/package source decision; verify the resulting launch class on a later authorized run. |
| NP environment | No automatic testkit=one-NP-environment rule was established. C+`0x609526/0x60952b` reads registry `NP_env` (`0x19800000`), with a local fallback on failure. N+`0x26740/0x26755` reads NonSys token `0x6b976df7f847ea43`, selector 0, capacity 17 and caches it; failure propagates. `machdep.rcmgr_utoken_np_env_switching` is another independent policy source. Retain existing environment state; do not invent accounts/network settings. |
| Other NP policy | C+`0x719f87/0x719f90`, `0x719ff7/0x71a000`, `0x71a130/0x71a139` enable extra registry-dependent paths on **either** kit; these read `NP_ignore_fakerif` (`0x198e0000`). Subscription simulation at `0x6cb00f/0x6cb018` and `0x6cb7bf/0x6cb7c8` additionally requires registry `0x78020a00`. Product alone does not make these settings true. |
| Debug menus / flags | The Rcmgr getters above remain independent. C+`0xb2a092` calls the PSM debug-menu getter; `0xb2a154/0xb2a166` query updater flags. Testkit/assist is not a grant of every QAF/utoken/debug-menu flag. |
| Reporting / host files | C+`0x1b11da–0x1b1217`, `0x232c99–0x232cd6` classify hardware as retail=3, devkit=1, testkit=2, Kratos=4. BGFT host/coredump handling C+`0xa9a388/0xa9a39d/0xa9a3ab` distinguishes devkit from testkit, with paths including `/user/data/sce_coredumps/` and `/host/`. A reporting/host-file policy changes; no claim that crash upload becomes disabled. |
| Update checks | PupReader C+`0xd922d2`, `0xd9352d/0xd9357f`, BdWriter `0xda1263–0xda1286`, `0xda140a–0xda14c9`, and HMD updater `0xdaaa6f/0xdaaab4/0xdaaae5` distinguish retail/tool classes. HMD update URL selection also checks GenuineCEX at `0xda8376/0xda862c`. Identity is not an update-disable switch. |
| Shutdown/standby timeouts | Development-only C+`0x582cea`, `0x5835e0`, `0x583945`, `0x584449`, `0x610255/0x610445/0x6106d8` can abandon sequences for debugging. Assist with development off avoids these particular development branches. |

## 4. Proposed single identity and implementation boundary — ASSUMED

Choose **testkit + assist**, rather than devkit or full development mode.
Both products satisfy the required trophy predicates; assist is enough for the
inspected PKG branch. Testkit avoids devkit-only host-file/PUP choices, and
development off avoids PlayGoDev, loader/dmem development selection and the
development-only shutdown behavior. Assist still activates Mdbg and extra
mounts: this is a deliberate, bounded tradeoff, not an assertion of a working
testkit emulation.

| Proposed profile field | Exact value |
|---|---|
| Synthetic IDPS | `[4]=0x01,[5]=0x82`; remaining 14 bytes zero; P=`0x0182`, GenuineN false |
| Dipsw CHECK and whole bitmap | Switch 2=1; every other switch=0, including 0, `0x18`, `0x1e`, `0x61`, `0x66`; bitmap byte 0=`0x04`, bytes 1–31 zero |
| `0x40048806` DEVMODE | int **0**, derived from profile switch 0 |
| `0x40048807` VALUE7 | int **1**, proposed assist projection from switch 2; **ASSUMED relation**, not a measured kernel rule |
| `0x40088808/09` VALUE8/9 | `{first=0,value=0}` for each; explicit provisional selector policy |
| Manufacturing / safe / backup boot | Existing int 0; these remain independent normal-boot state |
| Rcmgr / debugger / CPUID / registry | Existing values and explicit unsupported answers; do not invent hardware, QAF or privilege flags |

**One definition, existing interfaces:** in the later implementation, replace
`sce_idps` with one immutable `sce_console_identity` object defined in
`sce_sysctl.c`, exposed read-only through `sce.h`. Keep its IDPS and switch
bitmap/selector fields together there. `sce_dipsw.c` reads that object for
CHECK, SWITCHES and VALUE8/9; derives scalar 06/07 from its switch bits.
The IDPS leaf reads the same object, retaining title admission and buffer/error
semantics. Update the IDPS description's retail wording. No per-game switch,
userspace patch, extra process, runtime setter or new identity protocol.
Change the profile before Sony startup: D and K cache mode information.

Do not claim that this supplies syscall 606 or debugger attachment. 606 remains
explicitly unsupported until its contract is established; if later implemented,
its development-mode result must agree with the same profile (0 for this
choice), rather than acquiring another hard-coded identity.

Expected bounded result: GenuineCEX=0, CEX=0, TestKit=1, DevKit=0,
DevelopmentMode=0, AssistMode=1; retail-tag ESFM uses the original primary key.
**Still open:** new Mdbg/mount/activation dependencies, scalar-07 coherence on
real tool hardware, fallback communication-ID compatibility, and actual trophy
configuration/storage completion. In particular SBL trophy generation
`0x40845301`, VM-local sealed-record handling and PFS trophy image creation
remain downstream work ([Celeste Blocker 7](t6-celeste-boot.md#blocker-7-trophy-registration-after-the-owners-install-decision)).
The existing trophy overmount also still hides source entries until the owner
authorizes exposing them in a later experiment. No runtime success is claimed.

Validation for this note: export/address and source checks against the listed
images, branch reads for PKG/binding/ESFM and side effects, repository source
comparison, and `git diff --check`. No implementation tests/builds/runs apply.

## Status (2026-11-03): paused by the owner

The owner chose a VM trophy library for titles instead (ADR-017, op-q8o.14) and
paused this spike: a development identity is too risky for now because titles
may behave differently on a kit or load libraries that do not exist on retail.
Open before resuming: which identity predicates a title process can reach and
whether Celeste's modules import them (import tables only); which modules
Sysmodule or libkernel load differently on a kit and whether they exist in the
retail 11.00 firmware; and whether an identity seen only by system processes
(ShellCore, installer) is enough for the package route.
