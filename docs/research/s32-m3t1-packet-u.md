# S32 M3t-1 packet U: x86jit x87 metadata ownership

2026-11-06, `spike/s32-m3t1`. Source integration and portable validation only.
No commit, kernel/image build, VM execution or upstream source edit.

The runtime pin moves from `024003f296467c33c49412693cbfdaec3e4e8491` to
`c43bbe0c43d693af10859b7673aad041b744ce60` (xj-562.9).
Upstream inspection used only `git log`, `git diff` and `git show` on that range
in the checkout configured by `runtime/orbis-xlate/build.sh`.

## Upstream audit

The range contains five commits:

| Commit | Consequence here |
|---|---|
| `5dba761`, `4a63bf9` | Lock telemetry tests permit zero-duration samples on coarse clocks. Telemetry API and wire format do not change. |
| `fbad3bc` | Documents retained-handle `ExitRequest::request_exit` as async-signal-safe; requires native 64-bit atomics. |
| `0e4f7f2` | Accepts decision 14 for exit-owned exception metadata, explicit unknowns and partial-progress limits. This is a design record, not an implemented metadata API. |
| `c43bbe0` | Engine-owned FOP, FIP/FCS and FDP/FDS, including interpreter and compiled success paths and FP image import/export. |

READ at the target revision:

* `x86jit-core/src/state.rs`: `fpu_env_tail` is removed. The replacement fields
  are `fpu_fip: u64`, `fpu_fdp: u64`, `fpu_fop: u16`, `fpu_fcs: u16` and
  `fpu_fds: u16`. CpuState and internal JIT layouts must be rebuilt together;
  downstream never freezes their byte offsets or serializes CpuState as XI.
* `x86jit-core/src/ir.rs`, `lift/{mod,control,mmx}.rs`: X87 gains an instruction
  descriptor and pre-segmentation operand offset; FxState gains `wide`.
  This repository constructs neither variant by hand, so no IR caller changes
  are needed. Legacy and REX.W guest instructions select their proper layouts.
* `x86jit-core/src/x87.rs`: `exec_fxstate` keeps its signature and now transfers
  the REX.W image including FOP and 64-bit pointers. The additive
  `exec_fxstate_format(..., wide)` selects the legacy layout with selectors.
  Wide restore clears FCS/FDS because those slots contain pointer high halves.
  Legacy restore loads selectors; saved selector deprecation follows live
  CPUID leaf 7 EBX[13]. FNSTENV/FLDENV pack/unpack pointers and opcode, including
  the accepted real-address layout. FNINIT clears the metadata.
* `interp/control.rs`, `x87.rs`, and
  `x86jit-cranelift/src/{lib.rs,codegen/integer.rs}`: pointer commits follow
  successful accesses and deferred-exception checks. FIP/FCS update for
  applicable operations. Register operands retain FDP/FDS; memory operands
  use the effective offset and selected segment, not the segmented address.
  FDP exception-only saving follows live leaf 7 EBX[6]. FOP changes on unmasked
  exceptions (ES), consistent with the advertised identity. Faulting accesses
  do not commit new pointers/opcode. Control operations do not spuriously
  replace the last operation's metadata.
* The compiled helper's `X87_SKIP_FDP` is a private success flag consumed by
  codegen. It is not a compiled-block exit code. The FX helper packs restore
  and width separately and still reports FXSAVE writes for SMC.
* `x86jit-tests/tests/x87_pointers.rs` adds authored coverage of both FX widths,
  environment formats, segmented offsets, exception policy, and fault retention
  in interpreter/JIT. Upstream native witnesses are host-specific; they do not
  establish our QEMU TCG AMD EPYC oracle's behavior.

The range does not change `Exit`, access-site/fault-recovery descriptors,
flag recipes, landing/fixup contracts, exit-check placement, or memory policy.
Decision 14 explicitly says its implementation remains future work. There is
no new `Exit::fault_metadata()` to adopt at this pin, and the production
page-error refusal remains necessary. Do not synthesize #PF bits from host
PTEs or mistake advisory `Prot` for enforced guest permissions. Compiled split
stores and REP retain their existing partial-progress limitations.

There are no Cargo manifest, version or lockfile changes upstream. Runtime
dependencies use local paths; `Cargo.lock` contains no revision to replace.
Locked portable builds validate it without regeneration. XI v3's C/Rust
layout, sizes, alignment, CTL numbers and wire transport remain unchanged;
the existing xi-abi probe checks both FreeBSD amd64 and arm64 layouts.

## Integration

`publication.rs` removes the old tail assertion, metadata import rejection and
the associated private dispatcher diagnostic. It exports/imports `xc_fx`
through `exec_fxstate`; no embedder pointer tracker, opcode reconstruction,
sidecar metadata or native host FP substitution is introduced. Publication
preserves the vCPU's live selectors; wide import follows the engine and clears
them. Reserved MXCSR/context validation remains transactional.

Dispatcher tests seed nonzero FOP and pointers above 4 GiB, check exported
bytes and preservation, restore the image, and reject malformed images without
partially importing metadata. A fault-publication test exercises interpreter
and JIT with an out-of-backing x87 load. C1's native fixture now seeds/checks
nonzero metadata, and its portable engine test checks handler edits through
import/re-export. The shared amd64/arm64 smoke executes FLD1/FCHS through the JIT
and validates metadata and XI round-trip. These are engine integration checks,
not native AMD policy measurements.

The active M3 trace comparator now retains FOP's 11 defined bits and both
64-bit pointers instead of excluding bytes 6..24 wholesale. Its mutation test
rejects a change in every metadata byte. The authored exact-fault fixture also
compares those fields against its own pre-fault snapshot. Padding and empty ST
payloads retain their separate architectural undefined-byte treatment.

Historical M2t-3 results and O6 source-audit citations keep their measured old
pin. Current M3t-1 invocation instructions and XI recovery/telemetry citations
use the new pin.

## U3 supersedes the pending x87 comparison rule

Cycle9 adopts upstream xj-562.10 through the explicit `X87PointerModel::Amd`
configuration, beside the reference CPUID table. There is no pointer comparison
exception or named interim rule. FXSAVE/export emits zero pointers/opcode with
ES clear and the recorded fields with ES set; FNSTENV is unconditional. All
defined fields remain exact in H. The cycle9 append in
[s32-m3t1-first-live-run.md](s32-m3t1-first-live-run.md) records integration,
ordinary-syscall latent environment retention, tests and the upstream audit.
Fresh VM/native calibration is still required; host checks do not establish it.

## X1 signal-safety confirmation

`git show c43bbe0:x86jit-core/src/vm.rs`, lines 763–783, retains the
`fbad3bc` contract on `ExitRequest::request_exit`: one lock-free atomic RMW,
without allocation, locks, reference-count manipulation or libc calls. The
handle must be obtained and kept alive before signal delivery; cloning and
dropping are outside the handler. `target_has_atomic = "64"` is enforced.

`build.sh` therefore records the full `c43bbe0` hash in the literal
`XLATE_SIGNAL_SAFE_EXIT_CONFIRMED` and cites the retained contract. The Rust
gate continues comparing the confirmation to `X86JIT_COMMIT`; a subsequent pin
change needs a fresh audit. This confirmation does not prove actual FreeBSD
signal delivery, landing or routed fixups.

## Validation and supervisor handoff

Portable checks used Python 3.14.7 first on PATH and offline locked Cargo:

```sh
env CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo test --offline --locked \
  --manifest-path runtime/orbis-xlate/Cargo.toml --workspace
# Passed, 111 tests at the initial integration check.
env CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo test --offline --locked \
  --manifest-path runtime/orbis-xlate/Cargo.toml --workspace \
  --all-features --all-targets
# Final sources: 179 tests passed, including both C1 engine features and
# 66 shared arm64-smoke tests, plus the XI C/Rust probe for both target ISAs.

export PATH="$HOME/.local/share/mise/installs/python/3.14.7/bin:$PATH"
(cd tests/orbis && python3 -m unittest test_xlate_trace test_c1 \
  test_m3t1_fixtures test_m3t1_witnesses test_gate test_sony_cpus \
  test_xi_signal test_thr_prio)
# 292 tests run; 12 failures, all in unchanged test_gate fixture subcases.
python3 -m unittest discover -s tests/tools -p 'test_*.py'
# 20 tests run; 11 failures in unchanged arm64 tooling fixtures, 2 skipped.
python3 -m unittest discover -s tools/s32 -p 'test_*.py'
# 6 passed.
python3 -m unittest discover -s runtime/orbis-xlate -p 'test_*.py'
# 11 passed.
```

Offline locked `cargo check --workspace --all-features --all-targets` also
passes for both `aarch64-unknown-freebsd` and `x86_64-unknown-freebsd`, using
`CARGO_BUILD_JOBS=4`, empty `RUSTC_WRAPPER`, and
`RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15`. This type-checks the native C1 adapter
and runtime/example callers under their actual target cfgs; it does not link
or execute FreeBSD binaries. Logs are
`/private/tmp/packet-u-check-{arm64,amd64}.log`.

The `test_gate` scratch repository omits `tools/test_no_sony_keys.py`, now required
by the gate's `keys` step, so the failures stop there; no real build/VM runs.
The arm64 tooling fixtures omit `amd64-cpu.txt`/EFI variables, expect the old
WITHOUT_LOCAL_MODULES policy and expect RESULTS/RESULTS_CONTROL to be accepted
on arm64. Their tests and all inspected scripts/pins are unchanged from HEAD.
These existing fixture failures need separate upkeep; they do not justify
changing pin or runtime policy in packet U. Private logs:
`/private/tmp/packet-u-{orbis,tooling,s32,runtime}-python.log`.

`git diff --check`, `sh -n runtime/orbis-xlate/build.sh`, and rustfmt checks of
all changed Rust files pass. Workspace-wide `cargo fmt --all -- --check`
reports only the pre-existing sha256/rendezvous module ordering in unchanged
`c1run/src/lib.rs`. Cargo also reports upstream libc declaration signature
warnings for memcpy/memmove/memset/memcmp, outside this patch.
Cross checks also report existing target-specific unused import/dead-code
warnings; they are not suppressed by packet U.

`tools/pins` has only FreeBSD and QEMU pins and requires **no supervisor edit**
for this change. It was left untouched, as were architecture/ADR documents,
build patches and FreeBSD source.

The configured upstream working checkout remains clean at `024003f`. Validation
uses an unedited temporary git clone checked out at `c43bbe0`, with the runtime
symlink temporarily redirected there. The original symlink is restored after
the checks. For future builds the supervisor must supply a clean target-revision
checkout and run `runtime/orbis-xlate/build.sh --link-only --x86jit PATH`.
No existing upstream checkout was switched or edited.

Beads tracking is unavailable in this sandbox: `bd search 'Packet U'` cannot
open the shared workspace gate/database lock (`operation not permitted`).
No issue was claimed or closed, and no Dolt sync was attempted.
