# S29.1: VM-local `/dev/sbl_srv`

2026-11-01, op-hdt.36. Scope: ADR-016 decisions 1, 3 and 8.

**READ:** [Caller inventory](s29-sbl-srv-inventory.md),
[save-key envelopes and companion](s29-savedata-backend.md#sbl-requests-and-companion-record),
and [keystone callers](s29-keystone.md) establish read/write opens, full request
identities, 132/168-byte envelopes and the consumed output/status offsets.
No Sony binaries, bytes, disassembly or key material are included here.

**ASSUMED (VM policy):** `sce_sbl_srv.c` follows the Orbis-only RNG device's
open, cdevpriv reference, stream refusal and load/unload pattern. Permissions
are 0666 root:wheel to admit read/write opens by any Orbis caller. Native and
Prospero callers get EPERM, including on a descriptor retained across exec.
The module's busy check retains destructor text until all descriptors close;
failed SBL registration unwinds RNG and every earlier registration.

**ASSUMED (ADR-016 decision 3):** Generate `0x40845303` zeroes all 132 bytes,
then writes tag `OPSBLSK1` at +0 and 32 fresh `arc4random_buf` bytes at +8.
The first 96 bytes form the companion record. Convert `0xc0845302` checks the
tag and zero padding +0x28..+0x5f before writing the embedded key at +0x60 and
the four-byte zero status at +0x80. Invalid records return EINVAL without
modification. Records carry their keys; no kernel key storage or authentication
is intended, and records are not console-compatible.

**ASSUMED (ADR-016 decision 8):** `0xc0a84b01` and `0xc0a84b02` write only
the four-byte zero status at +0xa4. Contents are never inspected. All other
requests, including the other three inventoried S requests, return ENOTTY;
one call to the existing shared, rate-limited unsupported diagnostic reports
pid/comm, the full request and encoded size. Stream read/write return
ENODEV/ENOTTY, as RNG does.

**MEASURED (host tests):** `test_sbl_srv.py` executes the production handlers
and module busy predicate with kernel I/O doubles and host randomness under
ASan/UBSan. It checks exact bytes, both conversions, independent generations,
every invalid tag/padding position, all encoded size/direction mismatches,
native isolation and descriptor lifetime across exec and reload. The existing
production module-event harness also checks SBL registration-failure rollback.
Real FreeBSD headers and both guest probes are compiled. No key bytes are logged.

**MEASURED (coverage limit):** Guest probes are wired into the `sbl_srv` group
for execution in the Sony jail, alongside native isolation in prison0 and the
jail. They have not been run in a VM or on a console for this implementation.

**READ (remaining unknowns):** Retail record fields, secure-processor internals,
keystone validation/error details and the meanings of unsupported request
families remain unknown. The first live S24 must inventory actual requests and
compare boot, home screen and title launch: adding the node changes unsupported
wrappers from missing-descriptor to failed-transport errors. Live integration
and any resulting caller behavior changes remain unmeasured.

## S24 sbl1 (2026-11-01)

**MEASURED** (private `/Volumes/Dane/orbkit-dev/private/s29-sbl-r1`, kernel of `5e3d38af`,
title `menu-title-services5`): boot, the home screen and the title launch behave as in svc7.
SysCore issued no `/dev/sbl_srv` request. ShellCore's only unsupported request was
`0xc0284501` (40 bytes, envelope open), twice at each of four moments, refused with
`ENOTTY`; nothing visible changed. The title's CREATE mount now passes the save-key steps:
ShellCore creates `/user/home/1209c6c6/savedata/TMPS10070`, opens `sdimg_S28SERVICES`
with `0x601`, and stops at the preallocation ioctl `0xc02066a1` (`ENOTTY`; S29.2 was not in
this kernel). It unlinks the file and the server answers `0x809f8059`, which the title sees
as `0x809f000b`.
