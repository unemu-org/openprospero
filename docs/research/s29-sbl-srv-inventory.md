# S29: `/dev/sbl_srv` callers in 11.00 userspace

2026-11-01, bead op-hdt.36 (S29.1). **READ** = decrypted 11.00 userspace modules, by a
workflow of six READ agents and one critic that re-checked their claims. Offsets are
module-relative; no Sony bytes, disassembly or key material are recorded. Disc-DRM
modules (`libAacs`, `libBdplus`, `libCss` of NPXS20113) and `ScePlayReady2` were not
inspected.

## Who opens the device

Seventeen modules contain the path. Every inspected caller opens it read/write, caches
the descriptor, and never checks the open result:

| Module | Open | When |
|---|---|---|
| SceShellCore.elf | `0x8bab5d`, cached | module constructor (READ, critic) |
| SceSysCore.elf | cached slot `0xd8370` | module constructor (critic; the inventory first said lazy) |
| mini-syscore.elf | per call, two helpers | early loader; external-HDD metadata only (INFERRED) |
| libSceSystemService.sprx | cached slot `0x44114` | UNKNOWN trigger; no init array |
| libSceFsInternalForVsh.sprx | per call, `0x28f52`, `0x2903e` | external-HDD metadata (critic) |
| NPXS20001 (ShellUI), NPXS20120 | init array | module load |
| NPXS21000, NPXS21002 | cached | UNKNOWN |
| swreset.self, swagner.self | lazy | DTCP-IP tools, not on our paths (INFERRED) |
| coredump.elf, gpudump.elf | lazy | only after a process or GPU crash (INFERRED) |

## What callers do today and after the node exists

**READ:** every wrapper tests the cached descriptor first. A negative descriptor returns
`0x800f0413` without an ioctl; that is the answer every caller gets today, because the open
fails with `ENOENT`. Once the node exists, a request that the kernel refuses returns
`0x800f0405` instead (some `'E'` 40-byte wrappers return the raw ioctl result). On a
successful ioctl the wrapper returns the request's embedded status word and copies outputs.
The higher-level handling of `0x800f0413` versus `0x800f0405` was not traced in any module
(UNKNOWN). No wrapper aborts or retries.

**READ (critic):** a blanket "success" is unsafe: a wrapper treats a zero ioctl result as
success and then trusts the embedded status and the output fields, so an unimplemented
request answered with zeros would hand callers zero keys or hashes.

## Request families

`_IOC` group, argument size, embedded status offset where READ, and callers:

| Group | Requests | Size | Status | Callers | Meaning |
|---|---|---|---|---|---|
| `'S'` 0x53 | `0x40845301`, `0xc0845302`, `0x40845303`, `0xc0845304`, `0xc0845305` | 132 | `+0x80` | ShellCore, SysCore, libSceSystemService, ShellUI, NPXS20120/21000/21002 (dead code there), swreset, swagner | `0x40845303`/`0xc0845302` are the save-key generate/convert pair (S29 READ); others UNKNOWN |
| `'K'` 0x4b | `0xc0a84b01`, `0xc0a84b02` | 168 | `+0xa4` | ShellCore | keystone verification (`s29-keystone.md`) |
| `'U'` 0x55 | `0xc0405501`…`0xc0405506` | 64 | `+0x38` | ShellCore, SysCore, coredump, gpudump | AES service calls (INFERRED from coredump's `sceSblSsAes128*` strings) |
| `'C'` 0x43 | `0x40284301`, `0x40284302`, `0xc0284305`…`0xc0284308`, `0x40284309` | 40 | — | ShellCore, SysCore, coredump, gpudump | SHA-256/HMAC service calls (INFERRED from coredump strings) |
| `'C'` 0x43 | `0xc0304301`, `0x40304302`, `0xc0304303`…`0xc030430a` | 48 | — | ShellCore | UNKNOWN |
| `'B'` 0x42 | `0xc0404201`, `0x40404202`, `0xc0404203`…`0xc040420b` | 64 | — | ShellCore | UNKNOWN |
| `'E'` 0x45 | `0xc0284501` | 40 | `+0x24` | ShellCore, ShellUI, NPXS20120/21000/21002, libSceSystemService, swreset, swagner, coredump | envelope open (`sceSblEnvelopeOpen` family, READ in ShellUI) |
| `'E'` 0x45 | `0xc2204501`, `0xc2204502` | 544 | — | mini-syscore, libSceFsInternalForVsh | external-HDD metadata create/verify (critic) |
| `'N'` 0x4e | `0x40184e01`, `0x40184e02`; `0xc04c4e01`, `0x404c4e02` | 24; 76 | — | ShellCore | UNKNOWN |
| `'P'` 0x50 | `0xc1185001`…`0xc1185003`; `0xc4085004` | 280; 1032 | — | ShellCore | UNKNOWN |
| `'R'` 0x52 | `0xc1305201` | 304 | — | ShellCore | UNKNOWN |

Group `'E'` number 1 occurs with two sizes (40 and 544 bytes); the device must dispatch on the
full request number.

## Consequence for S29.1

The device answers the save-key pair and the keystone pair (ADR-016 decisions 3 and 8) with
real outputs and status 0. Every other request is refused with `ENOTTY` and a diagnostic
naming the caller, the request and its size (chapter 07, "Unknown device or ioctl"), never
with a zero-filled success. Because callers then see `0x800f0405` where they saw
`0x800f0413`, the first live S24 with the node compares boot, home screen and title launch
with the previous run and lists every request actually issued; a request that changes
behaviour for the worse is analysed on its own.
