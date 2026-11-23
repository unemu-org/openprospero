# M3t-1 packet W: witness producers

Cycle 3 (2026-11-06) supersedes the pid-provider mechanism described in the
historical W handoff below. The current observer uses kernel providers only;
`-D M3_TARGET=<pid>` filters the stopped target without `-p` or libproc.
Runtime witnesses travel through test-only XI REPORT kinds12–21 to
`sce:xi::m3-runtime`. K gates them on the frozen M3 test flag and thread owner,
then copies pointer payloads into temporary kernel snapshots for SDT. They do
not enter the ordinary report log. Ordinary runtime execution emits none.
Kind16 (cycle6) identifies an interrupted compiled PC through the immutable
codemap, with the current ASYNC token. Its block profile waits for that token's
successful host return and must cover an authored async spin boundary. It does
not supply compiler-lock deferral, helper/fetch origin, or execution witnesses
for cells whose notifications occur at syscall boundaries.
The H wire remains1, adding `deliver sequence` after actual handler-entry import;
the oracle requires exactly one per translated frame build in build order.
Begin markers associate cells only; stdout never manufactures witness rows.

Cycle8 qualifies a faulting block profile with both final HostAccess metadata
and the exact compiled access PC from successful `classify_with_raw_fault`.
REPORT13 c=3 carries final HostAccess/raw provenance with the fully published
TRAP/trap12 image. The observer retains REPORT12's guest site only across its
own successful host token return, then requires that site to equal the final
REPORT13 RIP in block mode. Other faults and syscall exits clear the pending
site. GuestMap, a helper fixup, and a materialized cache entry cannot stand in
for compiled execution. Multiple speculative-fetch/preflight fixups may precede
one guest frame; all host faults and successful returns remain accounted for.

Cycle10 adds REPORT13 c=5 (fetch-policy absence) and c=7 (fetch-policy
protection), after R validates Execute/is_fetch, exact denied byte and fetch
metadata under the installed policy. K validates the owned TRAP/trap12 image
and error20 for absence or20/21 for protection, then supplies the observer's
`fetch-refuse next_event 1 denied_byte verdict instruction_rip pf_error` row.
Cycle11 uses current valid-PTE presence for P independently of the verdict:
PROT_NONE and untouched PROT_READ give error20/ACCERR, PROT_READ with a valid
PTE gives error21/ACCERR, and unmapped gives error20/MAPERR. Only the
exact/fetch-straddle cell may use this alternative: its first denied-page byte,
instruction-start RIP, verdict-derived si_code, explicit error and delivered frame must match, with no host
recovery on that path. Every actual host fault keeps its full recovery proof.
The extra provenance cannot establish a block/region execution site, relax
native error-bit equality, or turn a data exit into a fetch witness. Saved runs
without this evidence remain red; this source change has not been VM-tested.

Public exact checks saved/restored vectors in full. Its userspace sigaction
dispatcher may clobber live volatile vectors before calling the authored shim;
the zero live XMM/YMM entry check therefore belongs only to raw416 entry.

The current x86jit pin is **49de8067b1bac56fd2aa581a5a8bb762a58049de**, the public commit whose tree is identical to
the audited 979ba53.
It retains Packet U7's contracts, including owned syscall-exit evidence; see
[the pin audit](../../../docs/research/s32-m3t4-child.md#pin-audit-00400e9-to-979ba53-2026-11-11).
Packet U6 adds owned Interrupted section evidence (xj-ir6.19); explicit vCPU IDs
(xj-ir6.20) are compiled without changing their local consumers.
Packet U5 adds xj-obx.8 precise split stores and xj-ir6.18 fault paths/forced
regions. All translated profiles enable precise split stores before execution;
CONFIG bit1 is the actual getter value. Split-store and retry memory predicates
remain exact on every compiled tier; the compiled partial-commit divergence is
no longer accepted. Earlier cycle measurements below retain their original pins.
The AMD pointer model and host-map fetch policy remain installed before running.
FreeBSD raw page-fault bit0 supplies P; known HostAccess transfer direction
supplies W/R (including a crossing store's read/CAS preflight); otherwise W/R
retains raw bit1. U/S is1, and I/D follows guest fetch intent. Missing evidence still refuses
exact delivery. Prefixed rejected INT gates use instruction_rip. FP selector
retention is limited to ordinary syscall completions; handler/417 imports clear
local selectors through wide restore. The wider XI selector transport gap remains.

Cycle 3 passed **113 build-free tests** and ran **no builds, compiled tests, or VMs**. Rust and portable C regression
tests are added for supervisor execution when builds are allowed. Current checks,
remaining matrix gaps, and exact next-VM expectations are in the appended cycle3
section of [the live-run note](../../../docs/research/s32-m3t1-first-live-run.md).
The recorded W/Cargo measurements below belong to earlier cycles.

First-live-run repair and supervisor experiments:
[M3t-1 first live run](../../../docs/research/s32-m3t1-first-live-run.md).
The closed `guest_signals=0` gate now preserves legacy raw-host containment;
enable recovery only in the supervisor's controlled transport/delivery tests.
Failed observer attachments print their DTrace diagnostic into the private run
capture. These changes do not establish a successful FreeBSD observer attachment.

Source handoff on `spike/s32-m3t1`, on top of packet H (`244c3191`). No
kernel/image build, VM run, commit, pin change or upstream edit was performed.
Portable checks are listed below. FreeBSD DTrace compilation and actual recovery
are **UNVALIDATED**, not runtime proofs.

`build.py` stages `observer.d`, `profile` and `run.sh` as
`extra/root/orbis/m3t1-observer.d` (0644), `m3t1-profile` (0755), and
`m3t1-run.sh` (0644). Existing `mkimage.sh` IMAGE_EXTRA copying preserves those
paths and executable modes. No second image staging mechanism is needed.

## Selection and available proof

| Profile | Selection | Required evidence |
|---|---|---|
| ordinary | flags0, eager JIT | No test witnesses or forced regions |
| interpreter | flags3072 | `Interpreter`, or `Helper` with interpreter caller; nonfaulting returns use exclusive InterpreterBackend |
| block | flags1024 | `CompiledBlock` with immutable code-map identity and exact transfer site for authored memory faults; helpers must name the compiled caller |
| region | flags5120 | Test-only forced startup region and real region compilation of later block fallbacks; `Region` or helper region caller with entry RIP |
| compiled_helper / helper | flags1024 | `Helper` family X87/String and compiled-block caller for the corresponding exact cell |
| lifter_fetch / fetch | flags1024 | `LifterFetch` with instruction RIP and first unavailable byte; never compiled execution |

REPORT19/SITE followed by REPORT18/PATH and the final REPORT13 supplies each
fault witness. The runtime rechecks compiled identities against the immutable
code map. Checked exits (such as UD2) have an instruction identity without an
invented transfer site. Recoveries still require their successful owning host
return. Nonfaulting block execution can use REPORT16's actual interrupted
code-map PC, paired with its successful async return; a region profile cannot
use that lookup to claim a region identity. Missing required fault metadata is
FAIL. Missing nonfaulting coverage stays NOT EXERCISED. Packet U6 makes
async/spin compile deferral required on each translated leg, using test-only
hold flags11264/9216/13312 for interpreter/block/region. REPORT21 carries
`deferred(0/1), kinds, count` after Interrupted, before REPORT13 and another run.
Kinds are lift1, compile2, publish4, tier-up wait8 and region build16. The new
`interruption admission token deferred kinds count` row requires an already
admitted authored signal, its successful async host token and no prior frame
build/token reuse. At least one row must say deferred=yes with compile present.
The old event-only `deferred` marker still decodes but supplies no proof.
A hold is only a bounded opportunity for real notification; missing overlap is
NOT EXERCISED. U7 supplies the separate nonfaulting region identity described below.
No FreeBSD DTrace compilation or live execution was performed for U5 or U6.

See [U5 audit and exact coverage list](../../../docs/research/s32-u5-x86jit-audit.md).

## Observer and H amendments

`observer.py` generates the checked-in `observer.d`. Only begin writes associate
an authored cell with a thread; no pass/handler/return417 stdout creates state,
recovery, return or tier proof. Native S28 uses its first real signal boundary.
The first tracer retains H's syscall/census/exec evidence. Each leg's second
tracer owns **all** m3 records for that leg, attached to a stopped target:

* Native launcher stops before exec; only kernel probes are enabled.
* Our initialized translator stops before dispatch; kernel SDT receives XI test
  reports. No libproc grab or userspace probes are involved.
* Kernel SDT probes carry real admission, copied signal-frame, committed guest
  417, native restored context, host-upcall and successful HOST_SIGRETURN data.
* Runtime test reports exposed through SDT carry actual post-import CPU publication, dispatcher exits
  and successful classifier/codemap results. Recovery records are delayed until
  successful HOST_SIGRETURN, never inferred from intent to return.
* Missing probes/records and DTrace errors or buffer drops remain failures.
  The attachment/rendezvous waits, processes and cleanup are bounded. Per-thread
  m3 streams are reconstructed by observer ordinal, with strict checks for gaps
  and duplicates. FreeBSD DTrace defaults to `temporal=yes`, so timestamp merging
  of per-CPU buffers can reorder a migrating thread's output. Timestamps and
  cross-thread arrival order provide no causal evidence. Cross-thread relations
  require causal evidence, as in M2t; host returns require their owning thread's
  token and tokens remain globally unique. Base and m3 streams are collected
  separately.

Two H corrections are intentional, retaining wire version 1 and payload lengths:

1. `return417` CONTEXT is **4**, the frozen XI v3 bit, not H's synthetic value 1.
2. Profile's third number is `witnessed_execution_entries`, not retired
   instructions. A real faulting instruction executed without retiring; the
   engine's executed-instruction counter may charge an unexecuted block tail.
   Compiled profile rows require a successful exact-site classifier witness.

The native restored-state capture reuses native get_fpcontext/trapframe/PCB
capture; translated resume re-exports the imported vCPU before the next drain or
run. Signal masks/registered altstack are observed separately from the imported
machine state. No host FP/context is substituted for guest XI state. User/kernel
snapshot pointers are borrowed only for the duration of the probe. Full hex
state stays in the private harness output. htonll formats bytes in address order.

## Portable verification

Use Python 3.14 first on PATH, including when changing directories (mise otherwise
selected Apple's Python 3.9 in tests/orbis). Commands from the repository root:

```sh
export PATH="$HOME/.local/share/mise/installs/python/3.14.7/bin:$PATH"
(cd tests/orbis && python3 -m unittest \
  test_xlate_trace.XlateTrace test_xlate_trace.XlateLints \
  test_xlate_trace.M3Integrity test_m3t1_fixtures test_m3t1_witnesses)
(cd runtime/orbis-xlate && env -u CARGO_TARGET_DIR RUSTC_WRAPPER= \
  CARGO_BUILD_JOBS=4 cargo test --offline --locked --workspace --lib --tests)
(cd tests/orbis && SCE_SIGNAL_SYNTAX_ONLY=1 python3 -m unittest \
  test_signal_frame.SignalFrame.test_xi_sigreturn_and_altstack_transactions \
  test_signal_frame.SignalFrame.test_actual_sigreturn_preflight_and_restore \
  test_xi_signal.XiSignal.test_production_transport)
git diff --check
```

Measured locally: the core Python selection passed 96 tests; the subsequent
M3/witness/Sony regression selection passed 92 tests (excluding the fixture-link
method); the final W-only run passed all 5 tests. The three selected signal
transaction/transport checks passed. These selections overlap. Cargo passed all
90 tests, including C/Rust layout assertions for the new flags.

The C1gate fixture had two pre-existing v2 assumptions (incomplete XiCtx literal,
size 960); only that test fixture was migrated to v3. The new backend test uses
own NOP/HLT, not a Sony program. Cargo emits four existing upstream libc symbol
signature warnings; upstream remains unchanged.

Additional attempted legacy `test_xi_trap` checks are blocked: its monolithic
signal double lacks the integrated v3 transport types/macros, and its native
header check lacks generated vnode_if.h. They are not green validation evidence.
The selected signal transaction/transport tests pass with observation-only hooks
in their doubles. No fixture-linking Python tests were selected.

Observer-order review correction: `_m3_records()` groups records by thread and
sorts by observer ordinal before checking contiguous ordinals, admission
sequences and host-token ownership. Synthetic tests accept shuffled complete
streams across all M3 images, reject gaps and duplicates, and check independent
thread ordinals with globally unique tokens. Input evidence remains unchanged.
The runner comments now describe DTrace's timestamp merge rather than promising
arrival order.

Validation for this correction used Python 3.14.7 first on PATH. The focused
`python3 -m unittest test_xlate_trace.M3Integrity test_m3t1_witnesses` run passed
21 tests. The core Python selection above (now 107 tests) plus these seven M2t
causality regressions passed all 114 tests in one unittest invocation:

```sh
(cd tests/orbis && python3 -m unittest \
  test_xlate_trace.SonyTrace.test_thread_creation_child_before_parent_return_passes \
  test_xlate_trace.SonyTrace.test_thread_creation_timestamps_do_not_define_causality \
  test_xlate_trace.SonyTrace.test_thread_creation_still_requires_parent_success \
  test_xlate_trace.SonyTrace.test_thread_creation_parent_requires_recorded_tid_output_before_use \
  test_xlate_trace.SonyTrace.test_thread_creation_unproven_transfer_fails_regardless_of_clocks \
  test_xlate_trace.SonyTrace.test_thread_creation_parent_and_child_learning_use_own_record_order \
  test_xlate_trace.SonyTrace.test_thread_cpu_buffer_interleaving_does_not_order_tid_or_exit_evidence)
```

`git diff --check` passed. This correction ran no builds or VMs and made no
commit; the Cargo and signal checks recorded above belong to the earlier W
handoff and were not rerun.

## Supervisor V0–V3 commands (future execution only)

Run serially with the heavy-job slot reserved. `M3W_OUT` must be private and
outside the repository; firmware inputs keep their existing private environment.
`M3_VM` below is an already running FreeBSD amd64 validation VM's SSH destination.
The requested `~/src/orbkit-dev/x86jit` was absent locally; inspection used
`git show` at the pin in the configured upstream checkout.

V0, on the host (after source review and the portable commands above):

```sh
export M3W_OUT=/Volumes/Dane/orbkit-dev/private/s32/m3t1-W/validation
export X86JIT_DIR="$HOME/src/unemu-org/x86jit-pins/49de806"
mkdir -p "$M3W_OUT"
chmod 700 "$M3W_OUT"
git rev-parse HEAD > "$M3W_OUT/revision.txt"
git status --short > "$M3W_OUT/status.txt"
git diff > "$M3W_OUT/source.diff"
cat runtime/orbis-xlate/X86JIT_COMMIT > "$M3W_OUT/pin.txt"
tools/build/build.sh --arch amd64 kernel > "$M3W_OUT/kernel.log" 2>&1
python3 tests/orbis/run.py --only xlate --prepare-only \
  --out "$M3W_OUT/image" > "$M3W_OUT/prepare.log" 2>&1
```

This builds/stages the static translator, authored fixtures, kernel and image;
it does not boot. Inspect the release host-signal path and test-report
boundaries before boot. A failed build stops V0. Boot only the
resulting current image using supervisor VM tooling. Keep delivery disabled.

V1, in that FreeBSD VM, with a clean pinned upstream checkout and its offline
Cargo dependencies already staged at `/root/x86jit`:

```sh
sysctl debug.sce_xlate.guest_signals=0 debug.sce_xlate.match=
/root/orbis/m3t1-profile ordinary
test "$(git -C /root/x86jit rev-parse HEAD)" = 49de8067b1bac56fd2aa581a5a8bb762a58049de
test -z "$(git -C /root/x86jit status --porcelain)"
dtrace -C -e -Z -D M3_OBSERVER -D M3_RUNTIME -D M3_TARGET=$$ \
  -s /root/orbis/m3t1-observer.d
cargo test --offline --locked --manifest-path /root/x86jit/Cargo.toml \
  -p x86jit-tests --test fault_landing_pad -- --test-threads=1
cargo test --offline --locked --manifest-path /root/x86jit/Cargo.toml \
  -p x86jit-tests --test rust_memory_faults -- --test-threads=1
```

Retain the actual FreeBSD results privately; compile-only DTrace is not proof
that the kernel witnesses were enabled or a guest ran. V1 also requires R's standalone
native XI transport/token/recursion/Drop driver. F's xlate_host_transport.c is
callable test support, not that executable. W does not invent a driver command
or claim this gate green. Do not enable V2 until the supervisor has run that
integrated driver and accepted V1.

Generate **the exact H/W guest commands** for V2 and V3 on the host:

```sh
python3 - "$M3W_OUT" <<'PY'
from pathlib import Path
import sys
sys.path.insert(0, 'tests/orbis')
import xlate_trace as x
out = Path(sys.argv[1])
stages = {
    'V2': ('signal_frame', 'xlate_exact_fault', 'xlate_sig_edit'),
    'V3': ('xlate_sig_async', 'xlate_sig_wait', 'xlate_sig_nested',
           'xlate_sig_shadow', 'xlate_sig_shadow_dfl', 'xlate_sig_shadow_ign',
           'xlate_sig_shadow_masked', 'xlate_sig_shadow_reset', 'xlate_code_signal'),
}
for stage, images in stages.items():
    (out / stage).mkdir(exist_ok=True, mode=0o700)
    for image in images:
        (out / stage / (image + '.sh')).write_text(x.m3_command(image) + '\n')
(out / 'V2' / 'legacy-traps.sh').write_text(x.XLATE + '\n')
PY
```

V2, after V1 acceptance, on the host (`M3_VM` must already be set):

```sh
: "${M3_VM:?set the FreeBSD amd64 validation VM SSH destination}"
for image in signal_frame xlate_exact_fault xlate_sig_edit; do
  ssh -o BatchMode=yes "$M3_VM" sh -s \
    < "$M3W_OUT/V2/$image.sh" > "$M3W_OUT/V2/$image.log" 2>&1
done
ssh -o BatchMode=yes "$M3_VM" sh -s \
  < "$M3W_OUT/V2/legacy-traps.sh" > "$M3W_OUT/V2/legacy-traps.log" 2>&1
```

V3, only after V2 acceptance (otherwise these are explicitly diagnostic runs):

```sh
for image in xlate_sig_async xlate_sig_wait xlate_sig_nested xlate_sig_shadow \
  xlate_sig_shadow_dfl xlate_sig_shadow_ign xlate_sig_shadow_masked \
  xlate_sig_shadow_reset xlate_code_signal; do
  ssh -o BatchMode=yes "$M3_VM" sh -s \
    < "$M3W_OUT/V3/$image.sh" > "$M3W_OUT/V3/$image.log" 2>&1
done
```

A successful shell/SSH exit is not an acceptance verdict. Apply the real oracle:

```sh
python3 - "$M3W_OUT" V2 <<'PY'
from pathlib import Path
import sys
sys.path.insert(0, 'tests/orbis')
import xlate_trace as x
failed = False
for log in sorted((Path(sys.argv[1]) / sys.argv[2]).glob('*.log')):
    if log.stem == 'legacy-traps':
        results = [x.verdict(log.read_text(), check=name) for name in x.FIXTURES]
    else:
        results = [x.m3_verdict(log.read_text(), log.stem)]
    for ok, detail in results:
        print(log.stem, 'PASS' if ok else 'FAIL', detail)
        failed |= not ok
raise SystemExit(int(failed))
PY
```

Use `V3` in place of `V2` for the V3 oracle. The commands intentionally return
failure/NOT EXERCISED for the gaps above. Raw/public paired V4 and the final full
gate remain required for slice acceptance; no selected raw-only run replaces them.

Beads tracking could not be read/updated: shared Dolt `openat LOCK: operation not
permitted`. The Beads skill was absent at both instructed paths. Supervisor should
attach this handoff to the existing M3t work; no bead was closed or remote synced.


## Packet U7 execution evidence

After Interrupted, REPORT22/23/24 copy the owned path, resume RIP and resolved
chain-link bit before REPORT21 and the owning REPORT20/13. REPORT25 records each
compiled entry and its published host range independently. Compilation alone
never proves execution: the interrupted host PC must belong to that range and
the published guest entry must be in the authored loop. A prologue need not have
a code-map source location; that optional field may be zero. Region entries must
equal the entry published by the forced region backend, including helper callers.
Async/spin requires an owned authored interruption boundary in addition to real
compile deferral. Unknown dispatcher paths cannot discharge execution coverage.

Fetch-straddle requires LifterFetch in every leg. Its block/region (and block
fallback in the helper-profile capture) cells remain NOT EXERCISED because decode
refusal precedes compiled execution. Ordinary interpreter faults reject helpers;
only authored x87/REP cells allow their corresponding helper family.

The fatal shadow dfl/ign/masked null load is GuestMap, before host access. Its
metadata retains CompiledBlock/Region identity with no transfer site. These cells
require that checked form and bind metadata RIP to the independently captured
fatal trap RIP; they do not require or accept a fabricated host recovery. Other
exact memory cells still require their transfer sites and recovery evidence.
Both smoke entries now enable precise split stores through their shared factory.
