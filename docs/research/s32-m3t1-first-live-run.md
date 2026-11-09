# S32 M3t-1: first live run repair

2026-11-06, `spike/s32-m3t1`, x86jit c43bbe0. Source repairs and host tests
only; no kernel/image build, VM, commit, pin change, upstream edit or remote sync.
This is a handoff, not slice acceptance. No raw captures were copied into the
repository. Beads was unavailable (`openat LOCK: operation not permitted`);
the supervisor must attach this finding to the existing M3t work. No bead was
closed. The Beads skill was absent at both instructed locations.

Evidence was read in place from
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/check/20261106-173414/`:
`orbis.log`, `orbis/results.log`, `orbis/xlate-checks.log`, and
`orbis/console.log`. The last file is under `orbis/`, not at the run root.
Design and ledger: the owner's private `s32-m3t-slice1.md` and
`m3t1-Q/ledger.md`; W's source handoff is `tests/orbis/m3t1/README.md`.
Evidence below describes relations and controlled diagnostics only.

## 1. Existing memory-fault containment

**READ, confirmed source cause:** `run.rs` returned
`XI_PAGE_ERROR_UNAVAILABLE` before CTL3 for every engine-reported #PF, even with
delivery disabled. Independently, K's raw-host hook recovered faults with the
gate closed; this changed formerly native fatal access faults into engine exits
that then hit the same refusal. That explains the missing CTL3 records for
null/jnull/kernel/hole/band and the unexpected EXIT/EXCEPTION reports for the
host-access cases. The production pin still lacks architectural #PF error bits
(xj-ir6.16); no host PTE supplies that guest information.

**Repair:** a shared C/Rust `XI_PF_ERROR_UNAVAILABLE` sentinel is allowed only
at the CTL3 containment boundary. Gate 0 retains the native VM signal mapping,
named XI trap where previously present, native raw traps where previously
present, and terminal containment. Gate 1 rejects the sentinel with
EOPNOTSUPP/CTL; runtime retains the explicit `XI_PAGE_ERROR_UNAVAILABLE` stop.
The queue also rejects the sentinel if the supervisor changes the knob between
validation and admission. No exact guest frame can contain it. Raw-host
recovery is bypassed with gate 0, preserving the old records/status exactly.
No layout, opcode, refusal number or existing check was removed.

**Host evidence:** C/Rust constant/layout probe; dispatcher tests for the
unavailable/error/ACCESSIBLE paths; C tests for valid/invalid guest error bits
and both gates; production raw-host hook gate test.

**Next VM:** the legacy access fixtures must regain their original complete
native/translated signatures, including the absence or presence of XI trap
records. Gate 1 exact #PF remains explicitly blocked by xj-ir6.16. Gate 0 is a
containment test, not evidence of recovery, current FP state or handler return.

## 2. INT n RIP

**READ, confirmed capture/oracle cause:** in STEP 41, both native calibrations
and XI agree on the fault RIP for int41, int44 and CD 01. The oracle added two
bytes to native si_addr, retaining v2's post-instruction assumption. The runtime
already subtracts two for rejected gates correctly. FreeBSD amd64 `trap.c`
starts si_addr at tf_rip, uses BUS_OBJERR for T_PROTFLT and FPE_INTOVF for
T_OFLOW; it does not rewind the successful INT 4 trap.

**Repair:** require XI RIP to equal the native signal address. Update authored
test streams; reject both plus-two and minus-two mutations. CC/CD 03 and INT 4
keep their post-instruction native convention. Prefixed rejected INT encodings
remain the named divergence op-xe1.26.17; subtraction by two does not establish
their instruction-start RIP. No claim was added for them.

**Measured host replay:** applying the real corrected oracle to STEP 41 in
place passes int41, int44 and int1cd without modifying the capture. Rust's
existing instruction/form/error/RIP tests also pass.

**Next VM:** these three cases must pass the complete differential; INT 3/4,
ICEBP and the other trap checks must remain green.

## 3. M2t cases

**Lazy miss, confirmed:** STEP 49 contains `XI_HOST_TRAP_METADATA` and translated
status 132 versus native 138. `sce_dynlib_lazy_miss` creates a guest BUS_OBJERR
KSI_TRAP while servicing a host syscall. K treated it as a raw user trap because
only CTL3 set the scoped `raising` marker. The guest trap number does not match
the host syscall frame, so the hook killed the translator with SIGILL. This is
not an admission overflow.

**Repair:** CTL3 and the amd64 lazy-miss path share
`sce_xi_guest_trapsignal`, which scopes guest provenance and error/fault metadata
around the actual `trapsignal` call. Native/default policy is preserved. arm64's
existing unreachable lazy path is unchanged. Production host tests exercise a
guest BUS trap with a mismatched host trap number, verify no host token is
created, and verify provenance is cleared on return. The lazy-bind transaction
host test still exercises the actual miss producer.

**Thread/MXCSR, unresolved cause:** STEPs 43/45 both exit 0; the translated
streams add successful parent op 17 (MUTEX_WAIT) and child op 23 (Sony mutex
WAKE2), at the same mutex eight bytes above the child's exit word. The first
main-stream difference is record 1650, and the child differs at record 0.
`sce_umtx.c` maps these operations through its mutex checks and native WAKE2.
The old completed-exit-word wait normalization covers neither operation.
Scheduling/translator overhead is a hypothesis, not a proven kernel or runtime
bug. The capture cannot identify why the guest chose the contended path.

**Strict handling:** the comparison continues to fail and labels this observed
path `M2T_JOIN_MUTEX_PATH_UNRESOLVED`. No mutex calls, arguments, owner values,
errors or output have been normalized away. Existing negative tests still
reject a translated-only child mutex wait. No speculative scheduler/fixture
change is included. The experiment below is required before choosing a fix.

**Next VM:** lazy-real must return to status 138 with the exact native BUS trap,
no XI host fatal, no resumed stub, and its existing diagnostic/admission checks
intact. Thread/MXCSR must either compare fully or retain the named failing
divergence with fresh causal evidence; a zero status alone is insufficient.

## 4. M3 observer and xlate_sig

**Observer, confirmed harness cause:** from STEP 50 onward every M3 command
stops at its first native observer attachment. `/tmp/m3-leg.dt` does not exist;
`XL-ERROR: M3 observer attach failed` precedes all cell runs. There are no state
rows to diagnose as a grammar mismatch. W's early exit omitted
`/tmp/m3-leg.err` from both normal collection and cleanup; the DTrace compiler/
probe diagnostic is absent from the supplied captures. Its underlying cause
cannot be recovered from these logs without a VM experiment.

**Repair:** print attachment stderr before exiting; remove prior-leg output
before starting the tracer so stale READY cannot satisfy an attachment; classify
the controlled failure publicly as `M3 observer attach failed`. Host shell tests
exercise successful attachment and a compiler failure with stale READY, verify
bounded cleanup and private diagnostic retention, and retain the red verdict.
No missing probe/row, buffer loss, unsupported tier or malformed state is accepted.
The observer itself remains **UNVALIDATED on FreeBSD**; no invented compiler fix
is included.

**xlate_sig, confirmed observation defect:** STEP 41 has identical stdout and
status, but the translated trace lacks the guest 53 entry/return pair. S's
synthetic sysent for 53 (also 417) is disconnected from the generated table's
live systrace IDs. Repair uses the real 53/417 entries with native/XI wrappers,
as already done for 431. Tagged native signal operations still use the restricted
native policy. Host tests exercise both wrapper routes and native 417 preflight;
the native-header syntax check covers the actual changed kernel sources.

**Next VM:** xlate_sig must pass its unmodified full comparison. M3 must attach
or print the actual private DTrace failure. A successful attach must then produce
all required records; exact-state comparison remains strict. Region/helper/fetch
and unprovable compiled/deferral cells at this pin remain NOT EXERCISED, never
green. Unsupported profiles do not establish the supported profiles passed.

## Supervisor experiments (not executed here)

After the supervisor builds/stages the repaired sources, first isolate observer
compilation in the FreeBSD VM. The destination must be private, outside the
repository. This does not establish that pid probes can attach to the translator:

```sh
export S32_FIX_OUT=/root/private/m3t1-first-live
mkdir -p "$S32_FIX_OUT"
chmod 700 "$S32_FIX_OUT"
for mode in native runtime; do
    if [ "$mode" = runtime ]; then set -- -D M3_RUNTIME; else set --; fi
    dtrace -C -e -Z -D M3_OBSERVER "$@" -p $$ \
        -s /root/orbis/m3t1-observer.d \
        > "$S32_FIX_OUT/observer-$mode.log" 2>&1
    echo "$mode compile rc=$?"
done
```

On the host, generate the exact current commands and run them serially against
the supervisor's already running VM. Keep the heavy-job slot reserved. The M2t
repeats include both native calibration legs; do not infer cross-thread order
from timestamps. Existing per-thread order/creation/exit-word evidence remains
necessary. The standalone mutex tracer below adds owner/flags observations for
the unresolved path; it does not read or disassemble guest code.

```sh
export PATH="$HOME/.local/share/mise/installs/python/3.14.7/bin:$PATH"
export S32_FIX_OUT=/Volumes/Dane/orbkit-dev/private/s32/m3t1-first-live
: "${M3_VM:?set supervisor validation VM SSH destination}"
mkdir -p "$S32_FIX_OUT"
chmod 700 "$S32_FIX_OUT"
python3 - <<'PY'
import os, sys
from pathlib import Path
sys.path.insert(0, 'tests/orbis')
import xlate_trace as x
p = Path(os.environ['S32_FIX_OUT'])
(p/'xlate_exact_fault.sh').write_text(x.m3_command('xlate_exact_fault')+'\n')
for image in ('xlate_lk_thr', 'xlate_lk_mxcsr', 'xlate_lk_lazy_real'):
    (p/(image+'.sh')).write_text(x.xlate_sony(image)+'\n')
PY
ssh -o BatchMode=yes "$M3_VM" sh -s < "$S32_FIX_OUT/xlate_exact_fault.sh" \
    > "$S32_FIX_OUT/xlate_exact_fault.log" 2>&1
for image in xlate_lk_thr xlate_lk_mxcsr xlate_lk_lazy_real; do
    for repeat in 1 2 3; do
        ssh -o BatchMode=yes "$M3_VM" sh -s < "$S32_FIX_OUT/$image.sh" \
            > "$S32_FIX_OUT/$image-$repeat.log" 2>&1
    done
done
```

In a second VM terminal while those M2t repetitions execute, collect separately
and stop with Ctrl-C after the repetitions (never merge these supplemental rows
into an acceptance trace):

```sh
dtrace -Z -q -n '
syscall:orbis:orbis_umtx_op:entry
/strstr(execname,"xlate_lk_")==execname && (arg1==17 || arg1==23)/
{
 printf("%d %d %d op=%d obj=%x owner=%x flags=%x\n",pid,tid,timestamp,
     arg1,arg0,*(uint32_t *)copyin(arg0,4),*(uint32_t *)copyin(arg0+4,4));
}' -o "$S32_FIX_OUT/join-mutex.log"
```

These samples are not an atomic mutex snapshot. Missing probes/CTF/copyin errors
must be retained; they do not establish benign contention. Inspect the complete
native/transformed streams and pointed owner/TID relations before deciding
whether a bounded scheduling divergence is justified or a runtime repair is
required. No extra wait/wake allowance is authorized by this note.

After resolving the reported observer diagnostic, repeat the W V1/V2/V3 ladder
under the supervisor's transport gate discipline, then run
`tools/check.sh orbis --only xlate`. The full gate must remain red for missing
M3 cells at c43bbe0. No worker claims that the first run's 43 failures have all
been repaired without this VM evidence.

## Host validation

Python 3.14.7 was first on PATH. Portable Rust used the installed 1.98.1 toolchain
and the existing c43bbe0 checkout, with no pin or source change upstream.
Measured: the Cargo workspace tests passed; 119 Python oracle tests passed;
the focused 13 Python/C/shell tests passed. The native-header syntax check was
also rerun successfully after extending it to the changed native signal and
dynlib-bind sources. Cargo emits four existing upstream libc-signature warnings.
Changed Rust files pass rustfmt; workspace-wide fmt additionally reports an
existing unrelated c1run module-order difference, left unchanged.

```sh
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
(cd tests/orbis && python3 -m unittest \
  test_xlate_trace.XlateTrace test_xlate_trace.M3Integrity test_xlate_trace.M2t3Trace)
(cd tests/orbis && python3 -m unittest \
  test_signal_frame.SignalFrame.test_altstack_wrapper_keeps_native_and_xi_routes \
  test_signal_frame.SignalFrame.test_actual_sigreturn_preflight_and_restore \
  test_signal_frame.SignalFrame.test_xi_sigreturn_and_altstack_transactions \
  test_xi_signal.XiSignal.test_production_transport \
  test_xi_signal.XiSignal.test_native_header_syntax \
  test_xi_trap.XiTrap.test_missing_page_error_is_containment_only \
  test_xi_trap.XiTrap.test_mapping_preserves_native_guest_rip \
  test_sce_lazy test_m3t1_witnesses)
git diff --check
```

## Second repair cycle (2026-11-06, starting at 799c0274)

The second live run recorded **60 PASS / 29 FAIL**. Evidence was read in place
from `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/check/20261106-181235/`,
primarily `orbis/results.log` and `orbis/xlate-checks.log`. Only controlled
results and address relations are recorded here; no capture, Sony bytes,
addresses or disassembly was copied into the repository. This cycle made no
commit, kernel/image/guest build, VM run, pin/upstream edit or remote sync.
Beads search again failed on the shared Dolt `openat LOCK: operation not
permitted`; neither instructed Beads skill location exists. Attach this cycle
to the existing M3t bead when the supervisor can access it; no bead was closed.

### 1. Observer declarations and static audit

**Cause:** every matrix stops during attachment, before cell execution. The
retained compiler diagnostic identifies `m3_stack` read before declaration at
line 165 (170 for the S28 variant). Its first assignment occurs later in the
same clause. Earlier `self->cell` predicates and incremented counters also
relied on implicit type inference; several metadata arrays are read along
paths whose first assignments appear later in the fragment.

**Fix:** the generator now explicitly declares every persistent global and
thread-local, plus clause-local pointer types. Every associative tuple is
`[pid_t, id_t, uint64_t]`: FreeBSD D's `pid`/`tid` types and the explicitly
unsigned 64-bit depth/event counters. Stack/sequence/address values are
uint64_t; signal metadata is int; masks/altstack flags are uint32_t; labels
are strings. Regenerated `observer.d` is checked against the generator.

**Audit/tests:** `test_m3t1_witnesses.py` scans source order after removing
comments, strings, directives and probe descriptors; unknown global/self
state and declaration removals/moves fail. Tests cover the exact key tuples,
missing stack/depth/cell declarations, new state, and comment false positives.
All referenced SCE probes and runtime pid entry functions are checked against
our definitions. Read-only inspection of public FreeBSD `dt_open.c` confirms
pid_t/id_t and the used printf/copyin/copyinstr/substr/htonll builtins. The
ksiginfo member paths match the public signal/signalvar headers. No additional
unknown probe/function or conflicting variable type was found. This is a
static audit, **not a FreeBSD D compilation result**.

**Next VM:** compile native, runtime and S28 observer variants before the
ladder, using the private compile command above with the S28 define added.
They must attach and emit READY, then the actual required state/path rows.
Missing probes, CTF errors, drops and unsupported tiers remain failures or
NOT EXERCISED; no row requirement was relaxed.

### 2. Excluded instruction fetch containment

**Cause, confirmed:** both excluded EXEC fixtures have native status 139;
translation exits 70 with an exception report and no XI trap. CTL3's new
`sce_xi_snapshot` applied the resumable-context RIP policy to a fault image.
For these fixtures RIP equals the excluded fetch target, so validation returned
EINVAL before trap mapping/probing. The runtime then reported an exception.
The previous repair of the unavailable #PF error was necessary but did not
reach this earlier validation failure.

**Fix:** snapshot validation distinguishes an explicit TRAP image from a
resumable context. The narrow additional RIP case requires guest page-trap
metadata, RIP equal to the fault address, and an excluded hole/band target.
Stack, flags, selectors, envelope and all other checks remain strict. CTL3
still checks form/access/metadata and maps these targets to the original guest
SIGSEGV without consulting translator mappings. Syscall/417 validation still
rejects the same RIP; it cannot authorize a resume into translator memory.

**Tests:** production CTL3 host tests now reproduce both targets with the real
fetch RIP, including `XI_PF_ERROR_UNAVAILABLE` in containment mode. They require
one trap, exact target relation and SIGSEGV, reject mismatched fault address,
excluded stack and syscall/resume reuse. The broader trap and native-header
checks run as well. Previously stale trap-fixture doubles were updated for
the existing guest-provenance boundary and FreeBSD EOPNOTSUPP.

**Next VM:** `xlate_band_exec` and `xlate_hole_exec` must regain exactly one XI
trap, translated status 139, and the existing complete native comparison with
delivery mode 0. All other access fixtures must remain unchanged. Exact #PF
with delivery mode 1 remains blocked by xj-ir6.16, not synthesized from a PTE.

### 3. Thread/MXCSR join contention

**Measured:** native/native calibration passes for both images; all three
legs exit 0 with equal stdout. After existing V6d exit-word treatment, the
only signature differences are translated T0's successful mutex WAIT (17)
at record 1650 and T1's successful WAKE2 (23) at record 0. Both use the same
object, eight bytes above that child's exit word, with zero auxiliary inputs.
A diagnostic-only comparison excluding those two pairs leaves every other
per-thread record identical: T0 1661/1661 for thread and 1707/1707 for MXCSR,
and T1 2/2. That diagnostic never changes the production oracle or raw runs.

**Source comparison:** compared this branch with `76b4ff15` and public x86jit
`024003f..c43bbe0`. Pin changes concern x87/FXSAVE metadata and the already
lock-free ExitRequest contract, not scalar mutex/atomic execution. The new
kernel hooks return immediately for native processes; registered mode 0
cannot admit/notify guest signals. Guest thread entry, inherited registers,
FP/TLS and requested start parameters retain the prior contracts; new host
transport allocation, full publication/import and queue polling add overhead
and change relative progress. No independent mutex-state regression was found.
The selector loss in item 5 is real and is repaired independently.

**Inference and fix:** this is the scheduling-sensitive concurrent join/exit
signature seen in M2t-3, rather than evidence justifying a mutex normalization.
The trace still does not reveal libkernel's user-space owner or prove its
internal branch. Apply the already established CPUID fixture precondition:
child publishes its real TID and work completion with release/acquire,
then stays live until the parent has returned from create and releases it;
parent makes one fixed grace sleep, then must obtain ESRCH from signal-zero
`orbis_thr_kill` on that TID before calling original `scePthreadJoin`. A live
child, failed/interrupted sleep, wrong result or failed child stops the test.
Thread TLS, MXCSR defaults, original create/join, join result and all payload
checks remain exercised. The C1 timing variant of the thread source keeps its
original timing protocol; the grace period is only in the differential image.

**Tests:** a production-helper host harness validates identity, child failure,
sleep errors and every success/error combination of the retirement probe;
only ESRCH passes and syscall counts are fixed. A native host-thread test also checks that successful child return waits
for the parent release. Both fixtures pass FreeBSD syntax checking. Existing oracle negative tests continue rejecting any extra
mutex calls; `M2T_JOIN_MUTEX_PATH_UNRESOLVED` remains a failing diagnostic.

**Next VM:** repeat both native legs and translation for thread/MXCSR several
times. Require the new child TID, one grace sleep, ESRCH on that created TID,
original join/result and full strict equality. Any remaining mutex difference,
earlier divergence, altered payload or retirement failure is red and needs
fresh causal evidence. A prior green run or zero exit alone does not accept it.

### 4. Delivery-mode race

**Cause:** the raw-host hook, CTL3 page-error check and sendsig independently
read the writable global sysctl. A 0-to-1 change between the first and last
can reinterpret a raw host KSI_TRAP as a guest admission.

**Fix:** first successful resource reservation latches the process delivery
mode; all live/pending sibling reservations inherit it under PROC_LOCK.
Raw-trap classification, sentinel validation and sendsig use this immutable
registration value. The sysctl now describes new-registration behavior.
Teardown/revocation retains its existing resource ownership and zeroing.

**Tests:** production transport tests flip the knob precisely between raw
classification and sendsig and require native terminal containment, zero
admissions and no host token for mode 0. A fresh mode-1 registration retains
host recovery and guest admission after a 1-to-0 flip. New sibling reservations
inherit the process mode in both directions; existing lifecycle/rollback tests
still pass. The mode-flip test changes only the sysctl, not the latched value.
Before the first reservation the hook retains configured legacy containment;
unregistered internal threads inherit any live process reservation's mode.
The final transport/native-header rerun covering these paths passes 3/3.

**Next VM:** changing the knob during registered execution must never mix
modes. Mode-0 processes retain legacy terminal records; mode-1 processes retain
host recovery/guest delivery. Only subsequent process registrations change.

### 5. FCS/FDS across syscall import

**Cause, confirmed:** c43bbe0 exposes `CpuState.fpu_fcs/fpu_fds`, but its wide
FXSAVE restore clears them. M3t-1 imports a full context on syscall completion,
so nonzero selectors loaded by FLDENV disappeared before a later FNSTENV.
The old smoke/import tests incorrectly expected those zeros.

**Fix/tests:** retain local FCS/FDS before the staged wide import and restore
them afterward, without changing transactional failure behavior or 64-bit
FIP/FDP. Correct the old expectations. A new portable test executes authored
FLDENV, syscall and FNSTENV through both interpreter and JIT and checks exact
FIP/FCS/FDP/FDS. Import still restores full wide offsets and all other FP state.

**ABI limit:** XI v3 has a canonical REX.W `xc_fx`, no FCS/FDS slots and no
separate selector fields. Therefore 417/signal-context selector edits cannot
be carried from XI. Local retention is not exact restoration of an interrupted
selector if a handler changes it. The available `Memory::exec_fxstate_format`
legacy import (`wide=false`) cannot reinterpret this image: that would truncate
64-bit pointers and treat their high halves as selectors. No field or alternate
layout was invented. `XI.md` and the Rust field comment document this gap; an
ABI amendment is supervisor work before claiming that exact signal case.

**Next VM:** ordinary syscall round trips must preserve selectors and wide
pointer state. Existing FP/default/MXCSR/417 tests must remain green; the absent
signal selector transport must remain an explicit acceptance limitation.

### Second-cycle host validation and handoff

Python **3.14.7** was explicitly first on PATH for the validation commands;
portable Cargo used Rust **1.98.1**, the unchanged c43bbe0 checkout, offline
locked dependencies and no RUSTC_WRAPPER/shared CARGO_TARGET_DIR.

- Portable workspace: **113 passed** (9 c1gate, 23 c1run, 79 translator,
  1 xi-abi, 1 C/Rust layout probe). Four existing upstream libc-signature
  warnings remain. The new FLDENV/syscall/FNSTENV test passes in both backends.
- Broad host selection: **235 tests**, excluding the two actual guest-image
  build tests (`XlateBuild` was not selected). **233 passed** on that run.
  It exposed a missing non-kernel stdbool include in the new portable helper,
  now fixed, and a join test loaded before its helper's final rendezvous edit.
  All affected modules were then run against the final sources: **17/17 pass**
  (`test_signal_frame` without its guest build, `test_xlate_join_exit`,
  `test_xi_trap`, `test_xi_signal`). This includes real production adapters,
  sanitizer execution, actual native-header syntax and the immutable-mode test.
- Focused observer checks: **7/7 pass**, including generator equality,
  declaration lint mutations, probe definitions, attach/error cleanup and shell
  syntax. Focused join checks also pass; no guest executable was linked.
- Changed Rust files pass rustfmt; `git diff --check` passes. No oracle
  normalization or accepted stop was added, and `tools/pins`, build patches,
  public FreeBSD sources and architecture/ADR documents were not edited.

Host logs are outside the repository at
`/private/tmp/m3t1-second-{host,focused,cargo,mode}.log`. The earlier broad invocation
was interrupted before any guest-build test; the completed selection above
explicitly excluded those tests. No kernel, image, guest build or VM was run.

Handoff changes cover the observer generator/static tests; fault-vs-resume
validation and trap tests; registration mode and transport tests; the two
authored join fixtures and their new shared helper/host test; publication,
selector regression/smoke tests, XI's field comment and protocol description;
and this appended note. Leave all changes uncommitted on `spike/s32-m3t1`.
Supervisor review and the next live run must establish the per-item outcomes
above. Old captures deliberately retain their strict failing mutex verdict;
this cycle does not claim 89/89 live acceptance or resolution of upstream
M3 capability/selector-transport gaps.

## Third repair cycle (2026-11-06, starting at 8c14c735)

Owner approved continuing on `spike/s32-m3t1`. Private run
`obj/check/20261106-185017/` reports 64 PASS overall and 25 failed M3 matrix
verdicts; XI/M2t are green. The narrower `orbis/xlate-checks.log` has 54 PASS
and those same 25 FAIL. Every M3 leg stops at observer compilation with a missing
pid provider. Loading fasttrap cannot solve the independent SELF/libproc grab
restriction documented in `tests/orbis/dev_fmod_window.d`: no Orbis `-p` attach.
Only verdicts/diagnostics were inspected; no private state captures were copied
into this repository. The owner's private design and Q ledger remain the input
contract; this section records source changes and future validation, not acceptance.

### Kernel-only witnesses (A)

The generated observer uses syscall and our kernel SDT probes exclusively.
The runner passes `-D M3_TARGET=<stopped pid>` and never calls DTrace with `-p`.
The rendezvous, BEGIN readiness, cleanup/status handling, per-thread ordinals,
full private state comparison and drop/error failures remain in place. Static D
checks now allow only known kernel providers and reject pid, usdt and arbitrary
custom user-provider names. Probe definitions are checked against our C sources.

Runtime boundaries reuse CTL2 REPORT kinds12–15, mirrored in C/Rust and the
layout/constant probe. They carry successful classification/site/path, actual
engine exit, post-import delivery and post-import/re-export 417 state. Ordinary
runtime execution emits nothing. K requires the frozen M3 start flag and current
thread registration, checks pointer ownership/payload, copies exactly1024 bytes
into a temporary kernel image, and exposes `sce:xi::m3-runtime`. Reports bypass
the production logger; neither pointers nor images are retained. Scalar recovery
reports touch no guest image in the callback. Witness REPORT entry is excluded
from the dispatcher phase so observation cannot acknowledge pending admissions
and suppress their async exit hint. Existing kernel frame/admission/417-commit/
host-return probes supply the independent kernel witnesses. Recovery rows still
wait for successful HOST_SIGRETURN, with owning-token validation in H.

H wire version1 gains only `deliver sequence`, required exactly once per
translated frame build in build order; native legs must have none. Parser tests
reject missing, duplicate, wrong-sequence and native delivery rows. Existing
state/return/profile payloads stay unchanged. Begin writes associate a cell only;
pass/handler/417 stdout never manufactures any row. Old captures without actual
delivery imports deliberately fail the stricter oracle.

### Packet U2 and raw fault policy (B)

The object `d284f58538a21aa8ae91031adcf7fe7ee50d9f47` was present in
`~/src/unemu-org/x86jit-orbis-gaps` and inspected with `git show`; no fetch or
upstream edit occurred. `runtime/orbis-xlate/X86JIT_COMMIT` and the literal X1
build confirmation now select it. Its ExitRequest contract remains the retained
lock-free RMW. No clean checkout was created; the ignored local `x86jit` symlink
still points to c43bbe0. A clean d284f58 checkout is a prerequisite for future
build/test commands. Upstream Cargo.lock has no change between these pins.

The host callback now builds `RawHostFault::new(FreeBsdX86_64)` before calling
`classify_with_raw_fault`. It preserves mc_trapno/mc_err/mc_addr and the copied
ksiginfo si_signo/si_code/si_addr as distinct fields, including zero/high bits.
The FreeBSD header was read at `~/src/orbkit-dev/freebsd-src/sys/x86/include/ucontext.h`:
16 register words precede trapno; mc_trapno=128, mc_addr=136, mc_err=152, relative
to uc_mcontext at16. The C adapter asserts these offsets against native types;
Rust has a synthetic native-prefix extractor regression. The unchanged kernel
host-frame builder already copies those si_* fields into XiHostEvent.

Forwarder::page_error reads Exit::fault_metadata().raw_host_fault(), requires
FreeBSD amd64 trap12 and an available error word, projects P=bit0 and W/R=bit1,
sets guest U/S=1, and takes I/D from guest fetch intent. Other raw bits are not
promoted. This is the requested embedder identity-backing policy, not an engine
architectural-error-code guarantee. Absent/wrong-platform/wrong-trap evidence
still takes the explicit sentinel/refusal route. Rejected INT n uses the engine's
instruction_rip, including prefixes; no encoding-length guess remains. This
addresses op-xe1.26.17 in source; the supervisor must validate before changing
that bead's status. Successful INT3/INT4 retain their saved-RIP convention.

### FP import review fix (C)

ImportReason distinguishes ordinary syscall completion (including failed417)
from handler-entry/successful417 imports. Only ordinary completion restores the
local FCS/FDS after wide FX restore. Signal-context imports keep the wide restore's
zero selectors, so handler-entry initialization and417 FPOWNED_NONE reset cannot
retain values from preceding guest execution. Full FIP/FDP remain wide. XI v3
still has no selector transport; edited/interrupted-selector fidelity across a
handler is a named ABI gap, not newly claimed here.

Added Rust regressions cover raw extraction, all P/W and fetch combinations,
missing/foreign/non-page-fault records, prefixed rejected INT in both backends,
handler/417 selector clearing and ordinary FLDENV/syscall/FNSTENV retention.
Existing handler/417 dispatch tests now seed nonzero selectors and require zero
after signal import. A portable C test exercises the actual production witness
admission function (disabled/unregistered/cross-owner/bad payload/copy failure,
borrowed SDT snapshot and scalar recovery). These compiled tests were **not run**.

### Cycle 3 validation and exact next-VM expectations

No builds, compiled C/Rust tests, kernel/image preparation or VMs were run. No
commit, push, remote sync, architecture/ADR, tools/pins, patch or FreeBSD-source
edit occurred. `bd prime` and the memory lookup remain blocked by shared Dolt
`openat LOCK: operation not permitted`; the Beads skill is absent at both
instructed paths. No bead was closed. Supervisor should attach this handoff to
existing M3t tracking.

Build-free verification used Python3.14.7, generated-observer equality, parser/
mutation/provider/source-order checks, staging and shell/rendezvous tests.
The initial106-test selection exposed one overbroad new test assertion that also
matched `ps -p`; it was narrowed to the DTrace command. The focused26-test M3/
witness rerun passed. Final expanded selection and formatting results follow below.

Future supervisor validation, when builds are authorized:

```sh
# First provision a CLEAN d284f58 checkout and link it using build.sh --link-only.
# Verify both the literal pin and a clean status before compiling.
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
(cd tests/orbis && python3 -m unittest test_xi_m3_report)
```

Then rebuild/stage the matching kernel/runtime/observer together and follow W's
V1–V3 gating and private raw/public capture commands. Inside the new FreeBSD VM:

```sh
dtrace -l -n 'sce:xi::m3-runtime'
dtrace -C -e -Z -D M3_OBSERVER -D M3_RUNTIME -D M3_TARGET=$$ \
  -s /root/orbis/m3t1-observer.d
```

Expected outcomes, to assess separately:

* All previous64 PASS remain green. Gate0 keeps the previous complete trap,
  containment, status and no-guest-delivery signatures. Normal start_flags=0
  emits no M3 runtime witness reports.
* Every selected M3 leg reaches M3-READY with no missing-pid-provider or libproc
  grab error, resumes only afterward, and terminates/flushed observer status0.
  Native calibration rows still come from real kernel delivery/417 boundaries.
* Interpreter access faults have scalar classification/fixup, a successful owning
  HOST_SIGRETURN, then exact delivery and417 import witnesses. A compiled exact
  access site has the corresponding landing/codemap-site witness. Each translated
  build has one ordered deliver row; each successful417 has matching committed
  context and actual imported resume state. Missing rows/drops stay red.
* With guest_signals=1, recovered raw FreeBSD page faults with records reach CTL3
  with P/W from raw error bits, U=1 and guest-fetch I/D, rather than the old blanket
  XI_PAGE_ERROR_UNAVAILABLE stop. For example user read/write on absent pages
  produces4/6, present read/write5/7, and fetch adds16. A fault without raw evidence
  must still refuse exact delivery; no blanket promotion of guest-map projections.
* Prefixed rejected INT n reports instruction-start RIP/address exactly; ordinary
  unprefixed INT, successful INT3/4, ICEBP and other exception regressions stay green.
  Authored FLDENV/syscall/FNSTENV keeps FCS/FDS, while handler FP initialization and
  417 NONE reset clear them. The remaining selector-transport gap stays explicit.
* This repair does **not** promise25/25 M3 PASS: region/helper/fetch selection still
  exits78; nonfaulting block/S28 path proof and compilation critical-section
  deferral remain unproduced. Their matrices and the aggregate must remain red/
  NOT EXERCISED until real witnesses exist. V1 native landing/fixup/Drop/token/
  recursion acceptance and V4 raw/public pairing remain supervisor gates.

Final build-free selection passed **113/113**:

```sh
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses)
```

Rustfmt checks on changed Rust files, shell syntax checks, Python syntax/extraction
of the new C test generator, generated-observer equality and `git diff --check`
pass. The C test now also exercises the actual production dispatcher-phase
expression: witness REPORT does not acknowledge admissions; ordinary REPORT,
GUEST and RAISE_TRAP retain their existing phase. This test was not compiled.
The source handoff comprises the kernel report/phase gate and C/Rust report
constants; runtime witness/fault/import changes and regression sources; observer/
runner/parser checks; XI/W documentation and this appended section. All remain
uncommitted. No claim of FreeBSD compilation, observer attachment, recovery or
matrix acceptance follows from these host checks.

Final review tightened delivery causality further: a translated build must import
before the next build and before its417; a late delivery row now fails. The final
M3/witness selection passed **26/26** again after that change. The successful417
NONE regression also isolates417 without any subsequent signal import, and checks
that a failed417 retains selectors as an ordinary completion. Compiled regressions
remain unrun under the no-build instruction.

## Fourth repair cycle (2026-11-06, starting at 09f5fd68)

The fourth run reports **63 PASS / 26 FAIL**. Evidence was read in place from
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/check/20261106-194657/orbis/xlate-checks.log`.
No captures, Sony bytes, addresses or disassembly were copied. There are **24
image matrices** (22 non-S28, two S28), plus the aggregate matrix verdict; these
25 failures and the smoke regression account for all 26. The observer attaches,
but attachment does not establish successful flush/termination: the saved exact
fault runs also contain observer/DTrace failure statuses.

Source changes and portable tests only: no kernel, runtime production, guest,
image build, VM, commit, push, pin/upstream edit or remote sync. The clean local
x86jit link now resolves to the requested d284f58 checkout. `bd prime` and
`bd search m3t1` cannot open the shared Dolt database (`openat LOCK: operation
not permitted`); the workspace gate lock is also unwritable. Both instructed
Beads skill locations remain absent. Supervisor must attach these findings to
existing M3t tracking; no bead was closed.

### 1. Static smoke regression: incorrect selector expectation

**Cause, proved:** cycle 3 changed this smoke import to `SignalContext` while
leaving the old syscall-retention assertion. The smoke's exported image still
round-trips exactly; only the post-import local FCS/FDS expectation is wrong.
Intel SDM Vol. 1, section 8.1.8, “x87 FPU Instruction and Operand (Data)
Pointers,” specifies that FXRSTOR/XRSTOR in 64-bit mode with REX.W=1 load full
FIP/FDP and clear FCS/FDS. See the
[Intel SDM](https://cdrdv2-public.intel.com/868137/325462-089-sdm-vol-1-2abcd-3abcd-4.pdf).
XI v3 carries that wide image; it has no selector slots. Therefore changing the
runtime back to preserving preceding selectors on signal imports would be wrong.

**Fix/tests:** correct the smoke assertion to require cleared selectors, retaining
the full 512-byte image equality, FOP/full-width pointer checks, actual x87 JIT
execution and compiled-cache check. Enable the existing smoke module under host
`cfg(test)`; previously the normal workspace suite never compiled or ran its
three tests. The smoke and ordinary-syscall selector-retention/signal-reset
regressions now execute and pass. No runtime import behavior was relaxed.

### 2. S28 markers: public parser defect and independent producer stop

Both native legs emit the complete nine authored S28 checks. Public legs also
emit original-module startup output **before** the first check. The parser
incorrectly treated that prefix as part of the authored marker grammar.
Both translated legs emit only the first three checks (handlers, mask, FS base).
Exactly these six authored checks are absent:

- `417 Sony signal context returns to edited RIP with preserved state`
- `Sony alternate stack setup`
- `Sony self signal uses alternate stack`
- `433 self signal handler returns normally through 417`
- `Sony self signal restores original mask`
- `Sony signal frame complete`

**Parser fix:** public marker parsing starts at the first authored check (or
M3T1 marker for the other public images). Startup bytes remain in the complete
stdout/syscall differential and must have independently traced, completed
stdout writes ending at the marker boundary. The stdout evidence checker now
distinguishes fd1 from stderr and other writes; those other syscalls remain in
the full differential, including wait-fixture interrupted pipe writes. Marker
order, extras, duplicates, missing checks and failures remain strict; the error
now names missing authored checks. No prefix is discarded from comparison.

**Producer cause/remaining limitation:** these are not six misspelled markers.
Both translated S28 legs report `XI_PAGE_ERROR_UNAVAILABLE`, no guest trap or
delivery, and stop before the first handler. Our authored `signal_fault_pc`
reads null. The identity window starts above the low-address guard; x86jit
rejects this as GuestMap without making a recoverable host access. In d284f58,
`memory_exit` supplies neither a raw host #PF nor an architectural guest error
code for that path. The runtime's selected identity-backing policy therefore
has nothing to project; CTL3 correctly refuses the unavailable sentinel with
delivery enabled. The marker parser cannot repair that producer capability.
This cycle **does not fix or accept S28 execution**: a genuine error-code
producer/policy extension is still needed, distinct from the public-parser fix.
No guessed page-error bits, low-host-memory access, fixture replacement or
three-marker acceptance was added. Separately, native exact-state calibration
already differs in `rdi`; that remains red too.

**Tests:** synthetic public startup/stdout and stderr; altered prefix still
fails the complete differential; missing/reordered/extra/duplicate S28 markers
still fail; the actual host smoke is exercised as described above.

### 3. Exhaustive verdict and offline replay

**Cause:** the first `XL-M3-NOT-EXERCISED` raised before parsing any available
native/interpreter/block evidence. Later checks likewise stopped at the first
bad leg/cell; a missing profile prevented otherwise available state comparisons.

**Fix:** validate unsupported-profile records strictly (including duplicates,
malformed lines and contradictions with an actual run), then evaluate all
available runs and source cells. Independent status, marker/write evidence,
observer integrity, registration/census/placement, signal/417 sequence, tier/
recovery/deferral proof, native calibration and cross-leg state/stream checks
contribute to each cell result. Failed observer/DTrace status remains a failure
while allowing inspection of available records; other callers of `_parse`
retain its previous fail-fast behavior. Missing structural prerequisites prevent
a dependent comparison, never a PASS. Missing tier proof no longer suppresses
an available state comparison. Public detail and optional `cell_results` contain
controlled cell/tier/status/reasons and differing field names only. Private
helper exceptions remain private. No state value, pointer or raw payload is
included in a public result.

All required region cells, and the exact-fault compiled-helper/lifter-fetch
runs, remain **NOT EXERCISED**, pending xj-ir6.18. The aggregate remains FAIL.
The replay below uses the unchanged saved evidence through the repaired oracle;
it is not a prediction that source repairs made this old run green. Four
translated cells pass: interpreter `query` and `ignored-blocked` in raw and
public shadow matrices. **114 available translated cells fail**, including every
block cell. There are **102 unsupported required cell/run combinations**. An
available run with a missing witness is reported FAIL with its explicit
NOT EXERCISED reason; it is never promoted to a calibrated pass.

Table groups cells only when their complete controlled reason sets match.
Native columns combine the two calibration legs (their reported results match).
`—` means S28 has no interpreter tier in its authored contract. `F(...)` means
FAIL with reason codes defined below; PASS names are explicit. All non-S28
matrices additionally have NOT EXERCISED region; both exact-fault matrices also
have NOT EXERCISED compiled-helper and lifter-fetch, covering all source cells
executed by those additional runs. These unsupported runs are not shown as
interpreter/block results.

| Matrix | Native calibration | Interpreter | Block |
|---|---|---|---|
| `xlate_code_signal` | `rewrite, remap, reprotect` F(R29) | `rewrite` F(R24,R35,R25,R19,R22,R23,R15,R27)<br>`remap, reprotect` F(R24,R35,R25,R19,R22,R21,R15,R27) | `rewrite` F(R24,R35,R25,R19,R22,R23,R15,R27)<br>`remap, reprotect` F(R24,R35,R25,R19,R22,R21,R15,R27) |
| `xlate_code_signal_public` | `rewrite, remap, reprotect` F(R08,R29) | `rewrite` F(R08,R24,R35,R25,R19,R20,R22,R31,R15,R27)<br>`remap, reprotect` F(R08,R24,R35,R25,R19,R20,R22,R21,R15,R27) | `rewrite` F(R08,R24,R35,R25,R19,R20,R22,R31,R15,R27)<br>`remap, reprotect` F(R08,R24,R35,R25,R19,R20,R22,R21,R15,R27) |
| `xlate_exact_fault` | `load, store, rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` F(R30,R08) | `load` F(R30,R08,R24,R35,R25,R19,R20,R22,R31,R15,R27)<br>`store` F(R30,R08,R24,R35,R25,R19,R20,R22,R23,R15,R27)<br>`rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` F(R30,R08,R24,R35,R25,R19,R20,R22,R21,R15,R27) | `load` F(R30,R08,R24,R33,R35,R36,R25,R19,R20,R15,R27,R11)<br>`store` F(R30,R08,R24,R33,R35,R36,R25,R19,R20,R23,R15,R27)<br>`rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` F(R30,R08,R24,R33,R35,R36,R25,R19,R20,R21,R15,R27) |
| `xlate_exact_fault_public` | `load, store, rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` F(R30,R08,R24,R26,R35) | `load` F(R30,R08,R24,R35,R25,R19,R20,R22,R31,R15,R27)<br>`store` F(R30,R08,R24,R35,R25,R19,R20,R22,R23,R15,R27)<br>`rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` F(R30,R08,R24,R35,R25,R19,R20,R22,R21,R15,R27) | `load` F(R30,R08,R24,R18,R35,R36,R25,R19,R20,R31,R15,R27)<br>`store` F(R30,R08,R24,R18,R35,R36,R25,R19,R20,R23,R15,R27)<br>`rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` F(R30,R08,R24,R18,R35,R36,R25,R19,R20,R21,R15,R27) |
| `xlate_sig_async` | `spin` F(R28) | `spin` F(R01,R04,R27,R09) | `spin` F(R03,R01,R04,R27,R06) |
| `xlate_sig_async_public` | `spin` F(R28,R07) | `spin` F(R31,R04,R27) | `spin` F(R03,R01,R04,R27) |
| `xlate_sig_edit` | `state` PASS | `state` F(R10) | `state` F(R03,R10) |
| `xlate_sig_edit_public` | `state` F(R24,R35,R36,R23,R16,R17) | `state` F(R24,R35,R19,R34,R32,R22,R23,R15,R27) | `state` F(R24,R35,R19,R34,R32,R22,R23,R15,R27) |
| `xlate_sig_nested` | `altstack, same-ast` PASS | `altstack` F(R24,R35,R25,R19,R34,R32,R22,R31,R15)<br>`same-ast` F(R24,R35,R25,R19,R34,R32,R22,R21,R15) | `altstack` F(R24,R35,R25,R19,R34,R32,R22,R31,R15)<br>`same-ast` F(R24,R35,R25,R19,R34,R32,R22,R21,R15) |
| `xlate_sig_nested_public` | `altstack` F(R29)<br>`same-ast` PASS | `altstack` F(R24,R35,R25,R19,R34,R32,R22,R23,R15,R27)<br>`same-ast` F(R24,R35,R25,R19,R34,R32,R22,R21,R15) | `altstack` F(R24,R35,R25,R19,R34,R32,R22,R23,R15,R27)<br>`same-ast` F(R24,R35,R25,R19,R34,R32,R22,R21,R15) |
| `xlate_sig_shadow` | `query, ignored-blocked` PASS<br>`nodefer, action-mask` F(R29) | `query, ignored-blocked` PASS<br>`nodefer, action-mask` F(R31,R27) | `query, ignored-blocked` F(R03)<br>`nodefer, action-mask` F(R03,R27,R12) |
| `xlate_sig_shadow_dfl` | `trap-dfl` PASS | `trap-dfl` F(R35,R36,R34,R32,R15) | `trap-dfl` F(R35,R36,R34,R32,R03,R15) |
| `xlate_sig_shadow_dfl_public` | `trap-dfl` PASS | `trap-dfl` F(R35,R36,R34,R32,R15) | `trap-dfl` F(R35,R36,R34,R32,R03,R15) |
| `xlate_sig_shadow_ign` | `trap-ign` PASS | `trap-ign` F(R35,R36,R34,R32,R15) | `trap-ign` F(R35,R36,R34,R32,R03,R15) |
| `xlate_sig_shadow_ign_public` | `trap-ign` PASS | `trap-ign` F(R35,R36,R34,R32,R15) | `trap-ign` F(R35,R36,R34,R32,R03,R15) |
| `xlate_sig_shadow_masked` | `trap-masked` PASS | `trap-masked` F(R35,R36,R34,R32,R15) | `trap-masked` F(R35,R36,R34,R32,R03,R15) |
| `xlate_sig_shadow_masked_public` | `trap-masked` PASS | `trap-masked` F(R35,R36,R34,R32,R15) | `trap-masked` F(R35,R36,R34,R32,R03,R15) |
| `xlate_sig_shadow_public` | `query, ignored-blocked` PASS<br>`nodefer, action-mask` F(R29) | `query, ignored-blocked` PASS<br>`nodefer, action-mask` F(R27,R12) | `query, ignored-blocked` F(R03)<br>`nodefer, action-mask` F(R31,R27) |
| `xlate_sig_shadow_reset` | `reset-dfl` F(R29) | `reset-dfl` F(R31,R27) | `reset-dfl` F(R31,R27) |
| `xlate_sig_shadow_reset_public` | `reset-dfl` F(R29) | `reset-dfl` F(R27,R12) | `reset-dfl` F(R03,R27,R12) |
| `xlate_sig_wait` | `eintr, restart, restart-edit` F(R28) | `eintr` F(R04,R27,R14)<br>`restart, restart-edit` F(R04,R27,R13) | `eintr, restart, restart-edit` F(R31,R04,R27) |
| `xlate_sig_wait_public` | `eintr, restart, restart-edit` PASS | `eintr, restart, restart-edit` F(R31,R04) | `eintr, restart, restart-edit` F(R03,R04,R14) |
| `signal_frame` | `frame` F(R29) | — | `frame` F(R05,R35,R02,R19,R34,R32,R15,R27) |
| `signal_frame_public` | `frame` F(R29) | — | `frame` F(R05,R35,R02,R19,R34,R32,R15,R27) |

Controlled reason codes (no captured values):

- **R01:** NOT EXERCISED: missing compilation critical-section deferral proof
- **R02:** NOT EXERCISED: missing exact-state observer
- **R03:** NOT EXERCISED: missing tier materialization/execution/site proof
- **R04:** Orbis/status/stdout/trap stream differs
- **R05:** S28 exact marker set: missing 417 Sony signal context returns to edited RIP with preserved state; Sony alternate stack setup; Sony self signal uses alternate stack; 433 self signal handler returns normally through 417; Sony self signal restores original mask; Sony signal frame complete
- **R06:** async boundary lacks native calibration
- **R07:** async state outside authored boundaries
- **R08:** dtrace failed
- **R09:** exact-state divergence at async boundary: trapno
- **R10:** exact-state divergence: addr, fpstate
- **R11:** exact-state divergence: fpstate
- **R12:** exact-state divergence: rdi, trapno, err, addr
- **R13:** exact-state divergence: trapno, err
- **R14:** exact-state divergence: trapno, err, addr
- **R15:** incomplete Orbis/status/stdout/trap stream
- **R16:** incomplete native calibration stream
- **R17:** incomplete native exact-state calibration
- **R18:** incomplete public startup write evidence
- **R19:** invalid XI registration/span/pin/flags/stats proof
- **R20:** invalid native syscall census
- **R21:** missing/ambiguous cell owner
- **R22:** missing/duplicate successful guest417 syscall
- **R23:** missing/duplicated signal or 417
- **R24:** missing/reordered handler/417/continuation or failed cell
- **R25:** missing/unexpected exact-state cell
- **R26:** missing/unexpected terminal guest exit
- **R27:** native calibration failed
- **R28:** native calibration stream differs
- **R29:** native exact-state calibration differs: rdi
- **R30:** observer failed
- **R31:** replayed/recursive host token
- **R32:** runtime stop: XI_PAGE_ERROR_UNAVAILABLE
- **R33:** truncated/missing marker write evidence
- **R34:** unexpected signal/refusal/diagnostic stop
- **R35:** unexpected status/fatal signal
- **R36:** unexpected/missing guest signal or recovery boundary

### 4. Software INT with an exception-number vector

**Cause:** `trap()` chose hardware EXC for numeric vectors 0/6/12/13/16 before
consulting d284f58's software-interrupt provenance. Thus a prefixed `INT 6`
could be stamped as UD rather than a rejected software gate, with the wrong
RIP, trap number and error metadata.

**Fix:** `FaultOrigin::SoftwareInterrupt` takes precedence over that numeric
fallback. Rejected gates use `FaultMetadata::instruction_rip`, including all
prefixes. Successful CD 03/CD 04 retain the saved post-instruction RIP. No
byte-length subtraction or scan for embedded CD bytes was introduced.

**Tests:** interpreter and eager JIT execute authored CD 06, 66 CD 06, CD 0D,
CD 03 and CD 04. Rejected cases require INTN, instruction-start stop/context/
fault RIP, FreeBSD protection trap and IDT error metadata. The same loop also
covers INT 0/12/16 and prior prefixed rejected-gate examples. Existing real
UD2/divide/ICEBP/CC and embedded-CD-immediate tests remain green.

### Cycle 4 validation and handoff

Cargo tests **were compiled and executed successfully in this sandbox**, using
Rust 1.98.1 and the clean, unchanged d284f58 checkout: **122 passed** (9 c1gate,
23 c1run, 88 translator including all three smoke tests, one xi-abi and one
C/Rust layout probe). The four existing upstream libc-signature warnings remain.
The broad Python 3.14.7 selection passed **119/119**. The final focused M3
rerun passed **25/25**, including the additional profile-plus-state-divergence regression. These
tests cover unsupported tiers with supported-cell passes, independent failures
in different tiers/cells, continued comparison after missing tier proof, failed
observer status, strict unsupported-profile framing, public startup retention,
and unchanged marker/privacy failures. Formatting and `git diff --check` pass.

```sh
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses)
```

Reproduce the offline per-cell report without copying a capture (only controlled
verdict text is printed):

```sh
python3 - <<'PY'
from pathlib import Path
import re, sys
sys.path.insert(0, 'tests/orbis')
import xlate_trace as x
path = Path('/Users/mikolajmikolajczyk/src/orbkit-dev/obj/check/20261106-194657/orbis/xlate-checks.log')
for chunk in re.split(r'^(?:PASS|FAIL)  ', path.read_text(), flags=re.M):
    title, _, out = chunk.partition('\n')
    match = re.fullmatch(r'S32 M3t-1: (\w+) exact-state matrix', title)
    if match:
        ok, detail = x.m3_verdict(out, match[1])
        print(match[1], 'PASS' if ok else 'FAIL')
        print(detail)
PY
```

Changed sources: runtime `run.rs` (INT provenance/tests), `smoke.rs` (SDM-correct
assertion), `lib.rs` (host smoke test inclusion); `xlate_trace.py` (complete
verdict/public marker and write parsing), its authored regression tests, and this
appended handoff/table. Private host test logs are
`/private/tmp/m3t1-cycle4-{cargo,host,final-m3}.log`; no VM capture was written
there. All changes remain uncommitted. No architecture/ADR, tools/pins, build
patch, FreeBSD-source or upstream file was edited. Next supervisor validation
must separately establish the smoke/INT fixes in FreeBSD and address the listed
producer/calibration/proof failures; neither this replay nor the parser fix
establishes live S28/M3 acceptance.

## Fifth repair cycle (2026-11-06, starting at 758db6bc)

Read the newest saved run, `obj/check/20261106-203811/`, in place:
`orbis/xlate-checks.log` and `orbis/console.log`. The reported overall result
is 64 PASS / 25 FAIL. No raw capture, Sony bytes, captured addresses or
disassembly was copied into the repository. No commit, push, remote sync,
kernel/image/guest executable build, VM run, pin/upstream/FreeBSD source edit,
or architecture/ADR edit was performed. `bd prime`/`bd search M3t` were blocked
by the shared Dolt `openat LOCK: operation not permitted`; the Beads skill
remains absent at both instructed locations. No bead was closed. This is a
repair handoff with unresolved failures, **not M3t-1 acceptance**.

### Native calibration first

1. **Own TID in RDI — confirmed, repaired as a named relation.** Both native
   samples of coherence, nested altstack, shadow nodefer/action-mask/reset and
   S28 self-signal retain their own thread ID in RDI after syscall 433. It is
   not a stack pointer or ASLR difference. `M3_SELF_TID` compares that field to
   its leg's independently identified owning thread, requiring a traced,
   successful 433 targeting that thread and signal in the authored self-signal
   fixture. Context/resume must retain that same value; an edit, wrong target,
   missing syscall, or nonmatching register stays exact and fails. All other
   fields remain compared. Mutation tests cover these negative cases. The
   native nested, shadow/reset and public S28 calibrations now pass offline.

2. **Raw S28 RBX — confirmed CPU-dependent fixture state, source repair.**
   The differing word decodes as CPUID leaf 1 EBX: identical logical-count and
   cache-line fields, different initial APIC-ID byte, low byte zero. Our
   `avx_available` leaves EBX live and the compiler's partial SETC can retain
   its upper bytes. `signal_self` now saves the C caller's RBX and establishes
   a fixed complete RBX before the actual self-signal syscall, then restores
   the caller on return. No CPU/APIC bits were masked by the oracle. The old
   raw S28 capture still fails RBX calibration; source changes cannot change
   that evidence. Public S28 had only the independent RDI problem.

3. **Raw async/wait stream mismatch — confirmed scheduling-dependent calls,
   source repair.** Native async differs in the number of sender nanosleep
   polls. Native wait additionally differs in parent child-liveness probes
   returning success versus ESRCH, and in sender handled-state sleep polls.
   Stdout and native exact machine-state samples agree. `m3_wait` now waits on
   the existing release/acquire words using PAUSE, under the outer leg timeout,
   without a scheduling-dependent syscall count. Join waits for the real 431
   completion word, performs twenty fixed grace ticks, then requires one real
   child-targeted ESRCH result. Slow teardown fails the fixture precondition;
   time alone never proves exit. The fixed read-interruption setup delay and
   handler validation remain. No wait/wake/sleep/error trace was normalized
   away. These old native raw streams remain red offline.

4. **Public async boundary — confirmed symbol relocation error, repaired.**
   `nm` supplies link-time symbols. The public zero-based PIE executes with
   `SCE_EXEC_BASE` from our `sce_dynlib.c`; the oracle had compared link-time
   values to relocated PCs. Apply that loader relation to all six staged
   symbols, without learning any boundary from handler samples. Every saved
   native public async event then names the authored `m3_spin_e` boundary and
   native calibration passes. Raw ET_EXEC symbols remain absolute. Existing
   mutations still reject an interior instruction, missing/duplicate symbols,
   uncalibrated event/PC pairs and state differences. Two native runs need not
   cover every event at every boundary: an uncovered translated sample still
   fails; there is no interpolation from another PC or event.

5. **DTrace/observer failures — confirmed OOM, resource repair not yet proved.**
   Actual DTrace stderr reports only `buffer size lowered to 2m` and
   `aggregation size lowered to 2m`, with exit 137. There is no compiler,
   invalid-probe, copyin-fault or drop diagnostic in this run. The private
   console independently reports the coherence/exact translated processes and
   DTrace processes killed with `failed to reclaim memory`. Native guests
   finish; the shared base tracer later dies during translated legs, making
   the complete session unusable. This is not evidence of a native compiler
   failure. The observer now requests 2 MiB buffers/dynamic storage and 256-byte
   string slots instead of 16 MiB and 4096-byte slots (fixture/cell strings fit
   comfortably). Full state arrays and printf payloads are unchanged. Remove
   the 8192-call fixture warm loops: one real warm execution suffices for cache
   coherence setup; the separate actual tier/site witnesses remain mandatory.
   This reduces work and pressure but does **not** establish that runtime/JIT
   memory growth is fixed. The saved run has no allocation profile proving the
   dominant allocator. Another authorized run must establish bounded memory.
   Per-leg observer exit status is now associated with its adjacent XL-PID;
   a translated observer failure no longer falsely labels successful native
   observers. Unscoped historical statuses and base-tracer failure remain
   global failures, with mutation coverage.

6. **Public edit's missing second handler/417 — source-supported TLS cause,
   fixture repair pending live validation.** Native legs record both intended
   SIGILL boundaries, one successful 417, then an unintended low-address SEGV;
   stdout ends at the first handler/return417 markers. Our first 417 changes
   FS to an authored small test array. The second UD2 enters the public
   dispatch path before our handler can restore it. Unlike the raw trampoline,
   that path needs working public TLS. After capturing the actual edited FS/GS
   loads and FP/vector/flags, assembly now restores the original FS with the
   supported raw guest sysarch operation before the second UD2. The second
   417 still restores GS and confirms original FS, and both frames remain in
   the exact comparison. No Sony trampoline was read or disassembled; the
   TLS diagnosis is an inference from our control flow and saved boundaries.
   A failed restore still fails the complete fixture/state comparison. The
   saved public edit run cannot become green through this source repair.

7. **Public exact's eleven native FAIL markers — unresolved assertion cause.**
   Both native legs execute all eleven handler/417/continuation sequences and
   exit normally with status eleven, one failed cell each. This is distinct
   from the translated OOM. Saved observer states calibrate against each other,
   but the fixture combines many internal assertions into one FAIL marker;
   the capture does not include its entry snapshot/results or assertion reason.
   It cannot establish whether entry FP, saved state or continuation checks
   failed. Add controlled `M3-CHECK 1 exact <cell> <reason>` stderr diagnostics
   for saved signal/GPR/flags/base/FP/address, handler control/vector checks and
   continuation state. They contain names only; no values or bytes. Marker
   stdout, failure status, syscall writes and full differential stay strict.
   Also recognize a traced normal nonzero `_exit(status)` as completed output
   evidence; it still fails the required zero-status/pass-marker checks.
   No claim that this native failure is resolved is justified without the
   new diagnostics. It remains a calibration blocker in the replay.

Whole-stream native calibration and cell state calibration now precede their
translated comparisons. An invalid native baseline yields a calibration failure,
not a speculative translated state divergence. Independent missing tier,
registration, handler, status and other structural checks still run.

### Translated cells after calibration

- **False host-token recursion — confirmed formatting defect, repaired.**
  The apparent bad tokens have bit 63 set; D's `%d` printed uint64_t as negative
  decimal. There is no overlapping live token or reuse in these saved sequences.
  New observer rows print opaque tokens in hex. Wire v1 replay accepts its
  signed-decimal representation only within signed-64/unsigned-64 width and
  reinterprets the same 64 bits. Zero, width overflow, reuse, wrong owner,
  wrong return and recursion remain failures. No token is discarded or
  renumbered. Tests include high-bit tokens, negative overflow, unsigned overflow
  and an altered signed return token. This exposes the real remaining state
  differences in shadow/reset/wait rather than accepting those cells.

- **`addr` and FP in raw edit — confirmed separate defects.** Our dispatcher
  assigned the signal-specific instruction address to saved mcontext `addr`
  for non-page traps. Public FreeBSD amd64 `exception.S` explicitly clears
  `TF_ADDR` in the non-page trap macros. Publish zero there; CTL3 continues to
  receive the exact signal-specific instruction address for `si_addr`. Fault
  tests retain distinct si_addr/saved-address assertions, including a seeded
  old address and both backends' rejected-INT cases. Page-fault addresses are
  unchanged. The saved native edit FIP/FDP bytes are zero while the engine
  updates them after FLD1. Instead of masking pointers/FOP or accepting an AMD
  exception, both edit and exact fixtures now explicitly author zero pointers,
  selectors and FOP with FNSTENV/FLDENV after initializing live ST values.
  The full FP comparison remains. A new interpreter/JIT test executes that
  instruction sequence and requires zero pointers/FOP, two nonempty ST values,
  TOP and control word. This changes the fixture precondition, not the claimed
  fidelity of instruction-updated x87 pointers across a signal.

- **Shadow/reset/wait `trapno, err, addr` — partly repaired, still blocked.**
  Native syscall-path frames contain trap-stack residue in trapno and addr;
  the first native sample can retain a prior page-fault image, later samples
  another trapframe value. These are not ASLR pointers to a fixture allocation.
  Public FreeBSD `fast_syscall_common` writes `TF_ERR=2`, but does not initialize
  TF_TRAPNO or TF_ADDR; a kernel-stack slot's previous occupant determines those
  words. XI had retained zero error as well as its own virtual metadata.
  Publication now sets the defined syscall error field to two; the syscall
  entry test requires it, and the existing 417/immediate-delivery tests retain
  edited context metadata after successful 417. **No rule yet relates the two
  uninitialized native words to independent per-leg syscall-entry provenance.**
  They are neither dropped nor guessed from a sampled native value. A future
  fixture must author that input state, or the supervisor must specify and
  witness a named preservation relation for native entry scratch and XI virtual
  metadata. Full comparisons stay red until then.

- **`XI_PAGE_ERROR_UNAVAILABLE` — still present, confirmed map-boundary path.**
  Both tiers of nested, the three fatal shadow variants, S28 block and the
  unintended public-edit TLS fault still report it. Nested/fatal/S28 authored
  accesses target null, below the registered identity window. The engine
  returns GuestMap/UnmappedMemory without executing a host access. Consequently
  no FreeBSD raw-host upcall/classification record exists to project. The
  existing kernel raw path would preserve the native trapframe in sf_uc,
  copy ksiginfo separately into XiHostEvent, and the runtime would extract
  mc_trapno/mc_err/mc_addr before `classify_with_raw_fault`; the dispatcher
  requires FreeBSD #PF trap 12 and an available error word. None of that is
  entered for an out-of-window address. CTL3 checks the unavailable sentinel
  with delivery enabled **before** its vm_fault_trap mapping path and refuses
  EOPNOTSUPP, so no guest handler can appear. This is not an offset or lost
  kernel-delivery record proved by the saved run. It still needs an explicit
  error-code producer for engine GuestMap faults or an approved excluded-map
  policy; there are no guessed #PF bits, low host accesses, alternate fixtures
  or accepted sentinel frames in this repair. The intentional null fixtures
  stay intact. Public edit removes an unintended cause of the same stop only.

- **Missing state/cell/417/status/proof and write evidence** in coherence/exact
  translated legs follow OOM termination/tracer loss; in nested/S28/public edit
  they follow the unavailable-error stop. Later cells never ran, so missing
  owner is expected evidence of truncation, not a different parser success.
  No rows, writes, native census, stats or signals were fabricated. Exact's
  available state is not compared to its invalid native session. The four
  query/ignored-blocked interpreter cells remain the only translated PASS cells.

- **Tier and deferral gaps remain real.** Nonfaulting block cells have no
  materialization/execution/site witness at this pin. Async lacks a compiler
  critical-section/lock-release deferral witness, and some translated event/PC
  combinations lack either native sample. Region/helper/fetch remain NOT
  EXERCISED pending xj-ir6.18. Neither one warm execution nor a marker grants
  compiled or deferral proof. These gaps are not source-fixed by this cycle.

### Fifth-cycle offline replay of unchanged saved evidence

Only the corrected oracle is applied to the saved run. Source/fixture changes
are **not** retroactively applied to it. Calibration gates comparisons; missing
evidence stays red. Per-column groups have identical complete reason sets.
Native1 and native2 verdict/reason sets agree in every row; that column combines
both. PASS/FAIL applies to cells, not a fresh VM result.

Translated: **4 PASS / 114 FAIL / 102 NOT EXERCISED** cell/run combinations.
Native calibration: **26 PASS / 34 FAIL** cell pairs. All 24 individual matrices and the aggregate remain FAIL.

| Matrix | Native calibration | Interpreter | Block |
|---|---|---|---|
| `xlate_code_signal` | `rewrite, remap, reprotect` FAIL (C07) | `rewrite` FAIL (C07,C19,C29,C20,C14,C15,C17,C18,C22)<br>`remap, reprotect` FAIL (C07,C19,C29,C20,C14,C15,C17,C16,C22) | `rewrite` FAIL (C07,C19,C29,C20,C14,C15,C17,C18,C22)<br>`remap, reprotect` FAIL (C07,C19,C29,C20,C14,C15,C17,C16,C22) |
| `xlate_code_signal_public` | `rewrite, remap, reprotect` FAIL (C07) | `rewrite` FAIL (C07,C19,C29,C20,C14,C15,C17,C18,C22)<br>`remap, reprotect` FAIL (C07,C19,C29,C20,C14,C15,C17,C16,C22) | `rewrite` FAIL (C07,C19,C29,C20,C14,C15,C17,C18,C22)<br>`remap, reprotect` FAIL (C07,C19,C29,C20,C14,C15,C17,C16,C22) |
| `xlate_exact_fault` | `load, store, rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` FAIL (C07) | `load` FAIL (C07,C19,C29,C20,C14,C15,C17,C22)<br>`store` FAIL (C07,C19,C29,C20,C14,C15,C17,C18,C22)<br>`rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` FAIL (C07,C19,C29,C20,C14,C15,C17,C16,C22) | `load` FAIL (C07,C25,C19,C27,C29,C30,C20,C14,C15,C22)<br>`store` FAIL (C07,C25,C19,C27,C29,C30,C20,C14,C15,C18,C22)<br>`rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` FAIL (C07,C25,C19,C27,C29,C30,C20,C14,C15,C16,C22) |
| `xlate_exact_fault_public` | `load, store, rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` FAIL (C07,C19,C29) | `load` FAIL (C07,C19,C29,C20,C14,C15,C17,C22)<br>`store` FAIL (C07,C19,C29,C20,C14,C15,C17,C18,C22)<br>`rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` FAIL (C07,C19,C29,C20,C14,C15,C17,C16,C22) | `load` FAIL (C07,C25,C19,C13,C29,C30,C20,C14,C15,C22)<br>`store` FAIL (C07,C25,C19,C13,C29,C30,C20,C14,C15,C18,C22)<br>`rmw, vector, x87-helper, split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw` FAIL (C07,C25,C19,C13,C29,C30,C20,C14,C15,C16,C22) |
| `xlate_sig_async` | `spin` FAIL (C23) | `spin` FAIL (C01,C22) | `spin` FAIL (C03,C01,C22) |
| `xlate_sig_async_public` | `spin` PASS | `spin` FAIL (C01,C04,C06) | `spin` FAIL (C03,C01,C04,C06) |
| `xlate_sig_edit` | `state` PASS | `state` FAIL (C08) | `state` FAIL (C03,C08) |
| `xlate_sig_edit_public` | `state` FAIL (C19,C29,C30,C18,C11,C12) | `state` FAIL (C19,C21,C29,C14,C28,C26,C17,C18,C22) | `state` FAIL (C19,C21,C29,C14,C28,C26,C17,C18,C22) |
| `xlate_sig_nested` | `altstack, same-ast` PASS | `altstack` FAIL (C19,C21,C29,C20,C14,C28,C26,C17,C18,C10)<br>`same-ast` FAIL (C19,C21,C29,C20,C14,C28,C26,C17,C16,C10) | `altstack` FAIL (C19,C21,C29,C20,C14,C28,C26,C17,C18,C10)<br>`same-ast` FAIL (C19,C21,C29,C20,C14,C28,C26,C17,C16,C10) |
| `xlate_sig_nested_public` | `altstack, same-ast` PASS | `altstack` FAIL (C19,C21,C29,C20,C14,C28,C26,C17,C18,C10)<br>`same-ast` FAIL (C19,C21,C29,C20,C14,C28,C26,C17,C16,C10) | `altstack` FAIL (C19,C21,C29,C20,C14,C28,C26,C17,C18,C10)<br>`same-ast` FAIL (C19,C21,C29,C20,C14,C28,C26,C17,C16,C10) |
| `xlate_sig_shadow` | `query, ignored-blocked, nodefer, action-mask` PASS | `query, ignored-blocked` PASS<br>`nodefer, action-mask` FAIL (C09) | `query, ignored-blocked` FAIL (C03)<br>`nodefer, action-mask` FAIL (C03,C09) |
| `xlate_sig_shadow_dfl` | `trap-dfl` PASS | `trap-dfl` FAIL (C21,C29,C30,C28,C26,C10) | `trap-dfl` FAIL (C21,C29,C30,C28,C26,C03,C10) |
| `xlate_sig_shadow_dfl_public` | `trap-dfl` PASS | `trap-dfl` FAIL (C21,C29,C30,C28,C26,C10) | `trap-dfl` FAIL (C21,C29,C30,C28,C26,C03,C10) |
| `xlate_sig_shadow_ign` | `trap-ign` PASS | `trap-ign` FAIL (C21,C29,C30,C28,C26,C10) | `trap-ign` FAIL (C21,C29,C30,C28,C26,C03,C10) |
| `xlate_sig_shadow_ign_public` | `trap-ign` PASS | `trap-ign` FAIL (C21,C29,C30,C28,C26,C10) | `trap-ign` FAIL (C21,C29,C30,C28,C26,C03,C10) |
| `xlate_sig_shadow_masked` | `trap-masked` PASS | `trap-masked` FAIL (C21,C29,C30,C28,C26,C10) | `trap-masked` FAIL (C21,C29,C30,C28,C26,C03,C10) |
| `xlate_sig_shadow_masked_public` | `trap-masked` PASS | `trap-masked` FAIL (C21,C29,C30,C28,C26,C10) | `trap-masked` FAIL (C21,C29,C30,C28,C26,C03,C10) |
| `xlate_sig_shadow_public` | `query, ignored-blocked, nodefer, action-mask` PASS | `query, ignored-blocked` PASS<br>`nodefer, action-mask` FAIL (C09) | `query, ignored-blocked` FAIL (C03)<br>`nodefer, action-mask` FAIL (C03,C09) |
| `xlate_sig_shadow_reset` | `reset-dfl` PASS | `reset-dfl` FAIL (C09) | `reset-dfl` FAIL (C03,C09) |
| `xlate_sig_shadow_reset_public` | `reset-dfl` PASS | `reset-dfl` FAIL (C09) | `reset-dfl` FAIL (C03,C09) |
| `xlate_sig_wait` | `eintr, restart, restart-edit` FAIL (C23) | `eintr, restart, restart-edit` FAIL (C22) | `eintr, restart, restart-edit` FAIL (C03,C22) |
| `xlate_sig_wait_public` | `eintr, restart, restart-edit` PASS | `eintr, restart, restart-edit` FAIL (C04,C09) | `eintr, restart, restart-edit` FAIL (C03,C04,C09) |
| `signal_frame` | `frame` FAIL (C24) | — | `frame` FAIL (C05,C21,C29,C02,C14,C28,C26,C22) |
| `signal_frame_public` | `frame` PASS | — | `frame` FAIL (C05,C21,C29,C02,C14,C28,C26,C10) |

Every non-S28 matrix additionally has NOT EXERCISED region; both exact-fault
matrices also have NOT EXERCISED compiled-helper and lifter-fetch across all
eleven cells, accounting for all 102 unsupported combinations. These remain
pending xj-ir6.18. An available block cell missing a witness stays FAIL.

Complete controlled reason-code legend (no captured values):

- **C01:** NOT EXERCISED: missing compilation critical-section deferral proof
- **C02:** NOT EXERCISED: missing exact-state observer
- **C03:** NOT EXERCISED: missing tier materialization/execution/site proof
- **C04:** Orbis/status/stdout/trap stream differs
- **C05:** S28 exact marker set: missing 417 Sony signal context returns to edited RIP with preserved state; Sony alternate stack setup; Sony self signal uses alternate stack; 433 self signal handler returns normally through 417; Sony self signal restores original mask; Sony signal frame complete
- **C06:** async boundary lacks native calibration
- **C07:** dtrace failed
- **C08:** exact-state divergence: addr, fpstate
- **C09:** exact-state divergence: trapno, err, addr
- **C10:** incomplete Orbis/status/stdout/trap stream
- **C11:** incomplete native calibration stream
- **C12:** incomplete native exact-state calibration
- **C13:** incomplete public startup write evidence
- **C14:** invalid XI registration/span/pin/flags/stats proof
- **C15:** invalid native syscall census
- **C16:** missing/ambiguous cell owner
- **C17:** missing/duplicate successful guest417 syscall
- **C18:** missing/duplicated signal or 417
- **C19:** missing/reordered handler/417/continuation or failed cell
- **C20:** missing/unexpected exact-state cell
- **C21:** missing/unexpected terminal guest exit
- **C22:** native calibration failed
- **C23:** native calibration stream differs
- **C24:** native exact-state calibration differs: rbx
- **C25:** observer failed
- **C26:** runtime stop: XI_PAGE_ERROR_UNAVAILABLE
- **C27:** truncated/missing marker write evidence
- **C28:** unexpected signal/refusal/diagnostic stop
- **C29:** unexpected status/fatal signal
- **C30:** unexpected/missing guest signal or recovery boundary
- **C31:** unsupported required tier

### Fifth-cycle validation and next handoff

Final broad Python 3.14.7 host selection: **123/123 passed**. After the final
native-calibration gate change, the affected M3/fixture/witness selection passed
**43/43**. Final offline locked Cargo workspace: **123/123 passed** (9 c1gate,
23 c1run, 89 translator, 1 xi-abi, 1 C/Rust layout probe) on the unchanged
matching d284f58 checkout. Cargo tests were allowed and executed successfully
in this sandbox; there was no sandbox block. Four existing upstream libc
signature warnings remain. Ten raw/public C syntax checks passed for the five
changed C units, with `clang -target x86_64-unknown-none -fsyntax-only -Werror
-ffreestanding`; no guest executable was built. The initial syntax attempt
used the host's arm64 default and rejected x86 registers; specifying the actual
fixture architecture resolved that invocation error. Rust formatting and
`git diff --check` pass.

```sh
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
```

The new Rust test executes FNSTENV/FLDENV through both interpreter and JIT;
updated fault tests verify the separate saved address and signal address, and
the syscall-entry test requires native error metadata two. Existing raw FreeBSD
extraction/projection, unavailable-error refusal, 417 transactional imports,
queue ordering, selectors, masks and FP tests remain green. Python mutations
exercise signed-token width/identity, missing self-target evidence, wrong RDI,
PIE-boundary relocation and uncalibrated boundaries, native-baseline gating,
per-leg observer errors, lost/duplicate rows and required unsupported profiles.
These are host tests; neither assembler linkage nor FreeBSD/public trampoline
execution of the edited fixtures was measured here.

Private host test logs: `/private/tmp/m3t1-cycle5-final-{host,cargo}.log` and
`/private/tmp/m3t1-cycle5-last-focused.log`. They contain test output, not copied
VM captures. The offline table was produced by reading the saved capture in
place through `m3_verdict(..., cell_results=rows)` and exporting controlled names,
statuses and field/reason codes only. Use the cycle 4 reproduction snippet with
the newest path above to print the same per-cell verdicts. The aggregate saved
run is still 25 failed checks: 24 individual matrices plus their aggregate.

Changed sources cover runtime trap/syscall publication and tests; oracle and
regressions; observer generator/output; shared fixture readiness/join and private
failure names; S28 self-signal register initialization; edit FP/TLS setup; exact
FP/setup/diagnostics; coherence warm execution; and this appended handoff.
Everything remains uncommitted on `spike/s32-m3t1`.

Before acceptance the supervisor still needs: a memory-bounded run retaining
both tracer exits; fresh native raw async/wait/S28 calibration of the changed
fixtures; the actual public exact assertion names and successful public edit
handler/417 sequence; an authored/proven relation for native syscall trap-stack
scratch versus XI metadata; and a real GuestMap page-error producer/policy.
Those are unresolved, not waived. Region/helper/fetch and other missing path
proof remain NOT EXERCISED/failing as described above, pending xj-ir6.18.
No commit or next VM/build command was executed by this worker.

## Sixth repair cycle (2026-11-06, starting at 7f9cc0b7)

Read `obj/check/20261106-213557/orbis/{xlate-checks,console}.log` in place.
The saved overall result is **64 PASS / 25 FAIL**. The matching, clean
x86jit checkout remains d284f58. The private design was read at
`/private/tmp/s32-design/s32-m3t-slice1.md`, and the numerical/source ledger
at `/private/tmp/m3t1/Q/ledger.md`. No captured addresses, Sony bytes,
disassembly, or raw logs were copied into the repository. No production
build, guest executable build, VM, commit, push, pin change, upstream edit,
FreeBSD-source edit, or architecture/ADR edit was performed.

`bd prime` and `bd search M3t` cannot open the shared database:
`openat LOCK: operation not permitted`; the workspace gate lock also rejects
access. The instructed Beads skill is absent at both locations. Tracking
must be attached by the supervisor to the existing M3t work; no bead was
closed or JSONL substituted for the database. This remains a repair handoff,
not acceptance.

### 1. Translated failures: distinguish missing metadata from signal policy

**Fatal shadow DFL/IGN/masked — confirmed upstream/embedder evidence gap,
still blocked.** In both raw/public native legs the authored null load ends
with the required fatal signal/status139. Both translated tiers instead end
with runtime status70. They have no raw host fault/return or guest trap
admission at that access. This is not evidence of a DFL/IGN/mask bookkeeping
bug: guest policy has not been reached. The engine rejects null below our
nonzero HostRam lower bound, returning `FaultOrigin::GuestMap` before a host
instruction accesses the address. `Forwarder::page_error` therefore has no
FreeBSD raw record to project. CTL3 rejects the unavailable error with
EOPNOTSUPP before VM mapping or guest signal policy, and dispatch reports
`XI_PAGE_ERROR_UNAVAILABLE`.

**Nested — same confirmed stop, not a separate reorder.** Each translated
raw/public leg admits/builds the outer30 and inner31 and completes the inner
417. It then stops on the null load in the outer handler: two admissions,
two builds, one417, status70, versus five total frames/returns and status0
in either complete native run. The fault's third admission and outer return
never happen; the same-AST cell is never entered. Missing/reordered markers
are consequences of this truncation. Do not patch queue order to hide it.

**S28 — same confirmed stop, not proved alternate-stack failure.** Native
raw/public legs each complete two frames, two417s, status0. Translated block
stops at the first authored null fault with status70. Edited-RIP continuation,
alternate-stack setup and self-signal occur later in this fixture and cannot
produce markers after this stop. The strict S28 marker set is unchanged.

**RawHostFault at d284f58 — works on the reached path.** The first exact-load
cell, before later OOM, has a successful raw host return, routed `fixup` in
interpreter, and compiled `landing` plus block profile in the raw block leg.
The public interpreter also completes that first cell through a raw fixup.
K copies the actual native ucontext into its host frame; R extracts
mc_trapno/mc_err/mc_addr before classify mutates registers, and
`classify_with_raw_fault` retains them on the engine exit. The reviewed
FreeBSD trap12 P/W projection then supplies this embedder's guest error.
Null GuestMap exits do not enter that path. There is no evidence here of a
bad native offset or a raw record lost after classification.

Across all M3 matrices, **18 translated legs** report the unavailable-page
error: four nested, twelve fatal shadow, two S28. No M3 report carries
BAD_RETURN, BAD_CONTEXT, BAD_EVENT_ORDER or DELIVERY_FAILED. This statement
is limited to the recorded M3 protocol diagnostics, not unobserved paths.

**Strict disposition and required producer.** Ledger section5/O3 requires
missing exact guest metadata to remain blocked. The engine's labelled
`page_fault_projection()` for an absent map byte is partial information;
it explicitly is not `architectural_error_code()`. Neither that projection
nor a VM lookup authorizes silently filling unknown error bits with zero.
The kernel comment now distinguishes supported raw-host faults from missing
GuestMap evidence. No sentinel enters a frame, no null fixture was replaced,
and no guest signal or recovery witness was manufactured.

An actual repair needs either (a) an engine/embedder resolver contract returning
a qualified, fully specified guest #PF error plus the exact instruction,
access and first-unavailable byte for GuestMap exits, or (b) an explicitly
reviewed XI excluded-map policy in which K proves absence and owns producing
the error at CTL3. A synthetic low host access or promoting a partial map
projection is not implemented as a substitute. These fatal/nested/S28 cases
remain **FAIL**, not accepted native equality.

**Tests:** the production-policy Rust regression now runs authored null
load/store/fetch and an upper-window miss through interpreter and JIT with a
nonzero HostRam base, matching production. It requires GuestMap provenance,
no raw host record, no architectural code, a separately labelled projection,
and strict unavailable-error refusal. Existing C tests still exercise both
delivery gates, invalid bits and available zero/nonzero errors. The existing
raw extraction/projection and transactional handler/417 tests remain required.

### 2. Syscall trapno/addr and async boundary metadata

**Confirmed source mismatch.** Shadow nodefer/action-mask/reset and all wait
cells complete the expected handler/417/continuation/status sequences in both
tiers, but differ in trapno/addr. Public async completes all three frames and
returns and has a trapno difference at a calibrated spin boundary. FreeBSD
stable/15 `fast_syscall_common` sets TF_ERR=2 but leaves TF_TRAPNO/TF_ADDR
uninitialized. Native `orbis_sendsig` exports the contiguous trapframe;
translated publication instead retains its previous imported metadata. These
are unrelated inputs, even when two native samples happen to agree. No
sampled kernel-stack word is a portable guest state value.

**Repair: initialize the personality's undefined syscall slots.**
`orbis_fetch_syscall_args` now initializes native trapno/addr to zero before
argument fetch, error exits or AST delivery. XI syscall publication mirrors
that image, including native error2. Non-syscall publication preserves its
last imported image; new traps replace metadata, and successful417 imports
all edited metadata. A queued signal immediately after417 therefore retains
those edits until an actual next syscall. Error2 was already repaired in
cycle5 and is not normalized out.

This deliberately defines previously undefined Orbis output; **zero is not
a value guaranteed by upstream FreeBSD**. It also prevents exporting those
two uninitialized kernel-stack slots. It changes native and translated
producers, never the comparison. It requires a new native calibration and
cannot turn old saved state green. The async boundary case still requires
fresh measurement, including boundaries interrupted after a hardware trap.

Proposed chapter06/ABI amendment for supervisor review (workers do not edit
architecture or ADRs): “Orbis amd64 initializes syscall-entry trapno and addr
to zero before argument fetch or signal AST delivery. XI publishes the same
defined image, with native syscall err2. Trap and successful417 images retain
their full metadata until the next syscall entry. Comparisons retain all
three fields.” This is the explicit personality policy behind the source
change, not a claim about Sony or an upstream FreeBSD guarantee.

**Tests:** a host C executable calls the production argument-fetch hook with
poisoned slots for native/translated success/error paths, checking initialization
before every downstream hook and unchanged syscall inputs/error. Rust checks
syscall initialization versus async preservation and edited417 metadata on
both selected backends. Existing immediate-after417 queued-delivery tests
still require preserved metadata and transactional imports. No field mask or
native calibration exception was added.

### 3. Native “M3 dtrace failed”: actual OOM and runtime repair

**Measured:** all four coherence/exact raw/public matrices finish with base
`xl-dtrace-rc=137`. Their DTrace stderr contains only “buffer size lowered to
2m” and “aggregation size lowered to 2m”; there is no captured probe/compiler
error. Console reports `was killed: failed to reclaim memory` for the
translated coherence/exact processes and DTrace processes. Native fixture
legs themselves exit0 and finish all three coherence or eleven exact frames.
Their failure label comes from the shared base tracer's lost lifetime, not
from a native fixture exit or a per-native observer error. Raw exact's block
observer also exits137. The global tracer failure must still invalidate its
capture; it has not been suppressed or reassigned away.

**Source-supported cause:** `local_coherence` invalidated the whole cache
after mapping/protection calls and invoked upstream `clear_all_code_pages`.
At d284f58 that routine writes every bitmap word between the lowest and
highest marked code granules. Low authored code and high public libraries
make a huge sparse extent; the full128-TiB span has a4-GiB page-bit table.
The scan commits previously untouched bitmap pages. The saved interpreter
coherence/exact tails end at a successful mprotect return, exactly before
this dispatcher-side coherence work. This explains why lowering DTrace
buffers did not remove OOM. Console proves OOM; attribution of the peak to
this specific scan is supported by source/control-flow, not an RSS profile.

**Repair:** retain positive code-page tags as a conservative superset while
still dropping every affected cached translation and invalidating backend
links. `local_coherence` no longer calls the bulk bitmap clear. Stale positive
tags only cause SMC slow-path work; they cannot preserve a stale translation
or skip invalidation. Neither cache invalidation nor the tests' mapping calls
were removed. This avoids adding a bitmap protocol or changing upstream.
Global invalidation/recompilation remains conservative and can still cost
time/arena memory; a fresh VM must measure memory and both tracer exits.

**Tests:** the mapping-change regression still changes code outside Memory's
SMC helper, invokes invalidation even on a partially failed mapping operation,
and executes the new code. It now also requires positive tags to survive,
then changes that code again through ordinary SMC and executes the second
new result. This guards against both reintroducing the bulk clear and making
retained tags break later invalidation. No stress test intentionally allocates
gigabytes on the test host.

### 4. Block sites and compiler deferral

**Available at this pin:** successful compiled-fault classify plus an exact
immutable recovery site already produces the block materialization/execution
witness. The saved raw exact/load cell contains that landing/profile; later
cells are lost to OOM. It is incorrect to label all block proof impossible
at d284f58. Routed interpreter fixups remain distinct from compiled landing.

**Additional producer implemented:** the native adapter now reads the
interrupted PC for ASYNC as well as FAULT, without modifying any ASYNC saved
register. R uses upstream's documented allocation-free, lock-free, signal-safe
immutable `codemap::lookup` to resolve an actual compiled PC to its guest site.
Test-only scalar REPORT16 carries host PC, guest site and host token. K accepts
it only for an M3 exec and the ready owner thread's live ASYNC token. It is
excluded from dispatcher-boundary bookkeeping just like REPORT12–15.
The observer publishes a block profile only after that exact token's successful
host return, and the async oracle requires the guest site to be an authored
spin boundary. Missing/wrong/failed returns cannot supply the profile.
The XI version, structures, CTL opcodes, production reports and H grammar
are unchanged; the new test report is documented in XI.md.

**Remaining block cells:** syscall-boundary notifications interrupt native
syscall/runtime code, not a compiled instruction. UD2/edit also need not
take a raw host access fault at this pin. Such PCs do not resolve to compiled
sites. Cache variants, warm execution, compile counts and publication callbacks
prove neither execution nor execution of the tested site. Those cells retain
**NOT EXERCISED: missing tier materialization/execution/site proof** as a
failure reason. The minimal proposed engine API is an execution-entry witness
owned by each vCPU: immutable unit/generation identity, tier, guest site and
host entry, recorded when the dispatcher actually enters that compiled unit,
including cache hits/chained entry and explicit interpreter fallback. R must
be able to consume it after return and associate it with the tested cell.
A materialize callback alone does not satisfy that API.

**Compiler deferral:** still **NOT EXERCISED**, including interpreter async.
An ASYNC return or compiled-PC lookup proves no compiler critical section.
The existing host test interrupts an embedder test backend under its own mutex;
it does not measure JitBackend's actual lock/lifter/cache critical sections
in FreeBSD. Required engine support is a deterministic test rendezvous inside
the actual critical section, correlated owner/section/notification sequence,
and an after-release/dispatcher-exit observation proving guest delivery occurred
only after release. It must work for interpreter materialization/lifting too.
No live deferral row is synthesized from that host test. Region/helper/fetch
remain unsupported at this pin with their prior precise origin/API gaps.

**Tests:** Rust compiles and executes authored code, then checks codemap
resolution inside its published host range and rejection of guest/unrelated
PCs. C tests the production REPORT16 path with wrong/stale token, wrong owner,
wrong reason, unready/missing state, zero fields and ordinary/nonregistered
execs. Observer tests require matching successful return, block-only mode and
no recovery/deferral row. Oracle mutation rejects an otherwise valid compiled
profile naming a site outside the authored spin. These are host/API checks,
not a measured FreeBSD ASYNC compiled-site witness.

### Sixth-cycle replay and expected next run

Unchanged saved captures, with the current strict oracle: native calibration
**32 PASS / 28 FAIL pairs** (64/56 individual cells); translated **6 PASS /
112 FAIL / 102 NOT EXERCISED** combinations. The additional two translated
passes versus cycle5 are raw/public interpreter edit/state, already fixed
before this run. All24 matrices and their aggregate remain FAIL. Source repairs
and the new producer are not retroactively applied to saved evidence.

| Item, raw/public unless stated | Required next-run result | Remaining limit |
|---|---|---|
| Native coherence/exact | All native cells and both tracers complete; base/leg statuses0; native calibration PASS | OOM fix needs actual peak-memory/FreeBSD validation |
| Coherence interpreter | Complete all three handler/417/code-change continuations, exact state and status0 | New syscall-slot policy needs native calibration |
| Exact interpreter and direct compiled block sites | Complete all eleven cells with exact state, correct store/REP progress and site-specific fixup/landing proof | Helper/fetch-specific tiers remain unsupported; do not infer them from a block |
| Interpreter edit/state | Remain PASS with both handler/417 boundaries | Block edit remains missing execution proof |
| Shadow nodefer/action-mask/reset; wait interpreter | Fresh native/XI syscall trapno/addr agree; complete existing signal/417/status contract | Defines Orbis syscall output; inspect full fields and immediate417 preservation |
| Public async interpreter | Remove calibrated trapno mismatch if syscall initialization is sufficient | Compiler-deferral proof still absent; matrix remains red |
| Async block | Produce a profile only when a notification actually interrupts compiled spin code and its owning host return succeeds | Otherwise missing site proof; compiler deferral remains absent in either case |
| Fatal shadow DFL/IGN/masked | Still FAIL/status70 unavailable-page error at this pin | Needs a reviewed GuestMap error producer/policy; native139 is not accepted as equivalent |
| Nested interpreter/block | Still FAIL at null access after inner417; later same-AST cell absent | Same GuestMap blocker; do not claim reordered queue repair |
| S28 block | Still FAIL at first null access; later edited-RIP/altstack/self-signal markers absent | Same GuestMap blocker, then independent tier/observer requirements |
| Other nonfaulting block cells | Keep missing-site NOT EXERCISED reason until real per-cell execution witness exists | Requires engine execution-entry API described above |
| Region / compiled-helper / lifter-fetch | Remain NOT EXERCISED | Existing forcing/origin/transfer-completion APIs still required |

### Sixth-cycle validation and handoff

Final Python3.14.7 host selection: **134/134 passed**, including M3 oracle,
observer generation/staging, fixtures, production C trap/signal/transport
checks and the new syscall-slot/REPORT16 tests. Final offline locked Cargo
workspace: **125/125 passed** (9 c1gate, 23 c1run, 91 translator, 1 xi-abi,
1 C/Rust layout probe). REPORT16 was then added to the C/Rust constant
assertions and that layout probe passed again. Four pre-existing upstream
libc signature warnings remain. Rust formatting, generated observer equality
and `git diff --check` pass. No sandbox block prevented host or Cargo tests.

```sh
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses \
  test_xi_trap test_xi_signal)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
```

The initial broad host run missed two timing-dependent RSS sampler checkpoints;
its isolated rerun and the final full134-test run pass. No sampler/product code
was changed to suppress it. Development checks also caught a missing standard
header in the new C test and a Rust regression initially using flat backing
that included address zero; those test setups were corrected before the final
passes. The latter now uses the actual nonzero-HostRam contract described above.

Private test output, not copied VM captures, is in
`/private/tmp/m3t1-cycle6-final-{host,cargo,focused,layout}.log`.
Changed files comprise kernel syscall initialization and test-report validation;
runtime publication/coherence, read-only ASYNC PC extraction and witnesses;
XI constants/layout assertions; observer generator/output and strict site
validation/regressions; XI/W documentation and this append. Everything remains
uncommitted on `spike/s32-m3t1` at7f9cc0b7. The supervisor still needs fresh
native calibration and actual FreeBSD tracer/memory/site validation, review
of the explicit undefined-slot policy, and the qualified GuestMap/engine
execution/critical-section APIs above. The six saved interpreter passes do not
establish those remaining requirements or M3t-1 acceptance.

## Seventh repair cycle: identity-view GuestMap page-error policy (2026-11-06)

Starting point: `spike/s32-m3t1`, cycle6 commit `992959fc`, with a clean
worktree and unchanged x86jit pin/checkout `d284f58`. This cycle implements
the supervisor's explicit decision to qualify GuestMap errors from the XI
identity-view layout. It supersedes cycle6's raw-host-only refusal for that
qualified case; the engine's partial map projection remains partial.

### Policy and implementation

`Forwarder::page_error` in `xlate/src/run.rs` now receives the running VM
and distinguishes an available error, unavailable evidence, and a protocol
failure. For `FaultOrigin::GuestMap`, there was no host access. The
`identity_vm`/`view::guest_regions` invariant tags every guest-accessible host
range across the span, except the reserved translator hole and band. An exact
linear fault byte in the low canonical half outside the span is therefore
not present in the guest view: P=0, W/R from the exit access kind, U/S=1,
I/D from `is_fetch`, RSVD/PK=0. Null load/store/fetch produce error words
4/6/20. Dispatch publishes the guest linear address from fault metadata as
CR2/`xc_fault_addr`, retains the faulting guest RIP and normal CTL3 path, and
never creates a host access or a raw host fault record to obtain those bits.
The existing FreeBSD trap12 raw-host P/W policy is retained for host faults.

The actual bounds come from `vm.mem.guest_base()` and `vm.mem.size()` (the
exclusive guest upper bound). GuestMap inside that span, outside the reserved
gaps, is `XI_BAD_GUEST_MAP` (EXIT/EXCEPTION detail `0x52300007`) before CTL3.
Later guest mmap changes host backing within already tagged guest regions;
it cannot legitimately create such an engine map miss. Missing/nonlinear,
inexact or inconsistent GuestMap address evidence, contradictory raw host
records and inconsistent fetch intent also fail this protocol check.
Canonical high-half addresses do not satisfy the user-view absence invariant
and retain unavailable-error handling. Noncanonical references retain the
existing #GP handling.

**N2 choice: explicit refusal.** XI section12/N2 names the different reach of
compiled inline/RawFpMem/RawStrMem accesses versus region-checked accesses;
it does not establish native absence in the reserved gaps. GuestMap faults
inside `[0x70000000,0x80000000)` or
`[0x7e0000000000,0x7f0000000000)` therefore stop before CTL3 with
`XI_GUEST_MAP_N2` (detail `0x52300008`). This applies to fetch as well as data
access. No P=0 trap is admitted for these addresses. The M3 harness names
both new diagnostics and retains FAIL for them. XI sections5/12 document
the qualified projection and explicit N2 refusal. No XI wire structure,
version, CTL opcode, native mapping or kernel signal policy changes.

### Tests and validation

The production-policy Rust tests execute authored null load, null store,
page-zero fetch and an upper-span miss with both interpreter and JIT backends
and nonzero HostRam base. They check GuestMap provenance, absence of raw host
or engine architectural error, independently qualified XI error words,
CR2, faulting RIP, trap12 and TRAP publication at the CTL3 boundary. Boundary
tests execute fetches below/at/inside/above the span, at both ends of both
reserved gaps, and at canonical high-half addresses. Deliberately untagged
inside-span targets must stop as protocol failures without invoking CTL3;
N2 targets must stop with their named refusal. Existing raw-host projection,
noncanonical fetch and handler/417 tests remain in the Cargo selection.
A host oracle mutation test verifies both new diagnostic names remain red.

Validation completed on the host:

- Offline locked Cargo workspace: **126/126 passed** (9 c1gate, 23 c1run,
  92 translator, 1 xi-abi, 1 C/Rust layout probe). Four existing upstream
  libc signature warnings remain. An initial compile caught one old raw-host
  assertion still expecting Option after the policy return type changed;
  the assertion was updated and the full workspace rerun passed.
- Python3.14.7 main host selection: **134/134 passed**, including M3 oracle,
  fixture/observer, production C trap, signal and transport checks. The new
  diagnostic-name regression was added after that run started and passed
  separately (**1/1**); total **135 passing host tests**.
- Rust formatting for the changed source and `git diff --check`: passed.
  x86jit checkout remains clean at the recorded pin.

```sh
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses \
  test_xi_trap test_xi_signal)
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.M3Integrity.test_guest_map_protocol_and_n2_stops_remain_named_failures)
```

The main host command now includes the additional regression automatically.
Private host-generated test output is in
`/private/tmp/m3t1-cycle7-{cargo,host,diagnostics}.log`; no captured VM data was
copied into the repository. No sandbox block prevented Cargo or host tests.
Beads remains blocked: `bd prime`/`bd search M3t-1` cannot open the shared
Dolt database (`openat LOCK: operation not permitted`); the workspace gate
lock also rejects access. The Beads skill is absent at both instructed paths.
The supervisor must attach these results to existing M3t tracking; no bead
was closed and no JSONL substitute was used.

### Expected effect on cycle6's 18 stops and handoff

The **12 fatal-shadow**, **4 nested** and **2 S28** translated legs stopped
at authored null loads. Those addresses now qualify for P=0/error4 and CR2=0,
so they should no longer send `XI_PF_ERROR_UNAVAILABLE` to CTL3 or stop with
`XI_PAGE_ERROR_UNAVAILABLE` at that access. Fatal DFL/IGN/masked cases can
reach the existing native guest disposition path (expected signal/status139).
Nested cases can reach their third admission/outer return and later same-AST
cell; S28 can reach edited-RIP continuation, altstack and self-signal work.
These are next-run expectations, not measured results or acceptance. Saved
cycle6 outcomes are unchanged. Exact state, complete handler/417 ordering,
strict S28 markers and independent tier/site/deferral proof remain required;
later faults or missing engine witnesses may still keep matrices red.

Diff summary: `run.rs` owns the projection, metadata publication, typed
protocol/N2 failures and interpreter/JIT tests; `XI.md` documents the policy
and N2 choice; `xlate_trace.py` names both diagnostics and its test verifies
rejection; this research note is append-only. Five tracked files changed.
No kernel, architecture/ADR, pin, patch, upstream engine or FreeBSD-source
file was edited. No production/guest build, VM, commit, push or remote sync
was run. All changes remain uncommitted on `spike/s32-m3t1`, HEAD `992959fc`.
The supervisor's next step is review followed by fresh native calibration
and translated live matrices using the cycle6 repairs plus this policy.

## Eighth repair cycle: exact-fault transfers, public entry and block evidence (2026-11-06)

Starting point: `spike/s32-m3t1`, clean HEAD `25ae6b82` (cycle7).
The seventh VM capture was read in place under the supervisor's private
`obj/check/20261106-223745/` directory. No captured bytes, register images,
firmware addresses or disassembly were copied into the repository. This
append records causes, source changes, host checks and predictions; it does
not claim a new live run. The x86jit checkout remains clean at `d284f58`.

### 1. Reserved fetch containment regression

**Cause:** cycle7 returned `XI_GUEST_MAP_N2` inside the dispatcher before
calling CTL3. R does not know the process-latched `guest_signals` setting.
Consequently the ordinary XI v3 `xlate_band_exec` and `xlate_hole_exec` legs
lost their existing XI trap record even with delivery disabled. Their
“expected one XI trap” failure is a regression, not a new accepted outcome.

**Fix:** preserve the qualified N2 distinction, but publish the existing
unavailable-page-error sentinel and call CTL3. K already owns the latched
mode: with delivery disabled it follows the exact pre-cycle7 excluded-range
trap/report/containment path. With delivery enabled its existing page-error
validation returns EOPNOTSUPP before admission; R maps that refusal to the
named `XI_GUEST_MAP_N2` diagnostic. No P=0 error is invented for either gap.
Other unavailable errors retain `XI_PAGE_ERROR_UNAVAILABLE`, and malformed
inside-span GuestMap evidence still stops before CTL3.

**Tests:** Rust executes authored reserved fetches on both selected backends,
requires CTL3 with the original target/RIP and unavailable sentinel, and tests
both terminal containment response and delivery refusal. The production C
trap harness additionally presents the same excluded-fetch image to K with
latched delivery off/on: containment emits exactly one trap; delivery returns
EOPNOTSUPP without emitting or admitting a trap. Existing complete XI v3
fixture oracles and strict diagnostic rejection remain enabled.

### 2. Raw exact interpreter: one terminal stop, plus oracle assumptions

All eleven cells inherited a run-wide failure. Reading the actual cell
markers and boundaries separates the already completed work from the stop:

| Cell | Seventh-run raw interpreter evidence | Cycle8 action / next-run requirement |
|---|---|---|
| load | handler, successful417, continuation and pass | Preserve exact state and fixup proof; remove run-wide cascade only after the leg completes |
| store | handler, successful417, continuation and pass | Same; retain write transfer/error semantics |
| rmw | handler, successful417, continuation and pass; initial read faults | Oracle must require the read XI detail, not a later write |
| vector | handler, successful417, continuation and pass | Preserve full saved/restored vectors and fixup proof |
| x87-helper | handler, successful417, continuation and pass; two routed host recoveries | Account for both host recoveries preceding one guest admission |
| split-store | begin, routed recovery, then UNMAPPED/status70 before handler | Fix write preflight error projection; require unchanged accessible prefix and exact fault byte |
| rep-progress | Not reached | Require exact completed prefix, RCX/RSI/RDI restart state, one handler/417 and full continuation |
| retry | Not reached | Require same-instruction retry after handler mapping repair; exact committed state |
| fetch-straddle | Not reached | Require instruction-start RIP, first unavailable fetch byte and every routed recovery |
| deadflags-load | Not reached | Require the earlier ADD's defined flags at the load fault and after417 |
| deadflags-rmw | Not reached | Same flags requirement; initial read XI detail |

**Runtime cause/fix:** at d284f58 a crossing routed store preflights touched
pages with a load/CAS before copying. The PROT_NONE page faults on the probe's
load. Raw W/R therefore says read even though `FaultMetadata` identifies the
failing guest transfer as Write. R previously copied raw W/R, then passed
XI_ACC_WRITE; K correctly rejected the inconsistent pair with EINVAL, which
R reported as UNMAPPED. The exact fault byte itself was already correct.

The identity-backing policy now retains raw P and obtains W/R from the known
Read/Write/Execute transfer **only for HostAccess**. U/S and guest fetch I/D
retain their existing policy. Unknown/unqualified transfer evidence retains
the old raw W/R behavior. The broader operand ReadWrite intent does not
convert an RMW initial-read fault to a write fault. No engine state, pin or
kernel page-error validator was relaxed.

**Oracle cause/fix:** the XI trap table incorrectly required WRITE for rmw
and deadflags-rmw. These specific authored PROT_NONE cells fail on their
initial read, as the native and translated error words and XI details show.
They now require READ. Store/split-store still require WRITE; fetch-straddle
still requires EXEC. Wrong form/detail/RIP/signal/thread, extra traps and
missing traps remain failures.

The recovery oracle also assumed one host access fault per guest frame.
Speculative decode windows and transfer retries can recover more than once
before the final fault exit. It now requires one recovery per successful
HOST_FAULT return, the tier's exact path for every recovery, and coverage of
the exact guest admission set. The signal stream separately pairs each
recovery with its unique successful owning host token. It still rejects
missing/duplicate recovery, replayed/failed return, wrong owner and extra
signals. Handler/admission/417 counts remain exactly the authored counts.

**Tests:** Rust covers qualified/unqualified origins and transfer directions,
both raw P values, both raw W/R values, and fetch intent. Existing production
page-error tests retain platform/trap/error-availability checks. Authored H
mutations accept two legitimate fixups before one x87 frame, but reject an
unaccounted recovery; RMW WRITE mutations remain red. Exact flag/FP/REP/
continuation and trap mutation tests remain in the host selection.

No interpreter exemption was added for split-store or retry. `xj-obx.8`'s
compiled partial-commit divergence does not apply to the interpreter. Neither
an unexpected prefix write nor a retry-state difference is accepted here.
The previously unobserved five later cells require fresh live execution.

Proposed supervisor architecture/ABI amendment: “For an identity-backing
HostAccess page fault, raw trap12 establishes P. Known engine transfer
Read/Write/Execute establishes guest W/R, including routed store preflight;
operand ReadWrite intent alone is insufficient. Guest U/S is1 and I/D follows
guest fetch intent. Other raw records retain the existing qualified projection
or unavailable handling.” This records the explicit refinement to cycle6's
raw-W/R policy; workers have not edited architecture or ADR files.

### 3. Public exact native calibration: volatile live vectors

**Measured cause:** both native public legs finish all eleven handlers,
417 returns and continuations, then exit11 because each cell diagnoses
`handler-entry-xmm` and `handler-entry-ymm`. There is no missing native
handler/417 sequence. No saved-GPR/base/FP/vector or continuation-state
diagnostic accompanies these failures. This differs from cycle5's edited-FS
problem: public exact does not change FS, and its dispatch completes.

Raw416 enters the authored assembly shim directly after kernel delivery.
Public sigaction enters a userspace dispatcher first; under the SysV ABI all
vector registers are volatile across that call path. Requiring their live
values at the later authored callback to remain the kernel's zero image is
an invalid public-entry assertion.

**Fix:** keep the zero-live-XMM/YMM entry checks on raw416 only. Both public
and raw still check saved FP/XMM/YMM, handler DF/x87/MXCSR controls, red zone,
all GPRs, flags, bases, memory/REP progress, successful417, restored vectors
and continuation state. The H oracle still compares the complete native and
translated saved/417/resume images; no native calibration exception or state
mask was added. Existing saved captures with fail markers/status11 stay red.

**Test:** a host C executable runs the production exact handler against
authored frames. Nonzero live vectors fail raw entry and pass public entry;
mutating saved XMM, saved YMM or handler DF still fails public entry. This
checks the actual conditional handler code without running a guest or public
library. A fresh native pair must pass all22 cells before translated public
exact can calibrate.

### 4. Async deferral remains unproved

Cycle6's REPORT16 resolves an interrupted compiled PC and waits for its owning
successful ASYNC host return. It can prove a block spin execution site. It
contains no compiler critical-section rendezvous, lock-release identity or
after-release delivery observation, so it cannot satisfy interpreter or block
compiler-deferral proof. No `deferred` row is manufactured from it.

The seventh raw async interpreter/block legs additionally sampled a boundary
absent from the two native calibrations. The public interpreter has only the
deferral failure; the public block also lacks a compiled-site profile and a
sampled native boundary. H retains these independent reasons. A host mutation
removes deferral evidence while retaining profiles and successful ASYNC return;
the interpreter cell remains red. Actual JitBackend/interpreter-lifting
critical-section support is still required upstream; an embedder test-backend
mutex or execution-site witness does not replace it.

### 5. Block witness and precisely remaining cells

The seventh raw exact block leg completes all eleven guest self-checks with
status0. Eight already carry successful compiled classify/landing sites:
load, store, rmw, vector, split-store, retry, deadflags-load, deadflags-rmw.
It was incorrect to classify those as universally impossible at this pin.
Their common XI trap mismatch came from the two RMW WRITE assumptions above.

**Witness implemented/tightened:** R resolves an exact immutable recovery
site only after successful `classify_with_raw_fault`. REPORT12 retains that
site and host PC. REPORT13 now follows complete trap metadata publication;
c=3 denotes a final HostAccess fault with attached raw evidence (c=0 syscall,
c=1 other trap). K validates the existing owned-context/M3 gate and requires
TRAP/trap12 for c=3. No XI version, structure, CTL opcode, report number or
H wire grammar changed; only the test-only REPORT13 payload gained this value.
The observer pairs REPORT12 with the **matching** successful HOST_SIGRETURN,
then publishes a block profile only if the final provenance3 REPORT13 has
exactly the same guest RIP and block mode. It clears pending evidence on the
next dispatcher exit. GuestMap/GuestException alone, an interpreted usercopy
fixup, warmup, cached variants and publication callbacks cannot supply it.

**Tests:** Rust executes authored load code, locates its exact compiled access
site and rejects guest/unrelated PCs; GuestException/unknown provenance does
not become HostAccess proof. Production C REPORT admission tests accept the
new payload only in the owned M3 TRAP/trap12 case, reject invalid payloads and
retain wrong-owner/token/context tests. The previously unselected generic
REPORT test was stale after cycle6's REPORT16 addition; its missing signal-
state/lock doubles were repaired so it can run in the host selection. Observer
checks require matching token, successful return, exact final RIP and block
mode. Existing H mutations still reject wrong-site profiles and malformed
recovery/trap streams. FreeBSD DTrace compilation and final provenance3 emission
still require the supervisor's next run.

These are the exact remaining block groups (raw **and** public):

| Cells | Why strict block proof still fails / pending API |
|---|---|
| exact: x87-helper, rep-progress, fetch-straddle | Only routed fixups are captured. No compiled access landing/site identity; helper/fetch caller-origin/transfer completion APIs remain missing. Faulting does not by itself establish a compiled caller. |
| code_signal: rewrite, remap, reprotect; wait: eintr, restart, restart-edit; nested: same-ast; shadow: query, ignored-blocked, nodefer, action-mask; shadow_reset: reset-dfl | Nonfaulting memory paths or syscall-boundary delivery; no tested compiled execution site. These24 raw/public combinations may remain missing-tier NOT EXERCISED pending `xj-ir6.18`. |
| sig_edit: state | UD2 is a GuestException, not a classified host access. Both backends can emit that origin. It still needs the execution-entry API; a materialized block alone is insufficient. |
| sig_nested: altstack; shadow_dfl/ign/masked: trap-dfl/trap-ign/trap-masked; S28: frame | Null faults are GuestMap outside the tagged span, with no host access/classified compiled site. FaultOrigin is available on both backends and cannot prove compiled execution. The null-page policy fixes delivery, not tier identity. |
| sig_async: spin | REPORT16 can prove a compiled spin site only when actually interrupted there (present in raw seventh capture, absent in public). Deferral and missing sampled native boundaries independently remain red. |

Thus a claim that *all faulting block cells* can be proved from FaultOrigin at
d284f58 would be too strong. Only the exact classified compiled sites qualify.
The other faulting groups above need upstream execution/caller/fetch evidence;
they were not reclassified as nonfaulting or accepted without that evidence.
Unsupported region/compiled-helper/lifter-fetch profiles remain NOT EXERCISED.

S28 additionally retains independent functional/observer failures in the saved
capture: its three FAIL markers, and resume rows emitted for rejected417s before
the actual417 commit. Source inspection shows K completes ordinary guest errors
in XiCtx and returns host transport success, while R currently uses host CF to
identify successful417. A distinct successful-signal-context completion witness
is needed to distinguish a rejected417 from an edited context whose CF may itself
be set. This cycle has not changed that completion contract or accepted those
rows; S28 remains red independently of its missing block execution witness.

### Saved replay and expected next run

With unchanged saved seventh-run evidence and the corrected H oracle: native
**98 PASS / 22 FAIL individual cells**; translated **42 PASS / 76 FAIL /
102 NOT EXERCISED combinations**. Eight raw exact block cells now pass the
existing captured evidence; this is an oracle repair, not a measured effect of
the new producer or runtime changes. The raw interpreter's incomplete leg and
all saved public fail markers/statuses remain failures. Missing-tier reasons
can coexist with run-wide failures; their counts are not disjoint subtotals.

| Item | Expected next-run result | Remaining acceptance condition |
|---|---|---|
| XI v3 hole/band exec, guest_signals=0 | Restore the previously passing single XI trap and containment outcome | Full existing v3 fixture oracle, not trap count alone |
| Hole/band with delivery enabled | Named N2 refusal, no guest admission | No fabricated absent-page error |
| Exact native public,22 cells | All handlers/417/continuations and pass markers, status0 | Fresh pair calibration; saved bad statuses are not rewritten |
| Exact interpreter raw/public,22 cells | Reach all eleven cells; split-store no longer stops at preflight; exact memory/REP/retry/flags/state contract | Later cells need fresh measurement; no compiled-divergence exemption |
| Exact direct block sites raw/public,16 cells | Correct READ RMW trap details plus provenance3 and matching exact compiled site/host return | Public native pair must calibrate; state/memory/continuation comparisons remain strict |
| Exact block helper/REP/fetch,6 cells | Retain missing tier/site/path proof unless new engine evidence exists | No landing synthesized from fixup or warmup |
| Async interpreter/block | Retain missing compiler-deferral reason; possible independent sampled-native-boundary/site gaps | Real compiler critical-section support and matching native sample required |
| Other24 nonfaulting block combinations listed above | Retain missing execution-site NOT EXERCISED reason | `xj-ir6.18` execution-entry support |
| Other faulting block groups and S28 | Retain the precise origin/entry/functional gaps above | Actual compiled-entry/caller evidence; S28 also needs rejected417 distinction |
| Previously passing interpreter code_signal/edit/nested/shadow/fatal-shadow/wait,34 cells | Remain PASS | No state/order relaxation or new accepted stop |
| Region / compiled-helper / lifter-fetch modes | Remain NOT EXERCISED | Existing forcing/origin APIs |

### Eighth-cycle validation and handoff

- Python3.14.7 final full host selection: **141/141 passed**, including the
  production C public-entry handler test, trap/transport checks, REPORT
  admission, observer generation and strict H mutations. The first full run
  passed140 tests and hit a name error in the new RMW test; its module reference
  was corrected and the entire141-test selection rerun successfully. An earlier
  focused run also exposed the stale generic REPORT harness described above
  and a regeneration command invoked from the wrong working directory; both
  test setup issues were corrected before final validation.
- Offline locked Cargo workspace: **129/129 passed** (9 c1gate,23 c1run,
  95 translator,1 xi-abi,1 C/Rust layout probe). Four pre-existing upstream
  runtime libc-signature warnings remain. No test was skipped or sandbox-blocked.
- Changed Rust files pass formatting; generated observer equals its generator;
  `git diff --check` passes. The x86jit checkout has no changes and remains at
  `d284f58`. No architecture/ADR, pin, patch or FreeBSD source file was edited.

```sh
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses \
  test_xi_trap test_xi_signal test_xi_m3_report)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
```

Final host-generated output is in `/private/tmp/m3t1-cycle8-host-final.log`
and `/private/tmp/m3t1-cycle8-cargo.log`; these are test outputs, not copied VM
captures. The sandbox blocked process enumeration (`ps: operation not
permitted`), but that did not block any validation. Beads tracking remains
unavailable: `bd prime`, `bd show xj-obx.8`, `bd show xj-ir6.18` and
`bd update xj-obx.8 --append-notes ...` all fail opening the shared Dolt DB
with `openat LOCK: operation not permitted`; the workspace gate also rejects
access. The instructed Beads skill is absent at both paths. No issue was
closed, no JSONL substitute was used, and no commit, push or Dolt sync was run.
The supervisor must attach this append to the existing M3 tracking and the
named upstream API gaps.

Changed files: runtime dispatch/projection, signals and M3 witnesses; K's
M3_REPORT13 validation/header comment; the authored exact C fixture; generated
observer and generator; strict H oracle and regression tests; production C trap
and REPORT host harnesses; XI/W documentation and this append. All changes are
uncommitted on `spike/s32-m3t1`, HEAD `25ae6b82`. The proposed next action is
supervisor review, then a fresh native calibration and translated run using
the expected-results table above. No kernel/image/guest build or VM was run in
this cycle. Neither host tests nor saved replay establish M3t-1 acceptance.

## Cycle 9 — S28 initial frame metadata and packet U3 (2026-11-07)

Starting point: clean `spike/s32-m3t1`, HEAD `ec94637f` (cycle8).
The eighth capture under the supervisor's private `obj/check/20261106-232915/`
was inspected in place. Its measured aggregate remains **64 PASS / 25 FAIL**:
native cells pass; interpreter cells pass except missing async deferral proof;
eight exact block cells pass, while x87-helper/REP/fetch-straddle lack their
required execution evidence. This append does not report a ninth VM run.
No Sony bytes, firmware addresses, captured register/FP images or firmware
disassembly were copied into the repository. Only the repository's own S28
fixture executable was used in a temporary host-side diagnostic replay.

### 1. S28 functional failure: initial mc_flags, not a stale compiled target

**Cause:** `publication::new_context()` initialized `xc_mc_flags` to
`XI_GUEST_MC_FLAGS_MASK`, which is3 (HASSEGS|HASBASES). That constant defines
valid bits, not the native initial image. Public FreeBSD amd64
`exec_machdep.c:exec_setregs` initializes `tf_flags=TF_HASSEGS` (1).
Ordinary XI publication deliberately preserves this metadata. Consequently K's
`sce_signal_xi_out` copied3 into the first S28 `uc.flags`, while the actual
fixture requires1. The first handler increments `handler_errors`; its sticky
value also fails the later self-signal and final-complete checks.

The private capture separately establishes that the two *committed*417 context
images equal their corresponding actual imported/re-exported resume images,
including RIP, flags and FP/vector state. Both guest continuations execute.
That evidence does not support a stale target or chain link as this failure's
cause. The previously observed extra “resume” images belong to rejected417
calls and are addressed separately below. `mc_flags` is not a field of H's
current state wire, so those otherwise matching images could not diagnose this
particular handler predicate.

**Fix:** initialize only TF_HASSEGS=1. Preserve subsequent metadata imports and
explicit handler context edits. Do not change the marker requirement, force
interpretation, invalidate code on417, or weaken any S28 state assertion.

**Tests:** a portable C host harness executes the actual authored S28 handler
against an aligned, fully populated own frame. Flags1 reaches the edited RIP
with zero handler errors; flags3 produces exactly the original handler error.
Only the final live-vector clobber is removed for host portability. Rust's
initial-image/admission regression now requires1. A separate Rust regression
warms a target on each backend, imports an edited417 image and actually executes
that target, checking RAX, edited CF/DF, stack flags, XMM15/YMM15, x87 pointers
and opcode. Neither host regression claims a fresh raw/public VM pass.

### 2. Rejected417 is not a successful signal-context completion

**Cause:** K completes ordinary guest errors in XiCtx and returns host transport
success. R used host CF to select signal-context import and its M3 resume
witness. Thus every rejected417 in S28 generated a false resume witness. Guest
CF cannot replace that test: a successful edited context may itself set CF.

**Fix:** successful K417 publishes `xc_aux[1]=XI_SIGRETURN_COMMITTED` (1), after
Sony-context validation and with the existing final CONTEXT commit. Ordinary
completion, including rejected417, clears this output. Input publication still
clears both auxiliary slots; K snapshots still require input aux[1]=0. R
validates the output, uses it for the import reason and emits REPORT15 only
for the committed417. `xc_ret=CONTEXT` remains4; XI structures, their offsets,
the H wire and guest syscall numbers are unchanged. This is a documented
auxiliary-output extension requiring matching K/R, not a guest-CF heuristic.

**Tests:** the production K transaction harness checks the completion output
and preserves copyout/commit rollback tests. Rust rejected417 now models the
real successful host transport with a guest error and requires ordinary FP
selector retention. Successful edited-CF417, immediate queued delivery and the
warm compiled-target regression remain green. Existing H tests continue to
reject malformed, extra or reordered return/resume evidence; saved bad captures
are not rewritten as passing runs.

### 3. U3a: explicit AMD x87 model and exact comparison

**Fix:** the pin is now
`5638dda8f4d7ba3f9c1affb79a03bbd87231f2de`. The existing ignored local dependency
link points to the supplied clean checkout `~/src/unemu-org/x86jit-pins/5638dda`,
which was read only. `Vm::set_x87_pointer_model(X87PointerModel::Amd)` sits beside
the reference CPUID configuration, before any vCPU is created. New contexts
and inherited thread seeds retain this setting.

Under this model FXSAVE/direct export writes zero FOP/FIP/FDP with ES clear,
and records the pointer/opcode fields with ES set. FNSTENV remains
unconditional. The old proposed named comparison rule has been removed from
the packet-U note and H's comment; every defined pointer/opcode bit remains
exact. Padding and architecturally empty x87 payloads retain their existing
normalization, not a new AMD exception.

**Integration detail:** an ordinary native syscall does not execute FXRSTOR.
R must not erase the recorded x87 environment merely because AMD's ES-clear
FXSAVE transport image contains zeros. Ordinary syscall imports therefore
retain the latent FIP/FDP/FOP when both current and imported ES are clear,
alongside the existing local selector retention. Handler entry and committed417
still restore/reset the full exported image, as required by those boundaries.
No comparison field is masked to implement this behavior.

**Tests:** both interpreter and compiled tiers exercise ES clear, sticky IE
without ES, and ES set. They require exact XI export and FXSAVE64 fields and
unconditional FNSTENV fields after an ordinary XI round trip. The edited417
regression exercises AMD state import separately. Upstream pointer-policy
suites also pass; native AMD hardware comparisons are cfg-excluded on this
arm64 macOS host and require the supervisor's native calibration.

### 4. U3b: real execute protection, absence, and approval revocation

**Cause:** the identity VM's RWX region tags describe the guest address span,
not the real sparse host map. Native mmap/mprotect/munmap are performed by K;
there was no R-side authoritative protection record. The old NX fixture accepted
translated execution of UD2 from a natively non-executable data page.

**Query/fix:** `XI_CTL_QUERY_FETCH=7` (count becomes8) takes one aligned guest
4 KiB page. The decoder requires this thread's owned XI context. K performs one
`vm_map_lookup_entry` under the process VM-map read lock and returns Allow0,
DenyProtection1 or DenyNotPresent2. Current map protection, not max protection,
supplies X. A mapped PROT_NONE/read-only page is protection-denied; an absent
or guard page is not present. Nonresident executable mappings are allowed:
RAM residency is not mapping presence. This logarithmic query needs no mincore,
whole-map sysctl walk, guest-memory probe or duplicated mapping database.
Hole/band, nonaligned and non-low-canonical query arguments are rejected.

The callback is installed before the first run and may make this syscall
outside signal context/engine locks. CTL7 is explicitly **not** a dispatcher
boundary: it cannot acknowledge a pending async queue or suppress its exit
hint while a lift is active. A query error stops the runtime instead of
inventing guest P=0. Shared backend adapters forward the new upstream
`tier_up_async_with_fetch_permit` method, preserving background cancellation.

A policy refusal produces `UnmappedMemory{Execute}` with explicit partial P
and fetch evidence. R's identity policy accepts it only on the installed-policy
fetch path, supplying U/S=1, I/D=1 and W/R=RSVD=PK=0. K receives trap12 with
error20 for absence or21 for protection, the exact failing byte and the
instruction-start RIP. Ordinary unqualified inside-span GuestMap failures
remain protocol errors; reserved hole/band N2 behavior is unchanged.

**Mapping/coherence audit:** guest73/74/477 reach their original Orbis kernel
handlers through R's existing tagged forwarding; handler calls use that same
path. Mapping/dynlib/batch changes already triggered conservative whole-cache
invalidation, even on potentially partial errors. That invalidation now revokes
fetch approvals too. An Arc shared by all guest threads records each queried
page, including in-flight queries; under the cache publication epoch it clears
only those page tags/approvals, then invalidates backend links. No bitmap scan
across low fixtures and high public libraries is reintroduced. Policy generation
changes reject an in-flight verdict, and cache epochs reject stale code
publication. This ensures the next execution re-asks after a mapping return.
It does not recall instructions already executing concurrently with a mapping
change; cross-thread mapping/quiescence remains an existing prototype limitation,
not a new demonstrated guarantee.

**Own fixtures:** `xlate_fetch_read` and `xlate_fetch_unmapped` map an authored
page, install a single RET byte and execute it once. They then remove X using
PROT_READ or unmap it, and jump back to that same page. Both join the normal XI
fixture discovery/staging/run set. They require exact native/translated
signals, death status, fault target and full mapping-syscall streams. Their
warmup CALL is explicitly admitted by the existing stack-use lint whitelist;
fence and integer-only restrictions remain enabled. Existing `xlate_fault_nx`
now requires exact SIGBUS/page-fault equality instead of an advisory divergence;
`xlate_fault_xu` requires its execute-page-fault record as well.

**Tests:** the production K query runs against a locked VM-map double, covering
read-only, PROT_NONE, executable, absent, guard and invalid-range cases. The
production syscall-gate harness checks owner routing and non-dispatcher phase.
Both engine tiers execute warm code, revoke to each denial, check error20/21
at the actual CTL3 forwarding boundary and prove no denied target side effect,
then allow and execute it again. H mutations reject absent trap/signal evidence,
wrong death status and the old translated NX-to-UD2 outcome. The new guest
fixtures were authored and staged by source selection only, not built or run.

### 5. Upstream audit: d284f58..5638dda

The range contains exactly two commits and changes13 files (1859 additions,
113 deletions); no dependency/lockfile update, XI integration or unrelated
engine feature is included.

| Commit | Audited changes and embedding consequences |
|---|---|
| `bb9cc7e` — xj-ir6.17 | Fetch verdict/permit API; callback approval bitmap, coalescing, generation cancellation and sparse touched-word reset; 4 KiB refill limits before touching bytes; instruction-start/exact-byte refusal metadata; guarded cache publication, victim-free epoch changes, step/replay and same-page unmap invalidation; compiled chain/region and background-queue permit handling. Refusals are not cached. Existing behavior remains when no policy is installed. R must supply real permission facts, revoke approvals with code invalidation and respect the documented concurrent-mapping boundary. |
| `5638dda` — xj-562.10 | Explicit per-VM/per-vCPU AMD/SDM model, inherited by new vCPUs/forks; state field appended without moving existing JIT ABI offsets. Direct export and both FXSAVE widths gate pointers/opcode on ES for AMD; restores and FNSTENV are unchanged. Interpreter/helper and inline compiled recording both use the chosen model. CPUID does not select it implicitly. |

Also re-audited `ExitRequest::request_exit` at the new pin: the retained handle's
method remains one native lock-free atomic RMW, with no allocation, locks,
refcount change or libc. The literal signal-safety confirmation in `build.sh`
now matches the full new pin. Handles are still obtained/cloned/dropped outside
the handler. No compiler-critical-section deferral API or new execution-entry,
helper-origin or fetch-origin witness appears in this range; the async and
three exact-block evidence gaps remain NOT EXERCISED.

Upstream targeted tests execute the fetch-policy suite (including concurrent
approval, invalidation during callback/first publication, step/replay,
compiled chains/regions and queued background cancellation) and x87 pointer
suite. They pass **50 tests**; the compile-heavy fetch-policy cost benchmark
is upstream-ignored and was not enabled. This is host engine evidence, not
FreeBSD or AMD-native execution evidence.

### 6. Validation, limits and supervisor handoff

- Full host selection: **149/149 passed**. The first full run found two harness
  setup errors: macOS's fortified memcpy macro expanded an own function
  definition, and a broad existing source slice accidentally included the new
  query. The test now undefines that macro and extracts the registration
  function precisely. The entire149-test selection then passed. After the last
  source-only cleanup, the five stack/fence/FP lints and the enhanced CTL7 phase
  gate were separately rerun and passed.
- Final offline/locked Cargo workspace: **132/132 passed** (9 c1gate,23 c1run,
  98 translator,1 xi-abi,1 C/Rust ABI/layout probe). Includes the final CTL3
  forwarding assertions, AMD round-trip and warm417 regression.
- Actual `x86_64-unknown-freebsd` R target type-check passes offline/locked,
  including the entry path, query callback and shared thread state. It does
  not link or run a FreeBSD executable. The four pre-existing upstream runtime
  libc-signature warnings remain.
- Targeted upstream suites: **50 passed / 1 ignored performance benchmark**.
  The supplied upstream checkout remains clean at the requested full hash.
- Changed Rust files pass rustfmt; `sh -n runtime/orbis-xlate/build.sh` and
  `git diff --check` pass. No build of a kernel, guest fixture, translator
  executable or image and no VM was run. Cargo/host test compilation is the
  explicitly requested validation.

Commands (Python3.14.7, working directories shown):

```sh
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses \
  test_xi_trap test_xi_signal test_xi_m3_report test_xi_decode test_xi_fetch \
  test_signal_frame.SignalFrame.test_xi_sigreturn_and_altstack_transactions)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15 \
  cargo check --offline --locked -p orbis-xlate --target x86_64-unknown-freebsd)
(cd ~/src/unemu-org/x86jit-pins/5638dda && \
  env CARGO_TARGET_DIR=/private/tmp/m3t1-cycle9-upstream-target RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked -p x86jit-tests \
  --test fetch_policy --test x87_pointers)
```

Host-created logs: `/private/tmp/m3t1-cycle9-host-final.log`,
`/private/tmp/m3t1-cycle9-cargo-final.log`,
`/private/tmp/m3t1-cycle9-freebsd-check.log`,
`/private/tmp/m3t1-cycle9-upstream.log`; focused checks are in
`/private/tmp/m3t1-cycle9-{s28,phase,lints}.log`. These contain test output, not
copied private VM captures.

Beads remains sandbox-blocked. `bd prime`/`bd show op-xe1.26.16` could not open
the shared Dolt DB; the requested explicit
`bd close op-xe1.26.16 --reason ...` also failed with
`failed to load database "op": openat LOCK: operation not permitted`, after
the workspace-gate permission warning. The instructed Beads skill is absent at
both configured paths. **No bead was actually closed.** The supervisor must
record this handoff and perform that closure with database access; no JSONL
substitute, commit, push or Dolt remote sync was used.

Changed areas: K's XI query/gate and sigreturn publication; R's pin, signal
safety literal, configuration, publication, dispatch, fetch tracking and shared
backend/thread adapters; C/Rust ABI tests; own warmed-page fixtures, their
build lint registration, strict differential oracle and host regressions;
XI/W/packet-U documentation and this append. All edits are uncommitted on the
existing task worktree. `tools/pins`, build patches, `freebsd-src`, architecture
and ADR files were left untouched.

Proposed supervisor amendment text: “XI CTL7 queries current mapping presence
and execute protection for one guest4KiB page without becoming a dispatcher
signal boundary. Mapping returns revoke fetch approvals together with compiled
code. Guest417 success is identified by its kernel-only auxiliary completion
output, independently of host or edited guest CF. Initial mc_flags follows
native exec's HASSEGS value. The configured AMD x87 model governs save/export
behavior; ordinary ES-clear syscall imports retain latent recorded pointers,
and comparisons retain every defined pointer/opcode bit exactly.”

The next supervisor run must calibrate native raw/public S28 and require both
translated S28 functional markers/status0 with only two committed resume
witnesses per leg. It must also measure both warmed-page execute fixtures and
the converted NX/XU exact differentials. Remaining tier/site/deferral evidence
requirements stay unchanged; passing these host checks alone does not establish
M3t-1 completion.

## Cycle 10 — fetch-policy refusal witness (2026-11-07)

Source base: `spike/s32-m3t1`, HEAD `0b272c36`, unchanged x86jit pin
`5638dda8f4d7ba3f9c1affb79a03bbd87231f2de`. Host/Cargo validation only;
no kernel, fixture, runtime executable or image build, VM, commit, upstream
edit, push or Dolt sync. Captures were read in place; no private bytes,
addresses or raw state images were copied into this note or the repository.

### Cause and strict witness fix

Cycle9's installed fetch policy refuses the exact/fetch-straddle instruction
before a host memory access. Its final exit is UnmappedMemory/Execute with
GuestMap origin, exact instruction-start/denied-byte metadata and an is_fetch/P
projection. H previously required a classifier/landing/fixup recovery for every
exact cell. That requirement cannot witness a path which takes no host fault.

REPORT13 now has two additional test-only provenance values:5 for policy
DenyNotPresent and7 for DenyProtection. R emits them only with an installed
policy and matching Execute access, GuestMap origin, no raw host fault, exact
linear byte in the identity span, known instruction start, Execute transfer,
one-byte FetchByte unit and is_fetch/P projection. The same metadata check
qualifies the existing page-error projection. Data, unknown and raw-host exits
cannot acquire this provenance. Existing trap1 and HostAccess/raw3 retain their
meaning; XI layouts, version and CTL opcodes do not change.

K admits the new provenance only with this thread's owned, fully published
TRAP/trap12 XiCtx and error20/21 matching the verdict. Its existing synchronous
kernel snapshot supplies RIP and denied byte to the real m3-runtime SDT
boundary. The observer emits `fetch-refuse next_event 1 denied_byte verdict
instruction_rip`, where verdict1 means protection and2 means not present.
No stdout, CONFIG request, policy-install flag or cache counter manufactures
this row. Ordinary runs emit no test witness.

H accepts the alternative only for exact/fetch-straddle. It requires exactly
one refusal before its admission, is_fetch=1, a denial verdict, instruction
start at the last byte of the preceding page, the first byte of the denied
page, matching admission identity and matching delivered RIP, address,
si_addr, trap12 and error20/21. That path must contain no host token or
recovery. Actual host-fault paths still require every successful owning host
return and the tier's classifier/landing/fixup proof. Block execution-site
requirements remain unchanged; the refusal does not establish a compiled
caller or region. Exact native state comparison, including every error bit,
remains unchanged.

### Ninth-run evidence and qualifications

The newest matching capture is
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/check/20261107-002630/`.
`orbis.log` and `orbis/checks.txt` confirm **66 PASS /25 FAIL**. The detailed
`orbis/xlate-checks.log` contains56 PASS headings and25 FAIL headings because
the other ten passing checks are outside its translator selection. All25 red
top-level checks are the24 raw/public M3 matrices and their aggregate.

Confirmed PASS in both summary and detailed log: `xlate_fault_nx`,
`xlate_fault_xu`, `xlate_fetch_read` and `xlate_fetch_unmapped` strict
differentials. The warmed-page fixtures preserve exact native/translated
signals, death status and syscall streams.

The requested claim that S28 **block cells pass** is not supported by this
capture. Both native calibrations and translated S28 raw/public processes exit0;
all required markers, two committed417 completions, two matching resume images
and exact state comparisons pass. Each block cell nevertheless remains
`FAIL: M3 NOT EXERCISED: missing tier materialization/execution/site proof`.
There is no profile row proving execution at that site's compiled instruction.
Its remaining classification is NOT EXERCISED, waiting for xj-ir6.18.

The premise that missing recovery is the only real fetch-straddle failure is
also incomplete in this capture. Both raw/public native legs save **err20**;
both interpreter and block legs save **err21**. H reports
`M3 exact-state divergence: err` independently of missing recovery proof.
The instruction starts at the last page byte and the saved fault address is
the first byte of the next page in all legs; none of the translated straddle
cells has a host fault or recovery. Cycle9's K query labels a mapped PROT_NONE
page DenyProtection, projecting P=1, whereas the native saved frame here has
P=0. This is a real native/translated error-bit difference, not permission to
mask P or infer a passing refusal witness. The requested witness repair does
not change that policy or repair the saved capture.

The audit covers every other exact cell, raw/public, interpreter/block:
load, store, rmw, vector, x87-helper, split-store, rep-progress, retry,
deadflags-load and deadflags-rmw. Each still has a successful owning host-fault
return and matching recovery; x87-helper has two speculative/routed recoveries,
the others one. Their saved errors retain I/D=0. Store/split-store keep WRITE
detail and err6; all other listed data cases keep READ detail and err4,
including the initial-read RMW faults. No data cell silently became fetch.
The complete run-wide signal/trap differential and exact-state checks remain
green for those interpreter cells and the eight previously provable block cells.

Unchanged saved replay with the current strict oracle: native **120 PASS**;
translated **70 PASS /48 FAIL /102 NOT EXERCISED** cell/run combinations.
Of the48 FAIL rows,44 are evidence-limited NOT EXERCISED as classified below;
four fetch-straddle rows additionally have the real err mismatch. New refusal
rows do not exist in this saved run, so it remains red after this source edit.

### Full remaining list

Every row below applies to **both raw and public**, unless otherwise stated.
The table covers every supported-tier nonpassing cell; NOT EXERCISED reasons
remain FAIL in H's supported-tier aggregate until actual evidence exists.

| Cell(s) | Tier(s) | Classification and exact prerequisite |
|---|---|---|
| exact/fetch-straddle | interpreter | **Real failure:** saved err21 versus native20. Missing no-host refusal witness is fixed in source, awaiting a fresh matching K/R/observer run; no saved pass is claimed. The error-bit discrepancy still requires a separate policy/projection repair or decision. |
| exact/fetch-straddle | block | **Real failure:** same error mismatch; additionally **NOT EXERCISED** compiled/fetch execution-site proof, waiting for **xj-ir6.18 path witness**. New refusal provenance supplies no compiled proof. |
| exact/x87-helper, exact/rep-progress | block | **NOT EXERCISED** — **xj-ir6.18 path witness**, including compiled helper/caller/transfer origin and completion. Routed fixups alone cannot prove the compiled caller. |
| edit/state | block | **NOT EXERCISED** — **xj-ir6.18 path witness** for actual execution of the UD2 site; GuestException and materialization alone are insufficient. |
| async/spin | interpreter, block | **NOT EXERCISED** — **xj-ir6.18 path witness**, compilation critical-section/lock-release deferral proof and native sampling at the observed authored async boundaries. Block also lacks its required execution-site witness in this capture. Missing native boundary samples remain red. |
| wait/eintr, wait/restart, wait/restart-edit | block | **NOT EXERCISED** — **xj-ir6.18 path witness** at the tested syscall/delivery site. |
| nested/altstack, nested/same-ast | block | **NOT EXERCISED** — **xj-ir6.18 path witness**; null GuestMap and syscall-boundary delivery do not prove compiled execution. |
| shadow/query, shadow/ignored-blocked, shadow/nodefer, shadow/action-mask | block | **NOT EXERCISED** — **xj-ir6.18 path witness**. |
| shadow/trap-dfl, shadow/trap-ign, shadow/trap-masked, shadow/reset-dfl | block | **NOT EXERCISED** — **xj-ir6.18 path witness** for the fatal/null/syscall-boundary paths. |
| coherence/rewrite, coherence/remap, coherence/reprotect | block | **NOT EXERCISED** — **xj-ir6.18 path witness** for actual execution of each tested unit after mapping/code changes. |
| s28/frame (`signal_frame`, `signal_frame_public`) | block | **NOT EXERCISED** — **xj-ir6.18 path witness**. Functional/status/state/committed417 checks pass; block site proof does not. |

The unsupported-profile inventory is complete below; no missing profile is a
successful test. “All exact cells” means load, store, rmw, vector, x87-helper,
split-store, rep-progress, retry, fetch-straddle, deadflags-load, deadflags-rmw.

| Required unsupported profile | Full cell coverage | Classification and prerequisite |
|---|---|---|
| region | All11 exact cells; edit/state; async/spin; wait/eintr, restart, restart-edit; nested/altstack, same-ast; shadow/query, ignored-blocked, nodefer, action-mask, trap-dfl, trap-ign, trap-masked, reset-dfl; coherence/rewrite, remap, reprotect. No S28 region profile is specified. | **NOT EXERCISED** — **xj-ir6.18 region force + path witness**;58 raw/public combinations. Async also needs deferral/native-boundary calibration. |
| compiled-helper | All11 exact cells in each matrix leg, including the block-profile companion cells; specialized helper cells are x87-helper and rep-progress. | **NOT EXERCISED** — **xj-ir6.18 path witness** with compiled caller, helper transfer and completion/Drop proof;22 combinations. |
| lifter-fetch | All11 exact cells in each matrix leg, including the block-profile companion cells; the specialized fetch cell is fetch-straddle. | **NOT EXERCISED** — **xj-ir6.18 path witness/forcing** distinguishing the requested lifter path from ordinary interpreter decode or a pre-access policy refusal;22 combinations. |
| exact/split-store on unexercised compiled paths above | Region/helper/fetch profile coverage just listed; not an extra counted row. | **NOT EXERCISED** — **xj-obx.8 split store**, together with **xj-ir6.18 path witness/region force**. The known possibly committed host-transfer prefix must still meet the authored exact-state/partial-store contract. Raw/public interpreter **and block split-store pass in this run**; that measurement does not resolve the upstream gap on every compiled lowering/host. |

Thus146 translated combinations remain evidence-limited NOT EXERCISED and
four have a real observed mismatch (two of those also lack block path proof).
All24 matrices and the complete raw/public aggregate remain red for the
listed reasons. Neither this classification nor the new witness relaxes
compiler deferral, region, helper, fetch-origin or split-store requirements.

### Host validation and handoff

- Full host selection: **151/151 passed**, including the production K REPORT
  admission/snapshot double, generated observer equality and declaration lint,
  authored raw/public refusal streams for both denial verdicts, and mutations
  for missing/duplicate/late/mixed-host evidence, wrong event, non-fetch/data
  claims, wrong byte/RIP/verdict/frame error and wrong XI access detail.
  Existing real host-recovery, signal/417, exact-state and NX differential
  negative tests remain enabled.
- Offline/locked Cargo workspace: **133/133 passed** (9 c1gate,23 c1run,
  99 translator,1 xi-abi,1 C/Rust ABI probe). The new test executes an authored
  last-byte crossing instruction on interpreter and JIT, for both denials. It
  checks unchanged CPU state, exact metadata/provenance and error20/21 at the
  actual dispatcher CTL3 forwarding boundary. It also executes a real data read
  from the execute-denied page and a genuine data miss, neither of which can
  become a fetch witness. Unqualified/mislabeled exits and a missing installed
  policy are rejected as provenance. The C/Rust probe checks all four named
  provenance constants.
- Offline/locked `x86_64-unknown-freebsd` R type-check: **passed**. This compiles
  the actual FreeBSD entry/runtime path but does not link or run an executable.
  The same four pre-existing upstream libc-signature warnings remain.
- Changed Rust files pass rustfmt; generated observer matches its generator;
  shell syntax and `git diff --check` pass. No extra upstream suites were needed:
  the pin and upstream checkout are unchanged.

Commands:

```sh
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses \
  test_xi_trap test_xi_signal test_xi_m3_report test_xi_decode test_xi_fetch \
  test_signal_frame.SignalFrame.test_xi_sigreturn_and_altstack_transactions)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15 \
  cargo check --offline --locked -p orbis-xlate --target x86_64-unknown-freebsd)
```

Test-only logs: `/private/tmp/m3t1-cycle10-host.log`,
`/private/tmp/m3t1-cycle10-cargo.log`,
`/private/tmp/m3t1-cycle10-freebsd-check.log`; the initial focused observer/
oracle/K check is `/private/tmp/m3t1-cycle10-focused.log` (46 passed).
These are host-test output, not copied VM captures. The new data-miss test
initially chose an in-bounds flat-backed address, then an unmappable region;
its final version uses the actual end-of-backing miss and passes on both tiers.

Changed files are K's XI REPORT header/admission, R's provenance/dispatch
qualification and fetch tests, C/Rust constant/layout tests, W's observer
generator/generated fragment, H's oracle/negative tests, XI/W documentation
and this appended handoff. All changes remain uncommitted in this worktree.
`tools/pins`, build patches, `freebsd-src`, architecture and ADR files remain
untouched. No new VM result is claimed. A future supervisor run needs matching
K/R/W to measure the new refusal row; old captures cannot retroactively supply it.

Beads remains unavailable: `bd prime` and `bd show op-xe1.26.16` fail opening
the shared database with `openat LOCK: operation not permitted`; `bd doctor`
reports embedded mode unsupported. The instructed Beads skill is absent at
both configured paths. No bead was updated or closed, no replacement task DB
was created and no remote sync was attempted. The supervisor must attach this
handoff to the existing work with database access and separately track/resolve
the observed native20 versus translated21 fetch projection discrepancy.

Proposed supervisor documentation amendment: “M3 fetch-straddle can be refused
by the installed fetch policy before host access. Its independent test witness
must carry fetch intent, the exact first denied-page byte and verdict from R's
validated exit through K's owned trap snapshot, tied to the delivered frame.
This replaces recovery evidence only on that no-host-fault path. Real host
faults retain classifier/landing/fixup proof; compiled execution and every native
error bit remain independently required.”

## Cycle 11 — separate fetch denial from hardware P (2026-11-07)

Source base: `spike/s32-m3t1`, cycle10 HEAD `17550eb6`; x86jit and its pin
are unchanged. Host/Cargo tests only; no kernel, fixture, runtime executable or
image build, VM, commit, push or Dolt remote sync. The FreeBSD checkout was
read as source only; no retail Sony kernel, binary, bytes or disassembly was
read or copied. Architecture/ADR files, pins, patches and `freebsd-src` were
not edited.

### Cause and FreeBSD source verification

The supervisor's analysis holds. `tests/orbis/images/xlate_exact_fault.c`
(mode8) writes and warms its own crossing instruction, then calls74 with
protection0 on the second code page. It is **mapped PROT_NONE**, not unmapped
or PROT_READ. Previously K correctly returned `XI_FETCH_PROTECTION`, and R
incorrectly treated that permission verdict as hardware P=1, publishing error21
instead of native20. The engine's provisional P marker identifies its denial
verdict; it is not evidence that FreeBSD has a valid hardware PTE.

Verified against the local FreeBSD source at `03d26200a59`:

- `sys/amd64/amd64/pmap.c:pmap_protect` (line6651): PROT_NONE calls
  `pmap_remove`. Warming backing memory does not retain a valid PTE after this
  protection change.
- `pmap.c:pmap_mincore` (line10029): under its pmap lock, walks valid upper
  entries and handles4KiB,2MiB and1GiB mappings. `MINCORE_INCORE` requires the
  final entry's valid bit. It observes hardware mapping validity without
  accessing or faulting in guest bytes.
- `sys/vm/vm_mmap.c:kern_mincore` (around line910): ordinary mincore can fall
  back to resident VM-object pages even without this pmap's mapping. Therefore
  ordinary residency alone is weaker evidence than a valid PTE; use the direct
  pmap query here.
- `sys/amd64/amd64/trap.c` (lines918–929): derives Execute from PGEX_I and
  passes the access to `vm_fault_trap`; it does not turn map membership into P.
  `sys/vm/vm_fault.c:vm_fault_lookup` (line935) uses `vm_map_lookup`;
  `sys/vm/vm_map.c` (line5104) rejects denied execute/PROT_NONE with
  KERN_PROTECTION_FAILURE before a page can be faulted in.
  `vm_fault.c:vm_fault_trap` (around lines754–790) maps protection failure to
  ACCERR and invalid address to MAPERR independently of the saved hardware error.
  The XI CTL3 path already uses that same function for its signal code.

| Fetch target | Verdict / si_code | Hardware P / error |
|---|---|---|
| PROT_NONE, including previously warmed backing | Protection / ACCERR | 0 /20 (`0x14`) |
| Unmapped | Not present / MAPERR | 0 /20 (`0x14`) |
| PROT_READ with a valid PTE after touching it | Protection / ACCERR | 1 /21 (`0x15`) |
| PROT_READ not yet touched, no valid PTE | Protection / ACCERR | 0 /20 (`0x14`) |

### Fix and scope

CTL7 retains its RAX permission verdict and now returns valid-PTE P separately
in RDX. Under the map read lock, nonzero map protection plus the direct
`pmap_mincore` INCORE bit produces P=1. PROT_NONE and absent/guard pages force
P=0. Nonresident executable mappings remain allowed. XI version, context layouts,
control opcodes and verdict constants do not change; matching K/R is required.

R's shared GuestMap/fetch projection no longer turns DenyProtection into P=1.
The production thread forwarder reissues CTL7 outside engine locks to obtain
current PTE validity just before projecting the refused fetch. It also requires
the current denial verdict to match the exit; a mismatch stops with the existing
XI_BAD_GUEST_MAP diagnostic. Error20/21 follows the returned P, and CTL3 still
gets the exact denied byte, instruction-start RIP and Execute detail. Its
existing `vm_fault_trap` independently preserves ACCERR versus MAPERR.

The data path shares `Forwarder::page_error`, but does not share the erroneous
verdict-to-P branch. Real host/data faults retain their raw hardware P (including
PROT_NONE P=0), with existing transfer-direction correction only. Out-of-span
GuestMap misses still project P=0 under the reviewed user-view absence invariant;
unqualified in-span GuestMap/data failures still stop. Hole/band and noncanonical
handling are unchanged.

The default forwarder without a PTE query conservatively uses P=0. Its named
limitation is a possible P mismatch for a denied page with a valid PTE; the
production FreeBSD thread forwarder always overrides it. Direct pmap querying
avoids a residency approximation in production, but remains a point-in-time
observation: a concurrent mapping change or reclamation after the snapshot is
not atomic with CTL3. No page is pinned or made resident to construct the error.

REPORT13 provenance5/7 continues to mean absence/protection, independently of
P. K admits error20 for absence, error20 or21 for protection. W now emits
`fetch-refuse next_event 1 denied_byte verdict instruction_rip pf_error` from
K's owned snapshot. H compares the explicit error, verdict-derived si_code,
RIP and denied byte with the delivered frame, retaining exact native/translated
error equality. No masking, manufactured host recovery, or compiled-site proof
is introduced. Old five-field refusal rows are incomplete evidence for this
observer/oracle pair. Prior VM results are not reclassified as passing.

### Tests and supervisor handoff

The production K query is compiled into the host C map/pmap double and checks
all four requested targets, independent RAX/RDX, no P query for PROT_NONE or
absence, and demand-paged executable allowance. The Rust tests execute an own
last-byte crossing instruction through interpreter and JIT for all four target
cases and inspect error20/21 at the actual dispatcher CTL3 boundary. They retain
unchanged CPU state, precise denied-byte metadata, verdict provenance, real data
read/miss checks and revocation/requery of warmed code. Query decode rejects
invalid P outputs and control failures; requery qualification rejects changed
verdicts. The conservative default and existing raw-host/data P preservation
are explicitly tested.

K witness tests admit protection/error20 and protection/error21, reject
absence/error21 and all other wrong error bits, and retain owner/TRAP checks.
H tests cover both raw/public, both protection P values, absence P=0, wrong
si_code/error/verdict and malformed refusal/recovery evidence. An additional
negative changes every translated refusal/frame consistently to P=1 while
native remains P=0: it still fails `M3 exact-state divergence: err`.

Validation results:

- **152 host checks passed:** the full existing151-test selection passed in
  `/private/tmp/m3t1-cycle11-host.log`; the subsequently added native-P equality
  regression passed separately in `/private/tmp/m3t1-cycle11-native-exact.log`.
  The initial focused K/query/observer/oracle selection also passed47 checks
  (`/private/tmp/m3t1-cycle11-focused.log`). The initial attempt with system
  Python3.9 could not import existing `int | None` annotations; the recorded
  runs use the same Python3.14.7 interpreter as cycle10.
- **135 Cargo tests passed**, offline/locked workspace:9 c1gate,23 c1run,
  101 translator,1 xi-abi and1 C/Rust ABI probe. Log:
  `/private/tmp/m3t1-cycle11-cargo.log`. The same four pre-existing upstream
  libc-signature warnings remain. No upstream code/pin changed.
- Changed Rust files pass rustfmt; generated observer equality/declaration lint,
  embedded shell syntax checks and `git diff --check` pass. No target build,
  FreeBSD target type-check, or VM test was run this cycle.

Commands (running the full host selection now also collects the added152nd
check):

```sh
(cd tests/orbis && /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 \
  -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses \
  test_xi_trap test_xi_signal test_xi_m3_report test_xi_decode test_xi_fetch \
  test_signal_frame.SignalFrame.test_xi_sigreturn_and_altstack_transactions)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
```

Changed areas: K's CTL7 query and REPORT13 validation/header; R's query decoder,
shared projection and thread adapter, fetch tests and witness comments; observer
source/generated fragment, strict oracle and host negatives; XI/W documentation
and this append. All edits remain uncommitted in the existing worktree.

The supervisor's next matching K/R/W run should measure fetch-straddle's
error20/ACCERR directly and retain exact native equality. No saved native20 /
translated21 capture has been edited, excused, or promoted to PASS. All remaining
cycle10 NOT EXERCISED tier/site/deferral requirements remain; this source fix does
not establish M3t-1 completion.

Beads remains sandbox-blocked: `bd prime` and `bd show op-xe1.26.16` cannot open
the shared Dolt database (`openat LOCK: operation not permitted`, plus the
workspace-gate permission warning). The instructed Beads skill is absent at
both configured paths. No bead was updated/closed, no substitute task database
was created and no remote sync was attempted. The supervisor must attach this
handoff to the existing work with database access.

Proposed supervisor documentation amendment: “The NX policy verdict describes
map permission and controls ACCERR/MAPERR, independently of hardware P. XI CTL7
returns map verdict and valid-PTE presence separately; denied fetch projection
uses the current pmap validity query. PROT_NONE faults retain P=0 even when their
backing was warmed. Fetch-refusal evidence records the resulting error explicitly,
and every native error bit remains independently required.”
