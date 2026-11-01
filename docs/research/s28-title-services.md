# S28 title services: pending IPMI notifications and SaveData keystone

Task `op-hdt.32`, branch `s28/title-services`, 2026-11-01. This implements
the two fixes identified by read-only analysis `task-mvx83ufe-h7c432`.
Evidence labels distinguish **READ** implementation facts, **MEASURED** run
or host results, **INFERRED** explanations, and **ASSUMED** compatibility
policy whose retail behavior has not been measured.

## Existing svc2 and svc3 answers

**MEASURED**, before these fixes: the owner's existing logs are
`/Volumes/Dane/orbkit-dev/private/s28-svc-r2/runs/svc2/console.log` and
`/Volumes/Dane/orbkit-dev/private/s28-svc-r3/runs/svc3/console.log`.
The service-result windows are lines 10217–10224 (svc2, title PID 24039)
and 10039–10049 (svc3, title PID 23839). Values below transcribe their
`S28MENU` diagnostics; the logs and firmware remain outside git.

| Question | svc2 | svc3 |
| --- | --- | --- |
| `sceSystemServiceGetStatus` | Not called: `App status rc NA KIT STATUS HEADER MISSING` | rc `0x00000000`; RAW0/RAW4/RAW8 all `0x00000000` |
| `sceSystemServiceGetAppStatus` | Same missing-header diagnostic | rc `0x00000000`; RAW0 `0x60001206`, RAW4 `0x00000000`, RAW8 `0x00000005` |
| `sceUserServiceGetInitialUser` | rc `0x00000000`, ID `0x1209c6c6` | Same |
| `sceNpGetState` | Not called: `NpManager rc NA KIT INIT AND STATE HEADERS MISSING` | rc `0x80550002`, `NOT INITIALIZED` |
| `sceNpGetOnlineId` | Same missing-header diagnostic | rc `0x80550002`, `NOT INITIALIZED` |
| `sceUserServiceGetLoginUserIdList` | rc `0x00000000`; four `0xffffffff` slots | Same |
| `sceUserServiceGetUserName` | rc `0x00000000`, ID `0x1209c6c6`, name `User1` | Same |
| `sceSaveDataInitialize3` | rc `0x809f000b`, `FAILED` | Same |

**MEASURED:** both logs also report successful UserService and pad
initialization, a connected pad, and a submitted/flipped first frame.
SaveData initialization fails before the title attempts its save mount and
file round trip. The svc3 raw app-status words are left uninterpreted.
The NP initialization result is recorded without adding a third fix.

## Fix A: enqueue notifications during the connect callback

**READ (11.00 userspace, previous analysis):** SceUserService inside
ShellCore sends the initial login notifications from `onNewClient` through
`Session::trySendMsg`, IPMI `0x254`, queue 0. This precedes the dispatcher's
`0x212` connect answer. The client drains queue 0 immediately after its
connect returns. None of this requires reading the retail kernel.

**MEASURED:** svc2 `trace.txt:2468183`, at ms **590783**, reports ShellCore's
`0x254` on session KID `0xc10` failing with errno **57 (`ENOTCONN`)**.
At ms 590784 the SceUserService connect request completes with transport
error 0 and method result 0. At ms 590785 the title's queue receive
(`0x252`, client KID `0xc08`) finds no message, errno 35 (`EAGAIN`).

**READ (repository):** `ipmi_message()` previously rejected every queue
operation when `c->established` was false. Session creation already binds
the session to a delivered connect request; `ipmi_handshake()` establishes
the connection only on a nonnegative `0x212` answer.

**INFERRED:** rejecting the callback's initial notification explains why
the title knows its initial user and user name yet its login-user list is
empty. This is an ordering failure in the transport, rather than evidence
that there is no logged-in user.

**READ (change):** a server session can now enqueue before establishment
only when it is the live connection's bound session and that exact
connection still has a registered, delivered kind-1 connect request.
The predicate checks the request under the domain mutex. A pending request
for another connection grants no permission. Client receives retain the
established-connection gate; operation ownership/type checks are unchanged.
No client operation gains admission before establishment.

**ASSUMED:** deferring message visibility until establishment is sufficient,
as supported by the READ client drain order. Exact retail visibility during
the callback is unmeasured. The same bounded pre-answer admission is applied
to session send `0x253` as to `0x254`; only `0x254` was READ in this callback.
No special queue number, service name, user ID or login payload is added to
the kernel.

**READ (change/lifetime):** both send paths retain the existing queue-size
cap, payer/domain charging, FIFO and copy reservations. After unlocked
copying, the send rechecks connection liveness and, if still unestablished,
the delivered connect binding. Rejection removes that binding immediately;
the connect waiter closes the connection on a negative answer. Cancellation
also closes it. Existing final-reference cleanup frees queued messages and
uncharges them; a send copying across close pins its reservation and rolls
it back before releasing its final reference. No new allocation or lifetime
mechanism is introduced.

**READ (host coverage):** the production-C IPMI harness now exercises both
send operations before answer, denied early client receives, a successful
answer followed by receive, queue limits and copy-fault accounting, rejected
answers, client interruption/exit, cancellation while a send is copying,
and stale/closed sessions while an unrelated connect is queued or delivered.
Tests assert charge recovery and preserve the harness's final allocation
check. Foreign server ownership and client use of a session-send operation
remain rejected.

## Fix B: generate and retain OpenProspero's own keystone

**READ (11.00 userspace, previous analysis):** ShellCore's SaveData server
opens `/app0/sce_sys/keystone` and requires exactly `0x60` bytes; the relevant
code is at ShellCore `+0xc7600` / `+0xc76f0`.

**MEASURED:** svc2 `trace.txt:3000048` (ms 761378) and svc3
`trace.txt:2978434` (ms 761396) report ShellCore opening
`/mnt/sandbox/TMPS10070_000/app0/sce_sys/keystone` with errno 2 (`ENOENT`).
Both runs then report the initialization failure in the table above.

**INFERRED:** the absent title keystone is the immediate SaveData
initialization blocker. Satisfying that read is necessary; it does not
establish that later mount, write or unmount operations will succeed.

**READ (op-hdt.41):** `package_adapter.py` now generates OpenProspero's own
96-byte keystone from the staged GP4's 32-character ASCII passcode, in both
directory and package builds, replacing PkgTool's keystone step and listing
our file in the GP4 so `pkg_build` consumes it. Using only
`hashlib`, it joins the 32-byte header (`keystone`, `02 00 01 00`, 20 zeros),
SHA-256 of `b'OpenProspero keystone fingerprint v1\0' + passcode`, and SHA-256
of `b'OpenProspero keystone digest v1\0' + header + fingerprint`. The bytes
stay equal across versions with the same passcode, contain no Sony secrets,
and a console rejects them (ADR-016 decisions 1 and 8). `verify.py` requires
the exact generated bytes in a regular, non-symlinked file; directory staging
and ISO transport retain them. PkgTool's other uses remain unchanged.

## Validation and limits

**MEASURED:** `python3 -m unittest discover -s tests/orbis -p 'test_*.py'`
passes: **944 tests**, **10 skipped**, 123.819 seconds. This includes the new
IPMI lifetime/accounting tests and title keystone/staging tests. Existing
guest-build helpers emit ResourceWarnings for unclosed files; no test fails.
The final log is `/private/tmp/s28-svc-orbis.log`. The title's separate
`python3 -B tests/titles/menu_title/test_runtime.py` also passes all **38**
ASan/UBSan host runtime scenarios.

**MEASURED:** the directory-install title build and `verify.py` pass with
`S28_MENU_OBJ=/private/tmp/menu-title-services3`, `PS4_BUILD_PKG=OFF`, and
the kit toolchain. The staged keystone is 96 bytes. The exact existing title
imports, SFO identity and module inventory pass verification.

**MEASURED:** `python3 tools/contracts/contracts.py check` passes (366
syscalls, 43 structs). `python3 tests/vhost/build_nodraw.py --out
/private/tmp/s28-svc-modules` passes and produces `orbis/orbis.ko` and
`opgpu/opgpu.ko` using the captured pinned kernel flags.

**MEASURED limitation:** an additional package-signing check in
`/private/tmp/menu-title-services3-pkg-check` reaches `pkg_build` after
keystone staging, but the installed PkgTool's AppleCrypto RSA signing fails
with `CSSM_ModuleLoad` / `The add-in load operation has failed`. The requested
directory build at that time used inner-PFS generation without RSA signing
and passed; op-hdt.41 replaces that keystone step with our generator.

**ASSUMED / unverified:** these host checks do not establish post-fix login
list contents or a successful SaveData round trip on the Sony services.
No new VM, S24 or console run was performed. The retail kernel was never
read or analyzed; Sony binaries, bytes and disassembly remain outside git.

Proposed architecture amendment (not applied): **2026-11-01:** server
sessions may enqueue bounded notifications while their own delivered
connect callback awaits its answer; clients observe them after connection
establishment. Directory title installs preserve OpenProspero's own
SaveData keystone, required by this title's verifier.

## S24 svc4/svc5 (2026-11-01)

**MEASURED, svc4** (private `/Volumes/Dane/orbkit-dev/private/s28-svc-r4`,
kernel with the IPMI pre-handshake send and keystone staging): the title
started through `lnc_kick` and kept focus, but never saw the scripted DOWN
press at 720 s, so X selected Start and no service query ran. The title reads
`scePadReadState` once per frame; under TCG a frame sometimes takes longer
than the 1 s hold. The pad summary shows one title-side HID read that returned
two samples, so press and release arrived in the same read. This is the same
loss as the missing RIGHT press in svc1. The pad scripts now hold DOWN for 3 s
and X for 2 s. No title or kernel change is needed for this.

**MEASURED, svc5** (private `/Volumes/Dane/orbkit-dev/private/s28-svc-r5`,
the same kernel plus `/dev/rng`, op-hdt.33; title `menu-title-services3` with
keystone):

| Query | Result |
|---|---|
| `sceSystemServiceGetStatus` | 0, all-zero status words |
| `sceSystemServiceGetAppStatus` | 0, words 0x60001407, 0, 5 |
| `sceUserServiceGetInitialUser` | 0, user 0x1209c6c6 |
| `sceUserServiceGetLoginUserIdList` | 0, 0x1209c6c6 then three invalid IDs |
| `sceUserServiceGetUserName` | 0, `User1` |
| `sceNpGetState` | 0, state 1 |
| `sceNpGetOnlineId` | 0x8055000a |
| `sceSaveDataInitialize3` | 0 |
| `sceSaveDataMount2` (RDWR, CREATE2, `S28SERVICES`) | 0x809f0008 |

The IPMI change fixes the empty login list. NP initialisation no longer fails:
the earlier 0x80550002 is gone after `/dev/rng`. The NP answers fit a local
user who has no PSN account. This interpretation is unverified until the title
runs on retail with an equivalent user.

SaveData moved past the keystone (the earlier 0x809f000b). In the trace,
ShellCore opens `/mnt/sandbox/TMPS10070_000/app0/sce_sys/keystone`, creates
`SceSaveDataSessionTMPS10070`, updates the user's `savedata.db`, and finds
neither `/user/home/1209c6c6/savedata/TMPS10070/sdimg_S28SERVICES` nor the
directory (ENOENT, expected for a first mount). The title's next SaveData
request (method 0x12340001) then returns 0x809f8022, which the library reports
as 0x809f0008. The console log has no unsupported kernel operation in that
window; the only kernel failures nearby are the periodic syscall 627
(op-mol.36) and `mdbg_service` op 14, which also appear outside the mount.
The trace dropped events (130516 drops), so a missing syscall cannot be ruled
out. **OPEN:** which ShellCore SaveData server check produces 0x809f8022 on
the CREATE2 path.

## S24 save4: SaveData round trip (2026-11-01)

**MEASURED** (private `/Volumes/Dane/orbkit-dev/private/s29-save-r4`, branch `t3/savedata` at
`1e0e4ce4`, title `menu-title-services5` with OpenProspero's own keystone): with the S29 save
backend (ADR-016: `/dev/sbl_srv`, preallocation, `/dev/pfsctldev` UFS2 formatting, `/dev/lvdctl`,
`nmount pfs`), the original ShellCore creates and mounts the kit title's save and the title
completes the round trip:

| Query | Result |
|---|---|
| `sceSaveDataMount2` `RDWR \| CREATE2` | `0x809f0008` (old SDK, as on retail) |
| `sceSaveDataMount2` `RDWR \| CREATE` | 0, `/savedata0` |
| `sceKernelOpen` / `Write` / `Close` `probe.txt` | fd, 7 bytes, 0 |
| `sceKernelOpen` / `Read` / `Close` | fd, 7 bytes `S28MENU`, match, 0 |
| `sceSaveDataUmount` | 0 |

ShellCore's SaveData server answers method `0x12340001` with 0 twice (mount and unmount).
The other answers of the run equal svc5-svc7. All four service families of T3 (system
service, NpManager, UserService, SaveData) now answer the title from the original services.
Retail comparison of the title's answers on the owner's console is still open.

## Retail comparison (2026-11-01)

**MEASURED, retail 11.00** (owner's console, the same staged title as S24 save4 packaged with
the kit outside the repository; klog private under
`/Volumes/Dane/orbkit-dev/private/console-2026-11-01/opmenu-retail1`; the retail user ID and
user name are not recorded here):

| Query | Retail | VM save4 | Reading |
|---|---|---|---|
| `sceSystemServiceGetStatus` | 0, all zero | 0, all zero | equal |
| `sceSystemServiceGetAppStatus` | 0, title app ID, `0x60000201`, 5 | 0, title app ID, 0, 5 | word 1 is the requester: ShellUI (`0x60000201`) after a tile launch on retail, `lnc_kick` in the VM run |
| initial user, login list, user name | 0, one user | 0, one user | equal shape, different users |
| `sceNpGetState` | 0, state 1 | 0, state 1 | equal |
| `sceNpGetOnlineId` | `0x80550006` | `0x8055000a` | differs; the retail user has an account and is signed out, the VM user has none |
| `sceSaveDataInitialize3` | 0 | 0 | equal |
| Mount2 `RDWR \| CREATE2` | `0x809f0008` | `0x809f0008` | equal; retail libSceSaveData logs `0x809f8022` and `compiledSdkVer=0x01000051`, confirming the READ normalisation |
| Mount2 `RDWR \| CREATE` | 0, `/savedata0` | 0, `/savedata0` | equal; retail logs `[PFS] mount ... finished 0` |
| `sceKernelOpen("/savedata0/probe.txt", 0x601, 0600)` | `0x80020016`; the kernel logs `pfs_create() line=531 error=22` | descriptor | **differs**: retail PFS refuses this create with `EINVAL` |
| `sceSaveDataUmount` | 0 | 0 | equal |
| `scePadOpen` | handle `0x03090700` | handle `0x00010002` | differs: the handle encoding |

**OPEN:** which part of the create PFS refuses (mode `0600`, `O_TRUNC`, `O_WRONLY` without
read, or something else). The VM's UFS alias must give the same answer (ADR-016, re-evaluation
"PFS-specific semantics"). The NP and requester differences come from account state and the
launch path, not from the ABI.

S29.6 (`op-hdt.43`) adds a klog-only create matrix before the unchanged
`probe.txt` test: flags `0x601`, `0x201`, `0x602`, `0x202`, each with modes
`0600`, `0666`, `0777`, use distinct files `m00`–`m11`. The first successful
file is reopened with `0x0`, `0x1`, `0x2`, `0x401`, `0x402` and mode 0;
all returned descriptors are closed and every created matrix file is unlinked,
with raw results logged. If the original `0x601`/`0600` probe fails, the first
successful matrix pair drives a labelled fallback round trip. This prepares
the comparison; no new retail or VM result is claimed.

### Create matrix on retail (2026-11-01, op-hdt.43)

**MEASURED, retail 11.00** (same private klog; save deleted by the owner before the run, since
retail refuses to reopen a save with our keystone, see `s29-keystone.md`): on a freshly created
save, every create with mode `0600` fails `0x80020016` and the kernel logs
`pfs_create() line=531 error=22`, whatever the flags (`0x601`, `0x201`, `0x602`, `0x202`).
Modes `0666` and `0777` succeed with all four flag sets. Opening an existing file with `0x0`,
`0x1`, `0x2`, `0x401` and `0x402` succeeds, and unlink succeeds. The probe row then fell back to
`0x601`/`0666` and the write/read round trip matched. **OPEN:** the exact mode rule; three
values cannot separate "group or other bits required", "other read required" or a list of
allowed modes.

The second retail run uses a mode-only list with flags `0x202` for every entry and modes `0400`, `0444`, `0600`, `0604`, `0606`, `0640`, `0644`, `0660`, `0664`, `0666`, `0700`, `0755`, `0777`, `0000` in files `m00`–`m13`.

### Mode rule (2026-11-01, op-hdt.43)

**MEASURED, retail 11.00** (second matrix, flags `0x202`, fresh save): creates with modes
`0444`, `0604`, `0606`, `0644`, `0664`, `0666`, `0755`, `0777` succeed; `0400`, `0600`, `0640`,
`0660`, `0700`, `0000` fail `0x80020016` (`pfs_create() line=531 error=22`). Every success has
the other-read bit `S_IROTH` (`0004`) and every failure lacks it; `0640` shows that group read
is not enough. **Rule (MEASURED on these 14 modes): a PFS file create without `S_IROTH` is
`EINVAL`.** Whether the umask is applied before the check is not separable from these values.
Opening the existing `0444` file `m01` with `0x0` succeeds and with `0x1`, `0x2`, `0x401`,
`0x402` fails `0x8002000d` (`EACCES`): the title is not root on retail. In the VM the title runs
as uid 0 (op-gf6.25), so those opens succeed there.
