# T2 — Startup dynlib eligibility: evidence boundary and prepared probe

2026-10-23; op-mol.42; follow-up to [N13](t2-np-alloc.md).
Supervisor authorized investigation and an evidenced generic fix.
**Current disposition (N46–N50): owner-selected eager/lazy loader implemented;
measured title controls match retail; S24 reaches ShellCore startup.**
The earlier STOPs below are historical and superseded by the owner's explicit
policy decision in N46 and subsequent evidence-scoped promotion in N49.
The original retail kernel's exhaustive selector remains unestablished;
our explicit policy is not a claim to have reconstructed it.

**Historical disposition before the owner decision:**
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
or ABI contract semantic change had been made at that point.

The [preload follow-up](#n33--read-599-precedes-the-cache-dependency-init-and-sysmodule-preload)
establishes that Sysmodule preload follows the initial dependency loop and
explains the retail census order. A new original-firmware VM trace confirms
our 599 maps NP before that loop. The retail initial-mapping selector and
deferred-binding behavior remain missing; N37 records the resulting STOP.
The owner-authorized main-entry system-import probe in N38–N40 prepares
the next retail discriminator. Its same-binary VM calibration completes;
retail inclusion and late-provider binding remain pending, with no loader fix.
**Update N41–N45:** the owner supplied the successful TMPS10056 retail
transition. An absent system provider's existing uncalled slot binds by
return from the public Sysmodule load. Unconditional DT_NEEDED inclusion
and universally permanent unresolved slots are refuted; a complete exec-set
predicate is still unavailable. The owner's conditional STOP is taken
before kernel implementation, with explicit options below.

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

## N33 — READ: 599 precedes the cache, dependency init and Sysmodule preload

2026-10-23, supervisor-authorized follow-up on `t2/np-host`, after main
`deb5a1d`. The [passive retail census](t2-np-host.md) was inconclusive; the
owner declined an intrusive IPMI connect. This investigation uses only the
permitted own-title crash excerpt, original **userspace**, our sources and
focused firmware VM runs. No retail kernel or other retail capture was read.

**READ:** title libkernel SHA-256 is
`b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f`.
System libkernel and Sysmodule identities remain allocator N1/N10; pinned
orbdata remains `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`. Kt/Ks/S below
mean these title/system libkernel and libSceSysmodule images, with
image-relative virtual offsets. Only behavior and metadata are recorded.

| Phase | Title libkernel | System libkernel | Established behavior |
|---|---|---|---|
| Entry / 599 | Kt+0x286c8; call +0x286d2 → stub +0x1d90 | Ks+0x29238; call +0x29242 → stub +0x2800 | Execute 599 before the C startup helper, with no explicit selection-mask/list construction. Save the initial stack pointer and test the syscall result. |
| Initial module cache | Kt+0x298c8 → +0x2afc0 | Ks+0x2a438 → +0x2bb30 | Build from raw/internal 592 and 608 flags 1. This is before Sysmodule's preload hook. |
| Dependency initializers | Kt+0x29e77 → +0x2a440; call +0x2a4b3 | Ks+0x2a9e7 → +0x2afb0; call +0x2b023 | Initialize cached uninitialized dependency records with size zero/null arguments. N16's result/initialized-bit behavior is unchanged. |
| Copy relocations | Kt+0x29ea1 | Ks+0x2aa11 | Raw 596, after that dependency loop. |
| Load/start Sysmodule | Kt+0x2a0da → +0x2c370 | Ks+0x2ac4a → +0x2cee0 | LoadStartModuleForSysmodule of the built system path; size zero/null arguments. Its 594 flag gains 0x10000. |
| Preload callback | Kt+0x2a215 / +0x2a22a | Ks+0x2af5d / +0x2af72 | Resolve `sceSysmodulePreloadModuleForLibkernel` by dlsym, then invoke it; require success. S+0xc30 jumps to S+0x2c70. |

For SDK at least 2.00, an intervening camera-preload query can precede the
callback; it does not move it before the dependency loop. The Sysmodule path
and symbol strings were checked in the images, not inferred from call names.

**Libkernel does not choose which modules 599 maps.** At its 599 call there
is no userspace fixed module list, DT_NEEDED/attribute traversal, SDK test or
610/612 classification selecting a subset. The current partial contract
declares 599 as `(void)`; the unprepared live register contents do not
independently prove kernel arity. No caller-supplied selection mask was
identified on this path. This does not exclude policy using executable
metadata, authenticated identity or other state **inside** the retail loader.
It also does not establish
which bootstrap objects retail exec mapped before the call. Neither hidden
rule can be recovered merely by reading the no-argument wrapper.

This establishes the hypothesis's phase separation: objects first loaded
by the later preload hook cannot have been in the earlier initial cache.
It does **not** establish that retail NpManager was first loaded by that
hook, or that the retail ShellCore cache excludes it.

## N34 — READ: SDK tables, process filters and original start arguments

The two tables at S+0x89c0 and S+0x8a60 each contain 38 module indices and
two terminal zeros. They are **SDK-order variants, not distinct title and
system lists**. Entries refer to 64-byte rows at S+0x107d0; the row's name
pointer is at +0x10. The complete +0x89c0 order is:

| Table positions | Module names, in order |
|---|---|
| 1–2, not walked by this routine | libkernel, libSceLibcInternal |
| 3–6, first loop | libSceMat, libSceDiscMap, libSceFios2, libc |
| 7–11 | libSceNet, libSceIpmi, libSceMbus, libSceRegMgr, libSceRtc |
| 12–18 | libSceAvSetting, libSceVideoOut, libSceGnmDriver, libSceAudioOut, libSceAudioIn, libSceAjm, libScePad |
| 19–25 | libSceCamera, libSceDbg, libSceDbgAssist, libSceNetCtl, libSceHttp, libSceSsl2, libSceHttp2 |
| 26–31 | libSceNpCommon, libSceNpManager, libSceNpGameIntent, libSceNpWebApi, libSceNpWebApi2, libSceSaveData |
| 32–38 | libSceSystemService, libSceUserService, libSceCommonDialog, libSceSysUtil, libSceRazorCpu, libSceRazorCpu_debug, libScePerf |

The +0x8a60 variant moves **only libSceRazorCpu** immediately after Rtc.
S+0x2f80 selects it for SDK above 0x04ffffff or development mode; otherwise
it selects +0x89c0. The ordinary first and second loops call S+0x1530 at
+0x3126 and +0x3384 with size zero, null argument pointer and null result
pointer. S+0x1630…+0x1697 forwards that pair to the genuine libkernel loader.
No preload-table mode-1 NP argument was found.

The table is filtered rather than blindly loaded. SDK and runtime/debug
conditions suppress DiscMap on newer SDKs, Mat/debug/profiler entries,
Http2, and newer NP APIs. Application Fios2/libc selection also depends on
authinfo capabilities; see [the detailed predicates](t2-sysmodule-list.md).
An additional path at S+0x26d0 / +0x2ca5 uses an explicit appinfo mask when
SDK is at least 0x02500000 and appinfo+0x20 has bit 63 set. That path must
not be conflated with ordinary-table filtering.

**For the ordinary-table path, 612 bit 0x20 suppresses every walked entry**
when the corresponding initialized process flag is set. The first-loop
Fios2/libc/DiscMap tests are at +0x303a, and Mat has its own +0x30a0 test.
Every one of the 32 second-loop indices belongs to the mask
`0x7e8ffdfffe0` tested at +0x3219; each then reaches the +0x3239 suppression
test. This includes NpCommon and NpManager. Other capability/name/ProcParam
filters remain independent; setting this bit does not establish the
actual retail process word or select the explicit-mask path.

Consequently, the older **13-library "system preload"** wording in the
[612 note](t2-proc-type-flags.md) is a historical census of 594 calls across
process startup, not evidence of a separate 13-entry table at S+0x2c70.
The source contains the two 38-entry SDK variants above. Explicit SysCore
module loads in its own main, documented in [S23](s23-syscore-boot.md), are
a separate source of 594 calls. The original VM counts are retained; this
clarifies the attribution that cannot be made from counts alone.

**Explicit ShellCore load:** allocator N10/N11 establish H+0x609e59's
`sceSysmoduleLoadModuleInternalWithArg(0x8000000d, 4, &mode_one, …)`.
S+0x10a0 looks up the internal-ID row. Its dependency-index array at row+0x20
is walked backwards by +0x1130…+0x119a: Net → Rtc → NetCtl → Ssl2 → Http →
NpCommon → NpManager. Earlier dependencies receive zero/null arguments;
+0x1180…+0x118c forwards the caller's size/pointer only to the final manager.
This is distinct from the row+0x30 prerequisite check in S+0x1530. The
mode-1 request is original userspace behavior, not a value for 599 or 594
to synthesize.

## N35 — MEASURED retail report order; no measured two-phase load clock

The only newly reread retail file was the permitted own-process
`/private/tmp/op-np-alloc-retail/crash-excerpt2.txt`. Its 31-object census is
already transcribed in N26. The report timestamps split its first six
objects from the remaining 25; the latter continue through the final
printed millisecond, including the last system-service libraries.

**Those are diagnostic-line timestamps, not per-object load timestamps.**
The same timestamped stream starts with the fatal signal, registers and
backtrace, then prints the complete dynamic-library report, and finishes
with the unresolved own observer import. No record labels a module-load
event or supplies a module creation timestamp. The pause in output cannot
be assigned to 599 or preload. In particular, it cannot establish that the
first six objects were the early bootstrap set. No randomized mount prefix,
address, fingerprint, PID or raw crash text is reproduced here.

**READ + MEASURED, consistency check:** after eboot/libkernel/LibcInternal/
Sysmodule, the remaining reported order is exactly an ordered subsequence
of the ordinary preload tables: DiscMap → Fios2 → libc → Net → Ipmi → Mbus →
RegMgr → Rtc → AvSetting → VideoOut → GnmDriver → AudioOut → AudioIn → Ajm →
Pad → Camera → NetCtl → Http → Ssl2 → NpCommon → NpManager → NpWebApi →
SaveData → SystemService → UserService → CommonDialog → SysUtil.

Relative to the table, the absent candidates are Mat, Dbg, DbgAssist, Http2,
NpGameIntent, NpWebApi2, RazorCpu, RazorCpu_debug and Perf. The archived own
observer fixture's ELF ProcParam SDK is 0x01000051, compatible with the
older ordinary list and several SDK exclusions. Neither the report's
timestamps nor this archived fixture independently attest a pre-599 list
or all live profile/filter inputs. Removing the absent candidates gives
the same reported order from **either** SDK table because RazorCpu is
absent. This is an order-consistency check, not a measured selector or
independent proof of why each candidate was omitted.

The absent app-local observer remains N26's real discovery difference.
Taken with the original preload code, the census supports deferred preload
as a plausible explanation for title system-library presence. It does not
measure an early list, initializer arguments or ShellCore's own profile.

## N36 — MEASURED VM firmware path and the conditional ShellCore explanation

Two focused runs used the existing r42 image, source stamp **14e7255**,
QEMU snapshot mode, eight CPUs/4 GiB, and the isolated Sony jail/VNET.
No kernel, image or Sony userspace file was rebuilt or patched. The two
dynlib implementation files are byte-identical between that image's source
commit and this worktree. This is a focused loader baseline, not a claim
that the whole old image equals current main or that T2 acceptance passes.

Artifacts: `/private/tmp/op-np-host/preload-vm{,2}/`. The first attempt used
the current guest helper, which does not execute the historical configured
AV prelaunch function: it stopped in SysCore's IPMI wait before spawning
ShellCore and supplies no ShellCore observation. The second used the r42
guest helper with original AV prelaunch and a three-second lead, followed
by original SysCore, which spawned original ShellCore. A replacement
observation-only DTrace script recorded 599 entry/return, maps, 592 entries,
594 paths/flags/stacks, and NP heap/endpoint operations. No stop probe,
debugger, user-state write, selection override or synthetic service was used.

Second-run `trace.txt` references are physical line / milliseconds:

| Location | Observation |
|---|---|
| 34 / 6436; 35–90 | ShellCore enters 599. **56 dependency maps** occur inside it, including NpCommon at line 47 and NpManager at line 48. Eboot and system libkernel were already mapped. |
| 91–97 / 9563–9564 | 599 succeeds; the first startup 592 follows. Its stack reaches Ks+0x2bb5c / +0x2a43d. Combined with our unfiltered `sce_get_list`, these mapped NP objects are available to the initial cache. No 592 output array was captured by this trace. |
| 98–119 / 9585–9590 | NP heap creation and the NpMgr client create have Ks+0x2b025 / +0x2a9ec in their stacks. The early client connect fails ESRCH. This agrees with N11's measured zero/null initializer and failed-cleanup sequence. |
| 138–142 / 9634 | Libkernel's later Sysmodule load uses 594 flag 0x10000, with Ks+0x2ac4f in its stack, after the failed client. |
| 312–319 / 9685 | Later NpManager 594 uses flag 0x10000; its stack reaches S+0x169c / +0x1191 / +0x766 and H+0x609e5e, the return from the explicit WithArg call. |
| 403–411 / 9932 | ShellCore creates the genuine NpMgr server; the stack reaches H+0x6a06c7. |
| `terminal.txt`:102–103 | Title-cache allocation still fails; PsnCore does not complete. This run is not a fix or acceptance success. |

The guest orchestration exits zero, its completion marker is present, and
QEMU shuts down. The collected startup DTrace diagnostic reports automatic
buffer-size reduction. Runtime stderr was not dumped after teardown, so
this run does not establish a drop/error-free complete trace; the table
uses positive observations. Existing source and N11 supply the initializer
arguments; the new trace does not pretend to
have captured those registers or an allocator-state snapshot itself.

The hypothesis can now be evaluated without calling it a measured repair:

| Phase | Current VM | Conditional reduced-startup hypothesis |
|---|---|---|
| Before initial 592 | NP is mapped by 599 and returned by our list. | If NP is absent from the retail initial mapping/cache, the early loop cannot call it. The actual inclusion predicate is unknown. |
| Dependency init | Zero/null NP start enters the client path before its server exists. | No early NP start occurs if that record is absent. |
| Ordinary Sysmodule preload | Later than that loop. | Under the current assumed 612 0x20 profile and ordinary-table path, it skips NP; actual retail profile/mask inputs remain unknown. |
| Explicit ShellCore request | The already-known handle is reused, so mode 1 is not delivered to a fresh initializer. | If this is the first tracked manager load, the original size-4/mode-1 arguments can reach it and skip the ordinary client path. Binding/refcount prerequisites must also hold. |

The right column is a **READ-derived counterfactual**, not execution of an
invented whitelist in the VM. No modified-loader success, retained heap or
cache allocation is claimed. The real firmware path remains the acceptance;
the ordinary title is calibration only, as ADR-014 requires.

## N37 — STOP: the generic loader rule is not established

The startup/preload **sequence and arguments** are established. The retail
599 **inclusion rule** is not. Neither a report-output pause nor the
preloader's later table supplies it. N17's uniform import attributes do not
distinguish NP from bootstrap imports. A fixed bootstrap whitelist, ignoring
all executable DT_NEEDED, filtering by filenames/process type, or reusing
Sysmodule's table inside 599 would each assert an unmeasured rule.

Our current `sce_load_graph` traverses DT_NEEDED for all pending roots on
599 and 594; `sce_load_needed` searches requester/sce_module/system paths.
It does not use a generic retail startup selector. There is another
necessary boundary: `sce_resolve` generally refuses an absent provider
unless its need was recorded as skipped; `sce_dynlib_relocate` marks even
supported unresolved sentinels finished; later 594 relocates **pending new
objects only**, with no rebinding of earlier import sites. Thus simply
reducing discovery would either fail initial relocation or leave imports
unbound when original preload/explicit loading should make them usable.
Existing sentinel stability is explicitly ASSUMED; late binding must not be
invented as a side effect of this hypothesis either.

Missing evidence needed for a generic implementation is:

1. The actual bootstrap/initial mapping and first 592/608 sets around 599,
   including positive and excluded classes of imports, on the original
   firmware path. Distinguish exec mapping from 599 mapping, relocation
   visibility from start eligibility, and title from system profile.
2. The input selecting those classes: executable/module attributes,
   authenticated process state, another explicit mechanism, or an evidenced
   fixed ABI rule. No explicit libkernel selector argument was found; its
   callers cannot reveal hidden kernel policy. Retail-kernel inspection is
   excluded.
3. Initial unresolved import behavior and how a later original 594 load
   makes such imports callable, including supported rebinding/provenance,
   references, repeated loads, failure/unload and rollback. Keep this
   separate from the already measured sentinel for a missing export.
4. Actual ShellCore profile/preload-mask inputs and its first manager-start
   eligibility/arguments, or equally discriminating permitted userspace
   evidence. A running title's healthy heap and the failed passive owner
   probe do not establish those facts.

**STOP before a kernel/contract semantic change.** No speculative selector,
loader mode injection, test of an invented predicate, or Sony patch was
added. Consequently there is no new implementation or guest regression to
claim. Existing host checks and the real ShellCore VM trace validate this
investigation's current-path findings; they cannot turn its right-column
counterfactual into a retail rule. No new console action is requested.

Follow-up validation:

```sh
PYTHONPATH=tests/orbis python3 -m unittest test_np_startup test_sce_dynlib_paths test_sce_image test_sce_module_info test_sce_unresolved test_sce_needed
python3 tools/contracts/contracts.py check
python3 -m unittest discover -s tools/contracts -p 'test_*.py'
git diff --check
```

Results: **70 focused host tests, four skipped, passed**; **112 contract
tests passed**; contracts check **365 syscalls / 34 structs, passed**;
whitespace and local note links passed. The focused command uses Python
3.14 from the repository root: an initial invocation inside `tests/orbis`
selected the system Python 3.9, which cannot import `tomllib`; rerunning
with the repository interpreter corrected that environment failure without
changing code. Existing ResourceWarnings remain nonfatal. The 31-name
retail/table alignment, both SDK table orders, the system-filter mask and
the VM's positive phase markers were checked independently with local
scripts. Private analysis/validation artifacts are under
`/private/tmp/op-np-host/preload-read/`. The two completed VM runs and their
limitations are recorded in N36. Only these research notes changed;
uncommitted, no Beads, console contact, retail-kernel inspection, private-log
search, architecture/ADR edit or speculative contract change.

## N38 — Own title TMPS10056: outside-table dependency and uncalled slots

2026-10-23; owner decision: measure the inclusion/binding boundary with an
own title on retail. The [new sibling fixture and full runbook](../../tests/experiments/dynlib599/README.md)
reuse np-startup's kit/CRT/logger/formatter and focused snapshot transport.
No observer PRX, app-local probe provider, early initializer, Sony patch,
dependency reordering, production loader or ABI contract change is involved.
The only packaged PRXs are the usual SDK libc and Fios2. TMPS10055 and the
ordinary gate title retain their existing selection and behavior.

**READ, userspace only:** independently decoded both complete 38-index
Sysmodule tables (+0x89c0/+0x8a60), their two terminal zeros and every name
through +0x107d0's 64-byte rows. SHA-256 matches N34. These are SDK-order
variants, filtered for the process, rather than separate title/system lists.
Random is absent from both; Rtc is position 11 in both. Sysmodule row 130
and the SDK public enum give Random ID **0x00ba**. The selected exports
exist in the original userspace providers, and the verifier checks their
encoded library/module import identities in our final OELF.

| Role | Ordinary DT_NEEDED | Strong uncalled import |
|---|---|---|
| Non-table discriminator | libSceRandom.prx | sceRandomGetRandomNumber |
| Preload-table control | libSceRtc.prx | sceRtcGetTickResolution |
| Minimal-set control | libkernel.prx | sceKernelGetCompiledSdkVersion |

Random's only declared dependencies are libkernel and LibcInternal. A
recursive DT_NEEDED census of the available system copies of both preload
tables' candidates plus Sysmodule found no incoming Random edge. The union
of visited names has 43 entries; five debug/profiler candidates are absent
from this dump (Mat, Dbg, DbgAssist, RazorCpu_debug, Perf). This reduces a
static transitive-dependency confound; it cannot exclude dynamic loads or
establish the runtime's exact filtered set.

**Own implementation:** each probe symbol is referenced only by
`lea name@PLT`. This forces a real strong JUMP_SLOT without the data import
that an initialized C function-pointer array could introduce. The verifier
requires exactly four system DT_NEEDED names (including Sysmodule), correct
encoded providers, exactly one JUMP_SLOT and no other relocation per probe
symbol, and a matching own PLT/GOT/index in readable LOAD/RELRO ranges.
Disassembly of our linked binary confirms no call/jump to any tested import.

The first main action captures self 592/608 flags 1/2, 649 indices 1/8 and
our own slots into our BSS. It logs that saved snapshot, captures a fresh
immediate baseline, conditionally makes one public
`sceSysmoduleLoadModule(ORBIS_SYSMODULE_RANDOM)` request only if Random is
definitely absent at both boundaries, then captures immediately afterward.
There is no logging between the baseline, conditional call and final
capture. The argument-free public API needs no guessed internal permission,
WithArg payload or fallback; a rejection is a valid outcome. Random, Rtc
and the selected libkernel import are never invoked. No service operation,
retry, unload, Sony-state write or query-derived call is made. Original
startup/loading still performs its normal constructors; the own logger
writes its normal file and the title idles until closed.

The slot read is bounded by hidden own-linker symbols for `.got.plt` and
the verifier's mapped-range checks. This handles RELRO, which our current
608 segment list omits. PLT reads require the own executable's readable
608 range. Only our code/slot bytes and self metadata are read at runtime;
no Sony code or state bytes are dereferenced. The optional 591 export-address
query occurs after sampling the corresponding slot and is never invoked.

Summary records are strictly categorical: loaded yes/no/unknown and slot
provider/resolver/other/unavailable, with fixed target/phase names. Provider
means the slot points inside the intended unique provider's executable
segment. Resolver recognizes only the own PLT continuation or the measured
unresolved sentinel with that exact JMPREL ordinal; the sentinel is a trap
marker, not proof of working lazy resolution. Unknown forms remain other.
Addresses, exact dlsym comparisons, query results, handles, references,
TLS/init/member values and load return remain private. Failed/oversized or
partial lists and duplicate targets cannot become an absent-provider result.
Presence is visibility through a complete self 592 census, not independent
proof that no hidden mapping exists. No 659 predicate is assumed.

The runbook contains exact build, same-payload VM, `make-pkg` (manifest extra
only), deploy, install/launch, `ps4-abi record` and private download/extraction
commands, matching np-startup's workflow. None of its console commands was
executed. Its outcome table separates main-entry inclusion from automatic
late binding. In particular, absent→present plus slot→provider without a
call would evidence late fixup; an unchanged resolver would measure only
the absence of eager fixup by that sample, leaving call-time resolution
untested. A main-entry-only result cannot separate exec from 599 or another
earlier dynamic load, supply all authenticated process selectors, or prove
ShellCore uses the title rule. N37's generic-implementation STOP remains.

## N39 — MEASURED VM calibration; retail still pending

Final artifacts are `/private/tmp/op-dynlib599/build/` and
`/private/tmp/op-dynlib599/vm-final/`. The existing r42 image identifies
source **14e7255**; it ran in QEMU snapshot mode with eight CPUs/4 GiB,
original title libkernel and isolated Sony jail/VNET. This direct-jexec
run is a **kernel ABI calibration**, not firmware-launched title acceptance
or retail evidence, as ADR-014 requires. No kernel/image was rebuilt.

| Final observation | VM result |
|---|---|
| First main snapshot | Random, Rtc and libkernel all uniquely present in 592; all three slots point into their intended providers. |
| Immediate baseline / final snapshot | Same presence and slot categories; all exact private export comparisons match. |
| Conditional public Random load | Skipped because Random was already present at main. |
| Late-provider binding | Not exercised; no absent-to-present provider transition. |
| Completion / cleanup | All three complete phases and nine target records, run.end/done, guest exit zero, no remaining eboot process, VM powered off. |

The final eboot SHA-256 is
`72ab5de68fd437ba1c5e016427e74b372dfb1e5a8bf65dbb230aed927baea313`.
SDK libc/Fios2 hashes remain N28's values. The final manifest, archived
VM tar and post-package staged runtime bytes match all three hashes.
Packaging without relinking is required for the retail comparison; a
supervisor rebuild with a different stamp needs its own matching VM run.

The first diagnostic run (`vm1`) reached main but conservatively rejected
all slot reads because 608 excluded RELRO. Adding own-linker GOT bounds
corrected the probe, without changing loader semantics. `vm2` completed
that correction; `vm-final` reran the final binary after the private
not-queried diagnostic and final-verifier improvements. All VMs stopped.

**Package limitation:** the existing local `make-pkg.sh` stages the same
eboot, two SDK modules and manifest, and generates GP4/SFO, then exits 1
because PkgTool.Core aborts during AppleCrypto ephemeral RSA-key import
while signing LicenseDat. No usable signed PKG is claimed. The generated
GP4's five payload entries contain no observer. Private error output is
`checks/package.log` under the artifact root. The supervisor's known-working
local signer must complete the documented command before deployment.
No console was contacted and no new retail output or `.expected` is invented.

## N40 — Validation and handoff for the prepared retail discriminator

The strict `-Wall -Wextra -Werror` title build, final OELF verifier and
focused same-binary VM completion oracle pass. Native ASan/UBSan tests run
the actual capture logic, replacing only architecture-specific own-address
acquisition: they cover provider/continuation/sentinel/other categories,
wrong sentinel ordinal, out-of-range/malformed PLT slots, failed/oversized/
partial/duplicate censuses and safe absence. Other checks reject unexpected
summary fields, missing/duplicate phase targets, unknown observations,
changed payload bytes and extra staged modules. Existing NP title checks
cover the shared runner's preserved command, cleanup and default behavior.

```sh
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tests/orbis python3 -m unittest \
  test_dynlib599 test_np_startup test_sce_dynlib_paths test_sce_image \
  test_sce_module_info test_sce_unresolved test_sce_needed
git diff --check
```

Focused host checks: **73 tests, four skipped, PASS**, with existing
ResourceWarnings. README shell blocks are syntax-checked without executing
console commands; relative links, all new files' whitespace, private-summary
separation and archived/staged hashes are checked. No broad host gate,
contracts semantic change, full dynlib/S24 acceptance or retail success is
claimed. Changes remain uncommitted; architecture/ADR files are untouched.

Beads `prime`, `show op-mol.42` and `update op-mol.42 --claim` could not
open the shared Dolt lock under the sandbox (`openat LOCK: operation not
permitted`); the update also reported the shared workspace-gate lock was
not writable. No issue state change or sync succeeded. Supervisor retains
the issue update and retail run. No retail-kernel inspection or read of
`~/src/orbkit-dev/logs` occurred.

## N41 — MEASURED retail TMPS10056: excluded dependency and later slot binding

Owner-supplied retail result, 2026-10-23. **Only**
`/private/tmp/op-dynlib599-retail/summary.txt` was read from retail. It has
14 categorical `dyn599_summary` records, without the normal logger prefix.
Adding only that prefix passes the existing strict grammar and complete
phase/target oracle. No private values, raw retail logs or missing fields
were reconstructed. Same-binary retail identity is **owner-attested**;
the summary itself contains no binary hash, firmware stamp or run.end.

The corresponding supervisor VM is
`/private/tmp/op-dynlib599/vm-supervisor`. Its manifest identifies eboot
SHA-256 **`5ab86c42318616d4b9a20f6607d60e8473c2aebfffb1d817e728a289539b8912`**.
Independently hashing its archived eboot and two SDK PRXs verifies all
three manifest entries. VM status is guest-exit zero and its saved own log
passes the completion oracle. This supervisor build differs in identity
from N39's worker build; their hashes are not interchangeable.

| Snapshot / observation | Retail, MEASURED | Matching VM, MEASURED |
|---|---|---|
| Main and immediate baseline: Random | Loaded no; slot resolver. | Loaded yes; slot provider. |
| Main and baseline: Rtc / libkernel controls | Both loaded yes; both slots provider. | Same. |
| Public Random load | Success. | Skipped because already present. |
| After public load: Random | Loaded yes; slot provider. | Remains loaded yes; slot provider. |
| After public load: controls | Remain loaded yes; slots provider. | Same. |

**Established:** the executable's ordinary strong JUMP_SLOT import and
DT_NEEDED do not unconditionally make this non-table system provider
visible by main. No measured elapsed/logger transition precedes the call.
After the public load, that same earlier import slot points into the
intended provider without ever executing the import. Thus an already
relocated executable can acquire a binding when a provider arrives later;
"relocated" cannot universally mean that all import sites are final.

**Not established by these value-free records:** which recognized resolver
representation occupied the slot, the exact retail export address, the
raw 594 entry/return boundary of the update, or resolution on first call.
N38's classifier deliberately groups the own PLT continuation and the
measured noncanonical sentinel under `resolver`. Do not promote this label
to a measured numeric sentinel for an absent-provider import. This is
automatic binding by return from the public load, not a call-time lazy
binder measurement. N15/M2's missing-export sentinel remains a separate
case with a provider already present.

## N42 — READ requirements give a bootstrap lower bound, not an exec selector

Re-read the original 11.00 title/system runtime and Sysmodule metadata;
identities match N33/N34 and allocator N1. No retail kernel was inspected.

| READ input | Consequence and limit |
|---|---|
| Both libkernel variants declare DT_NEEDED for **LibcInternal and GnmDriver**. | Walking all runtime dependencies is a specific policy, not equivalent to the claimed minimal bootstrap. It would include GnmDriver too. |
| Each runtime has seven undefined R_X86_64_64 relocations and 56 JUMP_SLOT imports from LibcInternal; GnmDriver contributes two JUMP_SLOT imports. | Bootstrap data bindings and deferred function imports are distinguishable generic candidates. This inventory does not prove retail chooses by relocation class. |
| LibcInternal declares libkernel and itself; Sysmodule declares libkernel and LibcInternal. | Their declared graphs do not specify the upper bound of retail initial inclusion. |
| N33's startup 592/608 cache and zero/null dependency initializers precede Sysmodule's explicit 594 load and preload callback. | Libraries required for that early execution must be usable then. This is a necessity constraint, not a complete list of everything mapped. |
| N34's two table positions for libkernel/LibcInternal are not walked by the preload loops. | This is consistent with the runtime/bootstrap already providing them; it is not a 599 whitelist or proof no additional object is initially mapped. |
| Sysmodule is explicitly loaded through libkernel after the initial dependency loop. | No READ here requires Sysmodule itself to be mapped by 599, even though it is present at main and in the earlier crash census. |

**There is no measured complete minimal exec set in these captures.**
TMPS10056's minimal-set *control* is libkernel. It does not observe a complete
pre-599 or post-599 list, and it does not query LibcInternal/Sysmodule as
controls. N26's eventual LibcInternal/Sysmodule presence likewise supplies
no earlier mapping time. Required early libc services can establish a
lower bound through READ, but cannot establish an exhaustive kernel rule.
No original userspace instruction or metadata field read here says
"599 maps exactly this fixed bootstrap set".

The two groups in the old crash report remain **diagnostic-output groups**
(N35), not two measured loading phases. Combining them with Random's new
negative observation cannot convert the first six objects into a bootstrap
whitelist. Likewise N34's NP suppression is READ behavior *conditional on*
process inputs; actual retail ShellCore classification/mask values have
not been measured. Its later genuine mode-1 request does not establish
its earlier object set.

These alternatives all remain compatible with the allowed observations:

1. A fixed runtime bootstrap, with other imports deferred to explicit loads.
2. Inclusion driven by non-PLT relocation requirements, with PLT-only
   providers deferred. Random and the old app-local observer do not supply
   the matched DATA-versus-PLT comparison needed to distinguish this.
3. Inclusion selected by executable/module/authenticated process metadata
   not discriminated by the probes. N17 found no useful difference in the
   sampled uniform import attributes; that does not eliminate all metadata.

Whether any selected providers' own dependencies are recursively included
is another unmeasured rule. Title exclusions do not determine ShellCore's
system predicate. Selecting one alternative now would be a guess, even if
it made our NP boot succeed. **The owner's explicit conditional STOP is
therefore taken before kernel implementation.**

## N43 — READ of our resolver/594; measured partial contract and repair boundary

Our current paths were checked directly, including all references to lazy
resolution, PLT resolution and the unresolved marker in the personality.
There is no executable lazy-binding trampoline, resolver syscall or
first-call trap handler that supplies a missing binding. `sce_resolve` is
a kernel helper used during relocation, not a runtime PLT entry point.
The noncanonical marker faults if called; it does not resolve on demand.

`sce_load_graph` walks every pending root's DT_NEEDED on 599 and on fresh
594 loads, searching requester, sce_module, common and priv. `sce_resolve`
normally returns ENOENT for an absent provider, except an importer-specific
skipped-file allowance. `sce_apply` emits the marker only for supported
unresolved strong JMPREL slots. `sce_dynlib_relocate` marks such objects
relocated; later calls immediately skip them. `sce_dynlib_relocate_pending`
visits only pending new objects. A same-path 594 merely increments refs.
Consequently there is no current old-import fixup path.

The safe evidence-backed constraints, short of an exhaustive contract, are:

- A valid executable DT_NEEDED/strong-PLT import can remain unresolved with
  an absent provider by main; initial relocation need not fail solely on
  that measured class of absence. No DATA/WEAK/TLS relaxation is measured.
- Mapping, dependency discovery, relocation completion, unresolved-import
  state and userspace initializer eligibility must remain distinct. The
  exact initial mapping selector remains open.
- The measured ordinary public load must be able to bind an earlier
  executable import without calling it or rerunning ordinary initial
  relocation. A pending-import representation/fixup mechanism is needed.
- Module initialization and its arguments remain original userspace work.
  No mode-1 injection, filename exclusion, 592-only hiding or Sony heap
  patch follows from this result.

The unconditional no-rebinding statement in our code and old M2 note is
refuted **as a universal rule**. The existing own tests' more specific
loaded-provider/missing-export cases are not individually settled by the
new absent-provider experiment. Unload/replacement, repeated 599, multiple
providers, failures, DATA/WEAK imports and hidden-object lifetimes remain
unmeasured. Do not silently generalize the one new transition to all of them.

**Kernel safety needed for a subsequent implementation:** validate original
metadata and full writable/RELRO slot extents; track unresolved relocation
sites rather than replaying RELATIVE/TLS/other completed relocations;
preserve existing bindings; serialize object state under the shared-aspace
lock and retain correct copying/shared-fork ownership. Plan late writes
only after all new mappings/relocations validate. If an old-slot write
fails, restore prior old slots before unmapping any newly bound provider,
or otherwise retain safe ownership: today's 594 rollback assumes no older
GOT points into its new objects and is insufficient after late writes.
These are implementation prerequisites, not claimed retail failure semantics.

Contract comments for 594/599 now cite the measurement and missing behavior;
both remain `partial`. The stale comment naming DT_SCE_NEEDED_MODULE as
file discovery is corrected to current DT_NEEDED behavior. No enforced
mapping/binding policy, prototype, kernel code or guest oracle is changed.

## N44 — Options and proposed documentation amendments (not applied)

| Option | Concrete evidence/work and remaining limit |
|---|---|
| Establish a generic selector with matched own titles | Compare the same non-table provider imported as strong JUMP_SLOT versus an actual strong DATA relocation; verify final relocations before packaging. Add matched module-attribute/profile variants only for a specific candidate input. Read slots/metadata, never invoke an unresolved import. A startup rejection is an outcome, not permission to weaken data safety. More negative PLT-only libraries alone cannot prove an exhaustive whitelist. |
| Obtain the missing early boundary | If an existing owner-approved userspace observation method can capture self 592/608 immediately around original 599, record the complete bootstrap set and later load transitions, separately for title/system contexts. No such method is invented here; the failed app-local observer cannot provide this boundary. A set measurement still needs a discriminated predicate before generalizing. |
| Split off the measured binding defect | Implement/test explicit late importer/provider binding under the existing discovery policy in a separate task, using own modules loaded in sequence through 594. This can address N41's binding requirement independently, but cannot fix exec inclusion or establish ShellCore's NP startup eligibility. |
| Explicitly authorize an assumed VM model | A named fixed-bootstrap or relocation-class hypothesis could be an experiment with clearly ASSUMED semantics. A passing ShellCore boot would show internal consistency, not make that selector a retail ABI measurement. This task expressly forbids guessing, so no such model is installed. |

**Proposed chapter 04 wording, for later review; file not edited:**

> DT_NEEDED is not an unconditional instruction to map every provider at
> initial 599. In the measured 11.00 own title, a strong PLT import of a
> non-preloaded system provider remains unresolved at main; the ordinary
> public Sysmodule load later binds that existing import without invoking
> it. Relocation completion must therefore permit deferred import sites.
> The complete initial object-selection predicate and unresolved-slot
> representation for this absent-provider class remain unestablished.
> Initializers and their arguments remain original libkernel/Sysmodule work.

**Proposed ADR-004 addition, for later review; file not edited:**

> Kernel ownership of mapping and relocation includes support for imports
> whose providers arrive after the executable's initial relocation. The
> measured public-load transition requires an existing import to acquire
> its binding without an import call. This does not establish a userspace
> or first-call lazy binder, an exhaustive exec bootstrap list, or a
> process/profile selector. Any implementation of initial selection must
> state its measured/READ source separately from assumptions and preserve
> transactional safety when binding older objects to newly loaded providers.

## N45 — STOP handoff and validation

No kernel implementation or own-module guest regression is asserted: its
exec predicate could not be derived without choosing an unmeasured model.
No new VM/kernel/image build or title/S24 run is presented as validation
of a fix. Repeating the unchanged eager-loader baseline would not supply
the missing retail selector. The checked supervisor VM establishes the
same-binary title baseline only. N36's existing original-firmware VM remains
the positive evidence that **our current eager model starts NpManager in
ShellCore's initial dependency loop with zero/null arguments**; no new run
shows that behavior removed. N41's ordinary title cannot substitute for
ShellCore's earlier boundary. T1/hello601 and other guest gates have not
been altered or claimed newly passing.
The two kernel dynlib source files are byte-identical to N36's image source
commit `14e7255` (`git diff 14e7255 --` those paths is empty).

The retail grammar/phase comparison, VM completion and archived three-file
identity checks pass. Validation executed in this follow-up:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 tools/contracts/contracts.py check
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tools/contracts python3 -m unittest discover -s tools/contracts -p 'test_*.py'
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tests/orbis python3 -m unittest \
  test_dynlib599 test_np_startup test_title test_sce_dynlib_paths \
  test_sce_image test_sce_module_info test_sce_unresolved test_sce_needed
git diff --check
```

Results: contracts **PASS, 365 syscalls / 34 structs**; contract host tests
**112 PASS**; focused Orbis/title host tests **89 tests, four skipped,
PASS**. Existing ResourceWarnings remain nonfatal. Documentation local
links and final whitespace checks pass. These are unchanged-kernel host
checks, not guest validation of a repaired ABI.

Beads remains unavailable: `bd prime` and
`bd show op-mol.42` again report `openat LOCK: operation not permitted`;
show also reports the shared workspace-gate lock is unwritable. No issue
state update succeeded. Changes remain uncommitted. No console contact,
retail-kernel inspection, other retail-file read, forbidden-log read,
architecture/ADR edit or speculative selector was performed.

## N46 — Owner-selected eager policy (2026-10-23)

N45's STOP is superseded by the owner's explicit implementation decision:
**known eager, everything else lazy; additions require evidence**. This is
initially an ASSUMED compatibility policy. N48 supersedes the library-set
assumption with the owner's new empty-preload retail result. The sole policy table is
[`dynlib-eager.def`](../../runtime/policies/dynlib-eager.def). Each library entry
carries its evidence and execution phase (the executable is an inherent root):

| Phase | Objects | Source and limits |
|---|---|---|
| ROOT, existing exec path | selected libkernel variant | MEASURED TMPS10058; variant selection retains existing policy. |
| BOOT, initial 599 | libSceLibcInternal; libSceSysmodule | MEASURED TMPS10058 empty-preload census; READ runtime DATA imports / bootstrap requirements (N33/N34). Placement specifically within 599 is our implementation policy. |

App-local libc.prx and libSceFios2.prx are **not eager-table entries**. They
arrive through the original preload/594 path; TMPS10058 omits both.

GnmDriver, DiscMap and other function-only dependencies remain lazy, except
for separately evidenced promotions recorded in N49.
There are no process-name or per-caller exemptions. DT_NEEDED filenames
are validated even when unused; neither that table nor either Sysmodule
preload table becomes a generic mapping list. The original Sysmodule
filtering, initializers and init arguments remain Sony userspace work.

Non-PLT DATA/TLS imports cannot hold a callable resolver. Before relocation,
load only an absent provider actually needed by such an import, and log
`eager by data import: <importer> needs <provider>`. Use the existing search
precedence: requesting object's directory, its `sce_module/`, common,
then priv; system directories translate `.prx` to `.sprx`. Try exact filename stems first, then preview declared candidates with the
same bounded image/dynamic parser before mapping a matching module identity.
This handles filename aliases without mapping unrelated lazy providers or
associating independent tables by ordinal. Absent files, permission failures
and invalid metadata fail loudly; no DATA/TLS pointer is left dangling.
This is the owner-authorized eager-DATA fallback, not a new eager-table row.
A final unload with live DATA/TLS references returns EBUSY.

## N47 — Deferred PLT implementation and private resolver diagnostic

MEASURED N41 supplies the transition: Random is absent/resolver before its
public Sysmodule load and present/provider afterward, without invoking
that import. Extending this to all load paths and resetting on unload are
owner-directed policy. Initial relocation records each validated standard
x86-64 PLT continuation. Unresolved JMP_SLOTs retain that continuation;
PLT0 pushes the object handle through GOT[1] and jumps through GOT[2] to
our per-address-space stub. The stub is our own 23-byte implementation,
allocated RW then protected RX in the existing process VM map. Fork copies
the mapping and its recorded address; shared-aspace processes share it.
Jump-only Sony PLTs use the owned context thunks described in N48. Other
unsupported PLT layouts fail ENOEXEC rather than executing an unattributable
placeholder. Historical M2 numeric markers remain retail evidence, not the
representation used by this owner-approved resolver implementation.

No FreeBSD trap hook is used. No tools/pins, build patch or FreeBSD source
change belongs to this implementation. Syscall 601 gains **OpenProspero-
private** operation `0x4f504c54` (OPLT): arg1 is the integer object handle,
arg2 the JMPREL ordinal. The contract records this extension explicitly;
it is not a Sony opcode measurement and consumes no new syscall number.
The handler verifies its caller PC is the owned stub's post-syscall PC,
then checks the live object, ordinal and bounded import metadata under the
existing dynlib lock. It emits once per import:

```text
dynlib lazy-miss <module> <library> <nid> pid <pid> comm <name>
```

It calls stock `trapsignal()` with SIGBUS, BUS_OBJERR, trapno T_PROTFLT,
and fault address equal to our stub's syscall instruction. This follows
the existing inherited Orbis #GP signal convention (M2); **the exact Sony
PRX_NOT_RESOLVED_FUNCTION exception record is not measured**. Default action
terminates the caller. If a signal handler returns to the stub it repeats
the diagnostic syscall and fault, while the per-import bit suppresses repeat
logging. It never calls the unresolved import or autoloads its provider.
Malformed private requests return EINVAL without walking foreign memory.

A successful 594 relocates its new objects, then resolves pending PLT
imports of all already-relocated live objects before returning. The planner
validates aligned writable/RELRO targets and pins every affected page before
publishing any pointer into a new object. Aligned 64-bit atomic compare-and-
store preserves slots concurrently modified by userspace. Preparation failure
publishes nothing into old objects, so rollback cannot leave old imports
pointing into rolled-back mappings. Last unload resets slots still bound to
the retiring provider to their recorded resolver continuations before the
handle disappears. Retired mappings remain for in-flight calls, matching our
existing retention limitation; true unmapping/quiescence is not implemented.

Own guest modules check startup membership against the policy BOOT rows,
provider arrival binding without an import call, reset on unload, DATA
provider discovery and EBUSY protection, unresolved-call SIGBUS and the
exact lazy-miss diagnostic. Host checks execute production resolver and
publication code with ASan/UBSan VM doubles, including a failed second-page
pin proving that no first-page pointer was published.

**Proposed chapter 04 amendment (review text only; chapter not edited):**

> Initial 599 applies the evidence-labelled policy in dynlib-eager.def;
> DT_NEEDED alone does not map a module. Original libkernel/Sysmodule performs
> its own later loads and initializers. A promoted EXEC_NEEDED row applies
> only to an executable declaring that row's dependency, as its evidence
> states; it is not a generic dependency eligibility predicate.
> Function imports remain on validated
> PLT continuations until a provider arrives; every successful provider load
> binds pending imports of already-loaded objects. Unload restores resolver
> slots and refuses live DATA references. DATA/TLS providers are loaded on
> demand during relocation, with explicit learning logs. Unresolved calls use
> our private diagnostic operation and SIGBUS/BUS_OBJERR; the exact retail
> exception record and exhaustive exec selector remain unestablished.

**Proposed ADR-004 amendment (review text only; ADR not edited):**

> Mapping and relocation remain kernel-owned, including transactional late
> publication into previously relocated objects. Initial inclusion is a
> single documented evidence-based policy, using the TMPS10058 measured
> empty-preload library set, explicitly scoped evidence promotions, and
> documented mapping-phase assumptions. No caller exceptions or generic DT_NEEDED
> traversal substitute for evidence. Original userspace owns initializer
> ordering and arguments. Resolver diagnostics use an Orbis-private operation
> of the existing 601 path and stock signal delivery, without a FreeBSD hook.

## N48 — Empty-preload retail result and Sony jump-only PLTs

**MEASURED/retail, owner report 2026-10-23:** matched own titles TMPS10057
(control) and TMPS10058 (ProcParam name `SceSpcPlayerCore`, empty original
Sysmodule preload). TMPS10058 reaches main with exactly `eboot.bin`,
`libkernel.sprx`, `libSceLibcInternal.sprx`, `libSceSysmodule.sprx`. Random,
Rtc, NpManager and NpCommon are absent and their uncalled import slots are
at the resolver. Control has 31 modules, including DiscMap and app-local
libc/Fios2. The source fixture/READ investigation is branch
`t2/preload-param` at `538aa7f07d742c73c45f29400e008d93838d8c1e`,
`docs/research/t2-preload-param.md`; the new retail result is the owner's
subsequent report, not a claim already made in that historical note.

The owner defines the measured eager-library contract as libkernel,
LibcInternal and Sysmodule. The executable is the inherent root. App-local
libc/Fios2 have been removed from the eager table entirely; their appearance
in control comes from original preload. The three base rows identify this
new measurement. Main-entry presence still does not trace the hidden retail
kernel's exact pre-exec/599 mapping phases; our ROOT/BOOT phases remain
explicit implementation choices. GnmDriver and DiscMap remain lazy unless
future, separately evidenced policy adds them.

**READ/11.00 userspace:** SysCore and Ipmi have compact jump-only PLT entries;
the initial GOT value names that jump itself. They have no push/PLT0
continuation. The loader recognizes that layout only after checking the
entry lies in the object's text and its indirect jump names this exact GOT
slot. It allocates bounded, owned RX per-import thunks which supply ordinal
and handle to the same private 601 diagnostic dispatcher. All layouts are
recorded before any thunk block is published. Copy/protection failure removes
the new block and publishes no continuation. Rollback removes these owned
blocks together with their objects; fork retains the copied VM mappings and
metadata. No Sony text is changed. Standard PLTs retain their own existing
continuations and reserved GOT/PLT0 path. Unsupported layouts refuse safely.
ASan/UBSan exercises both layouts, context bytes, RX sealing and failed-copy
cleanup in the production helper; the firmware VM exercises compact PLTs.

## N49 — Owner-authorized promotions from startup lazy misses

2026-10-23: owner authorizes up to eight promotions, after checking each
miss against original preload control flow and the VM trace. The default
three-library set remains the TMPS10058 measurement. A promoted row is
**VM evidence and compatibility policy**, not a new retail measurement.
Each row records its observed eligibility scope and why preload did not
provide that module. `EXEC_NEEDED` means only an executable declaring that
exact dependency filename stem. It does not force an unrelated library into
every title and does not test process names or make a caller exception.

First investigation (well within the requested ten-minute READ/trace bound):
`full/runs/p0-hmd-proof`, SHA of the new loader recorded in build artifacts.
Original SysCore declares `libSceHmd.prx`. Independent decoding of both
S+0x89c0 / S+0x8a60 38-entry tables finds **no Hmd entry**, under any filter.
The trace resolves `sceSysmodulePreloadModuleForLibkernel` from Ks+0x2af62;
READ Ks+0x2af72 calls the resolved address and checks success before main.
Its successful main execution therefore establishes callback completion by
READ plus trace, rather than assuming that every later 594 was preload.
Four early 612 replies report `0x20`, which suppresses the ordinary walk
(N34). Later loads have original SysCore call sites through Sysmodule
S+0x62a / +0x1191 / +0x169c, distinct from table-loop call sites. Hmd is not
loaded by that path before the call at SysCore+0xb67. The diagnostic is:

```text
dynlib lazy-miss libSceHmd libSceHmd 0z2qLqedQH0 pid 1368 comm SceSysCore.elf
```

This authorizes the first row, scoped to an executable's own DT_NEEDED:
`promoted: lazy-miss SysCore S24 p0-hmd-proof (preload ran, system 612 flag
0x20 filters ordinary walk; Hmd absent both 38-entry tables)`. The next VM
boots the newly built module normally. Between runs only the private image's
on-disk `orbis.ko` is updated by a native guest, then powered off; live
personality vectors/modules are never replaced or unloaded.


The first promoted run (`p1-hmd`) reaches original ShellCore exec. Its first
new blocker was a DATA alias: ShellCore requests identity `libSceJson` from
filename `libSceJson2.prx`. This required generic metadata-only alias discovery,
not another eager row. Preview and mapping use the same locked vnode/text
reference; candidates do not acquire VM mappings or module handles merely
because their metadata is read. An own guest alias exercises successful
DATA discovery and refusal of provider unload while that DATA reference lives.

`p1-alias` then exposed address ambiguity in the large ShellCore image:
a PLT's image-relative VA can numerically fall inside relocated text. The
resolver now checks candidate instruction targets, rather than choosing an
address by range alone. A sanitizer test makes the two spans overlap and
requires the correct slot-target match. `p1-overlap` passes ShellCore's 599
and reaches its original main/thread startup. There is no further lazy-miss
in that run, so no further promotion is authorized by the observed failure.
SysCore later faults after a native `kern.proc.vmmap` reply returns ENOMEM;
ShellCore subsequently faults after its SysCore IPC connection resets.
These are separate from the resolved Hmd import. The final VM records below
must distinguish NP never started from a heap which was initialized then lost.


## N50 — Final implementation validation and remaining S24 failure

**MEASURED/VM, 2026-10-23:** final module SHA-256
`aba79a6760d18c7b8e39bc169738f11426db2bbd683535ec5efb306ae77bcfd6`,
built against the unmodified pinned FreeBSD tree plus its already-approved
patch set. No trap hook, `sv_trap` consumer, pins change or build patch is
part of this branch. The module is loaded normally at boot, never hot-swapped.
Private artifacts are under `/private/tmp/op-dynlib-stock`; full firmware
image creation used `syscore_explore.py image --kernel`. Subsequent own-module
builds updated only the private disk's on-disk module through a native guest,
followed by shutdown and a fresh boot. At most two persistent VM disks existed;
obsolete disk/raw/transport images are removed after the runs, retaining
results, identity manifests, build recipes and compiled payloads.

The final arrival pass reads each aligned slot before symbol lookup and only
resolves slots still holding their recorded continuation. It does not repeat
completed relocations or scan export tables for already-bound imports. The
production-helper test verifies the repeated pass makes no resolver calls for
bound slots. This removes unnecessary lock hold time without changing the
transactional publication/rollback contract.

| Final capture / own regression | Result | Loader implication and limit |
|---|---|---|
| `calibration-dynlib599-completion`, TMPS10056 | Random absent/resolver at main and before load; present/provider after successful public load. Rtc and libkernel present/provider throughout. | Matches the permitted retail summary N41 with the exact same eboot (`5ab86c42318616d4b9a20f6607d60e8473c2aebfffb1d817e728a289539b8912`). Dependency declaration alone does not include Random; provider arrival binds an old import without calling it. |
| `calibration-spc-completion`, TMPS10058 | Exactly four objects: executable, runtime, LibcInternal, Sysmodule. Random/Rtc/NpManager/NpCommon absent/resolver; bootstrap controls present/provider. | Matches owner's empty-preload retail census and categories. No SDK libc/Fios2, DiscMap or GnmDriver eager row. |
| `calibration-control-completion`, TMPS10057 | Exactly 31 objects; original preload supplies app libc/Fios2 and DiscMap. Rtc/NP present/provider, Random absent/resolver. | Matches owner's control count and categories; the original preload, not 599, supplies the additional libraries. |
| `calibration-np-completion`, revised own TMPS10055 | Complete; main/before/after show NP heap absent with failed-cleanup state; public/internal loads succeed without observed state transition. | Standalone title without the required services still differs from the earlier retail heap result. This is not evidence that ShellCore initialized or destroyed its heap. |
| `gate-completion`, own modules | Startup excludes lazy provider; later 594 binds old PLT; 595 resets; DATA aliases load only the matching provider; live DATA prevents unload; missing DATA/permission errors roll back. | Exercises the chosen policy and generic arrival/unload mechanics independently of Sony code. |
| `gate-completion`, unresolved calls | SIGBUS, exactly one diagnostic per import in its kernel message stream. | Owned PLT0/compact thunks identify the import; no stock FreeBSD modification. |

Control and SPC use the owner-matched existing payloads unchanged: eboot
SHA-256 respectively `ccfae8645a61268ef87dc0d406bfed8c7e306bd44064f42106419fb3e21cd9ac`
and `a5e261be173ba1118b7fb1acc0b432096d5004abf871135b2145c42dbf6d4c89`.
The revised NP probe uses PLT references after the initial capture, avoiding
its old initialized function-address array's accidental DATA imports.
Its new eboot SHA-256 is
`9ec06c24daf1fdcb308a9b8b246d38c6d513b25237bce050a4a4da7dcc72ad6d`;
it is not the binary from the earlier retail NP run. Its README retains
build, no-observer package, supervisor deploy and record commands. The
unchanged dynlib599 README supplies the corresponding TMPS10056 commands;
preload-param carries the matched-pair build/package/record instructions.
No console command was run by this worker.

### S24: one promotion; NP not yet started

The sole promotion remains Hmd, evidence and exact eligibility scope in N49.
`full/runs/pending-final` (45-second observation) and
`full/runs/np-core-final` (25-second observation plus core read) both start
original AvControl with a three-second lead, then SysCore. Both reach original
ShellCore main and worker threads. **Neither has a lazy-miss line.**
There is no evidence for a second promotion. The complete observed miss set
across the promotion sequence and final regressions is:

```text
dynlib lazy-miss libSceHmd libSceHmd 0z2qLqedQH0 pid 1368 comm SceSysCore.elf
dynlib lazy-miss testmod testmod KB65e3RSSok pid 1416 comm unresolved_test
dynlib lazy-miss testmod testmod PBOOmrl061g pid 1417 comm unresolved_test
```

The first line is `p0-hmd-proof`, before promotion; the other two are
intentional own guest faults, not promotion candidates. Serial/syslog copies
of an existing kernel line are not additional misses.

The final trace maps NpCommon as an **eager-by-DATA** provider for ShellCore;
this does not make it an eager-table library or run its initializer. No
NpManager 594 load/start occurs before the failure. Live diagnostic snapshots
miss the available process/loader-lock window, so the harness also reads
only the pinned NpCommon allocator scalars from the resulting ShellCore core,
using the same run's map trace to identify its base. The verified-image
READ in `np-core-final/cores.txt` succeeds: architecture word zero, backing
pointer zero, mspace pointer zero. Together with the missing manager start,
this is **NP not initialized**, not the earlier failed-cleanup heap state.
There is no surviving initialized NP heap to claim.

The next blocker is outside this measured missing-provider transition:
SysCore's `kern.proc.vmmap` request returns ENOMEM, then its IPC dispatcher
SIGSEGVs in LibcInternal+0x2b358 with a null argument. ShellCore's outstanding
SysCore IPC operation 0x320 receives ECONNRESET; operation 0x310 then receives
ENOTCONN and ShellCore deliberately SIGBUSes in LibcInternal+0x35954.
The exact upstream ABI repair is not established here. GnmCompositor also
fails its unsupported mmap protection 0x30 path, and Vdec/Venc abort. None
of these failures emitted a lazy miss. Do not promote a library to mask them.

### Reproduction and completed checks

Run from this worktree with an existing private world/kernel object tree;
all paths below are worker-owned scratch, not the shared logs directory.
The full image preparation command executed was:

```bash
export MAKEOBJDIRPREFIX=/private/tmp/op-dynlib-stock/obj
export GIT_OBJECT_DIRECTORY=/private/tmp/op-dynlib-stock/git-objects
export GIT_ALTERNATE_OBJECT_DIRECTORIES="$HOME/src/orbkit-dev/freebsd-src/.git/objects:$HOME/src/orbkit-dev/openprospero/.git/objects"
MEM=4G SMP=8 PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/op-dynlib-stock/full image --kernel
MEM=4G SMP=8 PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/op-dynlib-stock/full run \
  --label np-core-final --wait 25 --pre /SceSysAvControl.elf:3 --np-snapshot
```

Use a fresh label/output directory for a new run. The private-object lock
avoids the unwritable shared lock and refuses an object directory outside
`/private/tmp`. The final focused guest invocation was:

```bash
IMAGE=/private/tmp/op-dynlib-stock/gate-image.raw OP_TITLE_REQUIRED=1 \
MEM=4G SMP=8 PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/run.py \
  --out /private/tmp/op-dynlib-stock/gate-completion --no-build --no-image \
  --only dynlib --only title --only experiments
```

The image contains freshly built own fixtures and the same final module.
**76/76 selected checks PASS**, including all four T1 title checks and
hello601. Exit 5 is the harness's successful **PARTIAL** selection status;
this does not claim the full merge gate. Production-host Orbis tests:
**516 tests PASS, four skipped**; contract unit tests **112 PASS**;
contracts check **365 syscalls, 34 structs PASS**. Standard/compact PLT,
rollback, page pinning and publication helpers run with ASan/UBSan. Shell
syntax and `git diff --check` pass. Logs are `checks/completion-*.log`.

Each calibration uses the final disk and its own actual package stage:

```bash
export D599_IMAGE=/private/tmp/op-dynlib-stock/full/image/openprospero.qcow2
python3 tests/orbis/dynlib599_guest.py --image "$D599_IMAGE" \
  --app /private/tmp/op-dynlib-lazy/apps/dynlib599 \
  --out /private/tmp/op-dynlib-stock/calibration-dynlib599-completion
python3 tests/orbis/np_startup_guest.py --image "$D599_IMAGE" \
  --app /private/tmp/op-dynlib-lazy/np-plt/pkg-stage \
  --out /private/tmp/op-dynlib-stock/calibration-np-completion
for variant in control spc; do
  python3 tests/orbis/preload_param_guest.py --image "$D599_IMAGE" \
    --app "/private/tmp/op-preload-calibration/build-release/$variant/pkg-stage" \
    --out "/private/tmp/op-dynlib-stock/calibration-$variant-completion"
done
```

All four observations complete with guest exit zero. They are captures,
not a claim that every NP service behavior matches retail. Changes remain
uncommitted. Beads update is blocked by the shared workspace-gate/Dolt LOCK
sandbox error (`operation not permitted`); no tracker mutation succeeded.
Chapter 04 and ADR-004 remain untouched; proposed amendments are in N47.
