# S27 — User Agreement acceptance and IPMI peer identity

2026-10-30 · `op-hdt.8` · `s27/after-eula`, from `main` `630492a`.

Accept reaches the original **UserService CreateUser** method, which rejects
the caller because IPMI's session peer-type query is missing. This change
implements that query, with an explicitly **ASSUMED** identity policy. It
does not establish successful user creation or arrival at home: no new
first-boot acceptance run was performed by this worker.

**Follow-up, 2026-10-30:** the supervisor's `eula1` run exposed a preceding
network regression introduced by `72ce984`, independent of the CreateUser
query. The callback correction and its guest replay are documented in
[S27 network](s27-netcheck.md#2026-10-30-regression-empty-callback-polls).

## Evidence and provenance

`VM` means the supplied OpenProspero run; `READ` means inspection of decrypted
11.00 userspace; `INFERRED` joins that evidence; `ASSUMED` identifies policy
without a retail observation. No retail kernel was opened or analyzed. No
console, network, firmware modification, commit or remote synchronization was
used. The private run and firmware remained read-only. Listings and generated
objects are outside the repository, under `/private/tmp/s27-after-eula/`.

Run root `R`:
`/Volumes/Dane/orbkit-dev/private/s27-net-r8/runs/net8`.
Frames are `../../frames` relative to R. The owner's `p349.png` visibly shows
CE-32901-5 with OK. Frame ordinals are not syscall timestamps; frames.jsonl
contains output registrations as well as frames. Use the joined `trace_ms`
in `pad-ipmi-summary.json` for button-to-trace correlation.

Userspace root: `~/ps4-abi-store/ps4/firmware/11.00`. Addresses below are
module-relative virtual addresses.

| Key | File under that root | SHA-256 |
|---|---|---|
| C | `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| I | `system/common/lib/libSceIpmi.sprx` | `e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743` |
| U | `system/common/lib/libSceUserService.sprx` | `b1d01f207b402ec5fb5fbff5a69be51385f7e5136a1b6499281760da52432143` |
| W | `system/common/lib/Sce.Vsh.UserServiceWrapper.dll.sprx` | `168c0f18e35f66d71a797027beecb0ff83bdd6697869dac33606e9238d06f665` |
| A | `system_ex/app/NPXS20001/psm/Application/app.exe.sprx` | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |

Dynamic symbols/segments were read with
[dynlib_oracle.py](../../tests/orbis/dynlib_oracle.py). Names come from
OrbAtlas's locked `external/ps4libdoc/known-names.json` at
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`. Managed metadata and the AOT method
address table were joined as in [S27 network](s27-netcheck.md), using the
reader in [regmgr_keys.py](../../tests/experiments/host/regmgr_keys.py).
Embedded IL bodies for the inspected A methods are empty placeholders;
the native AOT bodies supply the behavior.

## What failed at Accept

**VM:** `terminal.txt:11468–11485` records CreateUserJob, ordinary local user
creation (guest false), the UserService error `0x80960001`, user ID `-1`, and
the EULA modal. The same sequence repeats at lines 12939–12955 and
14412–14428. The job's generic completion Boolean does not mean its service
operation succeeded: its stored service result is negative.

| Trace time (ms) | Boundary in R/trace.txt | Outcome |
|---|---|---|
| 817261 | Script step 115: Cross at scheduled 816 seconds | Producer applied input; summary's joined clock |
| 817602 | line 2957779: ShellUI PID 2559/TID 100601 sends `SceUserService`, kind `0x8041`, method `0x30002`, sequence 15806, 73 bytes | Delivered to the original service |
| 817604 | line 2957792: ShellCore PID 2281 calls syscall 622, operation `0x464`, session `0x61` | errno 78 (`ENOSYS`) |
| 817605 | line 2957800: same request finishes on ShellCore TID 100487 | Transport error 0; method result `-2137653247` = `0x80960001` |
| 937583–937585 | lines 3409031–3409033: sequence 18364 | Same request, missing query and method error |
| 1057603–1057605 | lines 3863469–3863475: sequence 20944 | Same request, missing query and method error |

`pad-ipmi-summary.json` independently aggregates all three CreateUser methods
with this service result. The detailed syscall observer is bounded: its
64 recorded `0x464` ENOSYS returns are not the total query count. The summary
sets `absence_claims_supported=false`; neither a missing trace line nor the
background klog/terminal errors alone prove which later operations ran.
`results.log` packages the trace; the extracted `trace.txt` supplies the
physical line references above.

**READ:** U+`0x2d00` calls the CreateUser marshaller at U+`0x530`; its request
uses method `0x30002` at U+`0x580`. C+`0xdc7a0` dispatches the method number
relative to `0x30000`. Its table at C+`0xeafe6c`, entry 2, selects C+`0xdc800`,
which calls C+`0x5f2ae0`. That implementation checks the session's virtual
`isPeerPrivileged` slot at +`0x70` before creating the asynchronous work.
If false, it retains `0x80960001` and returns at C+`0x5f2c74`.

I+`0x3e50` is `IPMI::impl::SessionImpl::isPeerPrivileged()`, as established
by its exported NID `TY5vzD-y6EA`. It initializes a **32-bit** local output
to zero and queries I+`0x5170`, which invokes syscall 622/op `0x464` using
the session KID and an **eight-byte outer block containing one destination
pointer**. The diagnostic string names the query
`sceIpmiMgrGetClientProcTypeBySessionKid`. The predicate tests the output for
nonzero; on ENOSYS the initialized zero remains and the predicate is false.

**INFERRED:** this is an authorization query failure before user creation,
not a transport failure or an observed savedata/NP request failure. The
original server is alive and replies. Registry writes and system-state
updates can still fail after this boundary; the current read-only RegMgr
implementation does not establish those contracts. Returning success from
CreateUser or fabricating a user ID would bypass the original service.

## What CE-32901-5 means here

**READ:** W's managed Constant row 130, Field token `0x0400008e`, names
`0x80960001` as `ErrorCode::SCE_USER_SERVICE_ERROR_INTERNAL`.
C's error-display record at C+`0x108eb44` associates that numeric result
with the text CE-32901-5 at C+`0x108eb48`. It is UserService's general internal
error, not a diagnosis of a specific storage, network or registry fault.

In ShellUI, A MethodDef 52768 (`LoginMgr.CreateUserJob::Run`, A+`0x7d14b0`)
stores the service result and output user ID. MethodDef 52880
(`EULAScene::OnCreateUserFinished`, A+`0x7d5f70`) branches on that result:
its negative branch at A+`0x7d607a` sends the error to the dialog path.
The successful branch stores the new user ID and continues the original
login/setup flow. Those sources explain both the displayed code and why
Accept brings up the error without advancing past EULA.

## Kernel change and its limits

[sce_ipmi.c](../../kernel/sys/compat/sce/sce_ipmi.c) now admits **only** the
reached additional op `0x464`. It requires an eight-byte input block, an
owner-local session KID, and a connection whose client image remains alive.
It snapshots that client's type under the domain mutex, copies exactly
four bytes to the nested output, then publishes result32 zero. All user
copies stay outside the mutex. Other metadata operations, including `0x463`,
remain unsupported.

**ASSUMED policy:** default/title image = **0**, a listed system image =
**1**. These are synthetic privilege classifications; neither the exact
retail enum nor Sony's classification predicate has been measured. The
choice uses the existing loader identity decision (`sce_proc.title`, set
by `sce_authinfo_exec` from
[authinfo.toml](../../runtime/policies/authinfo.toml)), which already selects
default versus listed system profiles. ShellUI has a measured identity in
that table ([source](t2-shellui-authinfo.md)). No second executable-path list
or service-specific allowance is added. Budget ptype and syscall 612's
flags are separate contracts and are not reused as this query's enum.

The classification is captured while publishing the IPMI image owner under
`sce_proc.lock`. Connections already retain that owner, so querying a peer
does not retain a `proc` pointer or resolve a potentially reused PID. Exec
detaches the old owner; a later image gets a new snapshot. A concurrent exit
after the locked snapshot may complete that already admitted copy, as with
other snapshot getters; a query observing a dead peer returns ENOENT.
Error ordering and lifetime rules are compatibility policy, not retail
measurements. A final result-pointer fault can follow a successful value
copy; the getter consumes no transport state and remains retryable.

## Validation and build handoff

**HOST:** `python3 -m unittest tests.orbis.test_ipmi -v`: **58 tests pass**.
The three added tests execute the production implementation with checked
mutex/copy/OSD doubles. They cover opposite server/client identities,
four-byte output canaries, immutable owner snapshots, wrong owner/object
kind/jail, short blocks, input/output/result faults, retry followed by a
real method exchange, peer death and exit during copy, then a new image.
These are not retail or FreeBSD VM observations.

`python3 tools/contracts/contracts.py check` passes: 365 syscalls, 43
structs, policy/generated outputs consistent with the locked inputs.

`tools/check.sh kernel` was attempted and returned **3**:
`check: could not take /Users/mikolajmikolajczyk/src/orbkit-dev/obj/image.lock`.
The shared object directory is outside the sandbox's writable roots. No
full kernel build or gate result is claimed. The supervisor can run that
exact command from this worktree with the usual build environment.

A fallback build did succeed entirely under `/private/tmp/s27-after-eula/`:
all **66 module C sources from this worktree** were compiled with the
existing pinned FreeBSD cross-build command flags and read-only generated
kernel headers. `ld.lld -r -d --build-id=sha1` linked `orbis.ko`; the existing
FreeBSD host `ctfconvert` and `ctfmerge` tools generated its `.SUNW_ctf`
section. Commands are retained in `module/compile.json`, build output in
`module-build.log`, and the local reproduction script is `build_module.py`.
This is a module compile/link check, not `tools/check.sh kernel` passing.

Module: `/private/tmp/s27-after-eula/module/orbis.ko`.
SHA-256: `7285f354eca5160f17dc771961dd4103f38c76ad5d4c2fafad79a08c16bf38b3`.

## S24 command and next screen

Run this **as supervisor**, from this worktree. It uses the net8 plan through
the first Accept release, then leaves the UI idle for observation. The private
isolated launcher preserves the baseline PCI layout without external network
access. Reuse the net8 image/storage inputs, with fresh overlays. Nothing in
this command was executed by this worker.

```sh
S27_PAD_SCRIPT=$(python3 - <<'PY'
import json
from pathlib import Path
p = Path('/Volumes/Dane/orbkit-dev/private/s27-net-r8/runs/net8/pad-script-plan.json')
steps = json.loads(p.read_text())
parts = []
for s in steps:
    if s['scheduled_ms'] > 817000:
        break
    part = f"{s['scheduled_ms'] // 1000}:{s['action']}"
    if s['button'] is not None:
        part += ':' + s['button']
    parts.append(part)
print(','.join(parts))
PY
)
MAKEOBJDIRPREFIX=/private/tmp/s27-after-eula-s24/obj \
QEMU=/private/tmp/s27-netcheck-impl/qemu-isolated.py SMP=8 MEM=4G \
python3.14 tests/orbis/syscore_explore.py --private-lock \
  --out /private/tmp/s27-after-eula-s24 run --label after-eula \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/s27-after-eula/module/orbis.ko \
  --pad-module /Volumes/Dane/orbkit-dev/obj/s27main-6969bec/s24_pad_test.ko \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /private/tmp/s27-after-eula-s24/frames \
  --opgpu-frame-interval-ms 3000 --wait 950 \
  --pad-script "$S27_PAD_SCRIPT"
```

**Expected boundary:** op `0x464` succeeds for ShellUI's session, its output
is nonzero, and the original CreateUser implementation starts its job.
**Predicted next UI, conditional on that job succeeding:** the new-user
account/sign-in continuation after EULA (normally the PSN sign-in/skip flow).
The inspected success branch establishes continuation, not that exact next
layout or arrival at home. An asynchronous registry/filesystem failure may
still prevent the transition. Require the actual CreateUser result, valid
user ID and visual screen before calling this step accepted. Home remains
the larger `op-hdt.8` acceptance condition.

If the next failure is again CE-32901-5, distinguish the privilege gate from
the later asynchronous job: record op `0x464`'s result, methods `0x30002`
and `0x30009`, and the subsequent RegMgr/filesystem errors. The same displayed
internal-error label does not prove the same cause.

## Proposed architecture amendment and tracking

Proposed addition to chapter 08's IPMI identity discussion: session peer
classification belongs at syscall 622 and is derived from an immutable
client image identity retained by the transport. The current 0/1 mapping
from default/listed profiles is provisional and needs retail measurement;
it is distinct from budget type and preload flags. Original UserService
remains responsible for users, persistence, EULA state and login.
No architecture or ADR file was edited.

`bd prime`, `bd show op-hdt.8` and `bd update op-hdt.8 --claim` could not open
the shared database: `openat LOCK: operation not permitted`; the workspace
gate lock was also denied. Tracking therefore remains the supervisor's
step. No bead was closed. Record the S24 result on `op-hdt.8`, and retain the
unmeasured peer enum/predicate and any newly reached persistence failure
as follow-up work.
