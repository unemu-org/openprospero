# S28 — CPU VideoOut scanout and foreground selection

2026-10-31, op-hdt.16. Implementation on `s28/scanout`, based on main
`32ab62f9`. No architecture/ADR changes, commit, console experiment or S24 run.

## Evidence and provenance

**READ:** chapter [09](../architecture/09-graphics.md),
[t5-scanout](t5-scanout.md), [t5-setup-page](t5-setup-page.md),
[t2-app-spawn](t2-app-spawn.md) and
[s27-hid-state](s27-hid-state.md). The runtime already reads scanout through
MAPs, resolves DCE layouts and preserves independent flip completion. GC
previously published mappings only when submitting GPU commands; DCE
registration sent geometry without publishing the CPU framebuffer.

**MEASURED from existing artifacts, not a new run:**
`/Volumes/Dane/orbkit-dev/private/s28-kick-r4/runs/kick4`, with
`../../frames/frames.jsonl` relative to that run directory:

| Context | PID | Output | Registrations | Saved frames | Presenter errors |
| --- | --- | --- | --- | --- | --- |
| 1, SysAvControl | 1466 | 0 | four 1920×1080 linear surfaces | 0 | 13 |
| 2, GnmCompositor / ShellUI composition | 2386 | 1 | four 1920×1080 tiled registrations, two aliases | 324 | 0 |
| 3, authored TMPS10070 title | 24025 | 0 | two 1280×720 linear surfaces | 0 | 182 |

The title errors name unmapped scanout memory. These observations support a
missing export, not a missing flip. No Sony binary, captured bytes or
disassembly is included here.

**READ userspace, PS4 11.00:** VideoOut registration construction and allocation
rules remain those in T5. Additional inspection of
`libSceVideoOut.sprx` establishes unregister: `+0x23ea..0x2417` bounds the
buffer index and calls `+0x6df0`; `+0x6e4c..0x6ebc` sends DCE request
`0xc0308203`, op **4**, with that buffer index in `a`. The buffer-set teardown
at `+0x11e0..0x120e` iterates its registered buffer indices, then
`+0x121b..0x1264` sends op **5** for the attribute slot. Op 4 is not an
attribute-set unregister. Only derived facts and offsets are recorded.

**READ focus transport:** the previously researched SysCore helper
`+0x5b532..0x5b53b` uses HID selector 3, application byte 1, and the
application's primary PID through `0x80184808`. The kernel already stores
that bounded list in the exact jail's HID domain. Its use for display
arbitration, list order priority and the fallback port priority below are
**ASSUMED**, not measured retail display policy.

## Memory export and lifetime

`dce_exec.c` computes the supported 32bpp surface extent using the translated
DCE tiling field: linear height, mode-1 height rounded to 64, mode-2 to 128.
It checks dimensions, pitch/base alignment, 40-bit address bounds, arithmetic
and a 128 MiB surface limit. Mode 2 remains an explicit unsupported presenter
layout; exporting its allocation does not claim to decode it. Unsupported
formats/layout codes retain their previous registration/diagnostic behavior;
the kernel does not guess their bytes per pixel.

`orbis_gpu_scanout` reuses GC's cache and page/object ownership. A finite
surface range, rounded to amd64 pages, is pinned and published before
VIDEOOUT_REGISTER. CPU-readable direct/flexible memory can acquire a scanout
GPU_READ MAP without changing its Sony mmap metadata or CPU protections.
Existing GPU-readable mappings retain their CPU-PROT_NONE behavior. The
aggregate per-context cache remains bounded to 1 GiB. A previously cached
GPU-write-only overlap is revoked over the requested range before adding
scanout read access; unrelated parts of the heap keep their prior rights.

The existing object/COW resolution and kernel alias fault path are reused:
CPU-writable private memory is resolved with write faults before exporting
physical pages, and stale CPU PTEs are removed. There is no VA-as-host-pointer
shortcut, memory copy into a permanent mirror, PM4 decoder or label store in
the kernel. MAP publication is the same batched helper used by ordinary GC.
No aspace lock spans transport calls.

DCE keeps graphics serialization while pinning/publishing. It reserves
`gpu_busy` under the aspace gate, and returns EBUSY on an in-flight submit or
revoke instead of waiting while holding the lock GC needs for retirement.
Ordinary flips restore a revoked surface MAP before sending FLIP. A claimed
EOP token supplies its surface range to the GC snapshot, so it is exported
with the command buffers before SUBMIT and its dependent flip.

Lifetime rules:

- Op 4 sends VIDEOOUT_UNREGISTER before revoking the buffer's rounded range.
  Op 5 retires an attribute only after its buffers are gone. Pending flips
  prevent explicit unregister/replacement.
- Close removes the live port from selection, retires all tracked runtime
  registrations and revokes their exports. Port retirement excludes reuse
  while revocation temporarily releases graphics serialization.
- VM unmap/protection/object changes and process exec/exit use the existing
  GC revocation machinery. Confirmed UNMAP drains presenter RAM reads before
  page holds and object references are released. A shared page/alias revoked
  by another buffer is re-exported at its next use.
- Unconfirmed retirement keeps pages quarantined and the aspace failed;
  uncertain host access never accompanies physical-page reuse. Process-image
  detach already retires its context, so later inherited-fd close does not
  revoke another RFMEM process's context.

Sampling remains best effort after flip completion: concurrent CPU writes
can tear, as documented in T5. No atomic flip-time image is claimed.

## Presentation policy

Before each actual ordinary or EOP flip, the kernel sends VIDEOOUT_POLICY
(`0x42`) using the exact jail's application-focus snapshot:

1. Select the first focused primary PID with an active, registered title
   port. The existing default/title authinfo-profile boundary is an
   **ASSUMED proxy for game category**, not a new SFO category parser. Lowest
   port, then context, breaks ties. Registration alone never grants focus.
2. Otherwise select an active registered system port, preferring output 1
   (the observed GnmCompositor/ShellUI composition path), then lowest port
   and context. This prevents newly readable auxiliary SysAvControl output
   0 from replacing ShellUI. The output-1 preference is **ASSUMED** from the
   existing capture behavior, not a retail compositor rule.
3. With no system candidate, select no title; retain the legacy system path.

Runtime presentation observes only that selected `(context, output)`.
Background flips and blanks still produce their normal FLIP_DONE, update
status and retain their synthetic timing. They do not overwrite the window
or create background pixel samples. Registration diagnostics remain available
for every port. There is no title ID, process-name or per-game exception.
The HID setter's system-profile authorization and input routing are unchanged.

VIDEOOUT_UNREGISTER (`0x41`) removes one registration. Context destruction,
last-buffer retirement, reset and queue stop remove the corresponding runtime
policy. A changed policy invalidates queued pixel and blank observations and
drains outstanding RAM reads. Repeated identical policy messages do not
cancel the selected worker's frame. The existing sampling intervals, bounded
queues, optional sinks, default ShellUI renderer and command-line defaults
remain unchanged. Both guest modules and backend must be deployed together.

Policy is sampled at flip boundaries, not pushed asynchronously on each HID
update. The existing HID PID lists are retained until the services replace
them; their retail lifecycle and multi-app composition semantics remain OPEN.
This implementation selects a port, without emulating overlay composition.

## Validation and artifacts

Production-code host tests cover bounded direct/flexible CPU exports,
GPU-readable CPU-PROT_NONE preservation, COW fault rights, physical MAP spans,
cache reuse, holes/permissions/limits, fault cleanup, partial revoke, concurrent
VM mutation, quarantine, unregister/attribute retirement, EOP surface lookup,
focus rank, exact-jail isolation, compositor fallback and detached images.
The DCE and export harnesses run under ASan/UBSan.

Runtime tests read exact CPU-written pixels after registration and later CPU
updates, switch between system and two title contexts, check background blank
suppression with successful FLIP_DONE, preserve deduplication, exercise
unregister/re-register/context death and reject malformed policy without
changing selection. A separate worker test cancels an already queued blank.
Existing MAP read revocation tests remain enabled.

Reproduction commands (no VM/S24):

```sh
python3 -m unittest discover -s tests/orbis -p 'test_*.py'
python3 tools/contracts/contracts.py check
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo clippy --offline --release --all-targets --manifest-path graphics/runtime/Cargo.toml -- -D warnings
MAKEOBJDIRPREFIX=/private/tmp/s28-scanout-check tools/check.sh kernel
python3 tests/vhost/build_nodraw.py --out /private/tmp/s28-scanout-modules
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
```

**MEASURED:** runtime tests pass **183**, with **107** existing opt-in/private
cases ignored (69 library tests, 114 integration tests passed). Normal
all-target release Clippy completes with existing warnings. Strict
`-D warnings` Clippy fails in unchanged draw/mirror/shader/texture/test code;
no unrelated cleanup was included. Changed Rust files pass rustfmt, and
`git diff --check` passes. Contracts check passes.

**MEASURED:** the final Orbis host suite runs **933** tests: **922 pass, 10
skip, one failure**. The failure is the existing
`PadScript.test_guest_loads_before_launch_and_unloads_after_observation`
assertion: it expects an EXIT trap without `lnc_cleanup`, while the script
already includes that cleanup. Both conflicting strings were confirmed in
base commit `32ab62f9`. The scanout, DCE, GC revocation, HID, graphics boot,
AJM and codec host suites pass. Host harness declarations were updated for
the new DCE unregister entry point.

**MEASURED:** `tools/check.sh kernel` exits **1** in its pins step, before
contracts/build. `git apply --check` used by patch verification tries to
create temporary backing files in the shared, read-only FreeBSD checkout
and reports `Operation not permitted` (including `systrace-abi-header`,
`macos-libsysdecode-mktables`, `umtx-copyops`, `in6-oaliasreq`). No pin or
FreeBSD source was changed. Logs:
`/private/tmp/s28-scanout-check/check/20261031-191414/{pins.log,timings.tsv}`;
top-level output `/private/tmp/s28-kernel-check.log`.

**MEASURED:** the T5 module helper successfully compiles/links **69** translation
units into the two guest modules, and the release backend builds successfully.
Outputs to deploy together:

| Artifact | Path | SHA-256 |
| --- | --- | --- |
| Personality module | `/private/tmp/s28-scanout-modules/orbis/orbis.ko` | `d9bf3d293abab12f62259cb67ab5795347af39fe7b2a94eccd1e13b6e16c50b3` |
| Transport module | `/private/tmp/s28-scanout-modules/opgpu/opgpu.ko` | `faf9687224836107379f9bd3c23c41e23f3fb2971a7a3aa8fc12eaab13741559` |
| Release backend | `graphics/runtime/target/release/opgpu` in this worktree | `bc57f8be9d25c506b5def65b1fac8ecf4a44281cd838fb1589992278168b46ed` |

Validation logs are `/private/tmp/s28-{runtime-tests,orbis-host-final,
clippy,clippy-warnings,contracts,modules,backend-build}.log`.
The backend logs `opgpu: scanout selection Some((ctx, port))` on policy
changes, including the explicit ASSUMED label, for the owner's next S24 run.
No successful on-screen title presentation is claimed before that run.
The module helper reads the installed pinned FreeBSD headers and captured
cross-compiler flags; it writes only its output directory. It does not claim
a full kernel rebuild or a successful `tools/check.sh kernel` gate.

Beads `bd prime`, `bd show op-hdt.16` and `bd update op-hdt.16 --claim` were
attempted. The shared database is outside the writable sandbox: opening its
Dolt LOCK and workspace gate gives `operation not permitted`. No bead was
closed, synchronized or updated successfully.


## Proposed chapter 09 amendment for supervisor review

> Amendment 2026-10-31 (op-hdt.16): VideoOut registration exports supported
> CPU-readable direct/flexible surfaces through the existing GC page/object
> ownership and revocation path, bounded to the surface rather than its heap.
> Buffer unregister, VM mutation and process-image retirement revoke runtime
> access before releasing pages; uncertain revocations retain quarantine.
> An ASSUMED presentation policy selects the first focused title-profile
> primary PID with registered VideoOut buffers, otherwise the system
> composition output (prefer output 1). Focus comes from SysCore's existing
> exact-jail HID application selector 3. Presentation eligibility affects
> observations only; flips, labels and vblank retain independent completion.


## scan1 investigation and diagnostic/retirement correction (2026-10-31)

Scope follows the owner's follow-up: **strict HID application focus remains
unchanged; no registration, flip, PID, application-ID or game-specific fallback
was added.** No commit, S24/VM run, Sony binary inspection or architecture/ADR
edit was performed for this correction.

### What the existing run establishes

**MEASURED**, private artifacts
`/Volumes/Dane/orbkit-dev/private/s28-scan-r1/runs/scan1`:

- `terminal.txt:6169..6175` names primary PID **24260 / 0x5ec4** and app ID
  **0x60001407**. Line 6185 reports the services' AppFocusChanged to TMPS10070.
  That application-management message is not proof of a HID ioctl payload.
- `trace.txt:4041047..4041050` aggregates **261 successful** SysCore
  `0x80184808` calls (27 + 96 + 138). Only **84** calls have raw details;
  the last is at **518742 ms**, before title exec at **590283 ms**
  (`trace.txt:2436418`). The per-CPU/per-command raw budgets saturate, while
  aggregate counts continue. **Absence of later raw focus records is not
  evidence that no focus ioctl occurred.**
- The old observer records selector and count, but never the application byte
  at outer +16 or the nested IDs. Therefore **whether SysCore supplied PID
  24260 or app ID 0x60001407 cannot be recovered from this trace**. There is no
  basis to change the assumed PID comparison to app-ID comparison.
- `opgpu-backend.log:45542,45544` registers both title buffers as ctx 3,
  output 0, 1280x720. Line 45548 processes a policy update while retaining
  `Some((2, 1))`. The kernel does forward VIDEOOUT_POLICY; v1 carries
  `(ctx, port, title, selected_ctx, selected_port)`, **not the raw HID list**.
  Successful registration already requires a runtime context. The summary
  at line 77293 reports **151552 commands, zero execution errors**.
- `../../frames/frames.jsonl` has **313 frame records for ctx 2**, seven for
  ctx 1, and **zero for ctx 3**. Its two ctx-3 records are registrations.
  Suppressing title samples follows the selected compositor policy; it is
  independent of successful flip completion (6616 title flips in the trace).
- `NoContext(3)` at lines 77298..77299 occurs during teardown, after the
  summary; four analogous ctx-2 errors follow. Those errors do not establish
  missing context creation during registration/export/flip.

**READ**, production control flow: `sce_hid_app_focus()` snapshots
`domain->focus[1][3]` in the exact jail. `dce_policy()` compares its IDs with
primary PIDs of active, registered title-profile ports; absent a match it
keeps the existing system preference for output 1. It sends the policy
before ordinary and completed-EOP flips. This strict policy, including
ShellUI/compositor fallback and exact-jail isolation, is unchanged.

### CPU-only context ownership and teardown

**READ**, DCE already calls the shared `orbis_gpu_context()` at VideoOut
open. It emits protocol CTX_CREATE without opening a GC file or executing a
GC submit. CPU MAP publication and ordinary FLIP use that same context;
no Sony GC execution context is required. Later GC activity reuses the
existing protocol context rather than replacing its mappings.

The actual lifetime defect is in late fd cleanup. Process-image detach
calls `orbis_gc_detach()`: it disables DCE, revokes exports, destroys the
runtime context and clears the image's context ID. The old
`orbis_dce_live_close()` subsequently sent VIDEOOUT_UNREGISTER for each
retained buffer, even after that context had been destroyed. **INFERRED
from this call order and the run's late error pairs:** these stale requests
explain ctx 3's two NoContext errors and ctx 2's four. The old error log
omits command type, so the recorded request types cannot be independently
reconstructed.

DCE now marks image-owned ports `context_retired` at detach. A later fd
close releases the retained port/image metadata without sending another
unregister or revocation. An ordinary close, including an inactive port
whose context has not retired, still unregisters and revokes. Existing
quarantine, transport-epoch failure and VM retirement rules remain intact.
The backend's request-error diagnostic now includes `request_type` so a
future failure identifies its exact protocol operation.

### Diagnostics for the next owner-run observation

The kernel prints these records to its console/klog using `printf`:

- `opgpu: hid-focus`: monotonic `time_us`, caller PID, jail ID, selector,
  application byte, nested-copy validity, count and all **count-bounded IDs
  (up to four)**, error, outer-validity flag, request number and cumulative
  suppression count. Unused slots are zero, not transport padding. Rejected
  requests are accounted too; failed copies and access rejection are marked
  rather than dereferencing unavailable data. IDs retain the received
  namespace; the logger does not resolve or reinterpret them as app IDs.
- `opgpu: videoout-policy`: monotonic `time_us`, caller PID, jail ID,
  complete outgoing policy fields, the exact application-selector-3 snapshot,
  registered title-candidate count, transport result, per-port request
  number and cumulative suppression count. `error=0` means the transport
  accepted that policy; it does not assert title focus or pixel observation.

These diagnostics have **no lifetime record cap** and do not consume DTrace
budgets or the unsupported-command logger's budget. FreeBSD `ppsratecheck`
limits focus logging to **16 records/second globally**, and policy logging
to **four/second per port**. Every request increments its counter; excess
records are suppressed, with the cumulative loss shown on the next emitted
record. Logging resumes after the rate window, even after arbitrarily many
requests. These are rate-limited diagnostics, not a lossless event archive.
Focus storage/authorization, ABI return values, selection, flip completion
and ShellUI drawing remain unchanged.

### Validation and build artifacts

The production-code HID harness tests complete four-ID lists, selector and
application separation, errors, suppression accounting and recovery after
more requests than the per-second budget. The DCE harness now compiles the
**production context-creation function**: a CPU-only process starts with
context zero, handles a failed create without publishing a port, creates a
context on DCE open, registers and flips without a GC submit, then reuses
that context. It reproduces image detach before fd destruction and checks
that no stale unregister/revoke is sent. It also checks ordinary inactive
close cleanup, strict focus ordering/isolation/compositor selection and the
exact logged forwarding payload, including a transport error. ASan/UBSan
are enabled for these harnesses.

The runtime CPU scanout regression now sends CTX_CREATE and MAP through the
wire decoder, then reads CPU-written pixels and switches strict policies
with **zero GC submits**. The full release runtime suite passes **183 tests**
(107 existing opt-in cases ignored). Release all-target Clippy completes
with existing warnings; changed Rust formatting and `git diff --check` pass.
The complete Orbis host suite passes **933 tests, 10 skipped** (923 executed),
and the final expanded DCE harness also passes its separate rerun. Contracts
check passes.

`MAKEOBJDIRPREFIX=/private/tmp/s28-scan-r1-fix-check tools/check.sh kernel`
was attempted and exits **1** at pins, before the build. Patch verification
uses `git apply --cached`, which tries to create temporary object backing
files in the shared, read-only FreeBSD checkout; it reports `Operation not
permitted`. No pins, patches or FreeBSD sources were changed. Gate log:
`/private/tmp/s28-scan-r1-fix-check/check/20261031-195830/pins.log`;
top-level log `/private/tmp/s28-scan-r1-fix-kernel.log`.

Both current guest modules were successfully compiled/linked with the
existing read-only helper and pinned installed headers/flags:

```sh
python3 tests/vhost/build_nodraw.py --out /private/tmp/s28-scan-r1-fix-modules
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
```

| Artifact | Path | SHA-256 |
| --- | --- | --- |
| Personality module | `/private/tmp/s28-scan-r1-fix-modules/orbis/orbis.ko` | `c49c2ebb28b38cf4ce097cc37344d21772786565a2b80b0de47f69b25d8779ac` |
| Transport module | `/private/tmp/s28-scan-r1-fix-modules/opgpu/opgpu.ko` | `faf9687224836107379f9bd3c23c41e23f3fb2971a7a3aa8fc12eaab13741559` |
| Release backend | `graphics/runtime/target/release/opgpu` in this worktree | `10941ece081dd30e5d0fa9e2dcdbc114706590cd5b9a89a473390cf2eb03f821` |

These module builds do not constitute a full kernel rebuild or a passing
`tools/check.sh kernel` gate. Validation logs use prefix
`/private/tmp/s28-scan-r1-fix-` with suffixes `dce.log`, `hid.log`,
`runtime.log`, `clippy.log`, `contracts.log`, `modules.log`, `backend.log`
and `orbis.log`.

Beads `bd prime`, `bd search S28` and `bd update op-hdt.16 --claim` were
attempted. The shared database's Dolt LOCK/workspace gate remains outside
the writable sandbox (`operation not permitted`); no status, close or sync
operation succeeded. The focus-input question remains open for the owner's
next observation with these diagnostics.


## scan2: explicit ShellUI focus return, not a compositor override (2026-10-31)

**MEASURED** from the owner's existing run, without another S24/VM run:
`/Volumes/Dane/orbkit-dev/private/s28-scan-r2/runs/scan2` and its
`../../frames/frames.jsonl`. The important identity correction is:

| Process | PID | Application | VideoOut |
| --- | --- | --- | --- |
| Authored menu title | **24106 / 0x5e2a** | TMPS10070, app ID 0x60001306 | ctx 3, output 0 |
| System compositor | **2290** | GnmCompositor | ctx 2, output 1 |
| Newly started ShellUI | **24485 / 0x5fa5** | **NPXS20001**, app ID 0x60001401 | uses the system composition path |

`terminal.txt:6209..6221` identifies the title's process and app ID.
`terminal.txt:6326..6337` identifies **24485 as NPXS20001**, including its
source executable path and SCE_LNC_APP_TYPE_SHELL_UI launch context. Thus
`ids=[24485,0,0,0]` is focus **back to ShellUI**, not continued title focus.
No PID/process-group or application-ID conversion is involved.

### Exact switching evidence

1. `console.log:7952`: at **619604590 us**, SysCore's request 101 is
   selector **3**, **application=1**, count 1, ID **24106**, error 0.
2. At **622834636 us**, `console.log:8018` forwards selected **(3,0)**
   for the first title flip. The backend records `Some((3, 0))` at
   `opgpu-backend.log:46908`.
3. `console.log:8057..8067` contains compositor-origin policies at
   **627284509..627555338 us**, caller **2290**, ctx **2**, still selecting
   **(3,0)** with ID **24106** and one title candidate. Continued compositor
   flips therefore do **not** steal presentation.
4. Process-only focus updates (`application=0`, selectors 3/1/0), including
   empty lists at **626915163..627455649 us**, leave application focus on
   the title. Both title and compositor policies continue selecting ctx 3.
   `application=0` selects the independent process-focus namespace; it is
   not interpreted as "no application".
5. `console.log:8080`: at **628395935 us**, SysCore explicitly sends
   request **120**, selector **3**, **application=1**, ID **24485**, error 0.
   Requests 121..123 update process-focus selectors to that same ShellUI
   PID. Later repeated process-focus requests retain it.
6. `console.log:8091`: the **title itself**, caller **24106**, forwards
   ID **24485** and selected **(2,1)** at **628915601 us**. The compositor
   forwards the same selection at **628945590 us** (`console.log:8092`).
   The backend records the return at `opgpu-backend.log:47152` and retains
   it because application focus has actually returned to ShellUI.

One policy logged at `console.log:8090` still shows the title snapshot after
request 120's timestamp. This is a snapshot already taken before a transport
wait: the diagnostic timestamp is collected **after** the policy send returns.
The next flip sees the new list. It is not evidence of persistent stale state.
Across all logged policies, there are **no** records with one title candidate,
ID **24106**, but selected **(2,1)**.

The manifest contains two ctx-3 frame records,
`frame-000178.ppm` and `frame-000179.ppm`, 319 ctx-2 frames and seven ctx-1
frames. This agrees with a short title-focus interval followed by a real
ShellUI-focus interval. No new pixel observation is claimed.

### Result and changes

The requested invariant already holds in this run: **while application
selector 3 names the title's actual primary PID, every caller selects its
registered port; an explicit return to ShellUI restores composition.**
Changing arbitration to retain the title after request 120 would override
the strict HID policy and break the requested return-to-ShellUI behavior.
No selection rule, authorization, focus storage or protocol behavior was
changed; there is no evidence-supported scanout policy correction to make.

The upstream reason the focus returns is visible at the service level:
`terminal.txt:6263..6326` reports a Mono/native SIGSEGV, loss of the old
ShellUI PID **2589 / 0xa1d** and its application, followed by the NPXS20001
launch. **INFERRED**: the ShellUI restart causes SysCore's explicit focus
return. The underlying ShellUI crash remains a separate issue; its root
cause is not established by these scanout records.

Policy diagnostics now add **owner_pid**, **selected_pid** and **source**
(`focused-title` or `system-fallback`). These are derived from the same
candidate loop and do not alter its result. For this sequence they distinguish
owner/compositor **2290**, focused/selected title **24106**, and the
focused ShellUI **24485**, whose system output belongs to compositor 2290.
Existing rate limits and suppression counters are retained.

### Regression coverage and builds

The DCE ASan/UBSan harness now compiles both the **production HID focus setter
branch** and **production application-focus snapshot**, replacing its old
focus getter mock. A sequence using the scan2 PIDs exercises title registration
before focus, explicit focus to the title, 20 interleaved compositor/title
flip pairs, independent process-focus clears and ShellUI updates on selectors
3/1/0, unrelated application selectors 1/0, system buffer re-registration,
explicit application-focus return to ShellUI, 20 further interleaved flip
pairs, and refocus to the title. It asserts forwarded selection and the new
PID/reason diagnostics. **The sequence passed against the original selection
logic before the diagnostic additions**, so it is not claimed as a formerly
failing policy regression.

The runtime presenter test additionally sends compositor-origin policy and
flip commands while the title is selected, re-registers the system surface,
checks that selection remains on the title, then explicitly restores system
focus and confirms title flips cannot replace the system sample. All flips
retain successful completion and the CPU-only path uses no GC submits.

Release runtime tests pass **183**, with **107** existing opt-in cases
ignored. The complete Orbis host suite passes **933 tests, 10 skipped**
(923 executed). Contracts check passes; release all-target Clippy completes
with existing warnings. Changed Rust formatting and whitespace checks pass. No commit,
push, S24 run, Sony binary inspection, pin/patch/source edit, or
architecture/ADR edit was performed.

Both modules compile/link using the read-only module helper:
`python3 tests/vhost/build_nodraw.py --out /private/tmp/s28-scan2-modules`.
The release backend is built with
`RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu`.

| Artifact | Path | SHA-256 |
| --- | --- | --- |
| Personality module | `/private/tmp/s28-scan2-modules/orbis/orbis.ko` | `703a9c5675cbfd8e87fa0aba512aeef41f38799f33d5c9a6501ac28527e452bb` |
| Transport module | `/private/tmp/s28-scan2-modules/opgpu/opgpu.ko` | `faf9687224836107379f9bd3c23c41e23f3fb2971a7a3aa8fc12eaab13741559` |
| Release backend | `graphics/runtime/target/release/opgpu` in this worktree | `10941ece081dd30e5d0fa9e2dcdbc114706590cd5b9a89a473390cf2eb03f821` |

The backend and transport hashes remain unchanged because their production
behavior is unchanged. Both artifacts were rebuilt successfully.

`MAKEOBJDIRPREFIX=/private/tmp/s28-scan2-check tools/check.sh kernel`
exits **1** at pins, before building: `git apply --cached` cannot create
backing files in the shared read-only FreeBSD checkout (`Operation not
permitted`). Log:
`/private/tmp/s28-scan2-check/check/20261031-203440/pins.log`.
The module helper's successful compile/link does not claim a successful
full kernel gate. Validation logs use `/private/tmp/s28-scan2-` with
suffixes `dce.log`, `runtime.log`, `orbis.log`, `contracts.log`, `clippy.log`,
`modules.log`, `backend.log`, and `kernel.log`.

Beads `bd prime` and `bd update op-hdt.16 --claim` were attempted; the shared
Dolt LOCK/workspace gate still reports `operation not permitted`. No bead
was closed or synchronized. A follow-up on the ShellUI crash/restart is
required to explain why the services return focus, rather than changing
scanout to disregard that return.

## Supervisor validation (2026-10-31)

The sandbox-limited checks above are superseded by the supervisor's runs:

- **MEASURED:** the full gate on this branch, `tools/check.sh all` with the
  11.00 firmware and the kit title required, passes all stages (pins,
  contracts, build, mkimage, smoke, orbis) with **321** Orbis checks
  (`obj/check/20261031-203758`).
- **MEASURED:** S24 scan2 (`/Volumes/Dane/orbkit-dev/private/s28-scan-r2`,
  outside the repository) records two frames for ctx 3, the authored
  TMPS10070 title. `frame-000178.ppm` shows the title's own menu in its
  1280×720 CPU-written buffer; every pixel is nonzero. The policy selected
  the title while selector 3 named PID 24106, then returned to ShellUI
  composition on SysCore's explicit focus to the restarted ShellUI.
- The ShellUI crash that causes the focus return is filed as op-hdt.30. The
  focus-based selection rules above stay ASSUMED; the retail display policy
  is proper path op-xe1.21.
