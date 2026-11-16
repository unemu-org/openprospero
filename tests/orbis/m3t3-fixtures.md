# S32 M3t-3 packet F handoff

Packet H integration supersedes this handoff's public-fork assumption and
local-SDK blocker below. The title library has no public fork wrapper; the
public rung now calls its measured syscall2 stub using an image-bound private
orbdata plan, imports only real title APIs, and labels callback dispatch
NOT EXERCISED. See [H's finding, limits and exact V commands](m3t3/README.md).
The original F delivery record below remains historical.

2026-11-07. Authored fixtures and host validation only. No kernel/runtime/guest
build, VM, original-library execution, or live acceptance was performed. No
Sony binary, bytes, addresses, disassembly, or retail kernel was read or copied.
No commits, pushes, pin/base-patch edits, architecture/ADR edits, or Beads
closures were made. The frozen Q ledger and the slice design were read in full;
the supplied C1–C7 resolutions apply.

The implementation is confined to `tests/orbis`: `xlate_fork*` images, the
fixture contract and tests, `build.py`, and two additive changes to the original
`thread_suspend.c`. Kernel tickets, runtime adapters, trace decoding, and the
live runner remain with K/N/R/E/H/U/V.

## Delivered behavior

| Image / arguments | Assertions |
|---|---|
| `xlate_fork_exact` | Raw fork return RAX/RDX/CF; all other GPRs, defined flags, stack, selectors; x87 payload/tags/control/status, MXCSR, all XMM/YMM when AVX exists; FS/GS loads and independent child mutation; PID/PPID |
| `xlate_fork_exact native` | Same artifact, native calibration; explicitly records ES-clear latent x87 retention/loss. Translated invocation omits this argument and requires exact FNSTENV retention |
| `xlate_fork_resources` | COW/private and retained shared memory; copying fork; rfork `0x14` and `0x1010`, shared pipe description and independent/empty descriptor tables; malformed flags EINVAL/no child |
| `xlate_fork_resources busy` | Live selected dmem and pool reservation each refuse all three copying routes with EBUSY/no child; allocations released |
| `xlate_fork_resources refusals` | Translated-only vfork refuses with ENOSYS/no child (legacy `shared-vm-refused` marker). M3t-4 now implements valid RFMEM shapes; `xlate_rfork_mem` owns their positive proof. An assembly child branch exits before any shared-stack return if vfork refusal breaks |
| `xlate_fork_peers` | Indefinite read remains active across fork and completes once; syscall-free running peer resumes; held632 snapshot identical before/after copy and after real completion, remains held until633; secondary caller retains its own guest stack/TLS; known sibling TIDs absent in child |
| `xlate_fork_signals` | Blocked/pending parent versus empty child; inherited actions/mask, independent ignore mutation; fork inside guest altstack handler, both frames return via guest417; NODEFER and RESETHAND; SIGCHLD IGN and NOCLDWAIT auto-reap |
| `xlate_fork_exec` | ENOENT/EFAULT/invalid-file ENOEXEC preserve PID/TID and old memory; exec to native FreeBSD, explicitly translated Sony, explicitly native Sony oracle; signal death status9; twelve fork/failed-exec rounds and fresh thread/mapping on both sides |
| `xlate_fork_exec unselected` | With exec_strict=1, unselected Sony destination fails closed ENOEXEC; old image usable |
| `xlate_fork_exec missing-translator` | E/H configure unavailable translator for the selected destination: precommit ENOEXEC and old-image usability |
| `xlate_fork_exec postcommit` | E/H inject a real translator failure after VM replacement: native SIGABRT with optional native core-status bit; a returned errno or ordinary helper entry fails |
| `xlate_fork_exec child-rebuild-failure` | R/H inject actual child reconstruction failure, REPORT CHILD_REBUILD then native exit70; default SIGCHLD, real PID, ordinary wait/reap. An uninjected child exits93 and fails |
| `xlate_fork_public` | Original public guest fork wrapper and two atfork registrations; reverse prepare, forward parent/child; allocator calls in callbacks; twelve rounds; renewed public pthread, fresh TLS and allocation after each fork |

The entry helpers are `xlate_fork_native` (FreeBSD ELF),
`xlate_fork_translated` (Sony selected translated), `xlate_fork_oracle` (Sony
explicit native oracle), and `xlate_fork_unselected` (Sony deny fixture).
`xlate_fork_invalid` is an authored plain-text invalid executable.

The original full/lifecycle selectors and every assertion, error expectation,
wait family, and repetition remain. Fork while held now additionally compares
all 1280 frozen634 bytes across fork. `exec-done` adds a symbolic new-entry
marker. That marker alone cannot prove translated execution. The historical
M3t-2 `core` selector still identifies its excluded lifecycle dependency; it is
not the M3t-3 full-suite route.

## Integration contracts

`m3t3_fixtures.py` is the F/H contract: cells, arguments, source inventory,
required profiles, original obligations, explicit destinations, unavailable
upstream interfaces, and external proof. `parse_marker()` accepts only the
fixture stream `M3T3 1 fixture <cell> <phase>`. It verifies syntax, never a live
verdict. Guest state and addresses are never printed. Cross-process identity,
execution-path evidence, actual417, and causality must come from H's observer.

`build_m3t3_fork_fixtures()` is wired into `build.py`. It excludes the assembly
support from standalone discovery, retains fence rejection, checks native/Sony
personality and executable entry, LOAD extents/alignment, writable/executable
page separation and non-executable stack, and retains the public converter's
linked LOAD/BSS coverage check. The public support excludes raw thread stacks
to avoid introducing a large BSS alignment gap into the SDK conversion.

The build emits `m3t3-fixtures.json` and the matching `payloads.json` member.
It binds authored source, ABI header, recipe, SDK import metadata and artifact
hashes. Entries are `BUILT_NOT_RUN` or `BLOCKED`, never PASS. Its destination
plan is **requested configuration**, not installed kernel policy: E/H must
apply the explicit per-image choices and bind the selected mode to each image.
For native calibration, explicitly select raw Sony artifacts as NATIVE_ORACLE
and record that separate leg. The translated matrix uses TRANSLATED, including
`thread_suspend` and its self-exec helpers. `process_signal_native` and
`thread_suspend_debug_native` remain native FreeBSD. The unselected image must
be denied under explicit `debug.sce_xlate.exec_strict=1`; the runner saves and
restores that knob. Missing artifact hashes must never authorize fallback execution.

H must run raw fixtures before the public rung and then the full unchanged
original suite. Existing original coverage includes five kill kinds × three
repetitions, four terminal actions × eight wait families, all three debugger
pending632 actions, twelve lifecycle stress children, and exact foreign-TID
ESRCH. Announced stages are not proof of kernel wait enrollment. The read
fixture uses labeled actual634 entry to establish its read precondition; its
temporary stop is released before the unheld-read leg. The held leg retains
one request throughout fork/completion until633. H must bind that identity.

K/N own child translated/bootstrap status, guest altstack/mask inheritance and
fresh token/cursor state before userret. R owns the named runtime adapter for
shutdown/join and reserved source identities, plus the real child-rebuild
fault injection. E/H own timed missing-translator/postcommit configuration.
No fixture synthesizes those engine failures, joins, disposal events, tickets,
or native child creation. ABORT_REQUEST and FINISH_ROLLBACK proof must show
parent rebuild/rebinding between revocation and gate release. These fixtures
do not reopen any C1–C7 resolution.

The outer native reaper/watchdog must own every descendant and all cleanup.
`ff_wait` has a bounded WNOHANG loop and rejects timeout/wrong status, but is
not a cleanup broker. H must treat watchdog or cleanup failure as FAIL. Never
depend on a translated child successfully handling a signal or forking a
helper to enforce cleanup.

## Validation and evidence limits

Python **3.14.7 first on PATH**:

```sh
python3 -m unittest -v test_m3t3_fixtures test_m3t2_fixtures \
  test_m3t1_fixtures test_m3t2_observer test_xi_decode
```

Run from `tests/orbis`. The shell selected Xcode Python3.9 when changing into
that directory despite root-worktree PATH inspection; the successful run
explicitly prepended the installed Python3.14 directory to PATH. All **62
tests passed** under Python3.14.7. Checks include C syntax-only checks targeting
FreeBSD, assembly parsing without object output, sanitized host execution of
register/FP/wait predicates and public callback logic, metadata/layout negative
mutations, mocked build recipes, and M3t-1/M3t-2/decoder regressions. No guest
link/build was run. No Rust file/crate was touched; no Cargo test is applicable.

All native/interpreter/compiled live cells remain **NOT EXERCISED**. In
particular, no running/REP/chain/region/helper/actual compiler guard witness,
host libthr/jemalloc witness, zero-owner/disposal witness, renewed compilation,
real native fork/exec/wait status, phase-specific kill, resource-bound
measurement, or original full-suite live pass is claimed. Upstream
At pin `5a04b74`, `Vm::shutdown` (xj-ir6.3) and
`new_vcpu_with_source_id` / allocator snapshot and seed (xj-ir6.20) are wired
through R's real adapter. Shutdown/join, reset, secondary-caller identity and
future-thread allocation cells are **required**, without a pin exemption.
Their live witnesses remain **NOT EXERCISED** until measured.

The public-library rung is **BLOCKED**. Read-only inspection of the local open
SDK's `nids/libkernel.yaml` and `nids/libSceLibcInternal.yaml` found
`pthread_atfork` but no public `fork` export. This is a statement about those
SDK import declarations, not a claim about original Sony library behavior.
The recipe checks required public imports and records BLOCKED when absent,
removing a stale staged public fixture. It never substitutes raw fork or
manually invokes registered callbacks. With complete import metadata, the
recipe builds the authored source, but private original-library staging and
actual execution still need V validation. Which reviewed public wrapper/stub
mapping is available is an integration question for the supervisor.

`bd prime` and `bd ready` could not access the shared Dolt database:
`openat LOCK: operation not permitted` (the workspace gate is also outside the
writable sandbox). The project/global Beads skill was absent. No task IDs or
claim/status updates were invented; the supervisor must attach this handoff
to the existing packet tracking from a writable session.
