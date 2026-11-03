# T6 — VM trophy library: title contract and load/start requirements

Date: 2026-11-03. Task: op-q8o.16. Branch: `t6/trophy-lib`.
Decision: [ADR-017](../adr/ADR-017-vm-trophy-library.md), accepted.

## Evidence and scope

**READ** means a static reading of decrypted **userspace** ELF, its dynamic tables,
program headers, control flow, or managed metadata. **REPO** means a repository
contract or decision. **MEASURED** means an existing execution capture, explicitly
identified below; this task made no new execution measurements. **ASSUMED** marks
an inference or implementation choice that the reading does not establish.
Addresses are unrelocated image virtual addresses, written `T+0x...` for trophy.
They are not file offsets; the first trophy executable mapping has file offset
`0x4000` and image VA zero.

**READ:** findings below refer to these firmware userspace files beneath
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`:

| Prefix | Image | SHA-256 |
| --- | --- | --- |
| T | `libSceNpTrophy.sprx` | `adc2f8e2e844b481174a8455fd11909d0f452d4bfa150a1c103070879ea14413` |
| S | `libSceSysmodule.sprx` | `43c456e00b59b2bd1303023cbcb463f50c0647854b4837468f8fc6c290b55c23` |
| K | `libkernel.sprx` (title variant) | `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f` |
| Ks | `libkernel_sys.sprx` (system variant) | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| N | `Sce.Vsh.Np.Common.dll.sprx` | `9f716e30a013e056b8ff4957d31d28a2b26fd0b983d6f3a12d7932c9f04c2bc7` |

No retail Sony kernel was opened or analysed. No keys, title secrets, trophy
archives, or title bind files were extracted or used. No Sony bytes or
disassembly are included here. This note describes behaviour in our own words.
Static tools used: ELF64 program/dynamic/symbol table decoding with Python's
`struct`, LLVM objdump, and the existing ECMA-335 metadata reader
`tests/experiments/host/regmgr_keys.py` (Field/Constant/Blob join, as in
[Celeste Blocker 2](t6-celeste-boot.md#blocker-2-trophy-install)).

**REPO:** Sony ABI names/NIDs are references to orbdata, not a second ABI database.
For the export inventory below the authority is
`orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f:external/ps4libdoc/system/common/lib/libSceNpTrophy.sprx.json`,
export library/module `libSceNpTrophy`, `symbols` selected by name. That commit is
already pinned by `contracts/orbdata.lock`; the file also exists in the local
`../../orbdata` checkout. Its advertised firmware range is **1.05–9.00**:
the NIDs/addresses were independently joined to T's actual 11.00 dynamic exports
for this note. This is READ confirmation of these 16 exports on 11.00, not a
claim that ps4libdoc itself advertises 11.00 coverage. No unrelated exports are
reproduced.

## Export/contract inventory

**REPO + READ:** all function records below have implementation status **missing**
in this task: ADR-017 specifies a future replacement, and no runtime code is
added here. Each row identifies exactly one candidate function contract; its
ordered checks, outputs and evidence are in the corresponding subsection.
The common prefix of every function name is `sceNpTrophy`.

| Function suffix | NID (orbdata reference above) | 11.00 entry |
| --- | --- | --- |
| CreateContext | `XbkjbobZlCY` | T+0x12a0 |
| DestroyContext | `E1Wrwd07Lr8` | T+0x13c0 |
| CreateHandle | `q7U6tEAQf7c` | T+0x1590 |
| DestroyHandle | `GNcF4oidY0Y` | T+0x15b0 |
| AbortHandle | `aTnHs7W-9Uk` | T+0x15d0 |
| GetGameIcon | `HLwz1fRIycA` | T+0x15f0 |
| GetGroupIcon | `w4uMPmErD4I` | T+0x1870 |
| GetTrophyIcon | `eBL+l6HG9xk` | T+0x1b20 |
| GetGameInfo | `YYP3f2W09og` | T+0x1dc0 |
| GetGroupInfo | `wTUwGfspKic` | T+0x2160 |
| GetTrophyInfo | `qqUVGDgQBm0` | T+0x2530 |
| RegisterContext | `TJCAxto9SEU` | T+0x28f0 |
| CaptureScreenshot | `cqGkYAN-gRw` | T+0x3050 |
| ShowTrophyList | `d9jpdPz5f-8` | T+0x3570 |
| UnlockTrophy | `28xmRUFao68` | T+0x36b0 |
| GetTrophyUnlockState | `LHuSmO3SLd8` | T+0x3880 |

## Error names, values and origin

**READ:** error names below expand to Sony's exact
`SCE_NP_TROPHY_ERROR_<suffix>` names. The values are unsigned representations of
negative 32-bit results. They were read by joining N's Field names to Constant
rows and their Blob values, not inferred from emulator headers. Only constants
needed to describe this module are listed. The last column identifies the
constant's image VA in N, independently reproducing the Blocker 2 method.

| Suffix | Value | N constant VA |
| --- | --- | --- |
| UNKNOWN | `0x80551600` | N+0x5de65 |
| NOT_INITIALIZED | `0x80551601` | N+0x5de6a |
| OUT_OF_MEMORY | `0x80551603` | N+0x5de74 |
| INVALID_ARGUMENT | `0x80551604` | N+0x5de79 |
| INSUFFICIENT_BUFFER | `0x80551605` | N+0x5de7e |
| EXCEEDS_MAX | `0x80551606` | N+0x5de83 |
| ABORT | `0x80551607` | N+0x5de88 |
| INVALID_HANDLE | `0x80551608` | N+0x5de8d |
| INVALID_CONTEXT | `0x80551609` | N+0x5de92 |
| INVALID_TROPHY_ID | `0x8055160a` | N+0x5de97 |
| INVALID_GROUP_ID | `0x8055160b` | N+0x5de9c |
| TROPHY_ALREADY_UNLOCKED | `0x8055160c` | N+0x5dea1 |
| PLATINUM_CANNOT_UNLOCK | `0x8055160d` | N+0x5dea6 |
| NOT_REGISTERED | `0x8055160f` | N+0x5deb0 |
| ALREADY_REGISTERED | `0x80551610` | N+0x5deb5 |
| CONTEXT_ALREADY_EXISTS | `0x80551613` | N+0x5dec4 |
| ICON_FILE_NOT_FOUND | `0x80551614` | N+0x5dec9 |
| CONTEXT_USER_LOGOUT | `0x8055161e` | N+0x5def1 |
| INVALID_NP_TITLE_ID | `0x80551620` | N+0x5defb |
| INVALID_NP_SERVICE_LABEL | `0x80551621` | N+0x5df00 |
| CONTEXT_EXCEEDS_MAX | `0x80551623` | N+0x5df0a |
| HANDLE_EXCEEDS_MAX | `0x80551624` | N+0x5df0f |
| INVALID_USER_ID | `0x80551625` | N+0x5df14 |
| TITLE_CONF_NOT_INSTALLED | `0x80551626` | N+0x5df19 |
| CANCELED_BY_CLIENT_SUSPEND | `0x8055169b` | N+0x628d7 |
| CANCELED_BY_LOGOUT | `0x805516d1` | N+0x629e0 |
| NPCOMMSIGN_NOT_FOUND | `0x805516f9` | N+0x62aa8 |

**READ — origin convention:** **client** means T synthesizes the error while
checking arguments, local object tables, or returned data. **server** means T
passes back the service result, separately from an IPC transport failure. Both
origins can produce the same value. A failed imported IPC/helper call can also
propagate its own negative value; that is not proof of a server-side rejection.
The 16 wrappers do not translate every failure into a trophy-domain error.

**READ:** `NOT_REGISTERED`, `ALREADY_REGISTERED`, `ICON_FILE_NOT_FOUND`,
`TROPHY_ALREADY_UNLOCKED`, `PLATINUM_CANNOT_UNLOCK`, `TITLE_CONF_NOT_INSTALLED`
and `NPCOMMSIGN_NOT_FOUND` have no local rejection branch in these title-facing
paths: for these paths they are **server results**, not argument checks. In
particular, a positive context is not locally checked for a registered bit.
The RPC glue distinguishes transport status from returned service status, e.g.
T+0x8f37–0x8f3e (CreateContext), T+0xaac5–0xaacc (game-info result), and
T+0xafb5–0xafbc (unlock result). This classifies origin, not every condition in
the service or every error it can return.

**REPO:** ADR-017 deliberately implements some of those server semantics locally
(`NOT_REGISTERED`, `ALREADY_REGISTERED`, icon failure), and deliberately omits
others. That policy is separate from the READ retail client checks below.

## Shared ordered client checks

**READ — initialization (I):** every one of the 16 calls first reaches
T+0xc990. A zero initialization-state word at T+0x2c1d8 returns
`NOT_INITIALIZED`; any nonzero word passes. This happens before pointer and ID
checks, and before any caller-output write. Handle exports reach it through
T+0xbe40, T+0xbf30 and T+0xc080 respectively.

**READ — handle/context lookup (HC):** where specified below, after the public
argument checks the client locks its table, looks up the **handle first**
(T+0x7a70 → T+0x89e0), then the **context** (T+0x7ad0 → T+0x84b0).
A missing/dead handle gives `INVALID_HANDLE`; a missing/dead context gives
`INVALID_CONTEXT`. These search exact 32-bit IDs among live entries
(T+0x8a67–0x8a71 and T+0x8537–0x8541). The public sentinel checks reject exactly
`-1`, not all nonpositive or all negative values. Values such as 0 or -2 reach
the lookup and normally fail there.

With the context helper's check-logout argument true, it next checks a
title-type context's logout byte: T+0x7aed–0x7b0f returns
`CONTEXT_USER_LOGOUT` when the byte at context+0x78 is set. DestroyContext uses
false and therefore skips that check. Some icon/info wrappers then explicitly
require a title-type handle and title-type context (their +0x30 type words must
be zero, helpers T+0x8760 and T+0x7e90), in that order, with errors
`INVALID_HANDLE` and `INVALID_CONTEXT` respectively. Those extra type checks
are called out below; HC alone does not imply them.

**READ — retries and cancellation:** T+0x138f0 recognizes precisely
`CANCELED_BY_CLIENT_SUSPEND` and `CANCELED_BY_LOGOUT`. The icon/info/register/
unlock/unlock-state paths release temporary resources and retry on those
statuses. T+0xd170 acquires a server storage/operation token and handles busy
responses; a pending local handle error (including `ABORT`, set by AbortHandle)
can stop its busy retry at T+0xd1bd–0xd1c2. These are post-validation execution
conditions, not additional numeric argument bounds. The replacement has no IPC
or suspend retry loop (REPO, ADR-017).

## Per-function contract records

The argument lists below describe the registers/widths used by the client;
they are not newly published C headers. IDs/counts are 32-bit; pointers and
`size_t`/options are 64-bit. A non-null but inaccessible pointer is not
validated by these checks: the userspace access may fault. Unless explicitly
listed, caller memory is not written before the first server/IPC operation.
All checks below are **READ**, ordered with the first failure taking precedence.

### CreateContext — T+0x12a0

Arguments: `(ctxOut, userId, serviceLabel, options)`.

1. I.
2. `ctxOut == NULL` → client `INVALID_ARGUMENT` (T+0x12df).
3. `options != 0` → client `INVALID_ARGUMENT` (T+0x12ed).
4. `userId == -1` → client `INVALID_USER_ID` (T+0x12f6, return T+0x1377).
5. Unsigned `serviceLabel > 99` → client `INVALID_NP_SERVICE_LABEL`
   (T+0x12fc–0x1305); negative labels therefore also fail.
6. **Pre-write:** `*ctxOut = -1`, four bytes, T+0x1307.
7. Call T+0x8ed0 at T+0x1324 (server method `0x90000`). Only after server success
   and successful local context insertion does T+0x136d write the returned ID
   to `*ctxOut` and return 0.

Post-server **client** failures from local insertion (T+0x7a90 → T+0x7f70),
in order: eight existing title contexts → `CONTEXT_EXCEEDS_MAX`
(T+0x7f9c); allocation failure → `OUT_OF_MEMORY` (T+0x7fbb/0x80bc);
an equivalent live context → `CONTEXT_ALREADY_EXISTS` (T+0x8035–0x807e;
comparator T+0x7e10 matches a title context with the same userId and
serviceLabel, or falls back to object-ID equality);
user-event callback registration can propagate an imported error
(T+0x808a → T+0x7b20); no free backing-table slot → `EXCEEDS_MAX`
(T+0x80a0–0x80b4). These are not earlier public argument checks. On local
insertion failure, the client destroys the newly created server context at
T+0x139d–0x13b3 and leaves the caller's output -1. Server failures are forwarded
and also leave it -1.

### DestroyContext — T+0x13c0

Arguments: `(context)`.

1. I (T+0x13e3).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x13f0/0x14b5).
3. Context lookup with check-logout **false** (T+0x1427) → client
   `INVALID_CONTEXT` for absent/dead entry.
4. Non-title context type → client `INVALID_CONTEXT`
   (T+0x1444–0x144b, return T+0x14bd).
5. Server destruction via T+0x8ff0 at T+0x145e (method `0x90002`).

No caller outputs. It clears the local live bit only after server success
(T+0x147d); references may defer object destruction. Server errors propagate;
there is no local NOT_REGISTERED requirement.

### CreateHandle — T+0x1590

Arguments: `(handleOut)`; the wrapper calls the shared helper with type zero.

1. I at T+0xbe66.
2. `handleOut == NULL` → client `INVALID_ARGUMENT`
   (T+0xbe6f/0xbeef).
3. **Pre-write:** `*handleOut = -1`, four bytes, T+0xbe81.
4. Imported IPC CreateRequestForAsync through T+0xcd10 at T+0xbe8c.
5. On success, insert the type-zero local handle at T+0xbeca. Local checks:
   four existing title handles → client `HANDLE_EXCEEDS_MAX`
   (T+0x87e2–0x87f2), allocation failure → `OUT_OF_MEMORY`
   (T+0x8830/0x88ac), no free backing-table slot → `EXCEEDS_MAX`
   (T+0x888f–0x88a4).

Only after insertion does T+0xbee6 write the ID. An insertion failure deletes
the IPC request (T+0xbef6–0xbf05) and preserves -1. Imported failures propagate;
CreateRequestForAsync itself is an imported IPC operation, not a trophy server
method decoded in this task.

### DestroyHandle — T+0x15b0

Arguments: `(handle)`; shared helper T+0xbf30, expected type zero.

1. I at T+0xbf56.
2. `handle == -1` → client `INVALID_HANDLE` (T+0xbf63/0xc020).
3. Handle lookup → client `INVALID_HANDLE` (T+0xbf95).
4. Handle type != 0 → client `INVALID_HANDLE` (T+0xbfaa–0xbfb2).
5. Imported DeleteRequestForAsync at T+0xbfb7 via T+0xcd30.

No caller outputs. At T+0xbfbf–0xbfd4 the imported status `0x80559d0a` is
translated to trophy `INVALID_HANDLE`; other negative imported statuses
propagate. Nonnegative success clears the local live bit at T+0xbfe9.
The raw imported status is not given an invented trophy error name.

### AbortHandle — T+0x15d0

Arguments: `(handle)`; shared helper T+0xc080, expected type zero.

1. I at T+0xc0a6.
2. `handle == -1` → client `INVALID_HANDLE` (T+0xc0b3/0xc147).
3. Handle lookup → client `INVALID_HANDLE` (T+0xc0e5).
4. Handle type != 0 → client `INVALID_HANDLE` (T+0xc0f2–0xc0fb).
5. Set the local handle's pending error to `ABORT` at T+0xc100, **before**
   calling imported AbortRequestForAsync at T+0xc113 via T+0xcd40.

There is no caller-output pointer. The pending error is local state, not a
return of `ABORT` from this successful call. T+0xc11b–0xc12d maps imported
`0x80559d0a` to `INVALID_HANDLE`; other negative statuses propagate and
nonnegative status becomes 0.

### GetGameIcon — T+0x15f0

Arguments: `(context, handle, buffer, sizeInOut)`.

1. I (T+0x162a).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x1637).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x163d).
4. `sizeInOut == NULL` → client `INVALID_ARGUMENT` (T+0x1649).
5. If `buffer != NULL`, `*sizeInOut == 0` → client `INVALID_ARGUMENT`
   (T+0x164e–0x165f). If buffer is NULL, the old size is not checked.
6. HC, including logout, then title-handle/type and title-context/type checks
   (T+0x16d5, T+0x16f1, T+0x170e–0x1737).
7. Acquire token via T+0xd170 at T+0x1759, then icon-open/query helper
   T+0xc270 at T+0x1781.

**Pre-writes: none.** On successful null-buffer query, the size returned by the
server is stored at T+0x185e. For a buffer, the stream reader T+0xd380 writes
image data after server calls; only successful completion writes actual bytes
read to `*sizeInOut` at T+0x17cc. Too-small capacity can give **client**
`INSUFFICIENT_BUFFER`: T+0xd446–0xd473 probes one byte past the filled capacity
and synthesizes that result if more data exists. The buffer may already hold
partial data, while `*sizeInOut` remains unchanged. `ICON_FILE_NOT_FOUND` is a
server result, not a precheck.

### GetGroupIcon — T+0x1870

Arguments: `(context, handle, groupId, buffer, sizeInOut)`.

1. I (T+0x18af).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x18b8).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x18be).
4. `groupId` outside **{-1, 0, ..., 31}** → client `INVALID_GROUP_ID`
   (T+0x18c4–0x18d4). The 32-bit unsigned range test accepts -1.
5. `sizeInOut == NULL` → client `INVALID_ARGUMENT` (T+0x18d6).
6. If buffer != NULL, size zero → client `INVALID_ARGUMENT`
   (T+0x18e3–0x18f4); a NULL buffer permits a size query.
7. HC including logout, then title-handle/type and title-context/type checks
   (T+0x196a, T+0x1986, T+0x19a3–0x19cd).
8. Token acquisition at T+0x19ef and group icon helper T+0xc390 at T+0x1a20.

**Pre-writes: none.** Same stream/INSUFFICIENT_BUFFER rule as GetGameIcon.
Successful buffered size write: T+0x1a6c; successful query size write:
T+0x1b04. `ICON_FILE_NOT_FOUND` comes from the server.

### GetTrophyIcon — T+0x1b20

Arguments: `(context, handle, trophyId, buffer, sizeInOut)`.

1. I (T+0x1b5e).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x1b67).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x1b6d).
4. Unsigned `trophyId > 127` → client `INVALID_TROPHY_ID`
   (T+0x1b73–0x1b7d); all negative trophy IDs fail.
5. `sizeInOut == NULL` → client `INVALID_ARGUMENT` (T+0x1b7f).
6. If buffer != NULL, size zero → client `INVALID_ARGUMENT`
   (T+0x1b8c–0x1b9d); NULL buffer permits a size query.
7. HC including logout, then title-handle/type and title-context/type checks
   (T+0x1c13, T+0x1c2f, T+0x1c4c–0x1c76).
8. Token acquisition at T+0x1c98 and trophy icon helper T+0xc4b0 at T+0x1cc9.

**Pre-writes: none.** Same stream/INSUFFICIENT_BUFFER rule as GetGameIcon.
Successful buffered size write: T+0x1d15; successful query size write:
T+0x1dad. `ICON_FILE_NOT_FOUND` comes from the server.

### GetGameInfo — T+0x1dc0

Arguments: `(context, handle, detailsOut, dataOut)`.

1. I (T+0x1dfc).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x1e0c).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x1e12).
4. Both output pointers NULL → client `INVALID_ARGUMENT`
   (T+0x1e1f–0x1e2d).
5. If detailsOut != NULL, its 64-bit size field must equal **0x4a0**;
   otherwise client `INVALID_ARGUMENT` (T+0x1e2f–0x1e3b).
6. If dataOut != NULL, its 64-bit size field must equal **0x20**;
   otherwise client `INVALID_ARGUMENT` (T+0x1e3d–0x1e4d).
7. HC including logout, then title-handle/type and title-context/type checks
   (T+0x1ec5, T+0x1ee4, T+0x1f04–0x1f30).
8. Token acquisition at T+0x1f5b, then async operation T+0xa9f0 at T+0x1fe0;
   result retrieval T+0xaa70 at T+0x2029.

**Pre-writes: none**, including the size fields. Only after all operation/wait/
completion steps succeed does T+0x20f7–0x2137 copy each requested record's bytes
**after its first eight bytes**. The caller's size field is preserved.
`NOT_REGISTERED` is server-sourced, not a local registration-bit check.

### GetGroupInfo — T+0x2160

Arguments: `(context, handle, groupId, detailsOut, dataOut)`.

1. I (T+0x21a7).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x21b6).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x21bb).
4. groupId outside **{-1, 0, ..., 31}** → client `INVALID_GROUP_ID`
   (T+0x21c1–0x21d4).
5. Both outputs NULL → client `INVALID_ARGUMENT` (T+0x21ea–0x21f2).
6. Non-NULL detailsOut size != **0x4a0** → client `INVALID_ARGUMENT`
   (T+0x21f4–0x2200).
7. Non-NULL dataOut size != **0x28** → client `INVALID_ARGUMENT`
   (T+0x2202–0x2212).
8. HC including logout, then title-handle/type and title-context/type checks
   (T+0x228a, T+0x22ac, T+0x22cc–0x22f9).
9. Token acquisition T+0x2324, then async operation T+0xaaf0 at T+0x23a0;
   result retrieval T+0xab70 at T+0x23ed.

**Pre-writes: none.** Successful output copies at T+0x24bd–0x24fe preserve the
first eight bytes exactly as GetGameInfo does. `NOT_REGISTERED` is a server
result. A syntactically allowed group ID can still be rejected by the server
for the installed configuration.

### GetTrophyInfo — T+0x2530

Arguments: `(context, handle, trophyId, detailsOut, dataOut)`.

1. I (T+0x2577).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x2586).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x258b).
4. Unsigned trophyId > 127 → client `INVALID_TROPHY_ID`
   (T+0x2591–0x259e).
5. Both outputs NULL → client `INVALID_ARGUMENT` (T+0x25b4–0x25bc).
6. Non-NULL detailsOut size != **0x498** → client `INVALID_ARGUMENT`
   (T+0x25be–0x25ca).
7. Non-NULL dataOut size != **0x18** → client `INVALID_ARGUMENT`
   (T+0x25cc–0x25dc).
8. HC including logout, then title-handle/type and title-context/type checks
   (T+0x2654, T+0x2676, T+0x2696–0x26c3).
9. Token acquisition T+0x26ee, then async operation T+0xabf0 at T+0x276a;
   result retrieval T+0xac70 at T+0x27b7.

**Pre-writes: none.** Successful copies at T+0x2887–0x28c8 preserve the initial
64-bit size. `NOT_REGISTERED` is server-sourced; the server can also reject an
in-range ID that is absent from the actual trophy configuration.

### RegisterContext — T+0x28f0

Arguments: `(context, handle, options)`; the third argument is not a callback.

1. I (T+0x292b).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x2946).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x294c).
4. `options != 0` → client `INVALID_ARGUMENT` (T+0x2952–0x295b).
5. HC including logout (T+0x29c4, T+0x29e1). There are no additional explicit
   title-type checks in this wrapper.
6. Retrieve process NP title ID/secret through imported `sceNpIntGetNpTitleIdSecret`
   at T+0x2a19. A negative imported result propagates. A zero 16-byte title-ID
   object or an all-zero 0x80-byte secret gives **client** `INVALID_NP_TITLE_ID`
   (T+0x2a26–0x2a90). Only these comparisons were read; no secret was extracted.
7. Async setup starts through T+0xa0c0 at T+0x2af3 (method `0x90027`), then
   wait/result retrieval through T+0xa150. Later token acquisition at T+0x2c40
   and registration methods follow.

**Pre-writes: none to caller memory.** Stack-local IDs/statuses initialized to
-1 are not caller outputs. There is no local `ALREADY_REGISTERED` test.
Setup/service errors propagate; a later unknown registration-state value
outside 1..5 synthesizes client `UNKNOWN` at T+0x2d6c–0x2db3. Some failures are
also reported back to the server through T+0x9510 (T+0x2ba8–0x2bd3).

**MEASURED (existing, not rerun):**
[Celeste Blocker 7](t6-celeste-boot.md), the setup result for method `0x90027`
was `NPCOMMSIGN_NOT_FOUND`, `0x805516f9`. This is a returned server result and
is later than the client checks above. The client can independently return
`INVALID_NP_TITLE_ID`; omitting the original service does not make those two
errors synonymous.

### CaptureScreenshot — T+0x3050

Arguments: `(handle, targets, numTargets)`; targets is an array of 8-byte
`(context, trophyId)` pairs, with no size member.

1. I (T+0x3093).
2. `handle == -1` → client `INVALID_HANDLE` (T+0x30bf/0x3129).
3. Unsigned numTargets > 4 → client `INVALID_ARGUMENT`
   (T+0x30d1–0x30df). Negative counts also fail.
4. numTargets != 0 with targets == NULL → client `INVALID_ARGUMENT`
   (T+0x30d6–0x30e3). Zero targets permits either pointer value and does not
   dereference targets.
5. For each target in array order, first context == -1 → client
   `INVALID_CONTEXT` (T+0x3110); then unsigned trophyId >= 128 → client
   `INVALID_TROPHY_ID` (T+0x3116). Stride is eight bytes at T+0x311e.
   All syntactic target checks finish before table lookup starts.
6. Handle lookup at T+0x31b9 → client `INVALID_HANDLE`.
7. Context lookup including logout for each target, in order, at T+0x3250 →
   client `INVALID_CONTEXT` / `CONTEXT_USER_LOGOUT`. Token acquisition for a
   previously unseen storage follows at T+0x3310. A defensive fifth distinct
   storage would give client `EXCEEDS_MAX` (T+0x32e6–0x32f0); the public count
   bound already limits this to at most four in the ordinary path.
8. A second lookup pass constructs internal 12-byte targets, and the screenshot
   helper T+0xd0a0 is called at T+0x3504. It can propagate a server/IPC failure.

**Pre-writes: none to caller memory.** The input array is read, not modified.
The internal 12-byte representation adds a storage token; it is not the public
array layout. No local registered-bit or screenshot-enabled check is present.
This call has a handle, not a top-level context argument.

### ShowTrophyList — T+0x3570

Arguments: `(context, handle)`; no options argument is consumed.

1. I (T+0x3595).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x35a2).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x35ac).
4. HC including logout (T+0x35e8, T+0x3601), without additional explicit
   title-type checks.
5. Server/IPC helper T+0xba40 at T+0x362a; negative result propagates,
   nonnegative success becomes 0.

No output pointers, pre-writes, size checks, or local registration check.

### UnlockTrophy — T+0x36b0

Arguments: `(context, handle, trophyId, platinumIdOut)`.

1. I (T+0x36ea).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x36f3).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x36f9).
4. Unsigned trophyId > 127 → client `INVALID_TROPHY_ID`
   (T+0x36ff–0x3709).
5. platinumIdOut == NULL → client `INVALID_ARGUMENT` (T+0x370b–0x3712).
6. **Pre-write:** `*platinumIdOut = -1`, four bytes, T+0x3714. This precedes
   both local table lookups and the server call, so even a nonexistent positive
   handle/context can leave this write behind.
7. HC including logout (T+0x3786, T+0x379e), without additional explicit
   title-type checks; token acquisition at T+0x37cf, unlock helper T+0xd590 at
   T+0x37f4. The helper also passes the pre-written platinum value as input
   (T+0xd5e2–0xd608), and result retrieval writes through the supplied pointer
   (T+0xd62c–0xd639 → T+0xaf60).

`NOT_REGISTERED`, `TROPHY_ALREADY_UNLOCKED` and `PLATINUM_CANNOT_UNLOCK` are
server results, not client prechecks. The server/IPC result path can change the
output after the pre-write; the pre-write alone does not guarantee -1 on every
later failure. ADR-017 chooses successful unlock with -1 and no remembered
unlocks (REPO).

### GetTrophyUnlockState — T+0x3880

Arguments: `(context, handle, flagsOut, countOut)`.

1. I (T+0x38b3).
2. `context == -1` → client `INVALID_CONTEXT` (T+0x38c0).
3. `handle == -1` → client `INVALID_HANDLE` (T+0x38c6).
4. Both output pointers NULL → client `INVALID_ARGUMENT`
   (T+0x38cc–0x38dc). Either one alone is valid.
5. HC including logout (T+0x3945, T+0x3961), without additional explicit
   title-type checks; token acquisition T+0x3992; state helper T+0xd870 at
   T+0x39b4.

**Pre-writes: none.** On success, flagsOut, if present, receives **16 bytes**
(T+0x39cd–0x39d2), then countOut, if present, receives **four bytes**
(T+0x39dd–0x39e0). There is no size member or flags-buffer length argument.
A failed helper leaves both caller outputs untouched. `NOT_REGISTERED` is a
server result. ADR-017's zero flags/count response is REPO policy.

## Structure contract inventory and size rules

**READ:** each row below is a separate candidate structure contract, status
**missing**. Labels are descriptive identifiers in this note, not an invented
Sony typedef catalog. This is the layout information actually established by
the client: a checked record extent is stronger than an arbitrary largest
access, but it does not establish meanings of every payload field.

| Record | Extent | Input size rule / proven fields | Evidence |
| --- | --- | --- | --- |
| game-details | 0x4a0 (1184) | u64 at +0 must equal 0x4a0; preserve it | T+0x1e34, T+0x20fc–0x210e |
| game-data | 0x20 (32) | u64 at +0 must equal 0x20; preserve it | T+0x1e49, T+0x2125–0x2137 |
| group-details | 0x4a0 (1184) | u64 at +0 must equal 0x4a0; preserve it | T+0x21f9, T+0x24c2–0x24d4 |
| group-data | 0x28 (40) | u64 at +0 must equal 0x28; preserve it | T+0x220e, T+0x24ec–0x24fe |
| trophy-details | 0x498 (1176) | u64 at +0 must equal 0x498; preserve it | T+0x25c3, T+0x288c–0x289e |
| trophy-data | 0x18 (24) | u64 at +0 must equal 0x18; preserve it | T+0x25d8, T+0x28b6–0x28c8 |
| screenshot-target | 8 | i32 context +0, i32 trophyId +4; no size | T+0x3100–0x3125 |
| unlock-flags | 16 | complete 16-byte output; no size | T+0x39cd–0x39d2 |
| module-parameters | 0x20 (32) | fields described in the loader section | T+0x2c000; PT_SCE_MODULEPARAM |

**READ:** info sizes are exact equality checks, not minimum-size or
forward-compatible prefix checks. Smaller, larger and zero sizes all return
`INVALID_ARGUMENT` before HC or server work. Only the size of a non-NULL
record is read. Each pair may omit either record but not both. On retail
success the payload copy length is the caller size minus eight; no title
payload is pre-zeroed. All icon sizes are **u64 scalar in/out capacities**, not
records with size members. Context/handle/platinum outputs and unlock count
are four-byte scalars. These widths matter even on the 64-bit ABI.

**REPO:** ADR-017 wants zero-filled info records, preserving size and echoing a
requested ID, and zero unlock flags/count. **ASSUMED / not established by this
client reading:** payload field names, requested-ID offsets inside the six
info records, their full field layouts, and alignment requirements beyond
these accessed widths. The client copies opaque server-produced payloads and
does not establish those offsets. A future header/layout contract must obtain
that fact from orbdata/orbabi or a separately evidenced userspace producer;
it must not silently infer every first payload word at +8 to be an ID. The
extent/size rules above are complete for this client's checks; a guessed C
layout is deliberately not substituted for evidence.

## Loading entry 0xad through Sysmodule and libkernel

### Entry selection and the scope of Sysmodule's version check

**READ:** the Sysmodule table starts at S+0x107d0; the row whose public module ID
is `0xad` is at **S+0x12410** (row index `0x71`, not row index `0xad`). It names
`libSceNpTrophy` at S+0x78d7. The row has flags **1** at +0x0c; the development
`/app0` bit **4 is clear**. Row lookup compares public IDs
(S+0x1460–0x1480); the load routine then uses the resolved row index
(S+0x1530 onward).

S+0x161a–0x1620 branches to the `/app0/sce_module` route only for bit 4.
For trophy, S+0x1622 calls the path builder S+0x1e50. The normal bit-1 path
at S+0x21e2–0x2205 → S+0x2274 uses `/%s/common/lib/%s.sprx`; its prefix is
provided by the path-formatting helper (sandbox word or `system`). The load
at S+0x1697 calls `sceKernelLoadStartModuleForSysmodule`. There is no `/app0`
fallback for this row.

**READ:** Sysmodule initialization stores the process compiled SDK through
`sceKernelGetCompiledSdkVersion` at S+0xcb9–0xccc (cached at S+0x187f8,
returned by S+0xf40). It queries the disable-version-check setting at
S+0xea5–0xedc: the alternative key is `0x78020b00`; the normal token is
`0x2d946f62aef8f878`, identified as
`DEVENV_TOOL_disable_sce_module_ver_chk` in
[the existing RegMgr token evidence](t6-celeste-boot.md). The disable flag at
S+0x1885c is true **only if the query returns 0 and the value is exactly 1**.
S+0x1090 returns its inverse, i.e. check-enabled.

The version checks in the `/app0` route are conditional on the **title's
compiled SDK >= 0x10000000** and check-enabled. The preflight check additionally
requires the development-mode predicate S+0x1010 and row index 3 or 4
(S+0x1732–0x1768). The post-load check at S+0x179e–0x17bc uses S+0x1c40
for the loaded app0 candidate, and failure triggers StopUnloadModule/rollback
(S+0x17be–0x17cf).

**READ — exactly what is compared:** S+0x1c40 asks 649 for member **8**;
failure gives `0x80020003`, NULL parameters or a size below 0x18 gives
`0x80020008`. At S+0x1d2c it reads the module SDK as a u32 from parameter
**+0x10**; S+0x1d2f obtains the **title's** cached compiled SDK. At
S+0x1d37–0x1d41 it requires their XOR to be **less than 0x10000**. Thus the
upper 16 bits must match; the lower 16 may differ. A mismatch returns
`0x80020063`. This compares SDK versions, not the module's export-library
version, module identity version, fingerprint, or the +0x0c parameter version.
The common-library trophy row does not traverse either app0 version-check
site. No setting change is needed to load a replacement with retail trophy's
parameters on that route.

### Load/start, module parameters and 608

**READ:** title libkernel's export is K+0x2c370 (system variant
Ks+0x2cee0). It ORs load flags with **0x10000** and enters the common
load/start implementation K+0x2bb20 (Ks+0x2c690). A non-NULL fifth argument
(reserved option pointer) returns `0x80020016` before loading. Sysmodule calls
with args-size 0, args NULL, flags 0, option NULL and an init-result pointer
(S+0x168e–0x1697).

The ordinary path is:

1. Load the object through **594** (K+0x2bba6; Ks+0x2c716). A repeated load of
   an already tracked object increments its reference count and skips a new
   init (Ks+0x2c7c1–0x2c7d5).
2. Query **649(handle, 8, &moduleParam)** at K+0x2bd80–0x2bd8c
   (Ks+0x2c8f0–0x2c8fc). Member 8 is the PT_SCE_MODULEPARAM address, **not**
   DT_INIT. Query failure unloads and returns `0x80020003`. A NULL address
   falls through to module-info allocation; a non-NULL address is validated.
3. A non-NULL parameter block must have **u64 size >= 0x18**
   (K+0x2bf33–0x2bf37; Ks+0x2caa3–0x2caa7). Too short unloads and returns
   `0x80020008`. The SDK at +0x10 is masked with **0xffff0000** and compared
   unsigned against **0x11000001** (K+0x2c091–0x2c0a2;
   Ks+0x2cc01–0x2cc12). The masked value must be below that threshold:
   an SDK with upper 16 bits 0x1100 passes, 0x1101 fails. Failure unloads and
   returns `0x80020063`. This is a firmware ceiling, different from
   Sysmodule's title/module equality check. A development dipswitch path can
   bypass this validation (Ks+0x2c893–0x2c897); it is not a requirement for us.
4. Allocate libkernel's module-info record using **608(handle, 1, &info)**,
   with input `info.size = 0x1a8` at K+0x2b4fd–0x2b525
   (Ks+0x2c06d–0x2c095). The successful result is consumed by the info importer
   (Ks+0x2bd50–0x2be95). In particular **608's +0x128 supplies init and +0x130
   supplies fini**. A correct loader must report the replacement's mapped
   addresses here. T's DT_INIT value is zero, which is a **valid image-relative
   address** and must become the mapped base; it is not an absent tag.
5. If the info record advertises init/fini (`+0x1a0` copied to local +0x68,
   tested at Ks+0x2ca83), the loader uses the imported init at local +0x38.
   Otherwise it queries member **1** at K+0x2bfcf–0x2bfdb
   (Ks+0x2cb3f–0x2cb4b). Thus a trace can legitimately have 649 index 8 and
   608, with **no** 649 index 1 query.
6. For a first reference with a non-NULL init, lookup optional `module_start`
   by NID **`BaOKcng8g88`** through sceKernelDlsym at
   K+0x2c03b–0x2c04d (Ks+0x2cbab–0x2cbbd). A failed lookup sets the callback
   argument to NULL; it does **not** fail the load. Then call **DT_INIT** as
   `init(argsSize, args, optionalModuleStart)` at K+0x2c113–0x2c119
   (Ks+0x2cc83–0x2cc89). This is not a direct choice between calling the
   exported module_start or DT_INIT: DT_INIT is the wrapper, and the optional
   export is its third argument. T's own init calls constructors first, then
   invokes a non-NULL callback (T+0x0–0x82). A module with no module_start
   export works with a self-contained DT_INIT.

**READ — 608 fields consumed:** the existing ABI layout remains the authority
([`sce_module_info_ex`](../../kernel/sys/compat/sce/sce_dynlib.h),
[`contracts/orbis/types.toml`](../../contracts/orbis/types.toml),
[chapter 04](../architecture/04-loader-dynlib.md)). The userspace importer at
Ks+0x2bd50–0x2be95 consumes the name at +0x008, handle +0x108, low 16-bit TLS
index at +0x10c and flag bits 16/17 of that word, TLS pointer +0x110, its four
u32 fields +0x118..+0x124, init/fini +0x128/+0x130, the first two segment
records at +0x160/+0x170, segment count +0x1a0 and refcount +0x1a4. The count
and reference fields affect init selection and whether init runs. This is
userspace evidence for consuming those existing fields, not a new duplicate
608 layout or a retail-kernel reading.

### The init return value is significant

**READ:** K+0x2c11b–0x2c122 (Ks+0x2cc8b–0x2cc92) stores DT_INIT's signed
32-bit return in the caller's optional result pointer. Nonnegative returns
permit normal success; the load/start function returns the **module handle**,
not that init return. On a negative init return, when querying the title
compiled SDK succeeds and it is **>= 0x02000000**, libkernel runs failure
cleanup: obtain fini (from 608 or 649 member 2), call it if present, remove
local bookkeeping, and unload the module
(Ks+0x2ccaa–0x2ccc9, Ks+0x2cda2–0x2ced6). The ForSysmodule flag selects
load/start failure **0x80020064**, rather than the ordinary path's
0x80020016 (Ks+0x2cebf–0x2ced3). On the older-SDK/query-failure branch the
negative result remains in the result output but load success can still
continue. A replacement should simply **return 0** from DT_INIT, rather than
depending on that compatibility branch. DT_FINI must exist per ADR-017.

**MEASURED (existing):** [Celeste's CommonDialog load](t6-celeste-boot.md)
already showed 594, 649 index 8, 608 and a failed BaOKcng8g88 lookup, followed
by constructor effects proving that DT_INIT ran. That measures the general
load/start mechanism for another library, not the proposed trophy replacement.

### Retail trophy module parameter values to carry

**READ:** T's `PT_SCE_MODULEPARAM` is program-header type **0x61000002**, file
offset **0x30000**, image VA **T+0x2c000**, file and memory extent **0x20**,
alignment **8**, flags read-only (4). It is a view inside the writable
PT_LOAD mapping, not a separate executable segment. The values below are the
small set required for this replacement, described as fields rather than a
copy of Sony data.

| Offset | Width | Meaning / value |
| --- | --- | --- |
| +0x00 | u64 | Size: **0x20** |
| +0x08 | u32 | Magic: **0x3c13f4bf** |
| +0x0c | u32 | Parameter version: **2** |
| +0x10 | u32 | SDK version: **0x11008001** |
| +0x14 | u32 | Zero; semantic name not established by these readers |
| +0x18 | u64 | Zero; semantic name not established by these readers |

**READ:** the dynamic module-info tag declares `libSceNpTrophy` **v1.1**;
the export-library tag declares `libSceNpTrophy` **v1**. T has DT_INIT **0**
and DT_FINI **0x1bb40**. These are separate concepts from parameter version 2
and SDK version 0x11008001. The replacement needs its own init/fini addresses,
its own parameter block in mapped memory, the same identity/version values,
and the 16 NIDs above. It must not use the original T+ addresses as pointers.
The magic and parameter-version fields are present in T but neither of the
specific version-check readers above compares them; carrying them matches the
accepted ADR without inventing a requirement in those readers.

**REPO:** ADR-017 additionally requires no imports/DT_NEEDED, a zero fingerprint,
title-only substitution with the requested path preserved, original firmware
for system profiles, unload/reload safety and no IPC/storage. Those are design
requirements, not claims that this static reading measured a replacement.
No runtime/build/VM/console work was performed in this task.

## Chapter 11 / contracts handoff: an unsupported record category

**REPO:** [chapter 11](../architecture/11-contracts.md) gives a `[[syscall]]`
record, and `contracts/orbis/types.toml` gives `[[struct]]` records tied to
headers under `kernel/sys` or FreeBSD's sys headers. The checker
`tools/contracts/contracts.py` loads `syscalls.toml` and `types.toml` explicitly
(`Inputs.__init__`); its structure validator requires `header`, `size`, `fact`
and only personality/freebsd `defined_by` values. The other existing contract
files cover firmware and devices. There is **no checked form for a userspace
library function/replacement**, and no form for a runtime userspace header's
structure assertions. Adding an arbitrary TOML file would be ignored by the
checker and falsely imply coverage.

Accordingly **no contracts/ file, architecture chapter, generator, or lock was
changed**. The 16 function records and nine structure records are inventoried
above with status missing, evidence and behaviour, pending support for the
category. No machine-readable record is claimed to exist. The conditional
`python3 tools/contracts/contracts.py check` was not triggered because
contracts/ was not touched.

**Proposed smallest extension (REPO proposal, not an adopted schema):** retain
chapter 11's existing record model: identity, source fact, implementation status
and test reference. Permit a library-export identity selected by module/library
and name at the existing orbdata lock, instead of a syscall number; derive its
NID from orbdata rather than storing a second NID table. Permit the existing
structure records to name a userspace runtime header for assertion generation,
without requiring a kernel header. Attach each behavioural READ reference to
this note. Add validation/coverage for those records to the existing checker;
no separate generator, ABI database, new evidence claim, or speculative TOML
syntax is proposed here. Names and metadata-derived values not yet measured by
orbdata need the existing explicit READ evidence treatment, with console
confirmation still pending as chapter 11 requires. No READ fact here is promoted
to MEASURED to satisfy that policy.

Suggested chapter-11 amendment text for the supervisor to consider:

> Userspace library replacements also have contracts. An export contract selects
> its module, library and named symbol from orbdata at the contract lock; its NID
> remains derived from that source. It records implementation status, behaviour
> evidence and validation in the same model as other contracts. Structure
> assertions may target a userspace runtime header. Static userspace readings
> remain READ evidence and are not counted as console measurements.

**REPO / remaining evidence boundary:** ADR-017 is accepted and governs the
future implementation. This note establishes the complete ordered client
checks, output pre-writes, checked extents, NIDs and loader inputs. It does not
claim full layouts of opaque info payloads, exhaustive service error conditions,
or executed replacement behaviour. Those boundaries must remain explicit when
contract support and implementation follow.


## Implementation follow-up — op-q8o.17

**READ (additional permitted userspace producer evidence, 2026-11-03):** the
four requested-ID fields needed for ADR-017's answers are now established by
`system/vsh/SceShellCore.elf` (prefix C in this subsection), SHA-256
`5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`.
This is the decrypted userspace image under the same 11.00 store, not a kernel.
The earlier client-only reading's uncertainty about these four fields is
superseded by these producer writes:

| Record | Field | Producer evidence |
| --- | --- | --- |
| group-details | signed 32-bit groupId at +8 | C+0x8af9f0 saves the group argument, checks size 0x4a0, and writes it at C+0x8afa6c |
| group-data | signed 32-bit groupId at +8 | C+0x732210 saves the group argument and output pointer; C+0x732295 writes the argument at +8 after the info lookup |
| trophy-details | signed 32-bit trophyId at +8 | C+0x8afba0 saves the trophy argument and output pointer, checks size 0x498 and the ID, and writes it at C+0x8afc1d |
| trophy-data | signed 32-bit trophyId at +8 | C+0x732370 saves the trophy argument and data pointer; C+0x732404 writes the argument at +8 on successful lookup |

The trophy producer path is the job at C+0x741300, through C+0x80c240:
C+0x80c3a8 → C+0x72b670 → C+0x732370 produces data;
C+0x80c41d → C+0x72ba20 → C+0x72de80 → C+0x8afba0 produces details.
The corresponding group job at C+0x741230 calls C+0x80bfd0:
C+0x80c134 → C+0x72b5b0 → C+0x732210 produces data;
C+0x80c1a4 → C+0x72b920 → C+0x72dd20 → C+0x8af9f0 produces details.
Only these required fields are interpreted; other payload bytes remain opaque.
These facts are **READ**, not console measurements.

**REPO:** chapter 11's accepted amendment now authorizes checked export records
in `contracts/orbis/libraries.toml`, selected by module/library/name at the
orbdata lock, with no stored NIDs. `defined_by = "userspace"` allows the existing
structure/assertion mechanism to target a header beneath `runtime/`. The new
module and its contract status supersede the op-q8o.16 inventory's then-missing
implementation status. `contracts.py check --library-image <built.prx>` also
compares the built export set with the names resolved through pinned orbdata;
a normal check validates the source references without requiring a build.

**REPO:** the implementation uses eight context slots and four handle slots,
matching the retail client's local capacity checks. Allocation cannot fail:
there is no heap. Context creation checks capacity before duplicate identity;
a shared positive-ID high-water mark never wraps (EXCEEDS_MAX at INT32_MAX).
AbortHandle validates the live handle and returns 0; there is no pending IPC
operation to cancel. Process NP title ID/secret checks, logout and transport
retries are not reproduced: there are no imports or external service state.
The ADR's explicit results replace those post-validation retail operations.
All table operations and registration transitions serialize through one
lock-free byte atomic spin lock. DT_FINI clears live tables; repeated DT_INIT
and fini/init on the same mapping preserve the ID high-water mark.

**REPO — reload lifetime (owner clarification, ADR-017 decision 4):** IDs are
unique and never reused while one mapping of the module stays loaded. Destroying
a context or handle frees its slot but never reuses its ID; exhaustion fails
without wrapping. DT_FINI drops all live contexts and handles, and fini/init on
the same mapping retains the high-water mark. A fresh mapping has fresh private
storage and starts a new sequence; IDs from a previous load have no meaning in
that load. No process-wide seed or loader change is required. All 16 export
contracts are now `implemented` under this rule.

The native C harness checks non-reuse, including concurrent creates and ID
exhaustion, within one mapping. A separate host test loads our C as a native
shared library, initializes it, allocates and destroys IDs, finalizes/unloads it,
then loads it again and verifies that the new sequence begins at 1. These are
host measurements of our implementation, not measurements of Sony userspace or
an Orbis VM execution.

**REPO — narrow build/staging:**
`python3 tests/orbis/build.py --vmlib-only --out <out>` executes the existing
`build_dynlib` compile/link/post-link recipe with the clean orbsdk at
`contracts/orbsdk.lock`. It stages the plain Orbis ELF at
`<out>/extra/usr/lib/orbis/libSceNpTrophy.prx`; the existing `IMAGE_EXTRA=<out>/extra`
path expresses the target without modifying mkimage. No test kernel doubles
or other fixtures are built in this mode. An empty post-link brand makes all
20 fingerprint bytes zero (the fingerprint tag is an offset, not the bytes).
The SDK emits undefined weak plain module_start/module_stop markers; they are
not hashed imports and require no provider. Only the 16 contracted functions
are defined SCE exports. DT_INIT/DT_FINI use our hidden entry points.

Validation commands for op-q8o.17 are the native/built-module tests
`python3 tests/orbis/test_vmlib_trophy.py`, the checker's tests
`python3 tools/contracts/test_contracts.py`, the narrow build above,
`python3 tools/contracts/contracts.py check --library-image <built.prx>`, and
`python3 tools/no_sony_keys.py`. Native tests execute our C only; ELF tests
inspect our built artifact. No Sony code is executed, and no VM, console or
full gate is needed for this task.
