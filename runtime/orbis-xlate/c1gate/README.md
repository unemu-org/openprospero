# C1 publication and native syscall proxy (packet G)

BSD-2-Clause spike tooling. This packet contains source and portable tests,
with no native build, timing result or claim of C1 measurement completion.
The owner accepts the initial arm64 C1 gate row as publication plus native svc
under HVF, with **unknown additional XI cost**. Real arm64 XI is a later
integration dependency. Nothing here supplies an arm64 Orbis personality.

`xlate/src/run.rs` exposes `publication`, containing the existing volatile
publication function and context constructor. Both dispatch and this harness
compile that exact source. `xlate/src/sys.rs` and this harness likewise share
`xlate/src/syscall.rs`: real `syscall` on amd64, real `svc #0` on arm64, and the
FreeBSD `(retval0, retval1, carry)` convention. This is not a memcpy benchmark
or a libc syscall wrapper. Existing dispatch, self-tests and the arm64 smoke
entry retain their callers and behavior. No XI ABI numbers/layouts change.

The default crate includes only portable configuration, validation and timing
arithmetic plus `xi-abi`. `engine` enables x86jit-core for Vcpu state and its
FXSAVE serializer, and the native adapter. The interpreter backend constructs
state only; no guest instructions or JIT compilation run. It does not link
Cranelift. The dependency-pin check is R's existing build script, shared without
modification. Engine builds require the linked clean dependency at
`X86JIT_COMMIT`; no pin or upstream source is changed here.

## Cells and validation

One successful invocation produces these five cells with identical N:

| Cell | Operation repeated N times | Meaning |
|---|---|---|
| `publication_off` | Shared publish, FP off | All GPR/control stores retained |
| `publication_on` | Shared publish, FP on | GPR/control plus 512-byte FXSAVE and 256-byte YMM high halves |
| `native_getpid` | Untagged FreeBSD syscall 20 | Full native wrapper/kernel/return round trip |
| `combined_off` | Shared publish off then native getpid | Publication/native proxy |
| `combined_on` | Shared publish on then native getpid | Publication/native proxy with FP |

GPRs, flags, FS/GS bases, masked x87 control/status, a nonzero TOP/tag pattern,
eight finite x87 values and 32 distinct finite SSE/AVX lane patterns are seeded
outside timing. Preflight and post-batch validation checks syscall RCX/R11
publication, cleared return/aux fields and the FP flag. FP-off must preserve
every sentinel byte. FP-on checks significant FXSAVE fields independently,
then compares all 512 bytes against a direct untimed x86jit serializer reference
including reserved-byte behavior, and all 256 high-half bytes against the seed.
`fp_state_sha256` fingerprints the actual published 768 bytes from preflight;
require the same fingerprint at the same pin on both ISAs. Hashing is untimed
and uses R's shared SHA-256 implementation.
The reference shares the upstream serializer; it is not an independent oracle
for that serializer's architectural correctness. Existing conformance gates
remain necessary. All seeded GPR/FP fields are checked for mutation, and
host FP numerical control must remain unchanged.

Native preflight compares raw getpid against the process ID from std and tests
`close(-1)` (syscall 6), requiring EBADF=9 with carry set. Secondary returns are
retained raw and have no asserted value for these scalar calls. Every timed
getpid return is checked for the expected PID and clear carry using the same
loop/checksum scaffold as its empty control. The intentional error call is
outside timing and closes no owned descriptor.

There are no clocks, allocations, observer callbacks, transcripts or state
comparisons inside the operation except the common return-check/checksum
scaffold. Each batch has two native `Instant` clock reads. Each cell has its own
matched empty batch with the same N, black-box state arguments, loop and return
checks. `--pair-order` explicitly selects control then operations or the reverse;
`--fp-order` selects off/on or on/off within both publication and combined pairs.
No iteration count is adapted by the program. Start the supervisor pilot at
100000, then freeze an equal N on both legs after checking duration/resolution.

## Configuration and result contract for H

All ten options shown below are required; unknown, missing and duplicate options
fail. Configuration is validated through R's `c1_config::Config::plan()`.
Require E0, count off and observer off because no translated execution occurs;
E1/T/R cannot be measured by this harness. `primary` and `diagnostic` are explicit
run labels. Ordering is a recorded request only, with
`ordering_action=none-no-guest-execution`. It does not configure a backend or
prove the ordering of helper/interpreter paths. `entso-verified` requires the
arm64/HVF artifact and external supervisor attestation for every guest CPU.
`full-tso` does not insert extra fences into this native shared helper.

The environment is an external assertion checked against the artifact OS/ISA:
FreeBSD aarch64 for HVF, FreeBSD x86_64 for TCG. The harness cannot discover
accelerator, kernel identity, EnTSO, clocks/resolution, thermal state or competing
jobs. The supervisor records and validates those separately. No macOS native
call is accepted as the FreeBSD gate leg.

Successful stdout is strict schema `openprospero.c1gate.v1` key=value data,
with `valid=true`, target/configuration, actual dependency pin, raw preflight
returns, validation coverage and five result prefixes from the table. For each:

```text
<cell>_raw_ns                 # operation batch elapsed nanoseconds
<cell>_empty_ns               # matched control batch elapsed nanoseconds
<cell>_corrected_ns           # raw minus empty, SIGNED integer
<cell>_per_operation_ns       # corrected / N, never N-1
```

`publication_fp_delta_batch_ns` and `combined_fp_delta_batch_ns` are corrected
on minus corrected off; the corresponding `_per_operation_ns` divides by N.
Raw totals and signed integers are authoritative; floating values are display
conveniences. Negative corrected values/deltas remain visible. One invocation
does not provide a confidence interval; H must join sessions and repetitions.
The existing DTrace entry-to-entry bench denominator N-1 belongs to its separate
secondary measurement and must not be applied to these native batch timings.

Every success explicitly reports:

```text
boundary=publication-native-proxy
native_call_tag=untagged
kernel_handler=included-in-native-roundtrip
real_xi_ns=UNKNOWN
additional_xi_cost_ns=UNKNOWN
hvf_exit_cost_ns=UNMEASURED
```

`--boundary` accepts only `publication-native-proxy`. Requests for `real-xi`,
`arm64-XI` or any other boundary fail. No untagged native call can be labelled
XI through this CLI. Combined time omits registration, tagged kernel dispatch,
translated instruction/exit handling and restoration of guest return state;
it cannot substitute for complete-dispatch timing. The native round trip
includes the kernel handler: remove matching handler time from K before adding
it in a projection, or measure and reconcile handler work separately. A getpid
proxy covers no other syscall class. One svc does not count one exit to QEMU.
Compare the five cells to the same cells on the other ISA, and report any
comparison to TCG `xlate_bench` complete XI only as a proxy scenario.

Any parser/target/preflight/batch failure returns nonzero and emits `valid=false`
without valid timing rows. Panic, signal, timeout or truncated/missing stdout
also invalidates the attempt; retain stdout, stderr and exit status even then.
H must reject incomplete, duplicate or mismatched records/configuration/hashes.
The native adapter emits successful rows only after all validations pass.

## Supervisor build and staging (not executed by G)

Integrate G with R/H, review the shared-code extraction, freeze source/dependency/
toolchain/sysroot/kernel hashes and use fresh artifact directories. Establish
the approved dependency link with the existing `build.sh --link-only` if needed.
Use the existing pinned FreeBSD cross linker/sysroots, set the appropriate
Cargo target linker, and build serially for **both** targets:

```sh
RUSTC_WRAPPER= RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15 \
  RUSTFLAGS='-C force-frame-pointers=yes' \
  CARGO_TARGET_DIR=/private/tmp/m2t2/G/native-target \
  cargo build --offline --locked --release \
  --manifest-path runtime/orbis-xlate/Cargo.toml \
  --target aarch64-unknown-freebsd -p c1gate --features engine
```

Repeat with `--target x86_64-unknown-freebsd`. This is a normal native FreeBSD
executable with Rust startup/std; do not use the translator's low-hole/high-band
image-base link flags, `xlate/main.c`, `orbis_xlate_main`, or its custom staticlib
link recipe. The command assumes the supervisor has configured working target
linkers and FreeBSD 15 sysroots. For static guest artifacts also configure the
target's static CRT/link flags and verify dependencies; otherwise stage the
matching FreeBSD loader/libraries. Inspect ELF machine type, program headers
and undefined symbols, preserve linker diagnostics and hash each binary.

Install the matching `native-target/<target>/release/c1gate` as `/root/c1gate`
in each private guest staging tree using the supervisor's existing image helper;
keep artifacts, manifests and raw logs in the private C1 store. Do not install
it as the translated-process interpreter. No Sony artifact is required.

## Supervisor execution (not executed by G)

First rebuild the normal translator plus arm64 smoke after extraction and run
the integrated correctness gate outside this worker. Validate native syscall
conventions on both targets; a source-only packet does not establish those
results. Verify the main oracle EPYC-Rome-v1 change landed and calibrate there.
Run HVF FreeBSD smoke and verify EnTSO on all CPUs with the approved patched
QEMU before using the `entso-verified` label. Apple HVF host CPU remains `host`.

Representative arm64 invocation inside the already prepared HVF guest:

```sh
/root/c1gate --iterations 100000 --environment hvf \
  --boundary publication-native-proxy --pair-order control-ops --fp-order off-on \
  --mode E0 --count off --observer off --timing primary --ordering entso-verified
```

For the amd64 TCG artifact use `--environment tcg --ordering full-tso`.
Apply a supervisor process timeout (initially 60 s); this finite loop does not
preempt a stuck kernel call. Capture every invocation's stdout/stderr/status.
Pilot N so even the faster operation batches are well above clock resolution
(aim for 250 ms where practical); freeze N and use it for every retained matched
cell on both ISAs. Tiny empty controls may be shorter; retain their uncertainty.
Run two untimed warmup invocations per cell before retained repetitions.

Use the design's three alternating serial TCG/HVF sessions and ten retained
repetitions per valid cell per session, five of each paired order with a fixed
recorded shuffle seed; balance and record FP order too. Shut down one VM before
starting the other. Retain slow valid runs and all invalid attempts with reasons.
H computes session medians/spread, paired signed FP deltas and session-cluster
intervals. Record any timer reversal/drop, suspend, hash/config mismatch or
competing heavy load as invalid. Measure instrumentation/clock/scaffold effects
separately; do not turn a noisy negative subtraction into a zero overhead claim.

The later real-arm64-XI integration must add registration, guest-tagged getpid,
success/error return-state checks, complete translated dispatch with FP on and
separate kernel accounting. It needs a new reviewed boundary/schema and fresh
native calibration; this harness always leaves that row UNKNOWN. The supervisor
also supplies actual gate results and the broader frame/boot report. Packet G
does not enact a numerical stop threshold or close S32/ADR-018.

## Portable validation

```sh
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m2t2/G/target \
  cargo test --offline --locked --manifest-path runtime/orbis-xlate/Cargo.toml \
  -p c1gate --lib
```

Tests use invented timing/return values and synthetic state only. They cover
explicit/invalid configuration, unsupported XI labels/targets, signed subtraction,
FP work mismatches, syscall carry/error checks, GPR/control checks and corruption
of each FP byte, including reserved bytes. They do not build upstream x86jit,
the native adapter, a kernel, an image or a VM. No commit or push is authorized.
