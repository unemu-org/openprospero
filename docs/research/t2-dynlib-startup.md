# T2 — Startup dynlib eligibility: evidence boundary and prepared probe

2026-10-23; op-mol.42; follow-up to [N13](t2-np-alloc.md).
Supervisor authorized investigation and an evidenced generic fix.
**Disposition: measured title discovery difference; no generic kernel fix.**
The userspace consumer rule is established. Two own-observer title runs on
retail and the same binaries in the VM establish the app-local dependency
discovery difference in N26. The exact retail system/SDK eligibility predicate
and ShellCore activation rule remain unestablished. N20–N25 retain the old
observer design and refuted zero-export repair as history. The current
three-phase main-entry title is in N27–N28. Retail run 3 and its same-binary
VM control are compared in N29–N32: the retail title retains NP heap storage
and excludes preloaded NP from 659, while the VM destroys the heap and lists
NP in both APIs. Startup consumes 592, so these are distinct findings. The
generic 659 selector and genuine ShellCore startup remain open; no kernel
or ABI contract semantic change is made.

## N14 — READ: documented model and its limits

Read chapter [04](../architecture/04-loader-dynlib.md),
[S04](s04-dynlib.md), [hardening](harden-dynlib.md),
[module-info](m2-module-info.md), [name correction](t1-module-info-name.md),
[unresolved imports](m2-unresolved-imports.md) and
[ShellCore dependencies](t2-shellcore-deps.md).

The existing decisions put binding/relocation in the kernel and initializer
calls in original libkernel. They do not supply the missing selection
predicate: S04 section 1 explicitly labels **which modules 599 loads**
ASSUMED; section 6's E3 (compare an executable with and without DT_NEEDED)
was described but not implemented. Its flag variants of 608 were also open.
The later missing-file amendment establishes skipping absent retail files,
not selective activation of present Sysmodule-managed dependencies.
The current contract already calls 592/599/608 partial; 599's description
still mentions the earlier DT_SCE_NEEDED_MODULE model although the kernel
now follows DT_NEEDED filenames. That stale description is not a retail
measurement or authority for a new activation policy.

## N15 — MEASURED retail fixtures, with observer limitations

| Existing record and source | What it measures | What it cannot establish |
|---|---|---|
| `dynlib_list.expected`, `dynlib_list.c` | After startup: 592 count 33; NpCommon handle 53 and NpManager handle 82 are present. 608 flags 1 has high TLS/state bits 0x10000 for those modules; executable has 0x20000, libkernel/libc 0x10000. | Which objects were in the earlier startup 592, their start history, or a flags-1/flags-2 difference. |
| `dynlib_loadstart.expected`, `dynlib_loadstart.c` | Raw 594 of Random succeeds, returns handle 413; repeated 594 returns the same handle with refs 1→2; one 595 leaves refs 1. An export works before this experiment calls any initializer. | The experiment has no before-load list or before/after initialization trace. It cannot distinguish first mapping from activation of an existing mapping. |
| `dynlib_dlsym_forms.expected`, `dynlib_dlsym_forms.c` | Plain/NID/suffixed start names fail on the first eight listed handles; plain debug export succeeds on libkernel. No resolved start is invoked. | NpManager is not among those eight handles. These failures do not classify its startup eligibility. |
| `m2_unresolved.app.expected`, `m2_unresolved.c` | After title startup, 592 has 31 modules, including NpCommon and NpManager; lists full segment bases. Title libkernel and title-local Fios/libc stubs are present. | A system-process startup list or the time these modules became visible. |

**Important measurement ambiguity:** `dynlib_list.c` and
`dynlib_loadstart.c` print zero for a null `init_proc`, and also print zero
for a nonnull initializer equal to segment 0's base. Thus **`init +0x0`
does not mean suppressed initialization**. READ of the matching userspace
images confirms DT_INIT at image offset zero for NpManager, NpCommon,
Random and Sysmodule. The new observer records raw pointers and null flags.

These records are separate experiments, without a same-process phase
history tying handle 196 in the list record to handle 413 in the load
record. Their different Random handles do not prove either new-instance
or same-instance behavior. Reference-count observations constrain ordinary
repeated raw loads; they do not measure a deferred-to-active transition.
Do not equate a late 592 snapshot with its startup instance, or interpret
the full TLS/state word as only a TLS index.

## N16 — READ: original libkernel and Sysmodule consumers

K_sys/M/H identities and SHA-256 are those in N1/N10 of the allocator note.
All addresses below are image-relative; original userspace only was read.

| K_sys location | Established consumer behavior |
|---|---|
| +0x2a438 → +0x2bb30; +0x2bb57, +0x2bbe1 | Obtain startup 592, then 608(handle, 1) for every returned handle, and construct a userspace record. No module/import-attribute selection occurs in this construction. |
| +0x2bdc3…+0x2be95 | Copy the handle, low TLS index, init/fini, segments and refs. 608 word +0x10c bits 16/17 become user-record +0x70 bits 2/4. They are separate from the initialized bit 0. |
| +0x2b048…+0x2b086 | The dependency-init loop skips handles −1/0 and records with initialized bit 0 already set. It does **not** test those two copied high state bits or refs to suppress this loop's initializer. |
| +0x2c640…+0x2c665 | Obtain the init address from the saved 608 data when segments are present; otherwise request 649 index 1. Returning a null 608 init with a valid segment count is not a generic deferred-start mechanism: the loop calls the selected address. |
| +0x2b01b…+0x2b031 | Call selected init with size 0, null arguments and the looked-up module-start pointer; mark initialized without checking its result. N11 measured this path for NpManager in our VM. |
| +0x2c716, +0x2c7c8…+0x2c7d5 | Later LoadStart calls 594 with path/flags/output/zero, then looks up the **returned handle** in its cache. An already-known handle only increments the local reference count and returns. It does not reconsider the requested mode, earlier init failure, 608 state bits or initialized bit. |
| +0x2c8f0…+0x2ca96; +0x2bfe0; +0x2cb3f…+0x2ccce | For a new cache record, validate module parameters through 649 index 8, obtain 608/649 initializer metadata, require refs == 1 and a nonnull init before invoking it with the caller's original size/pointer. Negative init has a distinct SDK-dependent unwind. |

Consequently, **a first explicit start requires a handle not already known
to libkernel at that point**, with the new-record/refcount/initializer
prerequisites above. This does not yet tell us whether retail avoids the
early cache entry by discovery/list visibility, returns another instance
handle later, or has an intervening genuine unload/start history. Merely
zeroing an init pointer or changing 608's high bits does not implement the
required transition. Nor can 649 supply the absent original argument word.

Sysmodule +0xc30 → +0x2c70 is a real preloader with SDK/process/preload
conditions and table traversal (+0x2e09 onward); it is not an initializer
policy inferred from a filename. Its generic load helper +0x1530 forwards
arguments to LoadStartModuleForSysmodule. N10/N11 establish H's explicit
size-4/mode-1 request and its forwarding. The consumer code does not reveal
the hidden retail kernel object/list policy. A different preloading or
genuine service history must remain an alternative to list filtering.

## N17 — READ: dynamic-attribute comparison

Parsed PT_DYNAMIC and PT_SCE_DYNLIBDATA directly from the same 11.00
userspace dump; preserved duplicate tags when counting. No decompilation,
disassembly or Sony bytes are stored here.

| Image/sample | DT_NEEDED count | DT_SCE_IMPORT_LIB_ATTR count/low value |
|---|---:|---|
| ShellCore | 47 | 58 / all 0x9 |
| SysCore | 21 | 23 / all 0x9 |
| GnmCompositor; orbis_audiod | 9; 14 | 9; 14 / all 0x9 |
| SceVdecProxy; SceVencProxy | 4; 2 | 4; 2 / all 0x9 |
| coredump; fs_cleaner; gpudump; orbis_setip | 13; 2; 6; 7 | 13; 2; 6; 7 / all 0x9 |
| K_sys; Sysmodule; NpManager; NpCommon; Rtc | 2; 2; 14; 12; 2 | 2; 2; 15; 12; 2 / all 0x9 |

Every sampled image has one DT_SCE_MODULE_ATTR entry: own module ID 0,
attribute zero. ShellCore's NpManager needed-module row has local ID 14,
version 1.1; its import-library row has local ID 15, version 1. Its
import-library attribute is 0x9, just like libc/libkernel and the other
libraries. Module/library IDs and versions are not a deferred-start mask.
No additional per-import-module attribute tag distinguishes NpManager in
this dynamic table. The module's own attribute is not an importer flag.
This comparison cannot establish that other profiles/metadata never
affect loading, or that a uniform bit has no meaning; it establishes that
**no measured selector between these imports has been found**.

The fresh count of 58 ShellCore import-attribute tags supersedes the count
of 60 quoted in the older dependency note for this same SHA-256. The
conclusion of uniform 0x9 values is unchanged. Images newly named above
are only userspace executables under `system/sys`, not the retail kernel.

## N18 — READ: our kernel, and STOP

`sce_dynlib_sys.c:sce_load_graph/sce_load_needed` recursively processes
DT_NEEDED filenames on 599 and 594; `sce_get_list` returns every live
mapped object for both 592 and 659. 608 fills the same metadata for every
flag and does not supply high state bits. 594 reuses an already loaded
path and increments refs. `sce_dynlib.c:sce_parse_dynamic` decodes needed
module/import names, IDs and versions, but does not apply the attribute
tags as an activation policy.

A **592-only filter would be insufficient even as a hypothetical repair**:
with our existing same-path 594 reuse, a previously mapped object at refs 1
becomes refs 2. Even if libkernel had not cached it, N16's new-record path
then skips the initializer. The first-start reference transition and
ownership semantics need evidence alongside list visibility.

There are real differences from measured metadata (notably the high 608
bits and the partly unestablished 592/659 distinction), but the original
consumer does not make those bits an init skip. The measurements do not
support a mask, a path exclusion, an eligible-object subset, or a
relocation-only/first-start reference transition. Implementing any of
those now would assert the missing mechanism rather than repair an
evidenced wrong answer. The VM can test an implementation but cannot
establish which of these retail alternatives is correct.

**STOP before a kernel/contract semantic change.** No module-specific
exception, injected mode, patched state, synthetic endpoint, new budget
or generic mechanism was added. The earlier N8 proposed architecture
constraint remains conditional; no architecture/ADR amendment is made.

## N19 — Prepared read-only probe and validation

The [collector](../../tests/experiments/t2_dynlib_startup.c) and
[phase/outcome protocol](../../tests/experiments/t2_dynlib_startup.md)
specify the smallest missing same-process observations: startup 592 input,
pre-explicit-load state, and the natural load's returned handle/first-start
result. Outcomes distinguish discovery/list visibility, new instances,
earlier initialization and a genuine successful ordinary NP start.

**Execution-context limit:** existing late payloads do not reach the first
boundary, and their queries cannot target ShellCore by PID. The collector
does not supply an injection/attach facility. A separately reviewed phase
observer in the relevant process is required; otherwise the measurement
remains unavailable. An own-module fixture can calibrate ordinary startup
but does not establish ShellCore's system profile. No probe was executed,
no expected output was invented and no console was contacted.

Recommendation: obtain that same-process boundary/call trace before
choosing a list or reference-lifetime mechanism. If the necessary read-only
phase observer is unavailable, retain STOP; a late payload cannot settle
this question. The protocol gives the meaning of each observed alternative.

Validation in this follow-up (logs and objects under
`/private/tmp/op-np-alloc/n13/`):

- Collector compiled, **not executed**, with Clang targeting FreeBSD x86-64,
  `-ffreestanding -fno-stack-protector -std=c11 -Wall -Wextra -Werror`, using
  the existing external ps4abi header. Both default late phase and phase 1
  compile. `llvm-nm` confirms its only defined external is `ps4abi_main`.
- `PYTHONDONTWRITEBYTECODE=1 python3 tools/contracts/contracts.py check`:
  PASS, **365 syscalls, 34 structs**, pinned inputs.
- Contract host discovery with `PYTHONPATH=tools/contracts`: **112 PASS**.
- Orbis host discovery with `PYTHONPATH=tools/contracts:tests/orbis`:
  **503 tests, 4 skipped, 2 failures and 2 errors**. Console stale-pair and
  VNET oracle subprocesses exceeded 15 seconds; jail restart/unmount and
  stuck-unmount helper timing checks failed. Existing ResourceWarnings
  also occurred. This run is **not** a passing host gate.
- Reran those four cases alone: VNET and stuck-unmount passed; console
  `test_permanent_stale_pair_and_existing_aliases_fail_closed` again
  exceeded 15 seconds; jail
  `test_restart_retries_root_after_jail_delisting_until_vnet_releases_vnode`
  again returned the unmount-timeout status 124. These unchanged helpers
  and their tests were not edited to hide a timing failure.
- Focused loader checks with `python3 -m unittest -v test_sce_dynlib_log
  test_sce_dynlib_paths test_sce_module_info test_sce_image`: **55 tests,
  PASS with 1 skip**. The skip requires `M2_FIXTURE_DIR` after building
  the own bootdep guest fixtures; it is not retail activation coverage.
- `git diff --check`, and explicit final-newline, trailing-whitespace and
  relative-link checks on all four changed/new files: PASS.

Only research notes and the prepared observer/protocol changed. No kernel,
policy, ABI contract, architecture, ADR or gate-test expectation changed;
no new activation model or guest regression is asserted. No VM was run in
this follow-up, and no full dynlib VM gate/S24 success is claimed. Changes
remain uncommitted; issue updates and eventual console observation, generic
repair, own-module regressions and full integration remain with the
supervisor.

## N20 — Owner-authorized own-title calibration

The owner selected an **own-module/title fixture**, rather than attempting
to inject the previous observer into ShellCore. Sources and complete build,
VM, local PKG, supervisor console/record commands and outcome table are in
[tests/experiments/np-startup/README.md](../../tests/experiments/np-startup/README.md).
The dedicated title is TMPS10055; it shares the existing experiment-host
logger/formatter, kit toolchain/CRT and packaging tools. It does not replace
the normal TMPS10054 experiment host.

**Own implementation:** the eboot has real, uncalled import references to
NpManager and NpCommon. Its first declared dependency is our own freestanding
observer, which captures only to its own BSS. The SDK converter reordered
that dependency, so the build explicitly orders only our own title's two
dependency-tag tables, retaining their encoded IDs and all imports/code.
The existing orbsdk SELF writer wraps the result; the final build verifier
requires the first dependency, real NP imports, an observer initializer and
no observer dependencies. No Sony image or kernel behavior is changed.

The early buffer records the observer's actual caller/arguments. **READ**
of the original 11.00 title `libkernel.sprx` establishes K+0x2a4b5 as the
return from its startup init call. The fixture labels that context verified
only for the matching title-libkernel base/caller and zero/null arguments.
It separately checks observed order relative to the NP targets. This is a
point **inside** the loop, not the previously requested pre-first-592 point.

It then captures first main entry, an immediate pre-load baseline after
logger setup, and the immediate post-load state. It queries both lists,
608 flags 1/2, 649 and 591; raw pointers have explicit null flags. It reads
only bounded NP userspace scalar fields after matching 11.00 export anchors
and checking readable segment bounds. The NpCommon architecture word/heap
and NpManager mode word are not a generic module-initialized flag. Nothing
obtained from the queries is executed. Our linked observer export is ours.

**API choice:** the SDK's ordinary title header exposes the argument-free
`sceSysmoduleLoadModuleInternal(uint32_t id)` form; NpManager's ID is
`0x8000000d`. There is no public 16-bit module-enum ID for NpManager in that
SDK table. The fixture calls this SDK-exposed internal-name export once.
READ of original Sysmodule shows size 0/null arguments on the actual
LoadStartModuleForSysmodule path, if Sysmodule's own bookkeeping reaches it.
It does not call WithArg or supply ShellCore's mode 1. The WithArg export's
existence does not establish a supported title permission/argument contract;
this work neither claims it is inaccessible nor tests it. Retail can reject
the selected argument-free call, and that return is part of the experiment.

Summary records have a fixed enum/boolean grammar; scalar values and
addresses remain in `_private` records. The extractor fails closed on an
unexpected summary field. Whole captures remain outside the repository.
There are no availability/account/login/PSN/settings calls, retries or
unloads. Only original module startup can perform its usual network/IPC
work. Own logging and the standard idle-until-closed behavior are retained.

The standard `title_guest` gate stages/builds this title when
`OP_NP_STARTUP_TITLE=1`; it verifies the staged eboot/observer identity and
selects only this experiment. VM builds do not require PKG signing. The
ordinary gate title remains the default. No console `.expected` output is
invented; the calibration oracle checks bounded observation completeness,
not an assumed retail activation outcome.

## N21 — MEASURED VM: final own binary, retail still pending

Private final artifacts: `/private/tmp/op-np-alloc/title/vm4/`.
The existing r42 image reports source stamp **14e7255**; it ran in snapshot
mode, eight CPUs/4 GiB, isolated Sony jail/VNET, real **title** libkernel.
No kernel/image rebuild or console connection occurred. The title's final
eboot SHA-256 is
`9dab689c987a13a5c08f2c66b4808e24de7f058539847911bf4d3398911d2a08`;
the own observer SHA-256 is
`94ef9c973e2537c030766cc980cf878e014f111541d8856a6e5dc9724d5c4763`.
These are also in the staged manifest and VM `identity.json`. Packaging
the same staged pair without relinking preserves the comparison binary.

The final run completed all four bounded phases and the standard done/end
markers, remained alive until cleanup, left no eboot process, and shut down.
The observation-completeness oracle passes. The value-free result is:

| Observation | VM result |
|---|---|
| Own initializer and context | Once; the original title startup-loop caller is verified; observer precedes the NP targets. |
| Early 592 and 659 | Both NP targets are present with readable validated state; neither has a global heap at this early point. |
| Main entry | References have increased since the early capture. NpCommon is in the failed-cleanup architecture state, with no backing or mspace handle; NpManager remains in its default mode. |
| Immediate pre-load baseline | Same observed NP state as main entry. |
| Argument-free SDK-exposed load | Returns success. |
| Immediate post-load | Same handles/bases/references/validated NP state as the pre-load baseline. No observable first-start transition. |

This supports the existing VM lifetime diagnosis in an **own title**. It
does not prove that the explicit call never invoked a callback: observation
is indirect, and Sysmodule may short-circuit a module it already knows.
Retail comparison is required before choosing a generic activation rule.
It cannot substitute for ShellCore's profile or its explicit mode-1 request.

Earlier vm1/vm2 attempts did not calibrate the title: ISO9660 folded module
filename case, and the first attempt also lost reporting through shell
errexit. The runner now transfers a tar to preserve case and always reports
normal title termination. vm3 completed an earlier package-stamp variant;
vm4 is the final binary above. All worker VMs have stopped.

**Local PKG limitation:** payload/PRX/staging build succeeds. The existing
PkgTool.Core fake-package signer fails in this sandbox at AppleCrypto
ephemeral RSA-key import (“The add-in load operation has failed”). No usable
signed PKG is claimed. The README gives the exact existing-tool packaging
command for the supervisor to run in a local environment where signing
works, followed by install/launch/ps4-abi record/download commands. None of
those console commands was executed. The same eboot and PRX must be packaged,
not rebuilt into a different calibration payload.

## N22 — Calibration validation and handoff

The strict title/observer build and final import-order verifier pass. The
focused own-capture, title staging/oracle, dynlib list/path/module-info and
image host checks pass: **82 tests, one skipped**. The own capture test uses
the actual freestanding capture implementation with synthetic metadata and
checks missing anchors, unreadable ranges, duplicate targets and oversized
lists; it executes no queried address. The gate regression exercises both
complete and missing-early-phase logs, and confirms that saved summary output
excludes private fields. The first review caught and corrected a misplaced
calibration-check branch before handoff.

The corrected standard-gate checker also passes when replaying the final
VM serial capture; its extracted safe summary is byte-identical to the
focused runner's summary. This is an oracle replay, not another VM run.
The broad host suite completed **514 tests, four skipped, one failure** in
the unchanged jail lifecycle helper test
`test_stuck_unmount_is_terminated_before_lock_is_released` (a simulated
stuck-unmount action unexpectedly returned success). An earlier 513-test
run of the suite had a different jail-unmount timeout failure, which
passed its focused recheck. These are not claimed as a green full host gate;
no unrelated lifecycle code was changed. Private broad-suite logs are
`all-host-tests-final.log` and `all-host-tests.log` below the artifact root.
The final stuck-unmount failure also reproduces in an isolated one-test
recheck (`jail-final-recheck.log`); it remains a reported host-gate failure.

Contracts check passes (**365 syscalls, 34 structs**); contract host tests
pass (**112 tests**). The checks were:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 tools/contracts/contracts.py check
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tools/contracts -p 'test_*.py'
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tools/contracts:tests/orbis python3 -m unittest \
  test_np_startup test_title test_sce_dynlib_log test_sce_dynlib_paths \
  test_sce_module_info test_sce_image
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tools/contracts:tests/orbis python3 -m unittest \
  discover -s tests/orbis -p 'test_*.py'
git diff --check
```

The runbook's seven shell blocks pass syntax checks without executing console
commands. Its `record` options were checked against the local ps4-abi CLI
source: unlike `run`, `record` has no `--root`; explicit private settings,
working directory and capture paths are provided. Relative links, whitespace,
final staged hashes and the final VM completeness oracle pass. Raw logs and
build/package outputs remain outside the repository under
`/private/tmp/op-np-alloc/title/`.

The supervisor must make PKG signing succeed locally, package **the tested
pair**, install/launch/record the own title on retail using the runbook, and
compare the four phases before selecting an activation rule. A full dynlib
VM gate and S24 re-run are not claimed. The existing S24 supervisor placeholder
is unchanged. No kernel, policy, contract semantics, retail expectations,
architecture or ADR changes are proposed from this still-uncalibrated retail
rule. All changes remain uncommitted; no console was contacted.

## N23 — MEASURED retail failure mapped to our own import

**Correction from the complete second census (N26):** the provider was not
loaded; the zero-valued export was not the cause. The own-address/import
mapping below remains valid.

**MEASURED, owner-provided:** TMPS10055 built under
`/private/tmp/op-np-alloc/title/build-sup` crashed with
`PRX_NOT_RESOLVED_FUNCTION` before any npstart log record. Only the explicitly
supplied `/private/tmp/op-np-alloc-retail/crash-excerpt.txt` was read; no other
console logs were searched or read. The supervisor's same-binary VM observation
at `vm-sup` completed. Its manifest matches `build-sup`: eboot SHA-256
`0099550cf6a629de36d25c0b8e8c3fc4c725a7ea78d83dd80628a75b0b0d4962`,
observer SHA-256
`94ef9c973e2537c030766cc980cf878e014f111541d8856a6e5dc9724d5c4763`.

**READ, our own ELF/OELF and import metadata:** the eboot is mapped at
`0x400000`. Subtracting that base maps the reported branch source
`0x467fa0` to PLT offset `0x67fa0`: **opNpObserverRead**. The return
`0x410ed5` is main's instruction immediately after that call; `0x467bb1`
is the CRT's return from main. Thus main was entered and its first bounded
snapshot ran before the failing call. The logger had not yet opened.
The failing edge is the eboot's import of our observer, not a Sony-module
import and not `sceSysmoduleLoadModuleInternal` (the latter is a distinct
PLT entry and had not been called). No queried address was called.

The PLT slot uses GOT offset `0xa81d8`. Its SCE JMPREL entry is
`R_X86_64_JUMP_SLOT`, symbol index 58, `iN8dae6Ecq8#F#F`; the NID is the
own-name hash of `opNpObserverRead`. Both encoded IDs are 5. The title's
import-library ID 5 names `libOpNpObserver`; needed-module ID 5 names
`libOpNpObserver`. After ordering, the needed-module row IDs are 5,1,2,3,4;
their encoded identities were retained. The observer defines the same NID
as `iN8dae6Ecq8#A#A`, with its own library/module IDs 0 and matching names.
Versions also match. There is no observed NID or encoded name/ID mismatch.
The package's own GP4 contains the correctly cased observer path under
`sce_module/`. This confirms packaging intent, not runtime file discovery.

The original observer's defined global function has **st_value=0**, size
13. Its hash metadata has one bucket, five symbols, and a bounded chain
that reaches the own export at symbol index 2; it is not an obviously absent
hash entry. This structural check does not establish retail's hash algorithm.
The crash excerpt is not a complete module census: it cannot prove that the
observer was mapped or initialized. No such proof is inferred from the
absence of an early log (the observer intentionally logs nothing).

## N24 — REFUTED zero-value export hypothesis

The first partial crash excerpt did not establish whether the observer was
loaded. Treating its zero-valued function export as the leading explanation
was premature. The follow-up moved the own callable export to offset 0x50,
kept the NID/dependency identities unchanged, and passed the VM; **the second
retail run still failed at the same own import**. Its complete census proves
that the observer was not loaded (N26). The zero export was not the cause.
No retail rule rejecting defined zero-valued functions is established, and
no such kernel fix or contract change should be inferred from N23–N25.

The correct separate loader finding is startup **provider discovery**, not
the VM's acceptance of this symbol's value. The earlier Sysmodule permissions
question also remains unmeasured: both crashes occurred before that API call.

## N25 — Historical repair validation, not retail success

The offset-0x50 candidate passed the strict build, 84 focused host tests
(one skipped), 112 contract tests, contracts check and a complete four-phase
VM run at `/private/tmp/op-np-alloc/title/vm-retail-fix`. Its eboot hash was
`494c2c7a8f45273e7cb4c1e2fe1f504f5e867e679e12edf3604a538eeec4f941`;
observer hash was
`d123d97e15d3b6cf77fc77ae22116639d003d5e3288c6c1144782b689168d50b`.
These are historical own-worker artifacts, not the identity of the redesigned
title below or a claim that the supervisor's independently stamped build has
that eboot hash. The supervisor re-tested the nonzero-export design with a
matching VM/retail pair and reproduced the retail failure. **That repair is
refuted.** The zero-export verifier and the observer/order machinery have now
been removed; retaining them as a retail requirement would encode a false
conclusion. Current validation is in N28.

## N26 — MEASURED retail/VM startup discovery difference and preload census

**MEASURED, owner-provided second retail run:** only
`/private/tmp/op-np-alloc-retail/crash-excerpt2.txt` was read for this follow-up;
no other console logs were searched or read. The report names the unresolved
requirement as our module/library `libOpNpObserver`, function NID
`0x88df1d69ee8472af`, matching N23's own import. The complete dynamic-library
list contains **no observer**. Only the SDK `libSceFios2.prx` and `libc.prx`
are present from `/app0/sce_module`; NpCommon, NpManager and the other system
libraries below were already present when the call from main faulted.

**Precise measured difference:** for this ordinary title and its packaged
app-local observer, declaring the observer as a `DT_NEEDED` dependency did
not auto-load it at retail title startup. The same binary in our VM did
load and start `/app0/sce_module/libOpNpObserver.prx` and bind the own import.
READ of our `sce_dynlib_sys.c` explains the VM side: startup discovery walks
`DT_NEEDED` and searches the requester's directory and `sce_module/`, then
system locations, without a measured retail title-eligibility restriction
for the own dependency. Retail's system/SDK preload selection differs from
that general app-local search. This is a **separate loader compatibility
finding**, with no kernel fix in this task. It does not establish a blanket
ban on app-local modules or the exact retail whitelist/predicate: the two
SDK modules are counterexamples to a claim that no app-local PRX can load.
No per-filename exception, Sony-state patch or fabricated mode is justified.

The following is the complete reported order, retaining basenames and
locations in our own words. The randomized system mount prefix, addresses,
fingerprints, identifiers and raw crash text remain outside the repository.
This is a census/order of loaded objects at the fault, **not** a measured
initializer-call timeline or proof that every listed object initialized.

| Report order | Loaded object |
|---|---|
| 1 | `/app0/eboot.bin` |
| 2 | `system/common/lib/libkernel.sprx` |
| 3 | `system/common/lib/libSceLibcInternal.sprx` |
| 4 | `system/common/lib/libSceSysmodule.sprx` |
| 5 | `system/common/lib/libSceDiscMap.sprx` |
| 6 | `/app0/sce_module/libSceFios2.prx` |
| 7 | `/app0/sce_module/libc.prx` |
| 8 | `system/common/lib/libSceNet.sprx` |
| 9 | `system/common/lib/libSceIpmi.sprx` |
| 10 | `system/common/lib/libSceMbus.sprx` |
| 11 | `system/common/lib/libSceRegMgr.sprx` |
| 12 | `system/common/lib/libSceRtc.sprx` |
| 13 | `system/common/lib/libSceAvSetting.sprx` |
| 14 | `system/common/lib/libSceVideoOut.sprx` |
| 15 | `system/common/lib/libSceGnmDriver.sprx` |
| 16 | `system/common/lib/libSceAudioOut.sprx` |
| 17 | `system/common/lib/libSceAudioIn.sprx` |
| 18 | `system/common/lib/libSceAjm.sprx` |
| 19 | `system/common/lib/libScePad.sprx` |
| 20 | `system/common/lib/libSceCamera.sprx` |
| 21 | `system/common/lib/libSceNetCtl.sprx` |
| 22 | `system/common/lib/libSceHttp.sprx` |
| 23 | `system/common/lib/libSceSsl2.sprx` |
| 24 | `system/common/lib/libSceNpCommon.sprx` |
| 25 | `system/common/lib/libSceNpManager.sprx` |
| 26 | `system/common/lib/libSceNpWebApi.sprx` |
| 27 | `system/common/lib/libSceSaveData.sprx` |
| 28 | `system/common/lib/libSceSystemService.sprx` |
| 29 | `system/common/lib/libSceUserService.sprx` |
| 30 | `system/common/lib/libSceCommonDialog.sprx` |
| 31 | `system/common/lib/libSceSysUtil.sprx` |

## N27 — Redesigned main-entry title

The owner replaced the unsupported early-observer design with three eboot
snapshots: **2 first in main**, **4 immediately before the load**, **3
immediately after**. No observer dependency, callable own-module export,
phase 1, early-context claim or dependency-tag reordering remains. The
observer builder, source, memory helpers and order script were removed.
The ordinary kit `ps4_create_eboot` path now builds the title. Real uncalled
NP import references and the exact argument-free
`sceSysmoduleLoadModuleInternal(0x8000000d)` call remain; no WithArg/mode 1,
NP/account/network operation, unload, retry or state mutation was added.

The original bounded NP state reads are retained: 592/659 presence/order,
608 flags 1/2 with references/base/init fields, 649 and 591, validated common
architecture word/backing/mspace handle and manager mode word. A common
`heap present` summary means both pointers are nonzero; it does not test an
allocation. `heap absent` plus the validated N4 cleanup word is labeled
`lifecycle failed_cleanup`. Other absent states, missing anchors, unreadable
ranges or partial pointers cannot establish destruction. Raw numeric values
remain private; summaries use a strict enum/boolean grammar. No queried
address is executed. Snapshots are sequential rather than atomic.

The new build verifier requires exactly the ordinary system dependencies
and their correct encoded NP/Sysmodule identities, and rejects any obsolete
observer dependency or symbol. Staging removes a stale observer from reused
build directories. Manifest schema 2 binds the eboot and both SDK PRXs and
requires `capture=main-entry`, phases `[2,4,3]`. Both VM/gate staging reject
old observer manifests and files; the completion oracle requires the three
new phases exactly once, not an old startup-loop record. No retail expected
output or kernel/ABI contract semantics are invented.

The key retail measurement is now directly available at phase 2: after
ordinary title startup, is the global heap still backed, already destroyed,
or not diagnosable? Comparing phase 2 with 4 isolates elapsed/logger work;
comparing 4 with 3 isolates the explicit load as far as sequential snapshots
allow. Any inferred initializer invocation remains indirect. This does not
recover the former pre-main observation or establish ShellCore's profile.

## N28 — Main-entry validation and handoff

**MEASURED VM:** the strict title build and final dependency/identity verifier
pass at `/private/tmp/op-np-alloc/title/build-main-entry`. Its same staged
payload completed the focused run at
`/private/tmp/op-np-alloc/title/vm-main-entry`, using the existing r42 image
in snapshot mode, eight CPUs/4 GiB and isolated Sony jail/VNET. Guest exit
is zero; all three phases, run.end/done and title cleanup are present, and
the VM shut down. No image/kernel rebuild or console connection occurred.

| Observation | Main-entry VM result |
|---|---|
| Phase 2, both 592 and 659 | NpManager and NpCommon uniquely present; validated state readable. |
| Common architecture/backing/mspace at phase 2 | Failed-cleanup word `0xffffffff`, backing zero, handle zero: the global heap is already destroyed. |
| Manager at phase 2 | Mode zero; both targets have references 2 in flags 1/2. |
| Phase 4 | Same observed NP state as first main entry. |
| Argument-free NpManager Sysmodule load | Success. |
| Phase 3 | Same handles, references, validated words/backing/handle as phase 4; no observed first-start transition. |

This answers the new question for the VM only. The retail loaded-object
census establishes presence/order, not NP heap state; the supervisor must
run this redesigned title to obtain that missing scalar observation.

The exact eboot SHA-256 is
`5b09e1f2059b705eeb929eb31e3545d90f0acd083f1304f77c675d9e50bfd68f`.
The schema-2 manifest also binds SDK libc PRX
`39ad53672bb0b14895f8465eb1619478ab935f5afe5dbf69c15f02cfc0a75ce6`
and Fios PRX
`3f8236c5996cf8e9917b8d27706d9743f6603d89de3b9859eacbb9f466b19c01`.
The staged manifest and VM identity match. Original supervisor observer
build/captures were not overwritten. A different stamp on the supervisor's
rebuild requires another matching VM/retail identity comparison.

Focused host checks pass: **82 tests, one skipped**, covering current capture,
title staging/oracle, dynlib list/path/module-info and image checks. New
regressions reject observer dependencies/symbols, old manifests/captures and
stale observer files; they require phases 2/4/3 and reject duplicates. Native
tests still run the real bounded capture implementation against synthetic
metadata for invalid anchors/ranges, duplicate targets and oversized lists.
An actual rebuild with an injected obsolete own observer staging file
confirmed its removal. Contracts check passes (**365 syscalls, 34 structs**),
contract host tests pass (**112 tests**), and `git diff --check` passes.
Replaying the final VM capture through the standard gate checker also passes
and produces the identical safe summary. README shell syntax, documentation
relative links and the final staged/VM identity checks pass. No broad host suite or full
dynlib/S24 VM gate success is claimed; N22's unrelated failure stays reported.

The
[README](../../tests/experiments/np-startup/README.md) gives complete build,
PKG/install/launch/record commands and the revised outcome table. The S24
supervisor placeholder remains unchanged. All changes stay uncommitted; no
console was contacted and no architecture/ADR/kernel files were changed.

## N29 — MEASURED retail run 3: retained title heap, different 659 visibility

**MEASURED, owner-attested same binary:** TMPS10055 run 3 succeeded on
retail. Only `/private/tmp/op-np-alloc-retail/retail-summary.txt` was read
from this retail run; it contains value-free npstart_summary records only.
The matching VM directory is `/private/tmp/op-np-alloc/title/vm-sup3`.
Its manifest gives eboot SHA-256
`c7a892eadcf7f85182b94a32f9873cfc76ab2aa0ffc1ba3c7170eda18cc2322a`.
The VM's staged tar bytes independently match all three manifest hashes;
its guest exit is zero and its completion oracle passes. The retail
same-binary identity and successful run are supplied by the owner: the
summary itself contains no binary hash, run.end, or raw scalar diagnostics.
Its grammar was checked by adding only the logger prefix stripped from the
owner's summary; no retail values were reconstructed or other logs read.

All three phases (2 first main action, 4 before load, 3 after load) agree
within each process:

| Observation | Retail | Same-binary VM |
|---|---|---|
| 592 NpManager/NpCommon | Both uniquely present; state anchors readable. | Same. |
| Common heap storage | `present`: backing and mspace handle nonzero. | `absent`: both cleared. |
| Common lifecycle summary | `other`: not the measured failed-cleanup signature. | `failed_cleanup`. |
| 659 NpManager/NpCommon | Both absent in every phase. | Both uniquely present in every phase. |
| Argument-free NpManager Sysmodule load | Success; no observed target transition. | Same return/transition, despite different heap state. |

**READ + INFERRED interpretation:** N2/N4 establish that ordinary mode-0
NP client startup creates its own per-process architecture heap, connects
to SceNpMgrIpc, and destroys that heap on client-start failure. **Owner
context:** on the retail console, ShellCore is already running and hosts
the genuine SceNpMgrIpc endpoint when this title starts. Retained title
heap storage is consistent with that ordinary client having a real server
available, unlike the VM's missing-endpoint cleanup. The title does not
borrow ShellCore's mspace; the server makes the client path viable.

This is a confounded control for ShellCore boot. The permitted summary
does not expose a transport result, actual start arguments/mode, the raw
architecture word, provider PID or allocator health. `other` must not be
rewritten as a particular scalar value, and `present` is not an allocation
test. It also does not distinguish a first title NP start in libkernel's
initial loop from a start during Sysmodule preloading before main.
No observation here says whether ShellCore itself has a producer
available at its *own* first NP start, or whether its retail startup list
and first mode differ from the VM. It does not establish a budget fix or
that all startup eligibility is correct. Identical later load success in
the two environments is particularly weak evidence of a healthy allocator.

## N30 — READ: which list 659 is, and which list startup actually uses

The following original 11.00 **userspace** consumers were read. Addresses
are image-relative, and behavior is described in our own words. Pinned
orbdata `measured/ps4/libkernel/kernel.json` lists the two 659 call sites;
`gates.json` independently records the public API's compiled-SDK branch.
The export names/libraries agree with the userspace metadata and orbsdk NIDs.

| Consumer in title libkernel | List selected |
|---|---|
| `sceKernelGetModuleList2`, +0x2d3b0, exported by `libkernel_module_info` | Calls raw 659 at +0x2d3ed. |
| `sceKernelGetModuleList`, +0x2c7b0 | Reads the compiled SDK version. At least 0x05000000 selects 659 (+0x2c805); older SDKs select 592 (+0x2c815). A failed SDK query falls back to zero/the older branch. |
| `sceKernelGetModuleListInternal`, +0x2c880 | Always raw 592 (+0x2c8bd), independent of that SDK gate. |
| Startup cache construction, +0x2afc0 | Calls the internal 592 wrapper at +0x2afe7, then obtains 608 flags 1 for its records. |

The fixture calls both raw syscalls explicitly; its 659 observation does
not depend on which branch its own compiled SDK would select publicly.

The system libkernel follows the same distinction: startup +0x2a438 calls
cache construction +0x2bb30; its +0x2bb57 call reaches
`sceKernelGetModuleListInternal` +0x2d3f0, which calls the 592 stub at
+0x2d42d. N16 follows those records into the dependency-init loop and its
zero-size/null-argument initializer calls. **659 does not participate in
this startup init selection.** Public enumeration and the private startup
cache are different consumers even when their names both say module list.

Thus 659 is the newer **application-facing enumeration**, not an alias for
the complete internal/loaded-object list and not a list of objects awaiting
startup initialization. N29 directly proves exclusion of the two already
system-preloaded NP objects despite positive 592 visibility and a retained
retail heap. It does not prove those objects were uninitialized, unmapped,
or omitted from startup 592. A 659-only repair would leave the measured
startup loop's input and first mode-0 NP call unchanged.

For load provenance, there is another useful **READ**, not a measured
selector: `sceKernelLoadStartModuleForSysmodule` at title +0x2c370 adds
flag 0x10000 before the shared loader helper. Ordinary
`sceKernelLoadStartModule` +0x2bb00 requires its public flags to be zero.
The helper passes its saved flag word into raw 594 at +0x2bba6. The system
variant has the corresponding ForSysmodule entry at +0x2cee0 and 594 call
at +0x2c716. This gives a concrete, generic provenance hypothesis to test;
it does **not** prove that bit 0x10000 alone determines 659 membership.

## N31 — Known 659 defect; STOP before an invented generic selector

**MEASURED difference + READ implementation:** our
`sce_dynlib_sys.c:sce_get_list` walks every non-retired loaded object, and
both 592 and 659 call it unchanged. Consequently the VM exposes the
system-preloaded NP targets through the newer public list where retail
excludes them. The precise supported rule difference is:

> The tested title's system-preloaded NpManager/NpCommon are internally
> visible in 592 and publicly hidden in 659 on retail, before and after
> the explicit Sysmodule load with no observed target transition; our VM
> exposes them in both lists.

Other membership classes are **OPEN**, not implicitly all included or all
excluded. The permitted summary has no full 659 count/member set, positive
eboot/SDK-stub result, newly ordinary-loaded object, or fresh system-module
load. N26's earlier complete crash census is not a 659 census. Existing S04
reports that 659 had one entry where 592 had 33; that establishes a narrower
list, not the identity/provenance of every excluded object.

A filter by `/system`, library name, all startup mappings, or all dependencies
would claim unmeasured answers for ordinary explicit system loads, app-local
SDK preloads, and the executable. `sce_obj` has executable/libkernel identity
but no established retail preload-visibility class. Raw 594 currently ignores
its flags (already partial in the contract). Implementing the attractive
0x10000 hypothesis would require deciding first-load versus later promotion,
dependency inheritance, repeated loads, fork and unload/rollback lifetime.
Neither N29 nor a READ of the flag setter settles those decisions.

**STOP:** a real 659 compatibility defect is identified, but the evidence
does not support a complete generic class predicate/lifetime fix yet. No
kernel, policy or contract semantics, guest expected results or architecture
files are changed. The existing 659 `partial` contract remains accurate.
Own-module tests of an invented predicate would not make it measured. This
decision does not defer an evidenced one-line value correction: the missing
information is the identity of the generic class to represent.

## N32 — Ranked repairs and the smallest missing observations

| Rank | Repair direction | Decision/evidence needed |
|---|---|---|
| 1 | Establish genuine SceNpMgrIpc producer availability/order/namespace at **ShellCore's first NP start**. | Recommended next investigation. N3/N9/N11 establish the VM's early failed client, heap destruction and later real server; N29 is consistent with a client retaining its heap when a real producer is already live. Identify the genuine producer, not a synthetic successful connect. This is a prerequisite to choosing a service/bootstrap or routing repair, not permission to reorder Sony code. |
| 2 | Correct ShellCore startup eligibility/lifecycle if retail's first NP start differs. | Keep open. Compare the original ShellCore's pre-init 592/cache record and actual arguments with producer publication. Ordinary-title success cannot establish ShellCore's profile. Do not replace startup 592 with 659 or inject mode 1. |
| 3 | Repair 659 application visibility as a separate generic compatibility task. | Known defect, lower immediate leverage on op-mol.42 because startup consumes 592. Measure load classes and lifetime first; then implement generic provenance, with own guest modules and contract tests. |
| Reject | Increase budgets, grow/replace the NP heap, patch Sony state, suppress allocation failure or fake IPC success. | No new measurement supports these; they hide the established failed-start unwind. Waiting on ShellCore's main thread for a server its later work must create is also not a repair. |

**Smallest op-mol.42 discriminator:** at an owner-controlled genuine
ShellCore startup, obtain a bounded observation of the *first* NpManager
initializer: caller, size/nullness and mode if present; the NP record in
startup 592/608; common state/backing/handle before/after; and whether the
genuine SceNpMgrIpc producer is already published, with producer PID and
ordering relative to that first call. No account payloads or IPC message
contents are needed. An already live external producer favors discovery/
routing diagnosis; a later same-process producer requires comparing retail
eligibility/first mode before proposing a bootstrap-order change. This needs
an approved way to observe the original process that early; the ordinary
title and its unsupported DT_NEEDED observer cannot substitute for it.
No console access method is invented or run here.

**Smallest independent 659 calibration:** extend the own-title record with
complete bounded 592/659 membership (basenames and 608 flags, private numeric
diagnostics), covering executable, libkernel, system preloads and SDK stubs.
Explicitly load fresh inert own modules through the ordinary zero-flag path
and, if title permissions allow it, the original ForSysmodule path in a
separate fresh identity/process; never rely on app-local auto-discovery.
Compare before/after membership and 594 flags. Ordinary-visible versus
ForSysmodule-hidden would support the provenance-bit hypothesis; equal
visibility would refute that bit as a sufficient selector, and rejection of
the latter API would require the genuine Sysmodule context. A fresh ordinary
system-library load then distinguishes provenance from a system-path filter
if needed. No queried function address is called and no Sony state patched.
First-load/reuse/dependency/unload cases must be measured before treating
such a result as a complete lifetime contract. This probe is specified only;
no new console run or unsupported kernel fix was performed.

## Run-3 research validation

The permitted retail summary passes the fixture's strict summary grammar
after prefix normalization. A comparison script verifies every reported
phase/target contrast and both success/unchanged outcomes. The VM completion
oracle, guest-exit status and hashes of the archived eboot/SDK modules match
`vm-sup3/identity.json`; retail binary identity remains owner-attested.
No new VM was executed for this documentation-only follow-up.

Validation rerun: contracts check **PASS, 365 syscalls/34 structs**; contract
host tests **PASS, 112**; focused title/dynlib/image host tests **PASS, 82
tests, one skipped**; `git diff --check` and local documentation references/
whitespace **PASS**. Commands are those in N22; private check outputs are
`/private/tmp/op-np-alloc/title/run3-{contracts,contract-tests,focused}.log`.
No new guest regression is claimed: no generic kernel rule was implemented.
Only the two research notes changed, uncommitted. No console connection,
architecture/ADR edit, retail-kernel READ or new retail-log search occurred.
