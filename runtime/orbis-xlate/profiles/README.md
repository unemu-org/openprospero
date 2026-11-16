# S32 packet P reference CPU

The runtime embeds `reference.cpuid` and `reference.meta`. It verifies provenance,
SHA-256, eight-core topology and XCR0 consistency, then compares every captured
non-identity bit with the native oracle at startup. A mismatch prints its
leaf/subleaf and fails initialization with exit 70. Host CPUID is used for safe
host instruction selection, never as replacement guest identity.

The metadata has `status=derived-assumed`: the owner supplied an attested own O6
capture, and the two S24 signature fields are computed from AMD/QEMU encoding.
Both EAX fields remain explicitly ASSUMED until validation V captures them with
the S24 CPU string. See [O6-S24.md](O6-S24.md) and `reference.json` for exact
capture/run provenance, QEMU source lines and the profile hash. `overlay.rs`
permits only the two signature edits and the source-reviewed QEMU range-policy
correction, independently of the content hash.
Startup still refuses a host mismatch; it never adopts that host's identity.

Host comparison ignores leaf 1 EBX[31:24], topology B/1F EDX, and in-range
AMD leaf `8000001E` EAX, EBX[7:0] and ECX[7:0] (APIC, core and node IDs).
QEMU's `cpu_x86_cpuid` calls `encode_topo_cpuid8000001e` even with `-topoext`,
so host validation masks those IDs independently of feature advertisement.
Threads/core, nodes/package, reserved bits and all of leaf `80000008` still
compare exactly; its topology fields are counts/widths, not processor IDs.
This does not change the reference bytes or the guest context policy below.

Check the supplied derivation with `python3 profiles/derive_overlay.py`, or
regenerate it with `--write`. The script binds the original capture hash and
allows exactly two EAX replacements plus `out_of_range=highest-basic`; it also
generates runtime metadata. The supplied `fallback` row remains the ECX=0 sample.
QEMU 11.1.2 `target/i386/cpu.c:8624-8641` selects the basic, hypervisor, extended
or Centaur range limit, then redirects any overflow to the highest **basic** leaf
without changing input ECX. O6 has no Centaur range. There is no highest-extended
redirect. Thus `0xE/1` and `0x8000001F/1` return leaf `0xD/1`,
`(5, 0x340, 0, 0)`, rather than the ECX=0 sample `(7, 0x340, 0x340, 0)`.
Leaf `0xD` applies ECX in `cpu.c:8860-8895`.

## Supervisor capture and packaging

Use `python3 profiles/generate.py --print-config` from `runtime/orbis-xlate` to
obtain the effective CPU and machine. These come from the existing O6 configuration
and S24 expression; there is no second feature list in the packager. Both native
and translated legs must use that configuration and one package of eight cores,
one thread per core. Record the actual QEMU version and full launch arguments.

Build `capture.c` as a native amd64 FreeBSD executable outside this worker. Pin
the own probe to CPU 0 (for example, `cpuset -l 0 ./capture`), retain stderr and
exit status, and accept stdout only after exit 0. It captures bounded indexed
subleaves 0..255, sparse holes, invalid replies, software leaves, XCR0 and the
out-of-range policy. It verifies the topology tail before compacting it. Unknown
or unbounded policies fail explicitly. This is an own userspace probe.

Package successful capture bytes without editing them:

```sh
python3 profiles/generate.py --capture /private/path/own-effective.cpuid \
  --cpu '<full effective CPU printed above>' --machine pc-q35-11.1 \
  --qemu-version '<actual version>' --source '<reviewed own capture/run identifier>' \
  --output-dir /private/tmp/m2t3/P/validation-capture
```

The packager rejects the plain-EPYC signature, incorrect CPU/machine arguments,
missing topology, bad XCR0, incomplete ranges, an absent/fixed range policy and
fallback evidence that differs from the highest basic leaf at subleaf zero.
The runtime's shared Rust reader performs full schema validation after packaging.
Rebuild the runtime to embed the
new bytes and hash only after reviewing the full comparison with the derived
profile. The current runtime's overlay guard intentionally refuses changes
outside the two signatures and the QEMU range-policy correction relative to O6, even
with a recomputed hash; promoting a fresh effective capture requires an explicit
supervisor review of that guard and its provenance policy. No guest file
descriptor/path is used. Validate the exact embedded profile in V. Failed
validation requires corrected data and a new build/V.

`reader.rs` retains the parked C1 format, including the fixed legacy fallback.
An optional `out_of_range=highest-basic` record represents a dynamic redirect
with input ECX preserved for basic and extended overflow (and software overflow
outside captured software leaves). `fallback` is then subleaf-zero evidence,
not a fixed reply. Effective QEMU packaging requires this explicit policy;
legacy profiles without it still mean fixed fallback. The parked C1 wrapper
explicitly refuses that extension because its runner only installs fixed
fallbacks. No C1 run is needed for this packet.

## Context identity and witness handoff to H/T

Engine source IDs remain unique. Modeled CPU slots are `source_id % 8`, with
explicit reuse at context 9; these are processors, not FreeBSD TIDs. Main starts
at slot 0. Each child keeps a fresh source ID and shared CpuSource/table while
inheriting register/FP state and runtime XCR0. Leaf-1 initial APIC ID, every
materialized topology EDX (including terminator/tail), and RDTSCP AUX use the same
slot. AMD extended/core IDs change only when TopoExt is advertised. O6 disables
TopoExt. Absent topology leaves are not invented. N3 remains: topology inputs
above 255 use the captured fixed invalid reply, including its captured ID.

Packet T must retain the native TSC identity domain. This packet changes only
TSC_AUX, without changing the counter, scale, epoch or progress behavior.

H must add `xlate_lk_cpuid.c` to the existing original-libkernel dynamic recipe
and staged-firmware registry, retain the old masked static rung, and implement
the named relational verdict. The fixture requires the existing pthread exports
plus `sceKernelUsleep`; it installs no signal handler. Its successful syscall
sequence includes bounded sleep handoffs, one 816-byte stdout write, and the
existing invalid-fd `0x4f50` marker. Return 0 and complete thread join are required.

Binary stdout is little endian, with no pointers or timestamps:

| Layout | Meaning |
| --- | --- |
| Four u32s | magic `0x33504358`, version 1, sample count 4, sample size 200 |
| Six u32s per sample | role, phase, AUX-before, AUX-after, XCR0-low, XCR0-high |
| Eleven four-u32 tuples per sample | CPUID EAX, EBX, ECX, EDX in the order below |

CPUID tuple order is `0/0`, `1/0`, `B/0`, `B/1`, `B/2`, `B/3`, `B/255`,
`1F/0`, `1F/255`, `80000001/0`, `8000001E/0`. Sample order is parent phase 0,
child phase 0, parent phase 1 while child is waiting, child phase 1. Release/acquire
handoffs prove that two guest contexts are live together. A migration bracket
retries at most 16 times; persistent migration or a failed wait exits nonzero.

Compare every non-identity bit and XCR0 to the reference. For translated records,
both parent samples must have ID/AUX 0 and both child samples ID/AUX 1, with all
materialized topology IDs consistent. Native threads follow their scheduler:
check each bracket's internal identity relations, not a cross-run equality or
distinct native thread IDs. Native migration between brackets is permitted.
Do not globally mask stdout or registers. Reject missing/truncated records,
wrong IDs, changed feature bits, failed joins, missing markers and exit 70. Retain
full native/native calibration and the existing differential/first-divergence
rules. Pure Rust tests also cover all eight override sets and >8-context reuse.

## Instruction-path review at the existing x86jit pin

`x86jit-core/src/interp/mod.rs` routes CPUID, RDTSC/RDTSCP, XGETBV and
RDRAND/RDSEED through the shared runtime helpers; both Interpreter and eager
Cranelift are exercised by this packet's authored identity tests. `HostCpuSource`
selects optional host instructions only from host capabilities. The reference
does not acquire an invariant-TSC bit or lose advertised features to avoid a gap.

The pin's `x86jit-tests/compat/cpuid-waivers.ron` explicitly names incomplete
advertised paths, including XSAVE/XRSTOR, legacy SSSE3 PABS, SSE4.1 forms,
AVX/AVX2 forms and gathers, some x87/environment and SSE/SSE2 forms. Full EPYC
instruction coverage is not established by data equivalence. The existing
dispatcher emits XI_REPORT_LIFT and XI_EXIT_UNKNOWN_INSN for a reached unsupported
form; H must fail that leg and report the named form to the supervisor. It must
not lower CPUID bits or accept exit 70. No engine patch or pin change is included.

## Focused checks

Review-fix checks passed from `runtime/orbis-xlate`:

```sh
RUSTC_WRAPPER= CARGO_BUILD_JOBS=4 cargo test --workspace --offline --locked
RUSTC_WRAPPER= CARGO_BUILD_JOBS=4 RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15 \
  cargo check --offline --locked --target x86_64-unknown-freebsd -p orbis-xlate
python3 -m unittest discover -s profiles -p 'test_*.py'
python3 profiles/derive_overlay.py
```

Results: 90 Rust tests and eight profile tests passed; the FreeBSD cargo check
and derivation/hash check passed. Existing x86jit runtime-symbol warnings and
the smoke example's unused import remain. `capture.c` also passed an amd64
macOS syntax check with `-Wall -Wextra -Werror`. No VM or release build was run.

The startup regression models QEMU's range dispatch independently of the
reference table, using the original O6 probe for valid replies. It accepts the
corrected embedded profile and rejects the old fixed policy at `0xE/1`. All
overflow ranges and differing subleaf replies are covered. Profile generation
tests reject a missing/fixed rule or contradictory subleaf-zero evidence. The
original O6 capture bytes/hash stay unchanged.

The supervisor must build the FreeBSD runtime and dynamic witness, integrate H
after F's `run.rs` changes, and execute the serial native/translated validation V
and full required gate. Bead claim/notes remain unavailable because the shared
Dolt lock cannot be opened in this sandbox. No commit, push or bead closure.
