# S32 arm64 static build handoff — op-xe1.26.2 / M0.4 remainder

2026-11-05, follow-up to the measured guest run of commit `49fecc07`.
Prototype branch `spike/s32-arm64-xlate`; this revision is uncommitted.

## Result

**MEASURED:** rebuilt the amd64 and arm64 translator artifacts, all 61 static arm64 x86jit
test executables, and the static arm64 bench. All ELF and undefined-symbol checks passed.
Built and ran the same pinned bench natively on macOS; numbers are below. No VM was run.

**Blocked delivery:** the verified replacement bundle is
`/tmp/s32-arm64-v2/s32-arm64-guest.tar.gz`. Overwriting the requested destination failed:

```text
cp -f /tmp/s32-arm64-v2/s32-arm64-guest.tar.gz /Volumes/Dane/orbkit-dev/private/s32/arm64-guest/s32-arm64-guest.tar.gz
cp: /Volumes/Dane/orbkit-dev/private/s32/arm64-guest/s32-arm64-guest.tar.gz: Operation not permitted
```

The sandbox permits writes only in this worktree and temporary directories. The supervisor
must run that copy command; the old destination remains unchanged.

## Findings from the first guest run

**MEASURED input:** read
`/Volumes/Dane/orbkit-dev/private/s32/arm64-guest/v1-console.log`. The stable/15 GENERIC arm64
HVF guest reported 8 CPUs and a 24 MHz ARM MPCore event timer. Smoke exited 140/SIGSYS.
The corpus executable failed one test; the JIT executable reported 213 passed, 1 failed,
2 ignored. The suite was interrupted by the SMC executable's OOM kill, exit 137.
The bench completed with exit 0. This is not a complete suite pass.

**READ, SIGSYS cause:** `xlate/src/smoke.rs` previously deliberately issued syscall
`0xffffffff` to expect ENOSYS. FreeBSD `sys/arm64/arm64/elf_machdep.c:103` sets `SV_SIGSYS`;
`sys/arm64/arm64/trap.c:156-157` selects `nosys_sysent` for an out-of-range number;
`sys/kern/kern_sig.c:3759-3780` sends SIGSYS when `kern.signosys` is enabled, then returns
ENOSYS. The default signal disposition kills smoke before its errno check.

**READ:** the raw assembly in `xlate/src/sys.rs:38-65` is correct: syscall number in x8,
`svc #0`, values in x0/x1, error from NZCV.C. This agrees with FreeBSD
`lib/libsys/aarch64/SYS.h:34-48`, `trap.c:147,197-208`, and
`sys/arm64/arm64/vm_machdep.c:149-174`. A nonzero SVC immediate would give SIGILL, not SIGSYS.
The smoke-only entry calls no XI controls. No assembly or entry-cfg change was needed.
Smoke now uses untagged `getpid` (20) and `close(-1)` (6, EBADF=9), then untagged `mmap`
(477) and the existing compiled `mov eax,42; hlt` fixture.

**MEASURED packaging correction:** the old delivered tarball already contains all seven
tracked `x86jit-tests/vectors/*.ron` files. It also contains seven AppleDouble `._*.ron`
files with invalid UTF-8 and `LIBARCHIVE.xattr`/`SCHILY.xattr` provenance headers.
**READ:** `x86jit-tests/tests/corpus.rs:13-24` collects every `.ron` file, including those
sidecars, and `:40` unwraps `read_to_string`; `tests/jit.rs:1668` does the same read.
**ASSUMED explanation of the two logged failures:** the AppleDouble files fail those reads.
The filtered console log omits the panic error details, so this needs the guest rerun.
The replacement archive has all seven byte-identical UTF-8 vectors, zero AppleDouble entries,
and zero xattr headers. Extract into clean directories to remove old sidecars.

**READ, SMC footprint:** `x86jit-tests/tests/smc.rs:731-767` constructs
`VmConfig::reserved(16 << 30)`: 16 GiB (17,179,869,184 bytes), with a 32 KiB guest map at
8 GiB, code at 8 GiB+0x1000/+0x2000 and stack at 8 GiB+0x7000.
`x86jit-core/src/memory.rs:591-598,138-151` allocates the full span through `alloc_zeroed`
with 16-byte alignment. This is not an explicit sparse mmap or an RSS guarantee.
**MEASURED:** the 6 GiB guest killed the JIT case while reclaiming memory; the interpreter
case immediately before it passed. Skip only the JIT case for a partial low-memory run,
or give the guest more memory and run it separately. No x86jit source was changed.

## Changes in this revision

| File | Change and purpose |
|---|---|
| `runtime/orbis-xlate/xlate/src/smoke.rs` | Replace the fatal nonexistent-syscall probe with `close(-1)`; test the actual native number/argument encoding, carry and errno through a recording syscall boundary |
| `tools/s32/package-x86jit.py` | Require bundled vectors after source extraction and check their presence at the relocated source path before guest execution |
| `tools/s32/bundle-arm64-guest.sh` | Repeatable tar invocation with `COPYFILE_DISABLE=1`, `--no-xattrs`, Darwin `--no-mac-metadata`, and exclusion of AppleDouble files and Cargo target caches |
| `tools/s32/test_package_x86jit.py` | Extract real synthetic source archives, verify fixture bytes, reject missing fixtures, and test metadata-free bundling with an actual xattr plus a planted AppleDouble file |
| `docs/research/s32-arm64-xlate-build.md` | Current measurements, commands, limitations and proposed research amendment |

The small bundle script makes the required tar flags repeatable; it adds no service, protocol
or file format. The existing build scripts, XI ABI, pinned checkout and `lib.rs` are unchanged.

## Validation performed

All final checks passed. Heavy builds ran one at a time, offline with four Cargo jobs.
Paths below are relative to this worktree unless absolute.

```sh
python3 -m unittest discover -s runtime/orbis-xlate -p test_check_elf.py -v
# 11 passed, 0 failed; synthetic amd64/AArch64 ELF tests.
python3 -m unittest discover -s tools/s32 -p 'test_*.py' -v
# 6 passed, 0 failed; packaging, relocation, metadata and upstream write prevention.
env CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo test --offline --locked \
  --manifest-path runtime/orbis-xlate/Cargo.toml --workspace
# 5 passed, 0 failed: four dispatcher cases and the C/Rust XI layout probe.
env CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= cargo test --offline --locked \
  --manifest-path runtime/orbis-xlate/Cargo.toml -p orbis-xlate --example arm64-smoke
# 7 passed, 0 failed: four dispatcher cases, two syscall cases, compiled JIT smoke.
runtime/orbis-xlate/build.sh --arch arm64 \
  --out /tmp/s32-arm64-v2/s32-arm64-xlate/orbis-xlate
runtime/orbis-xlate/build.sh \
  --out /tmp/s32-arm64-v2/s32-amd64-xlate/orbis-xlate
# Both release Cargo builds, static links, ELF and undefined-symbol checks passed.
tools/s32/build-x86jit-arm64.sh /tmp/s32-arm64-v2/s32-arm64-x86jit-ready
# Workspace suite --no-run plus bench: 61 tests + bench passed static ELF/symbol checks.
env CARGO_BUILD_JOBS=4 RUSTC_WRAPPER= CARGO_TARGET_DIR=/tmp/s32-x86jit-target-macos \
  cargo build --offline --locked --release --target aarch64-apple-darwin \
  --manifest-path "$HOME/src/unemu-org/x86jit-orbis-gaps/Cargo.toml" \
  -p x86jit-bench --bin x86jit-bench
/tmp/s32-x86jit-target-macos/aarch64-apple-darwin/release/x86jit-bench experiment
# Exit 0. Final timing run after all builds completed; output assertions passed.
tools/s32/bundle-arm64-guest.sh /tmp/s32-arm64-v2 \
  /tmp/s32-arm64-v2/s32-arm64-guest.tar.gz
rustfmt --check --edition 2021 runtime/orbis-xlate/xlate/src/smoke.rs
sh -n tools/s32/bundle-arm64-guest.sh
git diff --check
```

**MEASURED archive audit:** Python `tarfile` inspected every member, rejected any xattr PAX
key, AppleDouble basename or Cargo target directory, counted 61 suite executables and seven
vectors, decoded every vector as UTF-8, and compared each byte for byte with the pinned
checkout. All assertions passed. A first test attempt used unavailable `os.setxattr` on this
macOS Python; the final test uses the host `xattr` command and passes.

Build logs: `/tmp/s32-v2-{arm64-xlate,amd64-xlate,x86jit,macos-bench}-build.log`.
Host Cargo log: `/tmp/s32-v2-host-tests.log`. Native final timing log:
`/tmp/s32-v2-macos-bench-experiment-final.log` (also in the bundle as
`s32-arm64-xlate/macos-bench-experiment.log`).

Final replacement archive: 135,662,928 bytes; SHA256
`5fd923795ca55b3370116f9465b35dd581ee9e8672f4f8d8adb926b7cf3c6be8`.

## Binary reports

**MEASURED:** LLVM 22.1.8, Rust 1.98.1; x86jit remains clean at
`5c7f991d55bc8881ffdef6676edca61730e83f87`. The FreeBSD arm64 sysroot is
`$HOME/src/orbkit-dev/obj$HOME/src/orbkit-dev/freebsd-src/arm64.aarch64/tmp`.
The scripts select `aarch64-unknown-freebsd`, static clang/lld linking and base
`0x800000000000`; amd64 keeps base `0x70000000`.

| Artifact under `/tmp/s32-arm64-v2/` | `file` result | Bytes | Entry |
|---|---|---:|---|
| `s32-arm64-xlate/orbis-xlate` | ELF64 FreeBSD AArch64, statically linked | 19,991,888 | `0x80000013e740` |
| `s32-arm64-x86jit-ready/x86jit-bench` | ELF64 FreeBSD AArch64, statically linked | 6,702,352 | `0x8000000fb640` |
| `s32-arm64-x86jit-ready/tests/*` | 61 ELF64 FreeBSD AArch64, statically linked | varies | see sidecars |
| `s32-amd64-xlate/orbis-xlate` | ELF64 FreeBSD x86-64, statically linked | 19,288,872 | see sidecar |

Every arm64 binary has four disjoint PT_LOADs, ELF type EXEC, ten program headers,
`AT_PHDR=0x800000000040`, and no PT_INTERP/PT_DYNAMIC. Full unabridged
`llvm-readelf -hW -lW` output for **all 63 arm64 binaries** is in
`/tmp/s32-arm64-v2/s32-arm64-xlate/readelf-all.txt`, included in the bundle.
Each binary also has adjacent `.readelf` and `.undefined` sidecars.
Our smoke entry's `main.disassembly.txt` shows `mov w8,#20`, `mov w8,#6`, and
`mov w8,#477`, each followed by `svc #0` and `cset ...,hs`; writing w8 clears its upper bits.

**MEASURED complete arm64 undefined-symbol list:**

```text
WEAK DEFAULT UND _DYNAMIC
WEAK DEFAULT UND _Block_copy
```

Zero disallowed undefined symbols. amd64 additionally retains the three accepted crt entries
`LOCAL HIDDEN UND .sizeof..dtors`, `.startof..dtors`, `.startof..ctors`.

**Entry limitation retained:** the arm64 executable links the temporary `arm64-smoke`
staticlib example. `lib.rs` still gates translated entry on x86_64, as requested.
The existing explicit 14-entry math/memory libcall table remains necessary because FreeBSD
static `dlsym` returns NULL (`lib/libc/gen/dlfcn.c:121-128`); no upstream patch was made.

## Native macOS comparison

**MEASURED:** native aarch64-apple-darwin Mach-O, macOS 27.0.1 (26A434), same x86jit pin,
release `experiment`, minimum of three samples per mode. The final run below occurred after
all builds completed; an earlier exploratory run is in
`/tmp/s32-v2-macos-bench-experiment.log`. Hardware sysctl reads were sandbox-denied.

All values are milliseconds. FreeBSD/HVF columns are the supplied first guest run on the
8-vCPU, 6 GiB GENERIC guest. These are separate runs, without affinity or uncertainty estimates;
they do not isolate HVF overhead or establish TSO/cache correctness.

| Workload | FreeBSD eager | macOS eager | macOS inline=50 | macOS bg=50 | FreeBSD region-bg=50 | macOS region-bg=50 |
|---|---:|---:|---:|---:|---:|---:|
| fib32 | 65.74 | 67.35 | 64.36 | 63.75 | 63.64 | 63.66 |
| hotloop | 25.63 | 25.38 | 25.07 | 24.92 | 7.67 | 7.40 |
| simd | 11.30 | 11.35 | 9.60 | 9.61 | 9.82 | 9.93 |
| memcpy | 4.05 | 4.18 | 3.73 | 3.63 | 2.54 | 2.42 |
| indirect | 18.96 | 21.64 | 20.81 | 20.22 | 18.54 | 20.25 |
| hotloop, long | 124.83 | 126.98 | 126.73 | 126.64 | 36.45 | 36.18 |

## Supervisor guest commands and remaining verification

First copy the replacement archive to the requested destination using the command above.
Transfer it to the guest. As guest root, remove old extracted directories before extraction:
otherwise old AppleDouble files survive an overlay extraction.

```sh
cd /tmp
rm -rf /tmp/s32-arm64-xlate /tmp/s32-arm64-x86jit-ready
tar -xzf /tmp/s32-arm64-guest.tar.gz -C /tmp
sysctl hw.ncpu kern.timecounter.hardware
/tmp/s32-arm64-xlate/orbis-xlate
# Required first result: orbis-xlate smoke: jit ok; exit 0.
/tmp/s32-arm64-x86jit-ready/run-suite.sh --nocapture \
  --skip smc_tracks_code_above_the_old_window_jit > /tmp/s32-suite-v2.log 2>&1
cat /tmp/s32-suite-v2.log
# This is deliberately a PARTIAL suite run for the 6 GiB guest.
/tmp/s32-arm64-x86jit-ready/run-bench.sh experiment > /tmp/s32-bench-v2.log 2>&1
cat /tmp/s32-bench-v2.log
# On a guest with enough memory, run the omitted test separately:
for binary in /tmp/s32-arm64-x86jit-ready/tests/smc-*; do
    [ -x "$binary" ] || continue
    "$binary" --exact smc_tracks_code_above_the_old_window_jit --nocapture --test-threads=1
done
# Or use run-suite.sh --nocapture without --skip for the complete suite.
```

Runners create the pinned source path symlink when absent and reject an existing different
source tree; the new fixture check verifies the relocated path before execution. The source
archive has no `.git`, so upstream bench metadata can say `unknown`; use the recorded pin.

For the remaining CNTFRQ_EL0 and membarrier measurement, compile/run in the guest:

```sh
cc -O2 -static -Wall -Wextra -Werror -x c -o /tmp/s32-m0-probe - <<'C'
#include <sys/types.h>
#include <sys/membarrier.h>
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
int main(void) {
    uint64_t freq;
    __asm__ volatile("mrs %0, cntfrq_el0" : "=r"(freq));
    printf("CNTFRQ_EL0=%" PRIu64 " Hz\n", freq);
    int mask = membarrier(MEMBARRIER_CMD_QUERY, 0, 0);
    if (mask == -1) { perror("membarrier QUERY"); return 1; }
    printf("membarrier mask=%#x\n", mask);
    if (!(mask & MEMBARRIER_CMD_PRIVATE_EXPEDITED_SYNC_CORE)) return 1;
    if (membarrier(MEMBARRIER_CMD_REGISTER_PRIVATE_EXPEDITED_SYNC_CORE, 0, 0)) {
        perror("membarrier REGISTER_SYNC_CORE"); return 1;
    }
    if (membarrier(MEMBARRIER_CMD_PRIVATE_EXPEDITED_SYNC_CORE, 0, 0)) {
        perror("membarrier SYNC_CORE"); return 1;
    }
    puts("membarrier SYNC_CORE: passed");
    return freq == 0;
}
C
/tmp/s32-m0-probe
```

**READ, remaining G16 blocker:** wasmtime-jit-icache-coherence 28.0.1
`src/libc.rs:94-104` makes FreeBSD's `pipeline_flush_mt()` a no-op;
`:151-160` makes aarch64 `clear_cache()` a no-op and relies on RW→RX `mprotect`.
It never requests FreeBSD's membarrier SYNC_CORE. Passing smoke/bench does not prove
cross-core publication correctness. The explicit FreeBSD coherence path remains open.
M0.6's 768-byte FP publish plus gate/exit timing needs its separate harness.
The rebuilt FreeBSD smoke, vector tests and complete suite remain unverified at runtime.

`bd prime` ran without memories; `bd show op-xe1.26.2 op-xe1.26.14` failed because Dolt
cannot open its LOCK outside the sandbox. No bead writes, commits, merges, pushes, rebases,
VM operations, upstream edits, pin edits, architecture edits or ADR edits were performed.

## Proposed research and architecture amendment for the supervisor

> MEASURED (2026-11-05, M0.4): the stable/15 GENERIC arm64 HVF guest boots with 8 vCPUs,
> a working 24 MHz event timer and a successful static x86jit bench run. The first suite
> run is incomplete: two corpus failures and an OOM kill in the 16 GiB reserved-span SMC
> test. READ: smoke's nonexistent-syscall error probe triggers FreeBSD arm64 SV_SIGSYS;
> it is replaced by untagged close(-1)/EBADF. MEASURED: the original bundle contains
> invalid-UTF-8 AppleDouble ._*.ron files as well as all seven real vectors. ASSUMED:
> these explain the read_to_string panics. A rebuilt bundle excludes macOS metadata and
> passes ELF, undefined-symbol and fixture audits; the guest rerun remains outstanding.
> Native macOS eager/region-bg times in ms: fib32 67.35/63.66, hotloop 25.38/7.40,
> SIMD 11.35/9.93, memcpy 4.18/2.42, indirect 21.64/20.25, long hotloop 126.98/36.18.
> G16 remains open: the pinned icache crate does not use FreeBSD membarrier SYNC_CORE.
> M0.6 FP publish and gate/exit timings have not been measured by this build task.

> ASSUMED M7a contract: accept EM_AARCH64 translator pages in [2^47, 2^48), fixed base
> 0x800000000000 for this prototype, with host heap/JIT/stacks in that half and guest W
> below 2^47. READ: sce_xi.c:225-261 currently accepts only EM_X86_64 and the amd64 hole;
> sce_xi.h:43-50 has only amd64 placement constants. The arm64 gate must inspect full-width
> tf_x[8] for the existing XI tag in bits 63..32 before truncating sa->code. Pass six
> arguments in x0–x5, return values in x0/x1 and errors via NZCV.C. Plain-FreeBSD smoke
> uses tag zero. No kernel contract or entry cfg was changed in this follow-up.
