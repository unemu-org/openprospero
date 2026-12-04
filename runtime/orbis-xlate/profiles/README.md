# S32 packet P reference CPU

The runtime embeds `reference.cpuid` and `reference.meta`. It verifies provenance,
SHA-256, eight-core topology and XCR0 consistency, then compares every captured
non-identity bit with the native oracle at startup, with the round 3 inactive
XSAVE rule below. Every refused mismatch prints its leaf/subleaf and all four expected/actual registers
before initialization refuses with exit 70; an XCR0 mismatch does not stop
the remaining checks. Duplicate queries are reported once. Host CPUID is used for safe
host instruction selection and admitted inactive XSAVE replies.

The metadata has `status=derived-assumed`: the owner supplied an attested own O6
capture; the two S24 signature fields and the owner-directed
`-rdseed,-monitor,-x2apic,-vme,-svm` edits are derived from QEMU source.
Round 2 additionally removes accelerator leaves, pins guest physical width to
zero and sets `level=0xe` for a zero terminal basic leaf.
Both signature EAX fields and all derived alignment fields remain
explicitly ASSUMED until validation V captures the new effective CPU string.
See [O6-S24.md](O6-S24.md) and `reference.json` for exact capture/run provenance,
QEMU source lines and the profile hash. `overlay.rs` permits only the two
signature edits, the documented alignment edits, and the source-reviewed QEMU
range-policy correction, independently of the content hash.
Startup still refuses a host mismatch; it never adopts that host's identity.

Host comparison ignores leaf 1 EBX[31:24], topology B/1F EDX, and in-range
AMD leaf `8000001E` EAX, EBX[7:0] and ECX[7:0] (APIC, core and node IDs).
QEMU's `cpu_x86_cpuid` calls `encode_topo_cpuid8000001e` even with `-topoext`,
so host validation masks those IDs independently of feature advertisement.
Threads/core, nodes/package, reserved bits and all of leaf `80000008` still
compare exactly; its topology fields are counts/widths, not processor IDs.
These existing identity comparison masks do not change guest data. No new
comparison mask is introduced by round 2.

Check the supplied derivation with `python3 profiles/derive_overlay.py`, or
regenerate it with `--write`. The script binds the original capture hash and
allows exactly two signature replacements, the alignment masks and SVM
dependent-leaf zeroing documented below, plus `out_of_range=highest-basic`;
it also generates runtime metadata. The derived `fallback` is the zero sample for the new terminal leaf E;
the original D/0 sample remains in `o6.cpuid`. QEMU 11.1.2
`target/i386/cpu.c:8624-8641` redirects overflow to the highest basic leaf,
preserving ECX. With `level=0xe`, the reserved leaf E returns all zeros,
matching AMD KVM undefined-leaf replies. See the round 2 note below.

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
outside the signatures, alignment edits and QEMU range-policy correction
relative to O6, even with a recomputed hash; promoting a fresh effective capture requires an explicit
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
RDRAND/RDSEED through shared runtime helpers; both Interpreter and eager
Cranelift are exercised by this packet's authored identity tests. `HostCpuSource`
supplies only RDRAND now; RDSEED returns unavailable on both host architectures.
The pin does not turn unavailable entropy into #UD (see XI.md N5). Host capability
checks still govern optional host instructions. The reference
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
corrected embedded profile and rejects the stale D/0 fallback at `0xF/0`. All
overflow ranges and several subleaf inputs are covered. Profile generation
tests reject a missing/fixed rule or contradictory subleaf-zero evidence. The
original O6 capture bytes/hash stay unchanged.

The supervisor must build the FreeBSD runtime and dynamic witness, integrate H
after F's `run.rs` changes, and execute the serial native/translated validation V
and full required gate. Bead claim/notes remain unavailable because the shared
Dolt lock cannot be opened in this sandbox. No commit, push or bead closure.

## O6 amendment 2026-12-04, round 1 (superseded by round 2 below)

The owner disabled RDSEED after BC-250 KVM rejected it before boot (`op-49p.11`),
then extended the suffix to `,-rdseed,-monitor,-x2apic,-vme,-svm` to align the
Mac TCG and BC-250 KVM model. Both request one identical CPU string from
`tools/qemu/amd64-cpu.txt`. This is a derived amendment, not a new capture: the
attested `o6.cpuid` and its SHA-256 remain unchanged. `reference.json` retains
`capture_cpu` separately from the amended `base_cpu`/effective `cpu`.

At QEMU revision `4fc49f46dc95d4a27de2509e7fceb2931e91faeb`,
`target/i386/cpu.c:1185-1202` maps feature name `rdseed` to
CPUID[EAX=7,ECX=0].EBX bit 18; `cpu.h:921` defines its mask and
`cpu.c:8789` returns that feature word. The derivation clears that bit
(`0x219c01a9` to `0x219801a9`). At the same revision,
`target/i386/kvm/kvm-cpu.c:175-187` defines the KVM defaults: X2APIC on
(`:182`), MONITOR and SVM off (`:185-186`). Explicitly disabling all three
removes those accelerator-dependent defaults. `target/i386/cpu.c:880-890`
omits VME from the TCG mask; `cpu.c:10150-10156` copies AMD EDX alias bits
from leaf 1 into leaf `0x80000001`, including VME. The feature names map to
their bits at `cpu.c:1051,1067-1072,1102`. Finally, `cpu.c:9236-9248` returns
all zeros for leaf `0x8000000a` when SVM is off, regardless of optional SVM
feature settings. The dependent leaf must therefore be zeroed too.

| Leaf/subleaf | Derived registers | Transformation from the attested O6 capture |
|---|---|---|
| `1/0` | ECX=`fed83203`, EDX=`178bfbfd` | Clear ECX[3,21] (MONITOR/X2APIC), EDX[1] (VME) |
| `7/0` | EBX=`219801a9` | Clear EBX[18] (RDSEED) |
| `80000001/0` | ECX=`00000173`, EDX=`2dd3fbfd` | Clear ECX[2] (SVM), EDX[1] (VME alias) |
| `8000000a/0` | EAX=EBX=ECX=EDX=`00000000` | Zero the dependent SVM leaf |

X2APIC and both VME bits were already zero in the TCG capture. All these
alignment fields are labelled ASSUMED in JSON/runtime metadata until validation
V recaptures the full amended O6+S24 profile on the intended accelerators.
The reference SHA-256 is
`3904cd9aee81e057c8a5e3cbba30990be947a0b79b200552b61406699a60ac07`,
matching the expected digest. Every other feature, topology, XCR0, invalid reply
and fallback sample is preserved, alongside the existing signature/range edits.
The packager rejects missing alignment leaves, any disabled bit still set,
a nonzero SVM dependent leaf, or the previous CPU invocation.

Host checks for this extension passed: `derive_overlay.py`, all 12 profile
tests, and `cargo test --workspace --offline --locked` (303 passed, one existing
ignored timing test). Validation V and the full gate remain supervisor work.

Guest RDSEED must raise #UD with this profile. That instruction requirement is
not yet met by the current x86jit pin: its `random_run` maps `None` to CF=0,
not an exception. Backend-only filtering cannot cover cold or uncached
interpreter fallbacks. No x86jit changes are permitted in this worktree; the
remaining enforcement needs supervisor resolution before this task is complete.

## Round 2: complete diagnostics and XSAVE evidence (superseded by round 3)

The shared profile now appends
`kvm=off,tcg-cpuid=off,guest-phys-bits=0,level=0xe`. The accelerator-private
leaves are zero, leaf 80000008 EAX[23:16] is explicitly zero, and leaf 0
advertises a zero terminal basic leaf E. The highest-basic redirect rule is
retained; every out-of-range reply is now zero. This removes the prior KVM/TCG
hypervisor, inferred-width and undefined-leaf differences through QEMU options.

The exact derivation adds constant E, changes leaf 0 EAX and fallback, and
zeros the accelerator leaves alongside the round 1 transformations. Python
and Rust guards reject every other mutation, including zeroing inactive XSAVE
rows even with a recomputed hash. New provenance fields remain ASSUMED.
The current SHA-256 is `4fd5c0a41b2b9abb63bba1a2184ceb634664b57da6f6badeef0d4ef4fb8547ab`.

The board gate's D/3 mismatch is real: global accelerator XSAVE support and
component offsets differ despite guest XCR0=7. QEMU returns inactive component
rows directly from that global table. Further guest feature removals do not
fix it, and XSAVE cannot be removed while preserving the runtime contract.
D/4..7, D/9 and other globally supported component rows require the full
board support/host-offset dump. See [O6-S24.md](O6-S24.md) for precise QEMU
source lines and the allowed handoff options. Startup remains strict and
prints every mismatching query before exit 70. No equivalence or passing board
gate is claimed. The sandbox blocked SSH and Beads lock access.

Upstream 11.1.2/11.1.4 source comparison found no CPUID construction change;
CachyOS patches still require board verification. The supplied gate log's own
native CPUID payload confirms the extended feature words and zero 1F reply.
The full table, measured/source labels and raw source comparison are in
`/private/tmp/op-rdseed/kvm-diff.md` and `qemu-version-diff.txt` in the same folder.

## Round 3: inactive XSAVE admission and host replies

Supervisor decision, 2026-12-04 (`op-49p.11`): leaf D subleaves n >= 2 are
inactive when bit n is absent from both **reference** supported masks:
`D/0 EAX | (EDX << 32)` for user state and `D/1 ECX | (EDX << 32)` for
supervisor state. Subleaves >=64 have no supported component bit. For each
inactive row, startup accepts exactly its reference tuple or all zeros;
any third tuple is listed with the other mismatches and refuses with exit 70.
D/0, D/1, active D/2 and every other active component keep their strict checks.
The existing identity policy and N3 topology bound are unchanged.

The validated runtime table uses the **host's admitted reply** for each inactive
row, including after exec rebuilds the VM. Native and translated CPUID therefore
agree on each admitted host: Mac TCG retains the captured size/offset tuples;
BC-250 KVM retains zeros. Inactive rows can differ across hosts; no cross-host
tuple equality is required. Arm64 continues to use the embedded x86 reference.
The reference bytes and overlay guard remain unchanged: the runtime table is
adapted only after validation.

MEASURED: the supervisor's `collect-kvm.py` output `kvm-supported.json` reports
`KVM_X86_XCOMP_GUEST_SUPP=0x7`. The resulting board rows D/3, D/4, D/5,
D/6, D/7 and D/9 are all `(0,0,0,0)`. With that collector input,
`make-kvm-diff.py` reports 1,144 MATCH and eight DIFF among 1,152 queries:
these six admitted inactive rows and the two existing N3 topology inputs above
255. This resolves the inactive-XSAVE admission blocker; it does not attest a
complete FreeBSD guest validation V or a passing board gate.
`reference.json` and generated `reference.meta` record this measured evidence
separately from the still-ASSUMED signature/profile derivation.

Final reference SHA-256 (unchanged):
`4fd5c0a41b2b9abb63bba1a2184ceb634664b57da6f6badeef0d4ef4fb8547ab`.
Focused Rust tests admit both host kinds, reject third values and active-component
changes, cover both support masks including high bits, and execute CPUID through
the interpreter and eager JIT to verify the admitted host replies.
