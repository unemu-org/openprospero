# T2 registry research — op-mol.26

2026-10-22 research; 2026-10-23 read-only kernel step 1, PS4 11.00, target T2.
The implementation section at the end supersedes the historical pre-implementation state.
No worker console connection, Beads operations, commits, or remote operations.

## Result and evidence boundaries

The syscall ABI and its userspace operation inventory are recoverable. Owner-supplied console
captures now establish read results in a GoldHEN host process and five readable registry files
under `/system_data/settings`. Their headers expose a structured binary format, but not a
complete decoder or authoritative default table. The name-token-to-ID mapping remains open.
The captures support a measured read profile; they do not yet justify treating every returned
initial-value byte as a Sony default. A caller's fallback is also not a measured initial value.

There are three distinct sources of values: current registry values, kernel-provided initial
values, and caller-local error fallbacks. Initial-value getters are separate syscall operations;
they are not a table in libSceRegMgr. Mini-syscore also migrates registry files. That migration
is not evidence that it authors the default database at first boot.

Evidence labels:

- **READ**: local static inspection of decrypted 11.00 ELF segments, imports, wrapper arguments,
  and managed metadata. References `read:<module>@11.00#0x...` are ELF virtual addresses at the
  image's linked base; mini-syscore uses its linked `0x400000` base. No Sony bytes, disassembly,
  or decompiled code are included here.
- **MEASURED-VM**: existing S24 logs; these measure OpenProspero, not retail behavior.
- **MEASURED-CONSOLE**: the owner's PS4 11.00, GoldHEN host process, supplied captures from
  2026-10-22. This identifies the measured environment; effects of host identity or GoldHEN
  are not separated from stock behavior. This worker did not contact the console.
- **MEASURED-LOCAL**: file inventory, compilation, and ELF inspection on the research host.
- **INFERRED**: interpretation supported by the preceding observations, with its limit stated.
- **PROPOSED**: implementation or future measurement; not a retail fact.
- **OPEN**: cannot be settled by the available evidence.

Reference sources are `~/src/orbkit-dev/orbdata` at `194369bc600a` and the read-only
`~/ps4-abi-store/ps4/firmware/11.00` tree. Existing ABI facts remain in orbdata:

- `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x17f0]` for syscall 532;
- `measured/ps4/libkernel/core.json#functions[7NwggrWJ5cA]`, particularly `call_constants`
  and its source-site records, for operation constants and callers;
- `measured/ps4/images/libSceRegMgr.sprx/kernel.json#kernel.imports` for the direct syscall
  import and its 55 calls; `external/ps4libdoc/system/common/lib/libSceRegMgr.sprx.json` for
  external symbol names, corroborated against the actual 11.00 wrappers here.

The metadata findings below are new READ evidence, not a second copy of orbdata's catalog.
The managed assembly in `Sce.Vsh.Registry.dll.sprx` contains an ECMA-335 metadata root at
`read:Sce.Vsh.Registry.dll.sprx@11.00#0x5c98`, with 2,839 constant fields. Its type/key/size
and error constants identify semantics; they do not supply per-key default values.
Image identities: RegMgr `ef1b035c…f6d298`, ShellCore `5f8e606d…df4a4b`,
mini-syscore `2e30b6f0…acea39`, managed Registry `36a4528f…54e0e` (SHA-256).

## Existing implementation and observed calls

**Historical READ, before kernel step 1:** the handler was
[`sys_orbis_regmgr_call`](../../kernel/sys/compat/sce/sce_start.c), with the contract at
[`contracts/orbis/syscalls.toml`](../../contracts/orbis/syscalls.toml), `[[syscall]] nr=532`,
status `partial`. The generated argument record is `struct orbis_regmgr_call_args` in
`kernel/sys/compat/orbis/orbis_proto.h`; its source is `syscalls.master`.
The handler logs, attempts to copy the first eight value bytes for diagnostics, and returns
`ENOENT`. It does not populate either output. The diagnostic's `name` field is meaningful
only for by-token operations: for a normal string/binary read it is merely the caller buffer's
first eight bytes. It is not evidence that op 4 takes a hash.

**MEASURED-VM:** `obj/s24/runs/` in the parent development checkout:

| Artifact | Observation |
|---|---|
| `r27-thr-evf/console.log:317–329` | SysCore's three op `0x19` startup tokens, then op 2 keys `0x7802a200` and `0x0b030000`, all `ENOENT`. |
| `r26-cpuset/console.log:325–331` | SysCore op 2 `0x05070000`, op 2 `0x7802c801`, op 4 `0x7802c802` with capacity 256, op 2 `0x02410000`. |
| `r26-cpuset/console.log:345–349` | ShellCore's three startup tokens and op `0x1b`, token `0x6b976df7f847ea43`, total length 41. |
| `r22-loader/console.log:285–302` | Independent earlier occurrence of the start keys and ShellCore's op `0x1b`. |

The accompanying `trace.txt` files corroborate syscall 532 failures; the console diagnostics
provide the decoded operation/ID/length/token. Log throttling and an incomplete boot mean this
is a lower bound, not a complete registry access trace. See also
[S23 step 6](s23-syscore-boot.md) and [the earlier start-path investigation](t1-start-stubs.md).

## Syscall contract and operation coverage

**READ:** the meaningful userspace arguments are `(int op, uint32_t id, int32_t *result,
void *value, size_t length)`. SysV calls put these in `edi`, `esi`, `rdx`, `rcx`, `r8`;
the syscall stub transfers the fourth argument to `r10`. No observed wrapper prepares a sixth
argument. Orbdata's arity floor inherited from FreeBSD `wait6` is not evidence of a sixth Sony
argument: consult the actual caller/site records rather than that table-derived floor.

There are **two result channels**. A syscall error follows carry/errno and the library translates
errno using `sceKernelError`. On normal syscall completion, the library reads the four-byte
`*result`. That word can hold a RegMgr error **or a scalar query result** (version, count,
region, etc.); it must not universally be interpreted as a Boolean status. Most wrappers test
syscall return against zero; the event wrappers at `0x6f0/0x750` test for a negative return.
See `read:libSceRegMgr.sprx@11.00#0x140`, `#0x280`, `#0x6f0`, `#0x14a0`.

The following is a semantic index into orbdata's source-site records, supplemented by READ
of packet construction. It covers all **55** syscall calls in libSceRegMgr, including private
functions and the four variable-size wrappers omitted by the simple constant-call analysis.
Names below omit `sceRegMgr`. `argN` means the wrapper's Nth argument, not a syscall argument.
Every row also passes a local four-byte result word.

| Op | Wrapper / meaning | Syscall `id`; `value`; `length` | READ anchor in libSceRegMgr@11.00 |
|---|---|---|---|
| `00` | GetVersion | 0; NULL; 0; scalar in result | `read:libSceRegMgr.sprx@11.00#0x140` |
| `01/02` | SetInt / GetInt | key; pointer to input/output int32; 4 | `read:libSceRegMgr.sprx@11.00#0x210`, `#0x280` |
| `03/04` | SetStr / GetStr | key; caller bytes; caller length/capacity | `read:libSceRegMgr.sprx@11.00#0x2f0`, `#0x350` |
| `05/06` | SetBin / GetBin | key; caller bytes; caller length/capacity | `read:libSceRegMgr.sprx@11.00#0x3b0`, `#0x410` |
| `07/08/09` | GetInt/Str/BinInitVal | as reads above, but initial value | `read:libSceRegMgr.sprx@11.00#0x470`, `#0x4e0`, `#0x540` |
| `0a` | SetInitLevel | 0; pointer to arg1 int32; **0** | `read:libSceRegMgr.sprx@11.00#0x5a0` |
| `0b` | ResetVal | key; pointer to arg2 int32; **0** | `read:libSceRegMgr.sprx@11.00#0x610` |
| `0c` | CheckError | 0; pointer to arg1 int32; **0** | `read:libSceRegMgr.sprx@11.00#0x680` |
| `0d` | CntSetInitReinst | 0; NULL; 0 | `read:libSceRegMgr.sprx@11.00#0xd30` |
| `0e` | CntlGetFilesCount | 0; NULL; 0; count in result | `read:libSceRegMgr.sprx@11.00#0xc70` |
| `0f` | CntlGetFileName | file index; output bytes; capacity | `read:libSceRegMgr.sprx@11.00#0xcd0` |
| `10/11` | CntlStopHdd / IsInitOK | 0; NULL; 0 | `read:libSceRegMgr.sprx@11.00#0x1370`, `#0xd90` |
| `12/13` | SrvGetRegion / SrvGetRegionStr | 0; NULL/arg1; 0/arg2; integer region in result | `read:libSceRegMgr.sprx@11.00#0x7c0`, `#0x820` |
| `14` | SrvCnvRegionStr | arg1 region; arg2 output bytes; arg3 capacity | `read:libSceRegMgr.sprx@11.00#0x880` |
| `15` | SrvCnvRegionInt | 0; arg1 string pointer; **0**; region in result | `read:libSceRegMgr.sprx@11.00#0x8e0` |
| `16/17` | SrvGetMachineType / SrvGetQAFforReg | 0; NULL; 0; scalar in result | `read:libSceRegMgr.sprx@11.00#0x940`, `#0x9a0` |
| `18/19` | NonSysSetInt / NonSysGetInt | 0; token/int packet below; 16 | `read:libSceRegMgr.sprx@11.00#0x1430`, `#0x14a0` |
| `1a/1b` | NonSysSetStr / NonSysGetStr | 0; token/bytes packet below; 24 + byte length | `read:libSceRegMgr.sprx@11.00#0x1540`, `#0x1640` |
| `1c/1d` | NonSysSetBin / NonSysGetBin | same envelope as string operations | `read:libSceRegMgr.sprx@11.00#0x1740`, `#0x1840` |
| `1e` | NonSysCheckError | 0; pointer to arg1 int32; **0** | `read:libSceRegMgr.sprx@11.00#0x1940` |
| `1f/20` | private fixed-record query / scalar query; names not established | arg1/0; arg2/NULL; `0x818`/0 | `read:libSceRegMgr.sprx@11.00#0xfe0`, `#0xf80` |
| `24` | SrvGetRealMachineType | 0; NULL; 0; scalar in result | `read:libSceRegMgr.sprx@11.00#0xa00` |
| `25/26` | ToolGetUpdateCnt / ToolGetEntryCnt | 0; NULL; 0 | `read:libSceRegMgr.sprx@11.00#0xeb0`, `#0xe50` |
| `28` | ToolDataCheckGet | arg1; arg2 opaque record; `0x818` | `read:libSceRegMgr.sprx@11.00#0xf10` |
| `29/2a/2b` | DrvGetUpdateCnt / DrvGetEntCnt / DrvDataOpen | 0; NULL; 0 | `read:libSceRegMgr.sprx@11.00#0x10b0`, `#0x1050`, `#0x1110` |
| `2c/2d` | DrvDataCheckGet / DrvDataClose | arg1/0; arg2/NULL; `0x818`/0 | `read:libSceRegMgr.sprx@11.00#0x1170`, `#0x11e0` |
| `2e/2f` | LogStart / LogPull | 0; NULL/arg1; arg1/arg2 | `read:libSceRegMgr.sprx@11.00#0x12b0`, `#0x1310` |
| `30` | IsChange | arg1; pointer to arg2 int32; 4 | `read:libSceRegMgr.sprx@11.00#0x1a0` |
| `31/32` | EvtGetCnt / EvtGetRegId | arg1; NULL/pointer to arg2 int32; **0** | `read:libSceRegMgr.sprx@11.00#0x6f0`, `#0x750` |
| `33` | BackupNeedMem | arg1; NULL; 0; signed scalar result widened to long | `read:libSceRegMgr.sprx@11.00#0xa60` |
| `34/35` | BackupPullData / BackupPushData | 0; backup envelope below; 24 | `read:libSceRegMgr.sprx@11.00#0xad0`, `#0xb40` |
| `36` | ToolGetInfo | 0; arg1 opaque record; `0x818` | `read:libSceRegMgr.sprx@11.00#0x1240` |
| `37/38/39/3a` | CntlStart / CntlDeleteReg / RecoverRegNvs / PrintInfo | 0; NULL; 0 | `read:libSceRegMgr.sprx@11.00#0xbb0`, `#0xc10`, `#0xdf0`, `#0x13d0` |

There is no call for `0x21`, `0x22`, `0x23`, or `0x27` in this library. That is absence of a
wrapper, not proof the retail kernel rejects those numbers. The orbdata callers include a much
larger private wrapper set in Sysmodule than the early note's shorthand suggests; libc has the
integer NonSys helpers, and libkernel has its own subset. Do not infer that all wrappers execute
during boot. The complete firmware set was not exhaustively audited for hand-coded syscall
sites outside the orbdata/library coverage.

### Packet layouts, types, and names

**READ:** little-endian LP64 packet layouts (offsets and meanings, not Sony struct declarations):

| Packet | Offset | Field |
|---|---|---|
| NonSys integer, 16 bytes | `+0` u64 | opaque name token, supplied by the caller |
| | `+8` u32 | second wrapper argument: index/selector, usually 0 in observed calls |
| | `+12` int32 | input/output value; getter initializes it to zero and copies it to the caller only on success |
| NonSys string/binary, `24+n` bytes | `+0` u64; `+8` u32 | same token and selector |
| | `+12..15` | padding, not initialized by these wrappers |
| | `+16` u64 | requested byte count/capacity `n` |
| | `+24..24+n-1` | inline bytes, **not a pointer**; setters copy in, getters copy out only on success |
| Backup, 24 bytes | `+0` u64; `+8` u64; `+16` u32 | copies of wrapper arg1, arg2, arg3; final four bytes padding. Pointer/length semantics inside the kernel remain OPEN. |

The NonSys variable wrappers allocate `0x818` bytes and reject `n > 0x800` before the syscall.
NULL output/input pointers return `PARAM`; oversize and allocation failure both use `PRM_SIZE`
in these wrappers. They copy exactly the requested `n` on success, rather than returning an
actual-length pointer. This does **not** establish general retail string truncation, NUL
termination, short-buffer errors, or the maximum size of ID-based values. The console results
below settle a short-buffer case for one numeric string key, not the general contract.
The `0x818` tool/driver records have the same size as the maximum envelope, but their field
layouts are **OPEN**; size equality alone does not prove they share that layout.

Type tags are integer/string/binary = 0/1/2, from
`read:Sce.Vsh.Registry.dll.sprx@11.00#0x32ab2`, `#0x32ab7`, `#0x32abc`.
Integers occupy four bytes; 64-bit quantities can be binary values, e.g. ShellCore's eight-byte
`SYSTEM_POWER_standby_start` read at `read:SceShellCore.elf@11.00#0x57f97f`.
The pathname capacity is 256, and NP environment capacity is 17, corroborated by metadata size
constants at `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32fee`, `#0x330de` and their callers.

**OPEN — name mapping:** a numeric `SCE_REGMGR_ENT_KEY_*` is a 32-bit ID; a NonSys token is
64 bits **plus its selector**. The wrappers pass tokens unchanged. They neither hash textual
paths nor convert a token to a numeric ID, and no conversion wrapper was found. Metadata
names bind symbolic key constants to IDs; they do not provide a token/ID crosswalk. A hash
algorithm, collision policy, and the significance of nonzero selectors cannot be recovered
from these thin wrappers. Keep the two namespaces distinct until a crosswalk is established.
In particular, do not truncate tokens to 32 bits or treat `id=0` as the sought key.

**INFERRED:** token `0x6b976df7f847ea43` is an NP environment selector: ShellCore's 17-byte
wrapper at `read:SceShellCore.elf@11.00#0x2cc270` and the NpCommon environment reader at
`read:libSceNpCommon.sprx@11.00#0x26740` agree with that role. Mapping it specifically to
numeric `NP_env=0x19800000` is a hypothesis to test with paired reads, not a proven alias.

### Error evidence

**READ:** the managed assembly names distinct RegMgr domain errors. Useful discriminators:

| Name (prefix `SCE_REGMGR_ERROR_`) | Value | READ constant anchor in Sce.Vsh.Registry.dll.sprx@11.00 |
|---|---|---|
| `NODATA`, `REGIDERR`, `TYPEERR`, `SIZEERR` | `0x800d0102`, `0105`, `0107`, `0108` within the same family | `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32b20`, `#0x32b2f`, `#0x32b39`, `#0x32b3e` |
| `UNINITIALIZED`, `PARAM`, `PRM_REGID`, `PRM_HASH` | `0x800d0201` through `0204` | `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32b9d` through `#0x32bac` |
| `PRM_TYPE`, `PRM_SIZE`, `NOTHING` | `0x800d0207`, `0208`, `020e` | `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32bbb`, `#0x32bc0`, `#0x32bde` |
| `COPYIN`, `COPYOUT`, `NOMEMORY` | `0x800d020f`, `0210`, `0211` | `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32be3`, `#0x32be8`, `#0x32bed` |
| process/access classes; `NOTSUPPORTED` | named process errors at `0x800d0214–0218`, plus `021e/021f`; unsupported `0219` | `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32bfc` through `#0x32c33` |
| driver `NOENT`, `ERRIO`, `FORMAT` | `0x800d0403`, `0404`, `0609` | `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32c60`, `#0x32c65`, `#0x32cdd` |

Additional families name NVS/EAP corruption, initialization, persistence, backup, and driver
failures (`read:Sce.Vsh.Registry.dll.sprx@11.00#0x32ae9` through `#0x32ec2`), including
initialization-masked variants. The names come from READ evidence; the following section
adds measured mappings for specific probe inputs. The response for an absent ID may differ
from an invalid ID, an unavailable database, or an inaccessible key. `ENOENT` in the current
handler does not settle any of those distinctions.

## Owner's read-only console results

**MEASURED-CONSOLE**, sources outside the repository, relative to
`~/src/orbkit-dev/logs/console-2026-10-22/`:

- `2026-10-22-t2_regmgr_read/run.klog`, 170 lines, contains both `run.begin` and `run.end`.
  The stamp reports firmware `11.008.001 (0x11008001)`, commit `unknown`; source/build identity
  is therefore the supervisor's attribution, not an independently verified commit stamp.
- `2026-10-22-t2_regmgr_files.log`, the full retained capture, contains `run.end` but no
  `run.begin`. Its `sce.regfiles` records cover five file reads and directory EOF. The count
  and filename-query records from ops `0x0e/0x0f` are absent: no result for those queries can
  be recovered from this capture. The file observations below stand independently of them.

The read probe made **67 calls: all returned carry=0 and rax=0**. Of these, 55 returned
result-word zero and 12 returned RegMgr errors. Result-word guards remained intact throughout.
Thus syscall success does not mean registry-operation success. None of these cases returned
syscall-level `ENOENT`; these observations supersede that provisional choice for the tested
cases only, without establishing a stock-retail missing-key policy.

| Input / read operation | MEASURED-CONSOLE result and output |
|---|---|
| Op 2, all 22 ordinary integer IDs, length 4 | Result 0; four output bytes. Current boot controls `0x7802a200`, `0x7802c801`, `0x02410000`, `0x7802c804`, and watchdog `0x5a020000` returned 0. Other returned settings include console-specific preferences, which are not reproduced. |
| Op 7, the same 22 IDs | Result 0, but values are heterogeneous: some match current values, some differ, and many unrelated IDs return the same `0x01100001`. This is also the leading 32-bit NVS word and a DAT header word; it is not an established per-key default. |
| Op 4, pathname key, capacity 256 | Result 0; the first 64 bytes are zero and the checksum matches a 256-byte zero buffer. This supports an empty override on this console. |
| Op 8, pathname key, capacity 256 | Result 0; first byte 1, remaining sampled bytes zero; checksum matches a one-byte marker followed by zeros for the whole buffer. Do not seed that control byte as a default pathname. |
| Ops 4/8, NP_env, capacity 17 | Both result 0; identical short NUL-terminated environment strings with zero padding. The environment value and checksums stay outside the repository as network configuration. |
| Ops 6/9, standby_start, length 8 | Both result 0; eight zero bytes in this run. This is a snapshot of runtime state, not proof of a universal factory default. |
| Op `0x19`, seven known startup tokens, selector 0 | Syscall success, result `0x800d0203` (`PRM_REGID`); packet unchanged. No value or token/ID mapping was obtained. |
| Op `0x19`, all-ones token, selector 0 | Result `0x800d0204` (`PRM_HASH`); packet unchanged. This is a measured invalid-token case, not a measured absent valid key. |
| Op `0x1b`, NP environment token, selector 0, total length 41 | Result `0x800d020f` (`COPYIN`); packet and output sentinel unchanged. Does not demonstrate a valid alias to the numeric NP key, nor establish why the packet was rejected. |
| Ops 2/7, ID `0xffffffff`, length 4 | Both result 0: op 2 returns 0; op 7 returns the recurring header-like word. The intended invalid-ID control did **not** establish an invalid/missing-ID error. Special-ID semantics or an environment/implementation effect remain hypotheses. |
| Op 2, boot_disable, length 0 or 3 | Result 0; writes **four bytes**, changing 4 or 1 bytes beyond the advertised length respectively. The enclosing allocation is large enough, so this does not overrun the probe's actual object. |
| Op 2, boot_disable, length 8 | Result 0; writes the low four bytes and leaves the upper four sentinel bytes unchanged. For this operation/key, length is not the output-copy bound. |
| Op 2, boot_disable, NULL value, length 4 | Result `0x800d0202` (`PARAM`); buffer remains unchanged. |
| Op 4, NP_env, capacity 1 or 16 | Result `0x800d0208` (`PRM_SIZE`); output unchanged. A 17-byte buffer succeeds. The shorter buffers fail even though the returned string itself would fit in 16; this supports validation against the declared field capacity for this key. |

No changed bytes beyond the advertised length were observed in the other samples. A zero
outside count is not proof that every requested byte was written: the oversized integer case
above explicitly retains sentinel bytes inside the requested span.

**INFERRED / OPEN:** the shared header-like result from many op 7 calls, the pathname marker,
and successful all-ones ID control require a targeted read-only comparison before accepting
these as seed data. Candidate explanations include special IDs, lookup/default representation,
or host/environment behavior; the capture does not distinguish them. Confirm with the original
library getter, inspect its complete packet/output, and compare with an independently decoded
offline record under the same identity. Do not manufacture an explanation or normalize these
observations into presumed zero/default answers. Failed NonSys reads cannot reveal boot-token
values; repeat under a separately authorized original system identity only if available.

**Privacy and expected output:** no `tests/experiments/t2_regmgr_read.expected` is added.
The full read capture contains console-specific regional preferences and settings, plus
network-environment bytes; derived checksums also encode those values. They remain in the
owner's external logs. This note keeps operation/status/layout observations and safe structural
comparisons, not a raw or selectively renamed copy of the capture. File headers likewise
remain external; no `t2_regmgr_files.expected` or header dump is added.

## Persistence and the origin of defaults

**READ:** ordinary RegMgr wrappers issue 532 directly; they do not open registry files, talk
IPMI, or connect a socket. The userspace ABI boundary is therefore a kernel operation, not
a registry daemon protocol. **INFERRED:** the kernel owns the public registry lookup/state
boundary. Without the retail kernel, a deeper internal worker/cache arrangement remains OPEN.

Mini-syscore provides stronger storage evidence than path-name guesses:

| READ location | Behavior and implication |
|---|---|
| `read:mini-syscore.elf@11.00#0x4013d0` → `#0x44ef60` | Calls the linked RegMgr `CntlStart` wrapper, op `0x37`, and logs failure. Startup control exists before full SysCore. |
| `read:mini-syscore.elf@11.00#0x402645` | Conditional migration path; mounts `/dev/da0x9.crypt` on `/mnt`, creates `/system_data/settings`. The condition's complete provenance was not resolved. |
| `read:mini-syscore.elf@11.00#0x4026c1` → `#0x44f020` | Obtains file count via op `0x0e`. |
| `read:mini-syscore.elf@11.00#0x402728` → `#0x44f080` | Enumerates names via op `0x0f` into 64-byte buffers; ignores failures and paths outside `/system_data`. |
| `read:mini-syscore.elf@11.00#0x402754` through `#0x4027a1` | Forms the source as `/mnt` plus the enumerated path's suffix after `/system_data`, and copies to the enumerated destination path. This restores/migrates existing files. |

This proves persistent registry files are enumerated by the kernel ABI and that a migration
path places system-data files on the jail-relevant tree. The console capture below now
establishes actual basenames through filesystem reads; it does not recover the missing
filename-query results or prove every registry partition lives under settings.
ShellCore also uses temporary backup containers `/user/tmpBackupReg.dat` and
`/user/tmpDataTransferReg.dat` (string references near
`read:SceShellCore.elf@11.00#0xed65ba`, `#0xee5af5`); these are not demonstrated live stores.

### Measured settings files and header structure

**MEASURED-CONSOLE:** the file probe saw exactly these five non-dot entries before directory
EOF: `system.nvs`, `system.dat`, `system2.dat`, `system.idx`, and **`system.rec`**. Each was a
regular file, mode `0666`, uid/gid 0, and each supplied a successful 64-byte read. This is
the GoldHEN host's visible tree and permissions; it is not an attestation of unmodified stock
permissions. The probe did not measure full file sizes or read beyond the prefixes.

| File under `/system_data/settings/` | Header observation, without copying the captured bytes | Interpretation and limit |
|---|---|---|
| `system.nvs` | Sparse 64-byte binary prefix: a leading 32-bit format/version-like word, nonzero fields at offsets `+4`, `+8`, and `+20`, and zeros in the other sampled aligned words. Its leading word matches the recurring op 7 result and DAT's `+12` word. | A structured binary store, with a shared format/version candidate. Field meanings, record locations, checksums, and ownership of current versus initial data remain OPEN. |
| `system.dat` | A 16-byte header: a count/length-like word at `+0`, four equal printable delimiter bytes at `+4`, an opaque word at `+8`, and the shared format/version candidate at `+12`. The next 48 bytes split into four consistent 12-byte record candidates. | **INFERRED** record shape: u32 key ID, u16 length (4 in all four), u16 opaque metadata/check candidate, then four value bytes. The first fields match registry IDs `0x01010000`, `0x01020000`, `0x01030000`, `0x01070000`. This is readable registry-shaped data rather than evidence that the entire file is an opaque encrypted blob. Count/checksum/type semantics and the rest of the format are not decoded. |
| `system2.dat` | Its **entire sampled first 64 bytes equal** `system.dat`'s first 64 bytes. | Redundant-copy or alternate-generation storage is plausible, not proven. No claim of equal whole files, primary/backup roles, generation selection, or write ordering follows from a prefix match. |
| `system.idx` | Dense binary header and two 16-byte record candidates at `+32` and `+48`: u32 opaque lookup/tag field, u32 known registry key ID, u32 length-like field (4), u32 offset-like field (0 then 12). The IDs match the first two DAT record candidates. | **INFERRED** index/lookup structure, with offsets potentially relative to DAT's record area. No complete index entry layout, hash algorithm, index-to-file mapping, or trusted offsets are established from 64 bytes. |
| `system.rec` | Non-text binary prefix with repeated and varying machine-word patterns; it does not show DAT's delimiter/record pattern in the sample. | Format and purpose OPEN. The suffix alone does not establish a recovery journal, record log, encryption, or compression. Preserve it in offline analysis rather than discarding it as irrelevant. |

The offsets and candidate layouts above are interpretations of the owner's external header
capture, not an imported binary fixture. They establish that offline format work is feasible,
not a safe read/write codec. A decoder should validate whole-file bounds, candidate lengths,
cross-file relationships and integrity fields using owner-held offline copies. No serial,
account, network, username, per-console payload, or other opaque header-word value is reproduced here.

**MEASURED-LOCAL:** the supplied tree has 1,899 files across `system/`, `system_ex/`,
`preinst/`, and the root ELFs. A filename search found no registry default `.reg`/`regdata`
file. `system_ex/app/NPXS20001/recognition/vision/data/init_reg.dat` is in vision data; the
name is not evidence of a system-registry seed. The dump has no `/system_data` live store
or retail kernel image. Filename and string searches cannot exclude embedded/compressed
default data in another image.

**READ:** initial-value getters at `read:libSceRegMgr.sprx@11.00#0x470` through `#0x540`
are syscall wrappers. ShellCore explicitly uses them, for example language current → initial
at `read:SceShellCore.elf@11.00#0xa06aa7` → `#0xa06ab9`, and NP environment current → initial
at `#0xa06b17` → `#0xa06b2e`. A large per-user initial-value loader at `#0x5ef290` requests
defaults from the kernel rather than carrying all values locally. This establishes where
clients **ask** for defaults, not where the kernel originally acquired them.

**OPEN:** whether the authoritative initial-value table is compiled into the kernel, stored
in NVS/EAP data, built from a firmware resource, or varies by hardware/region/init level.
RegMgr names involving NVS, EAP, initialization, reset, and recovery support those as leads,
now supplemented by structured file prefixes, not a complete file format. Mini-syscore control
and SysCore/ShellCore setters show lifecycle
activity, but no reviewed path proves that first boot constructs the entire default database.

## Boot keys and caller fallbacks

The tables distinguish **MEASURED-VM** boot reads from **READ** boot/helper candidates. Console
snapshot reads and their privacy limits are recorded separately above; they do not establish
that an original process takes the same path during boot. Failure
behavior is call-site-specific. Symbolic names below are interpretations of the new managed
metadata constants, cross-checked with callers; they are not guessed names for hashes.

### SysCore

| Key and type | Name / metadata anchor | Caller and action on failure |
|---|---|---|
| `0x7802a200`, int | `DEVENV_TOOL_mbus_mode`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x33b3b` | **MEASURED-VM**; `read:SceSysCore.elf@11.00#0x465f5`: retains cached BSS value (initially 0 at `#0x5e72d4`), replaces it only for nonnegative result. Later state may differ from initial BSS. |
| `0x0b030000`, int | `AUDIOOUT_headphone_out`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x33340` | **MEASURED-VM**; `read:SceSysCore.elf@11.00#0x46610`: logs and retains cached BSS value (initially 0 at `#0x5e72d8`). Event handler `#0x6f66f` presets its local value to 0 and continues after logging failure. |
| `0x05070000`, int | `DATE_utc_offset`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x331ab` | **MEASURED-VM**; `read:SceSysCore.elf@11.00#0xb79`: presets local 0, ignores getter result, converts and applies that offset. |
| `0x7802c801`, int | `DEVENV_TOOL_SHELLCORE_boot_disable`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x33bea` | **MEASURED-VM**; `read:SceSysCore.elf@11.00#0xc33`: failure explicitly selects 0; 1 skips ShellCore; other nonzero values affect the boot flag path before continuing. |
| `0x7802c802`, string, 256 | `DEVENV_TOOL_SHELLCORE_pathname`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x33bef` | **MEASURED-VM**; `read:SceSysCore.elf@11.00#0xc5a`: failure or empty string selects the normal `/system/vsh/SceShellCore.elf` spawn path, with no override argument. |
| `0x02410000`, int | `SYSTEM_testbutton_mode`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32f62` | **MEASURED-VM**; `read:SceSysCore.elf@11.00#0x327f0`: failure skips the setting-application call at `#0x32804`; no replacement numeric value is applied. |
| `0x5a020000`, int | `SYSCORE_shell_watch_dog`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x33836` | **READ** at `read:SceSysCore.elf@11.00#0x5a49`, `#0x18eca`, `#0x18f1f`, `#0x18f60`, `#0x19060`: local 0; only successful value 1 takes the opt-in branch, subject to the separate machine-mode predicate. |
| `0x7802ba00`, int | `DEVENV_TOOL_fake_neo4k_mode`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x33b9f` | **READ** at `read:SceSysCore.elf@11.00#0x1f66a`: presets 0; failure takes an error/reporting branch. Full downstream recovery **OPEN**. |
| `0x0a080000`, int | `VIDEOOUT_enable_cec`; `read:Sce.Vsh.Registry.dll.sprx@11.00#0x332cd` | **READ** at `read:SceSysCore.elf@11.00#0x4625d`: failed read skips registry update, rather than inventing a CEC setting. |

**READ, network candidates:** `NET_IP_ip_config=0x14140700` / `NET_dbg_ip_config=0x14770000`
select network setup at `read:SceSysCore.elf@11.00#0x272b`; a failed read skips that setup block.
The leased/debug address read at `#0x27b5` falls back to numeric 0 on failure; debug hostname
`0x14780000` at `#0x2834` becomes empty. At `#0x3254` through `#0x34e7`, failed/empty
`0x14140100/0200/0300` and `0x14700000/710000/740000/750000/760000` address strings clear the
corresponding cached address. These are conditional debug/IP initialization and management
paths, not observed retail boot values. The network getter at `#0x41da3` through `#0x41f05`
instead propagates a failed read; there is no single fallback per ID valid for all callers.

**READ, diagnostic candidates:** coredump keys `0x6e010000`, `0x6e030000`, `0x6e040000`,
`0x6e080000` occur at `read:SceSysCore.elf@11.00#0x2ffb7`, `#0x30688`, `#0x306e2`, `#0x30708`,
`#0x30e8f`, `#0x30ea4`, `#0x31306`, `#0x3137d`; key `0x7802a900` at `#0x31765` is another
diagnostic read. Their complete fallback flow and boot reachability are **OPEN**. They must
not enter a seed as zero merely because many other callers initialize their buffers.

### Shared constructors and ShellCore

**MEASURED-VM / READ:** both executables run Sysmodule's startup reads before their own main
work. The three tokens and fallbacks are already sourced in [t1-start-stubs](t1-start-stubs.md):
`0x1ac46343411b3f40` selects no special flags on failure;
`0x503f69bde385a6ac` and `0x2d946f62aef8f878` enable flags only for successful value 1.
Their textual names, numeric IDs, and retail values are **OPEN**. The same note records libc,
libkernel, and CommonDialog startup tokens, with their individual fallback behavior.

| Key/read | READ caller | Failure behavior; reachability |
|---|---|---|
| token `0x6b976df7f847ea43`, selector 0, string 17 | `read:libSceNpCommon.sprx@11.00#0x26740` | **MEASURED-VM** op `0x1b` during ShellCore startup; failed getter returns the error at `#0x267c6`. No local `sp-int` success is substituted here. Attribution of the logged invocation to this call site rather than another token user needs a caller PC trace. |
| `0x7802c804`, int, ShellCore load_config | `read:SceShellCore.elf@11.00#0x60c0a1` | True only for successful value 1; failure = false. Conditional startup configuration helper, not a measured read in r26. |
| `0x14790000`, int, NET emulation_type | `read:SceShellCore.elf@11.00#0x6093f7` | Logs and explicitly uses 0 at `#0x609476`; startup/network initialization candidate. |
| `0x19800000`, string 17, NP_env | `read:SceShellCore.elf@11.00#0x60952b` | On failure copies local `sp-int`; separate from the NonSys/NpCommon path. Another helper at `#0xa06b17` asks GetStrInitVal on failure, then retains an empty local string if neither supplies data. |
| `0x02020000`, int, SYSTEM language | `read:SceShellCore.elf@11.00#0xa06aa7`, `#0xdf53ce` | First helper tries GetIntInitVal; if that also fails it returns its error. The resource-language path at `#0xdf540c` falls back to 1 when the initial-value getter fails. These are different behaviors for the same key. |
| `0x02860100`, int, SYSTEM_SPECIFIC idu_mode | `read:SceShellCore.elf@11.00#0x57f527`, `#0x57f633` | Successful 1 enables the predicate; failure leaves it false. Device-mode checks also influence the larger caller. |
| `0x02820200`, int, POWER signin | `read:SceShellCore.elf@11.00#0x57f67c`, `#0x57fedf` | Failed read becomes local 0. |
| `0x02820100`, int, POWER charge | `read:SceShellCore.elf@11.00#0x57f91a`, `#0x57fec6` | Failed read becomes local 0. |
| `0x02820800`, int, POWER suspend_to_ram | `read:SceShellCore.elf@11.00#0x57f584`, `#0x57fef8` | Failure disables predicate; the two callers test successful 1 / successful nonzero respectively. |
| `0x02828000`, int, POWER charge_minutes | `read:SceShellCore.elf@11.00#0x57f8f2` | Failed or out-of-range read becomes 0; one output translates 0 to 180 minutes. This is a caller policy, not a registry default of 180. |
| `0x02820900`, binary 8, POWER standby_start | `read:SceShellCore.elf@11.00#0x57f97f` | Failure takes a different scheduling path; complete downstream fallback **OPEN**. |
| `0x02820500/0600`, int, POWER auto_off_media/other | `read:SceShellCore.elf@11.00#0x585fe7`, `#0x586075` | Failed read retains the cached timeout. Successful positive value becomes seconds; nonpositive becomes -1. Initial cache provenance **OPEN**. |
| `0x02040000`, int, SYSTEM initialize | `read:SceShellCore.elf@11.00#0x57fe89` | Part of a multi-key/machine predicate; a failed read proceeds to further checks, not an unconditional zero answer. |
| per-user current values | `read:SceShellCore.elf@11.00#0x5e61b0` onward | For valid user slot `u<16`, first read is `0x07800100 + (u<<16)`; failure returns the error. Later fields are selected by a field selector; do not copy every field into an unconditional boot list. |
| per-user initial values | `read:SceShellCore.elf@11.00#0x5ef290` onward | Separate loader calls ops 7/8/9 using template IDs. Failed selected-field reads return errors; bulk mode can continue. The initial values themselves are supplied through the syscall, not embedded here. |

Power/key names are anchored at `read:Sce.Vsh.Registry.dll.sprx@11.00#0x32ff8` through
`#0x33034`; IDU at `#0x3306b`; load_config at `#0x33bf4`; emulation_type at `#0x33534`;
NP_env at `#0x33552`; language at `#0x32f08`.

**Inventory completeness limit:** a linear census of direct calls/tail calls to known RegMgr
read imports found 45 sites in SysCore and 938 candidates in ShellCore. ShellCore candidates
include 535 current integer, 118 string, 46 binary, 12 NonSys integer, four NonSys string,
three NonSys binary, and 220 initial-value reads. These counts include runtime/event/diagnostic
paths and may include code/data decoding false positives; they are not a boot trace. In
particular the per-user loaders account for many sites. The tables above inventory measured
early boot and reviewed dependency candidates, **not every retail boot read and fallback**.
An exhaustive inventory still requires caller-PC tracing through a completed boot, followed by
review of the remaining reached callers. Marking hundreds of unreviewed static sites as
boot reads with default zero would conceal that open work.

## Proposed jail-tree design

**PROPOSED, not an architecture decision:** implement the syscall boundary in the personality
kernel, with state scoped to the Sony jail. Do not add a registry daemon merely to answer a
syscall that the existing libraries issue directly.

| Option | Advantages | Limitation |
|---|---|---|
| Native in-memory typed table | Simple locking/copyin/copyout; good for explicit, measured immutable T2 keys | Loses successful writes on jail recreation; compiling Sony-derived defaults into the repository duplicates ABI data and does not reproduce persistent registry behavior. |
| Jail-tree-backed typed store with kernel cache | Reproducible seed plus persistent overlay; uses existing jail/VFS mechanisms; preserves syscall ownership | Needs a specified loading/update path, bounded parser and crash-safe commits. Retail files and initial structural leads are measured; the complete format and write semantics remain unknown. |

Prefer the second option for persistent T2 state; an explicitly read-only table can be an
honest intermediate mode. Keep implementation format separate from any claim to decode retail
NVS/EAP. Analyze the five owner-held files offline, with copies kept outside the repository;
do not modify or regenerate retail files until integrity and recovery semantics are known.
Do not make the kernel parse an unbounded text database on every syscall.

1. Prepare a versioned seed outside the source repository from owner-held evidence. Each entry
   must record firmware/profile, key ID or token/selector, type, capacity, initial value,
   permissions, persistence class, and evidence locator. Keep device/user/network/account
   state distinct from factory defaults. Pair current and initial-value measurements, and
   validate apparent defaults against decoded records and library behavior: syscall/result
   success alone is insufficient given the observed recurring header word and pathname marker.
   An explicit measured-current T2 profile may record boot controls, but must not be labeled
   a factory-default table. No wholesale Sony table/blob or personal console state is checked in.
2. Load bounded, validated records into per-jail state before SysCore runs, through an explicit
   privileged configuration mechanism. Use a jail-root-relative backing path, reject symlinks
   and escape components, and retain the opened vnode. The exact path/format remains a design
   choice; `/system_data/settings` is now a measured retail directory with five files. Use a
   separate native overlay rather than assuming DAT/IDX/NVS/REC can already be rewritten.
3. Reads return the stored typed value; initial-value reads return the immutable seed value
   even after writes. Alias ID/token views only after the mapping is proven. Preserve both
   syscall and result-word channels. Measured errors in the tested cases go in the result
   word with carry clear/rax zero. For op 2, validate/copy a full four-byte value even when
   length is 0 or 3, and leave bytes beyond four unchanged for length 8; do not use the length
   as that operation's copy bound. For the measured NP string key, enforce declared capacity
   17 and leave output unchanged on `PRM_SIZE`. Other types/keys need their own validation.
   Never generalize the all-ones ID's zero answer into success for every unknown key.
4. Writes require a known writable entry, the caller's verified access class, matching type,
   and validated size/value. Serialize updates. An implementation with synchronous persistence
   must finish a durable same-directory temporary-file/fsync/rename/directory-fsync commit
   before acknowledging durability; alternatively reproduce a measured delayed-flush contract.
   Do not report a persistent write as successful after merely changing a volatile cache.
5. Keep unknown ID, unknown token, unavailable registry, access denial, unsupported operation,
   type mismatch, and capacity mismatch as separately named internal failures. Use the measured
   domain statuses for the exact tested token/NULL/size cases; missing valid IDs and access
   denial remain unresolved. Retain explicit provisional errors and diagnostics elsewhere.
   `ENOENT` remains the current documented missing-registry behavior, not a measured per-key code.
   A read-only backend returns a named write error. No setter/control/reset succeeds without
   its actual effect; file/backup/event operations remain unsupported until implemented.
6. Validate jail separation, concurrent readers/writers, reboot/reload, schema version changes,
   and interrupted commits using native disposable fixtures. Do not test recovery by writing
   the console registry. T2 success requires the observed Sony boot behavior, not only passing
   a synthetic read test.

**OPEN design gates:** authoritative seed provenance and anomalous initial reads; the missing/
access/type status mappings and generalization of the measured size cases; the hash/ID crosswalk;
complete DAT/IDX/NVS/REC layouts and redundant-file policy; current versus initial storage; reset/init-level rules;
permissions; event notification; and the persistence/flush contract. None is settled by making
the current `ENOENT` log disappear.

## Plan A: original initial-value getters

**PROPOSED:** [`t2_regmgr_initval.c`](../../tests/experiments/t2_regmgr_initval.c) loads
`/system/common/lib/libSceRegMgr.sprx` with `sceKernelLoadStartModule`, finds that exact
module in the process's module list, and resolves its six current/initial integer, string,
and binary getters with `sceKernelDlsym` (computed NID first, symbol name fallback).
The export names/NIDs are referenced from orbdata's RegMgr external-symbol and measured
identity records above; only the call prototypes needed by the experiment are declared.
A failed path load can still use that exact module if already present; an unavailable
getter is reported as unattempted. No guessed Sysmodule ID or access escalation is used.

For the earlier probe's 22 integer IDs, pathname (256 bytes), NP_env (17 bytes), and
standby_start (8 bytes), it calls original current, original initial, then the earlier raw
initial read: op 7 for integers, op 8 for strings, op 9 for binary. There are 75 getter/read
calls when all exports resolve. Buffers start with `0xa5`; the raw result word starts with
`0x5a5aa55a`. All buffers and dumps are bounded and guards are checked. Only RegMgr read
operations are issued; the probe never invokes RegMgr initialization or lifecycle controls.
It reads its own PID, authinfo (587), and ptype (610), preserving failures and guards.
The intended run is a **GoldHEN payload host, not a system process**; record the GoldHEN
version externally. Running the same source in the experiment host app is a separate identity.

`reginit` lines describe loading/resolution and each call. Library calls report public return
and libkernel `__error` after clearing errno; `errno=-1` means unavailable. Their internal
syscall carry and result-word slot are **unobserved**, printed `na`, not inferred from flags
after a C call. Raw calls report rax, carry, syscall errno (rax only when carry is set),
result word, result guards and changed bytes outside capacity. `ok=1` requires successful
return/status and intact guards. `reginit_private` lines contain all output bytes in address
order as hex, even on failure; they are private evidence, not automatically valid values.
`reginit_identity` contains the process identity, including the opaque authinfo tail.
The library's complete syscall packet is **not captured**: its stack/result slot cannot be
read back through the getter API; an inline syscall trace/hook would be needed and is skipped.

`reginit_summary` is the value-free record suitable for a reviewed research summary: key ID,
kind (0/1/2 = integer/string/binary), three success flags, initial/current and initial/raw
byte equality, and whether each integer initial value equals the recurring `0x01100001`.
Equality is over the entire capacity, including string padding; `-1` means unavailable or
inapplicable. Success and equality alone do not prove every sentinel byte was overwritten.
No `.expected` file or measured values are added. Keep both the klog and full capture private
under `~/src/orbkit-dev/logs`; do not ingest private byte records into an ABI/default catalog.

Interpret the pending result as follows:

- Original getters returning sensible per-key initial values support a kernel-provided table
  readable without reset. A difference from the raw read supports the packet/call-path
  hypothesis, but the uncaptured packet and sequential reads leave the cause open. Returned
  values alone do not locate the table's storage or prove universal factory defaults.
- Original getters also returning the recurring `0x01100001` for unrelated integer keys mean
  op 7 is not exposing the sought per-key table from this identity; a hand-built packet alone
  does not explain the anomaly. Do not seed the recurring word or pathname marker as defaults.
- Unresolved exports, denied loads/reads, failed guards, partial output, or otherwise ambiguous
  results require comparison from an already-authorized system-authinfo identity. This probe
  never changes identity, patches access checks, or performs a reset.

Owner-only command, from this worktree's root, using the existing configured `ps4-abi`
console settings. The temporary root supplies the harness's expected source/runtime paths;
its stamp may say `unknown` because the root is not a git checkout. Preserve the source hash
and the run's binary SHA-256 with the private capture. **This worker does not run this command.**

```bash
umask 077
ABI="$HOME/src/orbis-ports/ps4-abi-console-run"
RUNROOT="$(mktemp -d /tmp/t2-regmgr-initval.XXXXXX)"
LOG="$HOME/src/orbkit-dev/logs/console-$(date +%Y-%m-%d)/t2_regmgr_initval"
mkdir -p "$RUNROOT/hardware" "$LOG"
ln -s "$PWD/tests/experiments" "$RUNROOT/hardware/experiments"
ln -s "$ABI/abi-core" "$RUNROOT/abi-core"
ln -s "$ABI/pins.toml" "$RUNROOT/pins.toml"
shasum -a 256 tests/experiments/t2_regmgr_initval.c > "$LOG/source.sha256"
ps4-abi run t2_regmgr_initval --root "$RUNROOT" --out "$RUNROOT/build" \
    --hardware "$LOG/hardware" --captures "$LOG/captures"
```

The host build discovers this source automatically through its existing CMake glob; no host
registration change is needed. Local build commands (bash; outputs outside the repository):

```bash
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="$HOME/.local/opt/openorbis"
export PS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
cmake -S tests/experiments/host -B /private/tmp/op-regmgr-initval-host \
    -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
    -DPS4ABI_CONSOLE_RUN="$PS4ABI_CONSOLE_RUN" -DPS4_BUILD_PKG=OFF
cmake --build /private/tmp/op-regmgr-initval-host -j 4
```

**MEASURED-LOCAL:** this build passed with `-Wall -Wextra -Werror`, producing the host ELF,
OELF and `eboot.bin`. An initial attempt with `PS4_BUILD_PKG=ON` reached packaging but failed
in PkgTool's AppleCrypto license-signing path (`The add-in load operation has failed`);
no successful PKG build is claimed. The payload also passed `ps4-abi run ... --no-send`,
including the harness's no-relocation/no-writable-data checks; `llvm-readelf` independently
reported no relocations and an empty `.data`. All six computed NIDs match orbdata, and the
22 integer IDs match the earlier probe. A prose-only change in `s06_umtx_ctx.c` removes a
second `exp-host` mention that the host's strict budget-marker parser otherwise rejects.
No console connection, Beads operation, commit or push was made.

### Plan A result (2026-10-23)

**MEASURED-CONSOLE**, supervisor run through `ps4-abi run` on the owner's PS4 11.00
(firmware stamp `0x11008001`), binary SHA-256 `eb300296…be04d2f`; GoldHEN payload host,
ptype 2. The klog with values stays private under
`~/src/orbkit-dev/logs/console-2026-10-23/t2_regmgr_initval/`. Value-free summary:

- `libSceRegMgr.sprx` was already loaded. All six getters resolved by symbol name; resolution
  by computed NID returned `0x80020003` in this harness, so the name path was used.
- All 75 calls succeeded with intact guards (25 current, 25 initial, 25 raw).
- **The original initial getter equals the raw syscall read for all 25 keys.** The earlier
  hand-built op 7/8/9 packets were not the cause of the anomaly.
- 11 of the 22 integer keys return `0x01100001` as their initial value through both paths:
  `0x7802a200`, `0x7802c801`, `0x02410000`, `0x7802c804`, `0x14790000`, `0x02828000`,
  `0x5a020000`, `0x6e010000`, `0x6e040000`, `0x6e080000`, `0x7802ba00`.
- The other 11 return a distinct initial value: six equal their current value
  (`0x0b030000`, `0x02020000`, `0x02860100`, `0x02820200`, `0x02820100`, `0x0a080000`) and five
  differ from it (`0x05070000`, `0x02820800`, `0x02820500`, `0x02820600`, `0x02040000`), which
  is what a user-changed setting with a factory default looks like.
- Strings: the pathname override's initial differs from its current value; NP_env's initial
  equals its current value. The binary `standby_start` initial equals its current value.

**INFERRED:** the kernel answers initial-value reads with real per-key values for ordinary
settings, readable from a non-system process without any reset. For a set of system/boot
keys it returns the recurring `0x01100001` instead; that word also leads `system.nvs` and
appears in the DAT header, so it most likely marks "no initial value for this key" rather
than a default. This stays an inference: the probe cannot tell a marker from a coincident
value, and a system-authinfo identity might see different answers. Do not seed
`0x01100001` as a default.

**Consequence for the design:** initial values for ordinary settings can be measured from
outside the kernel, key by key, with the original getters. A wider read-only run over the
known key IDs (Sce.Vsh.Registry constants) would give the table this note's design needs,
subject to the privacy split between factory defaults and console state. The r40 blocker is
a different path: the NonSys token lookup (op `0x1b`), whose token-to-ID mapping is still
OPEN (the earlier probe got `COPYIN` for it).

## NonSys token path

**PROPOSED, op-mol.26:**
[`t2_regmgr_nonsys.c`](../../tests/experiments/t2_regmgr_nonsys.c) compares four read paths
in order: original `sceNpUtilGetEnv`, original `sceRegMgrNonSysGetStr`, raw syscall 532 op
`0x1b`, then raw op 4 on `NP_env=0x19800000`. This targets the required NP-environment
lookup in [r40 E4](t2-diag-r40.md), whose failure prevents Web API service initialization
and global Push2 setup. No console result for this new probe is claimed.

**READ, argument derivation:** `read:libSceNpCommon.sprx@11.00#0x26700` consumes an output
pointer and a byte capacity; `#0x26740` through `#0x26755` passes token
`0x6b976df7f847ea43`, selector `0`, a local buffer, and capacity `17` to NonSysGetStr.
The experiment therefore calls `sceNpUtilGetEnv(buffer, 17)` as a consumer, and separately
calls `sceRegMgrNonSysGetStr(token, 0, buffer, 17)`. Export identities are corroborated by
orbdata at `contracts/orbdata.lock`'s `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`:
`external/ps4libdoc/system/common/lib/libSceNpCommon.sprx.json` (`kBON3bAtfGs`) and
`external/ps4libdoc/system/common/lib/libSceRegMgr.sprx.json` (`DKWSr89zMsI`), also named in
r40 E10. These catalogs identify symbols; the call signatures and constants come from the
userspace READ sites. The numeric key/capacity are anchored above at
`read:Sce.Vsh.Registry.dll.sprx@11.00#0x33552` / `#0x330de` and ShellCore `#0x60952b`.
The token-to-ID alias is still a hypothesis.

The library envelope at `read:libSceRegMgr.sprx@11.00#0x1640` has token at `+0`, selector
at `+8`, capacity at `+16`, and inline output at `+24`; syscall arguments are
`(0x1b, 0, &result, packet, 41)`. The raw token call repeats the earlier
`t2_regmgr_read.c` case exactly at this boundary: zero `+12..15` padding, 17 sentinel bytes
at `+24`, the same 280-byte backing span and enclosing guards, and the same result sentinel.
The original wrapper allocates `0x818` bytes and leaves padding/output uninitialized; its
actual allocation contents, internal result slot and syscall carry remain unobserved.
A wrapper/raw difference would therefore identify a call-path discrepancy without proving
which packet detail caused it. The numeric comparison uses `(4, 0x19800000, &result, buffer, 17)`.

The probe uses an already-present exact module first, loading
`/system/common/lib/libSceRegMgr.sprx` and `/system/common/lib/libSceNpCommon.sprx` only if
needed with the same normal loader as Plan A. It resolves both exports **by symbol name**
with `sceKernelDlsym`, the form that worked in Plan A. Unavailable getters are unattempted;
the raw calls still run. There are at most four explicit getter/read calls. Module loading
may execute normal constructors; no RegMgr lifecycle/control operation is explicitly invoked.
No setter, reset, cache manipulation, unload, access patch or identity change is attempted.
NpCommon may already have cached its environment: its getter can then succeed without a new
registry read. This probe cannot establish cache state and does not invalidate it.

`regnonsys_summary` contains only call/identity metadata, library return and cleared libkernel
errno (`-1` if unavailable), raw carry/rax/result, guard checks, unchanged-packet/header flags,
and comparisons. `ok=1` requires zero return (and zero raw result) with intact guards.
Library carry/result are `na`; API errno alone is not an authoritative domain status.
PID (20) and ptype (610) are recorded; authinfo (587) is bounded to `0x88` bytes with guards
on both sides and dumped only in `regnonsys_private`. Output bytes, including failure sentinels,
also appear **only** in `regnonsys_private`; raw-token offsets `24..40` are its output.
Keep the entire capture private under `~/src/orbkit-dev/logs`; no `.expected` or value checksum
is added. Review only value-free summary records for inclusion here.

Comparisons report `string_equal` through the first bounded NUL, and `bytes_equal` over all
17 bytes, including padding. `-1` means unavailable (failed call/guards, or no NUL for string
comparison). Padding differences can coexist with equal strings. A successful call alone
does not establish that every sentinel byte was overwritten. Intended identity is the
**GoldHEN payload host, not a system process**; record firmware and GoldHEN version externally,
and review the measured ptype/authinfo before interpreting access behavior. The experiment
host title is a separate identity even when running the same source.

Expected controls are the earlier raw-token `COPYIN` (`0x800d020f`, unchanged packet) and a
successful numeric read, if the host/state are comparable. Original-library behavior is OPEN:
the point is to distinguish a hand-built-packet problem from the same failure through the
real consumer. Interpret the pending run without publishing values:

| Observation (all successful comparisons require intact guards) | Kernel-design implication and limit |
|---|---|
| Original consumer, original NonSys and raw token succeed; token/ID strings equal | Supports a token-to-ID alias for this token/selector on this console. One snapshot cannot prove a shared store, universal alias policy or hash algorithm. |
| Both token getters succeed but token/ID strings differ | Separate NonSys state or view is a candidate; cache, sequential reads and identity-dependent policy remain alternatives. Keep token/selector and numeric namespaces distinct. |
| Original NonSys succeeds; raw token still returns `COPYIN` | The earlier raw packet/allocation path is not equivalent in practice. Do not model valid library calls as universally failing `COPYIN`; the exact cause remains OPEN without further userspace evidence. |
| Original consumer and NonSys both return `COPYIN`, numeric succeeds | Failure is reproduced through original wrappers in this host. A guessed packet alone does not explain it; it neither establishes an alias nor proves access denial or a separate store. |
| NonSys reports a process/access-class error while numeric succeeds | Supports an access-class restriction for this host/path. Establish successful behavior with an independently authorized system identity; do not bypass access in this probe. |
| Consumer succeeds while direct NonSys fails or differs | An existing NpCommon cache is a candidate. Consumer success alone does not prove a successful token syscall in this run. |
| Unresolved/denied module load, failed guards, missing NUL, or numeric read failure | Incomplete or incomparable evidence; retain the exact failure and leave mapping/store choice OPEN. |

An access denial may appear in the RegMgr result channel with carry clear/rax zero and a
process/access-class domain error (named family `0x800d0214..0218`, `021e/021f` above), propagated
as the library's error return. A syscall-level `EPERM`/`EACCES` would instead appear as
carry set/errno and be translated by the library. Neither form is yet measured here;
`COPYIN`, `PRM_REGID`, an unchanged output, or `ENOENT` alone does **not** establish access denial.

**PROPOSED ShellCore acceptance:** implement the allowed system caller's typed token/selector
read, validate the 41-byte envelope and capacity, and copy an evidence-backed NP environment
into the inline 17-byte output with the expected NUL/padding contract. Successful completion
must be carry clear, rax zero, result word zero so the original NonSys getter copies out and
`sceNpUtilGetEnv` returns success instead of propagating `ENOENT`. Use a numeric alias only
when supported; otherwise represent the measured NonSys view/access policy explicitly.
Do not invent an environment string or make unknown reads succeed. This removes the diagnosed
lookup failure; a later VM run must still show Web API service initialization, global Push2
setup and survival past the assertion, since other prerequisites may fail next.
Retail-kernel storage/lookup internals remain **OPEN**; no retail kernel was read or searched.

Exact **supervisor-only** run, starting in this worktree (not executed by this worker):

```bash
umask 077
WORKTREE="$HOME/src/orbkit-dev/.worktrees/openprospero-regmgr-nonsys"
ABI="$HOME/src/orbis-ports/ps4-abi-console-run"
RUNROOT="$(mktemp -d /tmp/t2-regmgr-nonsys.XXXXXX)"
LOG="$HOME/src/orbkit-dev/logs/console-$(date +%Y-%m-%d)/t2_regmgr_nonsys"
mkdir -p "$RUNROOT/hardware" "$LOG"
ln -s "$WORKTREE/tests/experiments" "$RUNROOT/hardware/experiments"
ln -s "$ABI/abi-core" "$RUNROOT/abi-core"
ln -s "$ABI/pins.toml" "$RUNROOT/pins.toml"
shasum -a 256 "$WORKTREE/tests/experiments/t2_regmgr_nonsys.c" > "$LOG/source.sha256"
cd "$ABI"
./target/release/ps4-abi run t2_regmgr_nonsys --root "$RUNROOT" --out "$RUNROOT/build" \
    --hardware "$LOG/hardware" --captures "$LOG/captures"
```

The working directory is deliberate: the harness reads `ps4-abi.local.toml` there. RUNROOT
provides source/runtime/pins symlinks only; preserve the printed binary hash because its stamp
may be `unknown`. The existing experiment-host CMake glob registers the source automatically.
Local-only build/check commands, from this worktree, with products outside the repository:

```bash
# bash, same environment as Plan A above
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="$HOME/.local/opt/openorbis"
export PS4ABI_CONSOLE_RUN="$HOME/src/orbis-ports/ps4-abi-console-run"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
cmake -S tests/experiments/host -B /private/tmp/op-regmgr-nonsys-host \
    -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
    -DPS4ABI_CONSOLE_RUN="$PS4ABI_CONSOLE_RUN" -DPS4_BUILD_PKG=OFF
cmake --build /private/tmp/op-regmgr-nonsys-host -j 4
# With RUNROOT/ABI symlinks prepared as above; build only, no console contact:
"$ABI/target/release/ps4-abi" run t2_regmgr_nonsys --no-send \
    --root "$RUNROOT" --out "$RUNROOT/build"
python3 tests/experiments/host/test_host.py
python3 tests/experiments/host/test_s22.py
git diff --check
```

**MEASURED-LOCAL (2026-10-23):** the experiment-host build passed with
`-Wall -Wextra -Werror`, producing ELF/OELF/`eboot.bin` under
`/private/tmp/op-regmgr-nonsys-host` (PKG disabled). The harness's `--no-send` build produced
a 14,848-byte payload, SHA-256 `d26f3459804c288191643137efb02d8b4263f940d29188c34389b67e19654ee3`,
under `/private/tmp/t2-regmgr-nonsys-build.us3bcN/build`, stamp `unknown`.
Its relocation/writable-data checks passed; `llvm-readelf` independently showed no relocations
and a zero-byte `.data`. Host tests passed: 41 in `test_host.py`, 10 in `test_s22.py`.
`git diff --check` passed. These checks validate construction and the harness, not retail
behavior. Only this note and the new probe were changed; no console contact, retail-kernel
inspection, Beads operation, commit, push or sync was performed.

### NonSys result (2026-10-23)

**MEASURED-CONSOLE**, supervisor run through `ps4-abi run`, binary SHA-256 `d26f3459…`;
GoldHEN payload host, ptype 2. Values stay private under
`~/src/orbkit-dev/logs/console-2026-10-23/t2_regmgr_nonsys/`. Value-free summary:

- `libSceNpCommon.sprx` was not loaded in the host; it loaded and started normally.
- The original `sceNpUtilGetEnv` succeeded (rc 0) and filled its 17-byte buffer.
- The original `sceRegMgrNonSysGetStr` with token `0x6b976df7f847ea43`, selector 0,
  capacity 17 succeeded (rc 0) **from this non-system identity**.
- Both strings equal, byte for byte over the whole capacity, the numeric-ID read of
  `0x19800000` (op 4).
- The raw op `0x1b` with the earlier hand-built 41-byte envelope still returned
  `0x800d020f` (`COPYIN`) with the packet unchanged.

**INFERRED, high confidence:** the NonSys token is an alias of the numeric NP_env key
`0x19800000`; the token path is open to an ordinary process; and our hand-built packet, not
an access restriction, causes `COPYIN`. **OPEN:** the exact packet layout the library builds.
It does not need the retail kernel: our own VM sees ShellCore's real op `0x1b` request in
S24 (the klog decodes its name token), so the layout can be measured from that request.

**Consequence for ShellCore (S24 r40):** our kernel must accept the library's op `0x1b`
packet, map this token to `0x19800000`, and return that key's string in the measured
capacity. That alone answers `sceNpUtilGetEnv`; whether Push2 setup then completes is
the next S24 run's question.

## Wide initial-value survey

**PROPOSED / MEASURED-LOCAL, op-mol.26:**
[`t2_regmgr_wide.c`](../../tests/experiments/t2_regmgr_wide.c) reads current and initial
values through the six original `libSceRegMgr` getters. No console run has been made by
this worker. Plan A's measured symbol-name resolution is used directly. The exact module
must already be loaded in the process: this probe does not call LoadStartModule or any
RegMgr lifecycle, set, control, reset, init, backup, event, or log operation. Its only
other syscalls are read-only module/PID/authinfo/ptype queries, plus harness output.
It never changes identity or accesses a kernel image. Run in the same GoldHEN payload
host as Plan A; a title/system-identity run is distinct evidence.

### Key source and build-time extraction

[`host/regmgr_keys.py`](../../tests/experiments/host/regmgr_keys.py) reads only the local
**userspace** `system/common/lib/Sce.Vsh.Registry.dll.sprx`, from either
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00` or
`~/ps4-abi-store/ps4/firmware/11.00` (in that order), or an explicit `--firmware` root/module.
The input basename is restricted to this managed module. A bounded ECMA-335 table/heap
reader joins `SCE_REGMGR_ENT_KEY_*`, `TYP_*`, and `SIZ_*` by suffix. It requires every
key to have a supported type and positive bounded size, requires integer size four,
rejects conflicting aliases, deduplicates identical ID/type/size aliases, and sorts by
unsigned ID. It never infers adjacent IDs or expands category/range constants into keys.
Malformed/missing triples fail the build; no key silently falls back to an integer read.

The source's 2,839 constant fields are **not 2,839 keys**. Local extraction finds 2,817
`SCE_REGMGR_*` I4/U4 constants and **628 unique complete key triples: 474 integer,
119 string, 35 binary**, maximum declared size **1,024 bytes**. Module SHA-256 is
`36a4528fdec0649a7be20d6c96187fc31296b716e58f52b75c1e29bb49654e0e`.
A search of orbdata found the API/export catalog but no key/type/size table; direct local
metadata extraction avoids inventing another maintained catalog or copying a large
Sony-derived list into source. No Sony bytes, code, names table, generated key header,
measured values, or `.expected` fixture are checked in. The generator rejects output
inside this source repository. Its header contains just one selected batch, source hash,
total count, start index and maximum size; keep it with the private run artifacts.
Coverage is the known metadata IDs, not all possible retail keys, dynamic user slots,
NonSys tokens or hidden firmware entries. Their existence/expansion remains OPEN.

### Calls, bounds, privacy and classification

`--start N --count C` selects a zero-based half-open range in the sorted unique list;
`1 <= C <= 128`, clipped at the list end. Each key gets its declared type's current getter
then InitVal getter, with exactly four bytes for integers and declared capacity for
strings/binaries. Buffers begin with `0xa5`, with 16-byte guards and checks across the
unused buffer tail. A guard failure stops further getter calls immediately. Public return
codes, saved libkernel errno (`-1` if unavailable), guard counts and an initial-attempted
flag are reported. `ok=1` requires return zero and intact guards; internal syscall
carry/result are unobserved. Setup failure produces an explicit incomplete done record.

`regwide_summary` is value-free: index, ID, type, size, both success flags/return codes/
errno/guard counts, `initial_attempted`, `initial_eq_current`, and
`initial_eq_01100001`. Equality compares all declared bytes, including string padding;
`-1` means unavailable/inapplicable. The marker comparison applies only to successful
integer initials. It does not reinterpret arbitrary string/binary prefixes as that word.
Sentinel bytes may legitimately occur, and success alone cannot establish that every
byte was written. Current and initial reads are sequential, not an atomic snapshot.

`regwide_private` contains full bounded output in 64-byte hex chunks, including failed
or unattempted sentinel output. These are evidence, not automatically usable values.
`regwide_identity_private` contains PID/authinfo/ptype, including opaque identity fields.
Keep **all** raw klog/captures and derived values/checksums under the owner's private
`~/src/orbkit-dev/logs`; do not paste them into research or an ABI catalog.

Classify the private evidence as follows:

| Class | Criterion and seed treatment |
|---|---|
| Factory default available (candidate) | Successful initial getter, intact guards, complete private capture, no known marker/anomaly. A differing successful current value supports the defaults interpretation; equality alone does not prove it. Admit only after semantic/privacy review and independent corroboration of provenance/profile. |
| No-initial marker (inferred) | Successful integer initial equals `0x01100001`. Count/exclude separately; never seed that word. Wide recurrence across unrelated keys tests the Plan A inference but cannot distinguish an actual coincident default or prove the kernel's internal representation. |
| Error / unavailable / unresolved | Getter failure, absent module/export, invalid metadata, missing records, guard failure, or interrupted capture. Preserve exact codes and distinguish current failure from initial failure; no zero/current/fallback substitution. |
| Ambiguous initial | Known pathname control-byte anomaly, untouched/partial/padded output, or semantically implausible string/binary initial. Review privately and leave unseeded; integer marker rules cannot classify it. |

A factory seed is an owner-held, explicitly reviewed subset of **initial** outputs with
firmware, machine/region/identity profile, ID/type/size, and evidence locator. Account,
network, user, device identifiers and runtime state stay out even if current equals
initial. Do not copy all successful initials indiscriminately: an initial can itself be
profile-specific or sensitive. Keep an explicit measured-current T2 boot overlay separate
and label it as console state, never factory defaults. Confirm ambiguous entries using
independent userspace evidence, owner-held offline records or separately authorized
read-only runs; do not reset or change settings to create a difference. The source and
meaning of the authoritative initial table remain OPEN without kernel inspection.

### Volume and timing estimate

Five batches cover all 628 IDs once; two getter calls per key, **1,256 calls total**.
One summary plus `2 * ceil(size / 64)` private records per key gives **2,352 key records**.
Allow roughly 40 additional setup/identity/harness lines per run. The byte estimates
below conservatively allow 450 bytes per summary, 250 per private record, and 6 KiB setup;
actual raw klog can also contain unrelated system output.

| Batch / `--start` | Index range | Calls | Key records | Estimated survey klog |
|---|---|---:|---:|---:|
| 0 / 0 | [0,128) | 256 | 448 | 140 KiB |
| 1 / 128 | [128,256) | 256 | 458 | 143 KiB |
| 2 / 256 | [256,384) | 256 | 598 | 177 KiB |
| 3 / 384 | [384,512) | 256 | 470 | 146 KiB |
| 4 / 512 | [512,628) | 232 | 378 | 121 KiB |

**Estimate, not a measurement:** roughly **5–20 seconds per batch**, assuming getters
average at most 1 ms and log output averages 10–30 ms per record; approximately 25–100
seconds of survey work total, excluding builds and connection/startup. If batch 0 is
slower or loses lines, reduce `--count` and advance `--start` by that count. A payload has
no hard execution deadline; `--timeout` bounds the harness's log/network wait, not a blocked
getter. The optional host build has its existing 60-second process budget mechanism.

### Exact supervisor payload commands

**Supervisor only; this worker never runs a console connection.** Use bash. The harness
in `abi-core/src/run.rs` compiles the source with `-I <runtime>` and inherits Clang's
`CPATH`; pointing `CPATH` at the external batch build directory supplies the generated
header without writing beside the source or changing the harness. This path has been
verified with `run --no-send`; it needs no PKG or signing. The configured
`ps4-abi.local.toml` is read from the harness working directory.

One-time setup (from any directory):

```bash
set -euo pipefail
umask 077
WORK="$HOME/src/orbkit-dev/.worktrees/openprospero-regmgr-wide"
ABI="$HOME/src/orbis-ports/ps4-abi-console-run"
RUNBASE="$(mktemp -d /tmp/t2-regmgr-wide.XXXXXX)"
LOGBASE="$HOME/src/orbkit-dev/logs/console-$(date +%Y-%m-%d)/t2_regmgr_wide-$(basename "$RUNBASE")"
mkdir -p "$LOGBASE"
```

For each batch, set `START` to **0, 128, 256, 384, 512** in turn and run this same block.
Review completion and capture integrity after each run before proceeding. Keep these
variables in the same shell; every batch has a separate root/build/log directory.

```bash
START=0                         # then 128, 256, 384, 512
RUNROOT="$RUNBASE/batch-$START"
LOG="$LOGBASE/batch-$START"
mkdir -p "$RUNROOT/hardware" "$RUNROOT/build" "$LOG"
ln -s "$WORK/tests/experiments" "$RUNROOT/hardware/experiments"
ln -s "$ABI/abi-core" "$RUNROOT/abi-core"
ln -s "$ABI/pins.toml" "$RUNROOT/pins.toml"
python3 "$WORK/tests/experiments/host/regmgr_keys.py" \
    --start "$START" --count 128 \
    --out "$RUNROOT/build/t2_regmgr_keys.generated.h" > "$LOG/metadata-summary.txt"
shasum -a 256 "$WORK/tests/experiments/t2_regmgr_wide.c" \
    "$WORK/tests/experiments/dynlib_common.h" \
    "$WORK/tests/experiments/host/regmgr_keys.py" \
    "$RUNROOT/build/t2_regmgr_keys.generated.h" > "$LOG/source.sha256"
cd "$ABI"
CPATH="$RUNROOT/build" ./target/release/ps4-abi run t2_regmgr_wide --no-send \
    --root "$RUNROOT" --out "$RUNROOT/build" > "$LOG/build-summary.txt"
# Only after the build succeeds; this following command contacts the console.
CPATH="$RUNROOT/build" ./target/release/ps4-abi run t2_regmgr_wide \
    --root "$RUNROOT" --out "$RUNROOT/build" \
    --hardware "$LOG/hardware" --captures "$LOG/captures"
shasum -a 256 "$RUNROOT/build/t2_regmgr_wide.elf" > "$LOG/binary.sha256"
```

The first block's defaults locate the local userspace module; add `--firmware <root>` if
needed. Preserve `RUNROOT/build` with the private logs after the run, or retain its header,
ELF and hashes externally. The temporary root's stamp may say `unknown`; source/header/
binary hashes and the embedded module hash/range bind the result instead.

The supervisor reduces the private result by **allowlisting complete `sce.regwide_summary`
records only**, never by removing a substring such as `private` from all output. For a
retained `run.klog` (set `KLOG` to the actual batch capture path):

```bash
KLOG="$LOG/hardware/t2_regmgr_wide/run.klog"  # use the path printed by the harness
python3 - "$KLOG" "$LOG/value-free-summary.txt" <<'PYREDUCE'
from pathlib import Path
import re
import sys
pattern = re.compile(
    r'sce\.regwide_summary index [0-9]+ id [0-9a-f]{8} type [012] size [0-9]+ '
    r'current_ok [01] initial_ok [01] current_rc [0-9a-f]+ initial_rc [0-9a-f]+ '
    r'current_errno -?[0-9]+ initial_errno -?[0-9]+ '
    r'current_outside [0-9]+ initial_outside [0-9]+ initial_attempted [01] '
    r'initial_eq_current -?[01] initial_eq_01100001 -?[01]$')
rows = []
for line in Path(sys.argv[1]).read_text().splitlines():
    match = pattern.search(line)
    if match:
        rows.append(match.group())
Path(sys.argv[2]).write_text('\n'.join(rows) + '\n')
print(f'value-free rows: {len(rows)}')
PYREDUCE
```

Before incorporating this value-free file, check private run.begin/run.end, matching
source hash/range/firmware, `regwide_done_summary completed` equal to expected batch count
and guard_error zero, exactly one summary per selected index/ID/type/size, and complete
private chunks per getter. A run.end alone does not mean the survey completed. Across
five runs require 628 unique IDs with no gaps/duplicates; keep failures and marker counts
separate by type/status. Add only reviewed aggregate counts or these allowlisted summary
records to research; never the raw klog, identity lines, hex, values or value checksums.
The value-free summary cannot reconstruct a seed; the supervisor's separate private review
of the corresponding initial bytes performs that step.

### Local verification

**MEASURED-LOCAL:** batch 0 (128 keys) passed the exact `ps4-abi run --no-send` payload
path above, including the harness's no-relocation/no-writable-data gates. Output:
`/private/tmp/op-regmgr-wide/run/build/t2_regmgr_wide.elf`, 15,048 bytes,
SHA-256 `8560a272d272a59e73de1a8b1a32cbebf34705527b513ca71ddf49e53ebc5bad`.
`llvm-readelf` independently confirmed no relocations and a zero-byte `.data`. This validates build mechanics,
not console behavior, timing, return values or seed provenance.

The existing experiment host also builds successfully with `PS4_BUILD_PKG=OFF`, producing
ELF/OELF/eboot.bin. The optional `REGMGR_WIDE` CMake switch defaults OFF so ordinary host
builds do not require private firmware. Enable with `-DREGMGR_WIDE=ON`, select
`-DREGMGR_WIDE_START=0 -DREGMGR_WIDE_COUNT=128`, and optionally set
`-DREGMGR_WIDE_FIRMWARE=<root>`. Its always-run generator updates only changed content
in the external binary directory. Use the Plan A host toolchain command above with these
options; the payload path is the supervisor run path and avoids the earlier PKG signing issue.

Host checks: `python3 tests/experiments/host/test_host.py` (41 tests),
`python3 tests/experiments/host/test_s22.py` (10), and
`python3 tests/experiments/host/test_regmgr_wide.py` (5) pass. New tests use synthetic managed
metadata and getter doubles, covering ID sorting/deduplication/range selection, malformed
triples and input bounds, output privacy separation, marker/equality classification,
failed getter codes, complete multi-chunk output, and stopping after a guard failure.
`git diff --check` also passes. All 25 Plan A IDs are covered by the generated list.
No console, kernel image, Beads operation, commit or push is involved.

### Wide survey result (2026-10-23)

**MEASURED-CONSOLE**, supervisor runs through `ps4-abi run` on the owner's PS4 11.00
(GoldHEN payload host). Five batches, then three reruns for ranges whose summary lines
were lost: 628 of 628 keys have exactly one summary row, every batch reported
`guard_error 0`, and every current and initial read succeeded. Values and per-key rows
stay private under `~/src/orbkit-dev/logs/console-2026-10-23/t2_regmgr_wide-*`.

| Type (keys) | Initial is `0x01100001` | Initial equals current | Initial differs from current |
|---|---|---|---|
| int (474) | 275 | 174 | 25 |
| string (119) | not applicable | 44 | 75 |
| binary (35) | not applicable | 22 | 13 |

The `0x01100001` answers cluster by ID category: 112 of the 113 integer keys in the
`0x78xxxxxx` category, all keys in `0x44`, `0x58`, `0x6e` and `0x73`, and 28 of the 31 in
`0x19`. Ordinary settings categories (`0x02`, `0x03`, `0x0a`, `0x14`, `0x23`, `0x49`)
return mostly real values.

**INFERRED:** the kernel holds per-key initial values for ordinary settings and answers
system/internal categories with the recurring word, which most likely means "no initial
value" (it also leads `system.nvs`). An initial value equal to the current one is
consistent with an unchanged setting; a differing one marks a setting the user changed.
**OPEN:** whether some keys legitimately default to `0x01100001`; what a first boot stores
for marker keys (their current values are console state, not defaults); and whether a
system identity sees different initial values.

**Harness note:** in three batches, and in the two attempts at one rerun, the first lines
of the payload's klog stream (including `run.begin`) did not reach the host, although
`run.end` and the completion summary did. Count summary rows against the completion
line; a missing `run.begin` alone does not mean the payload did not run.

**Consequence for the design:** a per-jail registry can be seeded from measured initial
values of ordinary keys, with a private review of which string/binary initials are
factory data and which are console state; marker keys need another source (their
consumers' fallbacks or explicit T2 boot values) and must not be seeded with the marker.

### Indexed-family omission and COMPANION follow-up (2026-10-25)

**READ / MEASURED-LOCAL, op-mol.69 part 1:** the 628-key survey above covered
constant-field keys only. Indexed keys are **MethodDef accessors**, not Field/Constant
rows, so the old `constants()` → `triples()` join never saw their `ENT_KEY_*` names.
Their `ENT_TYP_*`, `ENT_SIZ_*`, and family `ENT_MIN_*`/`ENT_MAX_*` are constants;
the orphaned types/sizes were silently ignored. The embedded managed PE bodies are
stubs, so reading their MethodDef RVA does not recover the IDs. The ELF contains the
native AOT implementations. This explains the missing COMPANION policy keys behind
ShellUI's `init_system.cpp(692)` failure (`0x800d0203`, S24 r72-s26); it does not
establish any current or initial retail values for them.

The same userspace module/hash as above has **266 missing field templates in 41
indexed families**, expanding to **4,234 omitted keys** (3,294 int, 512 string,
428 binary). Including the original constants gives **4,862 keys** (3,768 int,
631 string, 463 binary), maximum size **2,000**. The inventory treats each nested
USER category as a family, matching its own MIN/MAX pair. It includes REGISTRY,
HDD write statistics, USER and its 23 subcategories, audio levels, Bluetooth,
Wi-Fi cache, VR tracker/sensor, GLS dummy SF, all four REMOTEPLAY families,
COMPANION, PRJSP wakeup auth, unlicensed pads, and development savedata.

The generator keeps the **default constant-only list and its historical batch indices**.
`--indexed` explicitly includes every supported indexed accessor; `--family NAME`
selects only that family's slots. It joins MethodDef order to the unique Mono AOT
rel32-call address table, then validates the complete affine leaf implementation,
unsigned slot bounds, matching category accessor, MIN/MAX, signature, type and size.
Both `0x100` and `0x10000` slot strides occur; neither is assumed from family names.
An unsupported body or unmatched type metadata fails indexed extraction. No firmware
is executed and no category or neighbouring ID is promoted to a key. Local anchors:
`read:Sce.Vsh.Registry.dll.sprx@11.00#0x74e8` (method-address table),
`#0x6760/#0x6780/#0x67a0` (COMPANION field accessors; ELF VAs
`0x2760/0x2780/0x27a0`).

Generate the **complete field-by-field missing-family list**, with first/last IDs,
stride, slot count, type and size, outside the source repository:

```bash
python3 tests/experiments/host/regmgr_keys.py --family COMPANION_01_16 \
  --out /private/tmp/op-companion-keys/t2_regmgr_keys.generated.h \
  --inventory /private/tmp/op-companion-keys/indexed-families.tsv
```

The TSV contains all 266 omitted field templates, regardless of `--family`; for each
row its exact IDs are `first_id + slot * stride`, `0 <= slot < slots`. The TSV and
generated headers are local metadata artifacts, never checked in. This command emits
48 COMPANION triples (16 strings and 32 binary keys); it makes no console connection.

[`t2_regmgr_companion.c`](../../tests/experiments/t2_regmgr_companion.c) reads exactly:

| Names (every slot `01` through `16`) | Exact ID (`slot = 0..15`) | Type / capacity |
|---|---|---|
| `COMPANION_01..16_model` | `0x64800100 + slot * 0x10000` | string / 17 |
| `COMPANION_01..16_mac_address` | `0x64800200 + slot * 0x10000` | binary / 6 |
| `COMPANION_01..16_reg_date` | `0x64800300 + slot * 0x10000` | binary / 8 |

For each key it calls the original type-specific getter and InitVal getter, resolved
by symbol name on the already-loaded `libSceRegMgr.sprx` handle. There are **no integer
fields**. Each read records only ID/current-or-initial selector, rc and saved errno;
strings also record bounded length, exact equality to `"\x01"`, and emptiness. A length
of 17 means no NUL in capacity; `-1` classifications mean failure or damaged guards.
Empty/marker checks ignore bytes after NUL. No string content, binary bytes, hashes,
or current/initial binary comparisons are logged, even when a failed getter writes
output. Errno is cleared immediately before each call and captured immediately after.

The probe has 16-byte guards, checks the unused buffer tail, and stops before another
getter on any guard change. Output is bounded to **96 read records plus setup/done**;
the title host enforces its 60-second budget. The only raw syscalls are read-only
module queries 592/608. There are no identity queries, module loads, lifecycle calls,
raw RegMgr calls, setters, or policy changes. The probe needs no generated header and
is registered automatically by the existing host CMake glob.

**MEASURED-LOCAL:** `test_regmgr_companion.py` uses synthetic metadata/AOT fixtures and
getter doubles to check both strides, table-driven method association, fail-closed
validation, all 96 exact calls/capacities, error handling, marker/empty/nonterminated
strings, redaction, guard stops and setup failures. `test_regmgr_wide.py` retains
coverage of the original constant-only mode. Both the payload build via
`ps4-abi run t2_regmgr_companion --no-send` (including no relocations/writable-data
checks) and the host CMake build with `-Wall -Wextra -Werror` passed. Build outputs
are under `/private/tmp/op-companion-payload/build` and `/private/tmp/op-companion-host`.
Part 1 made no console run or value claims; the supervisor's subsequent measurement
and policy admission are recorded below.

### COMPANION survey (2026-10-25)

**MEASURED-CONSOLE, supervisor report; record private:** all **96** original current
and initial getter calls over the 48 COMPANION slot keys returned **rc 0**. Every
`COMPANION_01..16_model` current and initial string had length **0**, was empty, and
was **not** the `"\x01"` marker. The `mac_address` and `reg_date` getters succeeded;
their bytes were deliberately not recorded. Success does not establish binary values.

The owner's policy admits precisely these **48 indexed keys**, in addition to the
628 constant-only keys: **676 keys / 1,352 current-and-initial reads**. Empty model
initials are measured. Zero-filled MAC/date initials remain explicitly **assumed**
for an unpaired console; they are not inferred measurements. Generation preserves
these source labels and uses the same exact-match lookup for indexed and constant
IDs. Metadata cross-checks must include the expanded COMPANION triples, rather than
requiring every admitted ID to be a constant field.

The metadata-only inventory found **41 omitted families, 266 field templates and
4,234 indexed keys**; it is an inventory, not authorization to read their values.
`USER_01_16`, all its subcategories, and other personal families (including account,
network credential and pairing records) are explicitly **out of any future value
survey**. Only a family required by an observed firmware path may be proposed for
measurement, and **each family requires the owner's explicit approval** before any
console read. `--indexed` supports metadata enumeration only; do not feed its full
output to the value-dumping wide probe. COMPANION approval does not authorize another
family or recording the paired-device binary contents.

**MEASURED-LOCAL / VM:** policy and syscall outputs were regenerated; `syscalls.master`
and its derivatives needed no content changes. The metadata check admitted exactly
628 constant triples plus the 48 expanded COMPANION triples. Contracts check passed;
host suites passed **117 contract tests, 78 experiment-host tests, and 630 Orbis tests
(8 skips)**. A fresh module and fixtures in an isolated copy of the staged base image
passed the focused `regmgr` group: **10/10 checks**, covering all **1,352** policy reads,
expected partial-run exit **5**. Artifacts: `/private/tmp/op-companion-vm/run.log` and
`/private/tmp/op-companion-guest-build/{checks.txt,results.log}`. Shared source, object
and base-image paths were read only; this is not the full merge gate or S24 boot.

## Read-only probes and remaining measurements

[`t2_regmgr_read.c`](../../tests/experiments/t2_regmgr_read.c) uses raw syscall 532 with an
allowlist of read operations only. It compares current/initial integers, the pathname and NP
environment strings, and the eight-byte standby timestamp; probes the known startup tokens;
then issues invalid-ID/token, short/oversize integer, NULL-output, and short-string reads.
Every sample prints carry, raw rax, sentinel-initialized result, output checksum, bounded byte
samples, and output/status guards. These distinguish syscall errors from domain errors,
unchanged output from zeroed output, and writes beyond the requested capacity. It deliberately
does not sweep arbitrary operations or assume query-like names imply no side effects.

[`t2_regmgr_files.c`](../../tests/experiments/t2_regmgr_files.c) calls only filename/count
queries `0x0e/0x0f`, then lists `/system_data/settings` with raw getdirentries/lstat. It opens
only entries identified as regular files with `O_RDONLY|O_NOFOLLOW`, rechecks with fstat, and
reads at most 64 header bytes. It does not open names returned by RegMgr elsewhere, traverse
subdirectories, follow symlinks, initialize RegMgr, or touch devices. Directory entries and
files are capped; the FreeBSD 9 stat/dirent assumption is explicit. Header captures must stay
in private console artifacts; do not add Sony file bytes or `.expected` data dumps to this repo.

The owner ran both probes; the retained results and capture limits are above. The following
are **PROPOSED remaining measurements**, not requests to repeat the already-completed run:

| Question | Read-only observation / acceptance criterion |
|---|---|
| Are reads permitted to the measurement process? | Run the same read probe under already-authorized title and system identities, recording authid/type/firmware/jail root externally. Distinguish access denial from missing keys; do not change identity or patch access in the probe. |
| What are the default values? | The first current/initial comparison is captured. Explain the recurring header-like op 7 value and op 8 pathname marker through the original library getters and offline record decoding before admitting them to a seed. A successful read establishes returned bytes in this environment, not their factory-default meaning. |
| Does the NP token alias NP_env? | Compare token read against numeric current and initial reads. Equality on one machine is corroboration, not proof of aliasing; settle with kernel lookup/table evidence or multiple distinct already-existing states. No write-to-differentiate test. |
| Where are the files and what format? | Five readable files and their 64-byte prefixes are captured. Recover any retained query prelude separately; do not infer ops 0xe/0xf from filesystem success. Analyze full owner-held offline copies privately, including system.rec, candidate record/index layouts, integrity fields, and the relationship of the two DAT files. |
| Who owns persistence and when is it initialized? | Passive boot syscall/VFS traces under an existing tracing facility: PID, caller PC, op, ID/token/selector, length, carry/rax, result word; file opens/reads and already-occurring writes. Observe mini-syscore before SysCore and compare later snapshots. No injected setters, reset, recovery, or control operations. |
| Which reads really occur during boot? | Trace through the completed SysCore/ShellCore initialization table, including worker threads and library constructors. Resolve PCs to these 11.00 modules; review failure branches only for reached callers and extend the inventory. Buffer reads must follow pointers without modifying the traced process. |
| Does state survive restart? | Compare snapshots across owner-initiated normal boots and ordinary existing settings changes, without inducing registry writes from an experiment. Read-only probes cannot establish all write atomicity/flush semantics. |

**MEASURED-LOCAL validation:** both C files compiled with Clang for
`x86_64-unknown-freebsd`, C11, freestanding/PIC/hidden visibility, no builtins, stack protector,
or unwind tables, with `-Wall -Wextra -Werror`. Each linked with the existing `ps4abi` runtime
and `payload.ld` using LLD. `llvm-readelf -r` reported no relocations in either final ELF;
both have a zero-byte `.data` section. Build products are outside the repository under
`/private/tmp/op-regmgr-probes/`. This checks payload construction, not retail syscall behavior.
This worker made no console connection or VM/full-kernel-gate run. The supervisor subsequently
supplied the owner's completed console runs, whose retained evidence is integrated above.

## Kernel step 1 (read-only policy table)

**IMPLEMENTED, op-mol.26 step 1 (2026-10-23):** syscall 532 reads an immutable,
typed table compiled from the owner's reviewed `runtime/policies/regmgr.toml`.
That file is the sole value source. Its admission by the owner supersedes the earlier
proposal to keep every seed outside source; the privacy and evidence limits above remain.
No private console log or retail kernel was read for this implementation. Sony userspace
was consulted only for the packet ABI, never for table values.

`tools/contracts/regmgr.py`, invoked by `contracts.py gen/check`, strictly validates
IDs, duplicate IDs, type/size, u32 hex, printable ASCII strings with room for NUL,
even-length binary hex, source labels and marker encodings. Binary suffix zeros are
implied up to the declared size. Generated byte arrays are deduplicated; the lookup
table is sorted by unsigned ID. `check` refuses stale or missing generated output.
The build previously had an implicit PS4 11.00 target, but no machine-readable firmware
selection shared with a policy compiler. The single explicit setting is now
`contracts/orbis/firmware.toml`, `firmware = "ps4-11.00"`. A mismatching policy fails
generation/check. `tools/build/build.sh` also checks this policy/header before any build
or source preparation; changing just the TOML cannot silently select another firmware.

The initial and fresh-boot current columns implement the policy header literally:
value keys use the initial for current; marker keys use zero/empty current unless an
explicit `current` overrides it. Int/binary initial marker is little-endian `0x01100001`
(binary padded with zeros); string marker is byte 1 followed by zeros. Markers are
reproduced as initial-getter output, never treated as defaults. The three explicit
assumed currents are `0x01010000`, `0x01020000` (both `0x01100001`) and `0x02860200`
(zero). The synthetic nickname and excluded secret use the owner's policy substitutions;
they are not claimed as measured factory data.

| Operation/input | Implemented answer | Evidence and limit |
|---|---|---|
| `2/4/6`, known numeric ID and matching int/str/bin type | Fresh-boot current bytes; syscall success, result word 0 | MEASURED-CONSOLE getters/channel; values and substitutions from reviewed policy. No claim of running-console current state. |
| `7/8/9`, known ID and matching type | Initial bytes including marker; syscall success, result 0 | MEASURED-CONSOLE Plan A and wide survey; marker interpretation remains INFERRED. |
| Op 2 integer length 0/3/8 | Exactly four bytes, retaining tail | MEASURED-CONSOLE for boot_disable; extended to other int reads and op 7 as ASSUMED. |
| NULL value on reads | `PARAM` in result; syscall success | MEASURED-CONSOLE for op 2; extension to other getters ASSUMED. |
| NP_env string capacity below 17 | `PRM_SIZE`, value unchanged | MEASURED-CONSOLE op 4 capacities 1/16. Same capacity rule for initial and other string/binary fields is ASSUMED; successful survey covers exact sizes. Oversized buffers retain bytes after declared size (ASSUMED). |
| Ops 2/7, ID `0xffffffff` | Zero current / integer marker initial, result 0 | MEASURED-CONSOLE special case only; not an unknown-ID rule. |
| Other unknown numeric IDs / type mismatch | Named `PRM_REGID` / `PRM_TYPE` result | ASSUMED; absent versus invalid versus inaccessible IDs remains OPEN. |
| Op `0x1b`, NP token, selector 0, numeric syscall ID 0 | Numeric `0x19800000` current string in inline payload; minimum capacity 17 | Original NonSys/numeric equality MEASURED-CONSOLE; shared-store alias INFERRED with high confidence. Bounded packet parsing is READ + MEASURED-VM as detailed below. |
| Op `0x19`, seven measured startup tokens with selector 0 / all-ones token | `PRM_REGID` / `PRM_HASH`, packet unchanged, syscall success | MEASURED-CONSOLE; no integer token aliases. Other tokens/selectors provisionally get `PRM_REGID` (ASSUMED). |
| Op `0x1b`, all-ones / other unmatched token or selector | `PRM_HASH` / `PRM_REGID`, unchanged output | ASSUMED extension of measured op `0x19` classes. No unknown token is aliased. |
| Value copyin/copyout fault | Named `COPYIN` / `COPYOUT` result | Names READ; fault mapping ASSUMED. Result pointer faults use native `EFAULT`. |
| Unsupported `0,1,5,0x0b,0x12,0x16,0x17,0x24` | Syscall `ENOENT`, result and value untouched | Retained compatibility failure, ASSUMED. These include r40 setters/reset/scalar queries plus libkernel GetVersion. No effect is simulated. |
| Every other operation, including `3`, `0x0e/0x0f`, control, events, init, backup and unrecognized numbers | Named `NOTSUPPORTED` (`0x800d0219`) result, syscall success | ASSUMED explicit refusal; name READ. No write/reset/control succeeds. |

All unsupported library op numbers, including gaps, log once per module lifetime using
atomic bits. Out-of-range integers share one diagnostic bucket to keep memory bounded.
The unimplemented NonSys integer path logs once too. No user-controlled allocation,
unbounded scan, file I/O or daemon exists. Lookups use binary search, output copies use
the trusted policy size, and packet sizes are bounded to `24+0x800` before subtraction.
The result slot is checked for readability before output; final status-copy failure can
still leave a successfully copied value, and a value copyout fault can partially copy
before returning `COPYOUT` (ordinary FreeBSD copyout semantics, not transactional output).
**There is no per-jail state yet:** every jail reads the same immutable kernel data.
Writable per-jail state, permissions, serialization and persistence are later work.

### NonSys request derivation and remaining packet question

The r40 VM's own `klog.txt:273` reports op `0x1b`, ID 0, length 41 and token
`0x6b976df7f847ea43`. `trace.txt:8230` records the packet address `0x880002820`;
`:14314`, `:14555` and `:14716` show further requests from ShellCore. These logs
do **not** dump the packet body. They establish the envelope's external arguments,
not new byte-offset measurements. Re-reading only the original userspace wrapper at
`read:libSceRegMgr.sprx@11.00#0x16a7..0x16c8` confirms token +0, selector +8,
uninitialized padding +12, u64 capacity +16, and inline bytes +24; the wrapper copies
that inline payload to its caller at `#0x16e3..0x16f1`. This agrees with the earlier
READ layout and r40 length 41. No retail-kernel inspection is involved.

The handler accepts this envelope, ignores padding, snapshots the header once, requires
`capacity == length - 24`, and writes only the trusted key's 17-byte payload. It checks
address addition for wraparound. Malformed envelope/length uses provisional `PRM_SIZE`;
unreadable header uses `COPYIN`. The earlier raw 41-byte console packet's `COPYIN` is
**not reproduced for an otherwise valid envelope**: why it differed from the successful
original wrapper remains OPEN (allocation, environment or an unobserved detail). This
step implements the successful original-library path; it does not claim to resolve that
black-box discrepancy. A later VM capture can record bounded header fields if needed.

### Validation and supervisor acceptance

`tools/contracts/test_regmgr.py` covers valid policy/marker/value encoding, sorting,
current overrides, rejected encodings/types/sizes, firmware mismatch and CLI drift.
`tests/orbis/test_sce_regmgr.py` executes the production C with copyin/copyout doubles:
all 1,352 policy reads, guards, special ID, measured integer/NULL/capacity cases,
NonSys alias and malformed packets, missing IDs/types, faults, explicit failures and
atomic log suppression. It also compiles the actual source against pinned FreeBSD headers.

Guest group `regmgr` runs `tests/orbis/images/regmgr.c` inside the Sony jail, checking
all policy bytes and status/guard/size cases. The `title` group also runs
`regmgr_library`: six **original libSceRegMgr** getters over every policy entry,
original NonSys-to-numeric equality, short-string/NULL failures, refused original
setters and unchanged value. Its VM-only source is outside console-probe discovery;
the experiment title includes it with `-DREGMGR_POLICY_GUEST=ON` (the gate's title
builder sets this). It logs only counts and failure IDs/status, no values. Its oracle
requires `completed 1352 edges 7 failures 0 ok 1` for the current 676-key policy;
the oracle derives the expected count from the policy so stale prebuilt titles fail.
No fabricated console `.expected` is used. A prebuilt `OP_TITLE_APP` must include
this fixture and the current generated policy.

**MEASURED-LOCAL:** generator tests (4), authinfo regression tests (25), contract tests
(83), production registry handler tests including pinned-header compilation (10), start
handler tests (7), title harness tests (16), selection tests (9), experiment-host tests
(41) and S22 host tests (10) passed. `contracts.py check`, standalone policy/header check
and `git diff --check` passed. The complete Orbis host suite also completed: **496 tests,
4 skips, no failures**. The complete `orbis.ko` module cross-built from this worktree
under `/private/tmp/op-regmgr-module`, using the existing OPENPROSPERO option headers
read-only. `tests/orbis/build.py` built the raw fixtures; CMake built the current experiment
title with `REGMGR_POLICY_GUEST=ON`, `PS4_BUILD_PKG=OFF`. A full base kernel/world was not
rebuilt; shared source/object directories are outside this worker's writable roots.

**MEASURED-VM:** an isolated copy of the existing staged base image, with the freshly built
module and fixtures, passed `--only regmgr --only start_stubs --only title`: **19/19**
checks, exit **5** as expected for a partial run. Both raw and original-library getter
passes cover all **1,256** current/initial reads. The original library additionally
reports **7** successful alias/size/NULL/refused-write checks, zero failures. Existing
`hello601`, `t1_sonylib` and `t1_mxcsr` title checks also pass. The final-module rerun
includes the bounded logger change; results are in
`/private/tmp/op-regmgr-vm/run-final.log` and
`/private/tmp/op-regmgr-guest-build/{checks.txt,results.log,runs/title-regmgr_library/}`.
The image, staging copy and build outputs stayed under `/private/tmp`; the shared
FreeBSD source, object tree and base image were read only. This is a focused test,
**not** the full pinned gate or S24 service boot.

Supervisor: run the full pinned `tools/check.sh all` gate with title inputs required before merge.
Use `OP_PS4_FW` for the local decrypted 11.00 userspace root and `ORBIS_KIT_DIR` to
build the current title (or a rebuilt `OP_TITLE_APP`). No console is contacted.

**S24 re-run (r41, 2026-10-23).** Run `r41-regmgr`, image from `tmp/integ8` 3ba8102:
main 52903d6 plus this branch, `t2/evf-named` and `t2/mbus`, `--pre /SceSysAvControl.elf:3`,
wait 60. Full analysis: [t2-diag-r41.md](t2-diag-r41.md).

- **MEASURED + READ, high confidence:** ShellCore's real NP environment read now succeeds;
  `sceNpWebApi2ServiceInit` and the global Push2 setup are reached and pass. The r40
  `np_webapi2.cpp:118` assertion does not occur.
- **MEASURED:** ShellCore's start is much faster (ShellCoreMain 57 ms instead of 4026 ms,
  UserService 168 ms instead of 2761 ms).
- **Next failure (MEASURED):** 3.4 s after exec, ShellCore aborts on
  `ASSERT(s_serviceClient)` in `np_service_client.cpp`. NpIdMapper's synchronous IPMI request
  `0x320` to ShellCore's own `SceNpService` server hits our unimplemented simple synchronous
  mode and gets ENOSYS (`0x8002004e`). This is IPMI work (op-gf6.16), not a registry fault.
- Registry operations still refused in this run: SetInt/SetStr/SetBin, ResetVal and the
  region/machine-type service reads (ops 0x1, 0x3, 0x5, 0xb, 0x12, 0x16, 0x17, 0x24); their
  callers and handling are inventoried in t2-diag-r41.md.

### Proposed architecture amendment (supervisor review; architecture files unchanged)

Chapter **08 — Services and IPC** owns the service/profile policy description; chapter
**03 — Personality ABI** describes syscall adapters and start stubs. Proposed chapter 08 text:

> RegMgr syscall 532 reads a firmware-pinned immutable policy compiled by the contract
> generator from `runtime/policies/regmgr.toml`. Initial getter output includes measured
> markers; fresh-boot current output follows the reviewed policy rather than treating
> markers as defaults. Numeric typed reads and the measured NP environment token alias
> use the registry result-word channel. Unsupported mutation/lifecycle operations fail
> explicitly. This first stage shares immutable data across jails and has no daemon or
> file I/O; writable per-jail state and persistent storage remain future work. The build
> firmware is selected once in `contracts/orbis/firmware.toml`. Evidence and provisional
> statuses are documented in `docs/research/t2-regmgr.md`; no retail kernel is inspected
> (ADR-000, 2026-10-23 amendment).

Proposed chapter 03 correction: replace the earlier universal-ENOENT description of
532 with a link to the above typed read-only stage, retaining the documented unsupported
boot-operation failures. Changed answers: reads `2/4/6/7/8/9`, token reads `0x19/0x1b`,
and every unsupported op outside the retained set in the table (now `NOTSUPPORTED`).
The retained set still fails `ENOENT`; 605 and 612 are unchanged.

For clarity, among the library-number range `0x00..0x3a` the changed operations are
`0x02..0x04`, `0x06..0x0a`, `0x0c..0x11`, `0x13..0x15`, `0x18..0x23`, and
`0x25..0x3a` (including unused wrapper gaps). Unrecognized numbers outside this range
also change from `ENOENT` to the explicit `NOTSUPPORTED` result. Bad result pointers
now return `EFAULT`; they are not a successful operation.

**OPEN:** retail missing-ID/type/access mappings outside the measured cases; the raw
NonSys `COPYIN` discrepancy; nonzero selectors and further token aliases; the three
fresh-boot current assumptions and identity/profile differences; writable state,
per-jail isolation, reset/events/control, file enumeration, persistence and flush rules.
Only a supervisor S24 rerun can establish the effect on original service boot.
