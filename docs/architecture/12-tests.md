# 12 — Tests

## Goal

Every contract has a test that can be run in the VM image with one command, and every Sony behavior
has a reference test on the console. Tests check compatibility of behavior, not similarity of code.

## Decisions

- **Two levels of running.** On the host there is one runner, `tests/orbis/run.py` (stdlib only, like
  `tools/qemu/smoke.py`). It builds image add-ons, boots the VM, controls it through the serial
  console and collects the result; this is what goes to CI. Guest test programs report through the
  COM2 result channel (chapter 13). ATF/Kyua is not a target (owner decision 2026-10-21, op-5xv.5
  closed): the runner already gives one command, nonce-framed results and panic detection, and a
  move would rewrite every check without a gain.
- **Orbis test programs before M2** are built by `tests/orbis/build.py`: own crt, `sce.ld`, Sony
  `e_type` and `PT_SCE_PROCPARAM`, no imports. `orbis-elf.py` from orbsdk needs a full orbsdk link
  (PT_INTERP, PLT, imports), i.e. a working dynlib, so it comes in from M2 (F3).
- **F1 experiments use the same ELF payload file on the console and in the VM.** We build the payload
  exactly by the ps4-abi rules (`tests/orbis/build.py` gives byte for byte the same file as
  `ps4-abi run --no-send`). In the VM it is run by `exp-loader`. The BinLoader register convention on
  payload entry is an assumption today and awaits measurement on PS4.
- **Differential tests against the console** run through `ps4-abi-console-run`: the payload is sent to
  the GoldHEN BinLoader (port 9090), the result is read from the klog (port 3232) and saved with the
  commit and firmware markers. The same C file gives a result on the console and in OpenProspero; we
  compare the texts.
- **Loader oracle:** unemups4 loads the same module; we compare relocations, symbols, TLS and the
  initialization order.
- **GPU oracles:** PM4 dumps from the console and the GCN interpreter from unemups4; the mesa-ps4
  corpus and VK-GL-CTS.

| Level | What | Where |
|---|---|---|
| Unit | Conversions, decoders, contract generator | Host |
| ABI | Syscalls, TLS, signals, loader, dynlib | VM image: TCG on the Mac; BC-250 bare metal in CI |
| Integration | Processes, IPC, services, GPU | S24 in the VM today (Mac TCG; Legion KVM bridge host since 2026-10-26); later BC-250 bare metal for processes, IPC and services; GPU on the Mac (window) or headless files; BC-250 GPU role open (S08b `op-5ry.23`) |
| Reference | Compatibility with the console | PS4 11.00 (harness exists), PS5 7.00 (S14) |

## Full gate and test selection

The daily gate remains amd64 (ADR-018, decision 9). arm64 joins at M7a's arm64 gate stage;
M7a-1 uses the manual V9 HVF boot, preload, module load/unload and late-load refusal check.
It does not run Orbis fixtures on arm64. The contracts step checks effective kernel options
for both amd64 (`OPENPROSPERO`) and arm64 (`OPENPROSPERO_ARM64`).

**`tools/check.sh all` is mandatory before every merge that changes code, tests or the build.** A
partial run only serves work on a change; its success does not replace the full gate. The check
before a merge follows from what the change touches (owner decision 2026-10-21):

| Change | Check before merge |
|---|---|
| Documentation only (`*.md`), no code, tools or tests | Review and a link check; no gate |
| Documentation plus comments or file paths in code, tools or tests | `python3 tools/contracts/contracts.py check` and the host unit tests; no VM |
| Any change to code, tests, tools or the build | Full `tools/check.sh all` |
| Change to `graphics/*` crates | `RUSTC_WRAPPER= cargo test --offline` and `cargo clippy --offline` in each touched crate, plus the full gate when `graphics/runtime` or the transport changes; a change to runtime behaviour also needs an S24 run with `--opgpu-no-draw` (below) |

`tests/orbis/run.py --only ipmi`, `--only ipmi_client.c`, `--only 594` or `--only dynlib_load_prx`
select a group, an image or a contract record (number or name). The flag can be repeated; the
runner extends the selection with session setup and oracle dependencies. `tools/check.sh orbis
--only 594` checks pins and contracts, builds incrementally, creates one image with the tests and
runs the selected groups. The report is marked `PARTIAL`, without an extra smoke boot.
`tools/check.sh kernel` runs only pins, keys (ADR-016: no Sony key names in tracked code), contracts and the kernel build, without image, smoke and
Orbis tests; it also reports `PARTIAL`.

Exit statuses of the runner and the gate: `5` means success of a partial run (`run.py --only`,
`check.sh orbis --only` or `check.sh kernel`) or of a full run in which a check was `SKIP`ped, and
`1` a failure, also for a partial run. Only `check.sh all` (also the default invocation), without a
test selection, on pinned sources and without any `SKIP`, can return `0` after running the whole
gate: `0` means a full pass and nothing less (owner decision 2026-10-21). Precedence in `check.sh`:
`129/130/143` for HUP/INT/TERM, `3` for an image in use, `1` for failure, `4` for `UNPINNED`, `5`
for partial or skipped success. A successful
partial run with `OP_PIN_OVERRIDE=1` reports `PARTIAL UNPINNED` and returns `4`: missing trust in
the source pins takes precedence over partial success as the more cautious non-zero status. A full
`run.py` returns `0` on success only when no check was `SKIP`ped (otherwise `5`);
`run.py --prepare-only` returns `0` on success.

The full runner still requires the named check of **every live record** to pass. A partial run
checks only the records of the selected groups, writes the lists `evaluated`, `not_evaluated` and
`unmet` and `full=false` to `coverage.json`, and does not report full coverage. An unknown or
unrunnable selection is an error. Groups and dependencies: `tests/orbis/run.py`; measurements:
[gate-speed](../research/gate-speed.md).

The `fork` group (op-s98.9, ADR-013) covers P4b (copying fork and `rfork` `0x1030`, inherited
dynlib state, exec of a native ELF), P5 (references and leaks across share, copy, exec, exit and
signal death), P6b (wait status, signals and `EVFILT_PROC` across ABIs), the shared-module and
named-error cases, and a stress step. The stress step forks until DTrace has seen both a gate
sleep and `fork1`'s `SINGLE_BOUNDARY` single-threading, bounded in time; neither can be forced
deterministically, so a run that does not see both fails with the missing event named.

Commands and their frames go into the image through `IMAGE_EXTRA` before its only build. The host
types a short `f3 <nr>`; the commands run in the same login shell on the pty, with a new nonce for
the session. COM2 stays the only source of results, the console still detects panics, and the
boundaries and integrity of the dmesg slices are checked as before. `profile.json` records the
phases, each step and the moment each check is judged; `check.sh` records the stage times in
`timings.tsv`.

## Machine-dependent changes: amd64 equivalence

M7a-1's review method compares the amd64 build before and after a machine-dependent move.
Compare `orbis.ko` with `cmp` after removing build-id and debuglink metadata. Compare a scoped
manifest of kernel `.o` files, `config.c` and every `opt_*.h`. With the separate
`OPENPROSPERO_ARM64` configuration, all amd64 kernel objects and configuration outputs are
expected to stay identical. A changed build counter may explain only `vers.o`, with the
`vers.c` diff limited to `#N`; any other difference needs an explanation. Compare module code
per function if type/debug metadata prevents byte identity. MEASURED M7a-1: 4,349 kernel objects
and configuration outputs identical; module results and limits are in
[the audit result](../research/s32-arm64-audits.md#8-m7a-1-status-2026-11-05).
The equivalence check supplements the full gate.

## Host unit tests

The host shims select `SCE_HOST_AMD64` where they compile native state handling, even on an
arm64 Mac. `test_dmem_units` compiles that branch with real amd64 headers. These checks do not
exercise the arm64 placeholders or XI. The mmap shim also supplies the fixed guest superpage
constants (M7a-1).

`tools/check.sh` does not run the host unit tests; run them before a merge when the table above asks
for them (all pass on `main`, 2026-10-26):

```
(cd tests/orbis && python3 -m unittest discover -p 'test_*.py')            # ~730 tests, ~2 min
(cd tools/contracts && python3 -m unittest discover -p 'test_*.py')        # contracts generator
(cd tests/experiments/host && python3 -m unittest discover -p 'test_*.py') # console experiment host
(cd graphics/<crate> && RUSTC_WRAPPER= cargo test --offline)               # each graphics crate
```

## S24: the original firmware in the VM

S24 (`tests/orbis/syscore_explore.py`, not part of the gate) boots the original PS4 11.00 stack and
records how far it gets. `image [--kernel]` stages the firmware and builds a private image under
`$MAKEOBJDIRPREFIX/s24/image`; `run --label L` boots it in snapshot mode and splits the results into
`$MAKEOBJDIRPREFIX/s24/runs/L/` (`final.txt` processes and kernel stacks, `terminal.txt` Sony
stdout, `trace.txt` DTrace, `console.log`, GPU captures). Main options:

| Option | Meaning |
|---|---|
| `--launch mini` (default) / `direct` | original `mini-syscore.elf` boot on the ADR-015 storage, or SysCore started directly for comparison |
| `--wait N` | seconds to observe after start (300 for a merge check) |
| `--module PATH` | boot a replacement `orbis.ko` (and its devfs rules) through a private overlay |
| `--opgpu-no-draw --opgpu-module PATH [--opgpu-backend PATH]` | attach the `opgpu` runtime over vhost-user (our QEMU build, chapter 13); draws and dispatches skipped |
| `--opgpu-frames DIR`, `--opgpu-window` | scanout presenter: PPM files outside the repository, or a MoltenVK window (chapter 09) |
| `--retail-dir`, `--image`, `--firmware` | explicit inputs instead of the defaults |
| `--evf-name`, `--exec-snapshot`, `--np-snapshot`, `--gnm-payload` | extra bounded observers |

A run that drops DTrace records is reported as incomplete, not `ok`. `tests/orbis/test_s24_nodraw.py`
is an opt-in host test of the no-draw path.

## The title check (T1)

The group `title` (`op-gf6.31`, `tests/orbis/title_guest.py`) turns the T1 demo into a gate check:
the host app `eboot.bin` (`tests/experiments/host`, title `TMPS10054`), built with the kit and
unchanged, runs each experiment of `EXPERIMENTS` in `title_guest.py` (`hello601`, `t1_sonylib`,
`t1_mxcsr`), one process each, in the jail `sony` with the original 11.00 libkernel and system modules,
as in VM run 16 (`docs/research/s98-17-eboot-blockers.md`, section 21). `t1_sonylib` is the
differential of Sony libraries other than libkernel (libSceRtc, libSceLibcInternal; op-gf6.2) and
`t1_mxcsr` the floating-point control state (op-5ry.35). Each step writes
`/data/opexp.cfg` = the experiment's name, starts `jexec -d /app0 sony /app0/eboot.bin`, waits at most 300 s
for `run.end <name>` and the host's final line `ps4-abi: host: done; close the title with the PS
button` in `/data/opexp.log`, checks that the app still runs (it idles waiting for the PS button, as
on the console), then stops it. Two checks:

- the app reached the done line, was still alive, was stopped and left no process, and the image's
  `/system` was restored;
- `/data/opexp.log` equals `tests/experiments/<name>.app.expected` (the console's record): every expected line, in
  order, none extra, and the done line once at the end (the current host writes it just before the
  file's final `run.end`, the build of run 16 after it; both are accepted). `{commit}` matches the stamp's commit field
  (`<ps4abi>+op<openprospero>`, each optionally `-dirty`), since it depends on the build, not on the
  kernel. The only other lines allowed are the host's resolver notes (`ps4-abi: … linked symbol`,
  `ps4-abi: … asked by name`), matched by their exact form.

The failure trace (every Orbis return with an errno, `ENOSYS` included, by DTrace), the app's kernel
lines and the log go to `<out>/runs/title/` (`hello601`) and `<out>/runs/title-<name>/` as artifacts;
they are not pass conditions. An experiment whose `.app.expected` does not exist yet gets its log
check as a SKIP (`console record missing`).

**Inputs come from the environment, never from the repository** (ADR-000):

| Variable | Meaning |
|---|---|
| `OP_PS4_FW` | Root of the decrypted 11.00 firmware, with `system/common/lib` and `system/priv/lib` (e.g. `~/src/orbkit-dev/obj/ps4fw-11.00/11.00`) |
| `OP_TITLE_APP` | A built host app's `pkg-stage` (`eboot.bin`, `sce_module/`); takes precedence |
| `ORBIS_KIT_DIR` | Otherwise the runner builds the host app from this checkout into `<out>/title-host`, with the steps of `tests/experiments/host/README.md` (`ORBIS_COMPAT_DIR`, `OO_PS4_TOOLCHAIN`, `PS4ABI_CONSOLE_RUN` as there) |
| `OP_TITLE_REQUIRED=1` | A missing input is an error instead of a SKIP, when the `title` group is selected (a full run selects it; `--only` of another group does not) |

The runner stages the inputs while it prepares the image (`IMAGE_EXTRA`, hard links): `/app0`
(`eboot.bin`, `sce_module/`), `/data/opexp.cfg`, and the whole `common/lib` and `priv/lib` under
`/root/title/system` (about 530 MB). The whole directories, not a list of the modules one run
loaded: the set a title loads grows with every service that comes up, and a derived list would
change the test's environment silently. The image's `/system` holds the test doubles of
`build.py` (libkernel, bootdep) at the same paths, so the step swaps the two directories for its run
and swaps them back on every exit path; it is the last step of the traversal.

**SKIP policy.** An input that is not set makes both checks `SKIP` with the reason; one that is set
but unusable (missing directory, failed build) is an error. A SKIP does not fail `run.py` or
`check.sh`, because the inputs are Sony binaries that a CI runner or a contributor may not have, but
it never counts as a pass: a run with a SKIP returns `5`, like a partial run, never `0`; `run.py`
prints `N SKIPPED` after the count, `checks.txt` lists it, and the verdict of `check.sh` reads
`PASS, N orbis check(s) SKIPPED (not a full pass)` followed by the SKIP lines. The merge gate on the
Mac runs with the inputs set and `OP_TITLE_REQUIRED=1`, so a merge needs the title check PASS there.

## The truth about shader semantics

The source of truth for the semantics of GCN instructions is the PS4, not any emulator or
interpreter. The console harness (F1) runs small GCN compute shaders on PS4 through GNM: a test case
is the program code, the initial registers and memory, and the result saved from the console. The same
case file is replayed by the GCN interpreter (`graphics/gcn`) and by the GCN → SPIR-V recompiler on the
host; both must give the console result. Until measurement on the console, expected results come from
the Sea Islands ISA guide and are marked as unconfirmed; ambiguities in the guide go to the list of
questions for the console. The unemups4 interpreter serves only as material for review.

## TCG reliability

ABI tests in TCG are reliable for SSE4a (`extrq`, `insertq`, `movntss`, `movntsd`) in the cases defined
by AMD; Sony code 11.00 and 7.00 uses only such cases (S19). Tests that depend on the misaligned SSE
mode (MXCSR.MM, bit 17), on undefined SSE4a results, or on #GP when reserved MXCSR bits are written go
to real hardware only (BC-250, or KVM): TCG accepts MM without an error and ignores it. Sony code does not enable MM itself. The
initial MXCSR of a PS4 11.00 title is 0x9fc0 (FTZ and DAZ set), MEASURED by `t1_mxcsr`; the Orbis
personality starts its threads with it (chapter 06, `docs/research/t1-mxcsr.md`).

## What we do not do

- We do not measure progress by the number of syscalls. Metrics: coverage of contracts by tests, stage
  of process start, coverage of service dependencies, gaps in CPU instructions.
- We do not make tests depend on a working GUI.

## Unknowns

- PS5 harness: S14 (`op-5ry.18`).

## Amendment 2026-12-04 (op-49p.8, op-49p.10): remote board gate and dev

`tools/check.sh all --vm-host bc250` now sends committed HEAD as a verified Git
bundle and runs the entire native gate on the BC-250 board: pins, keys,
contracts, world/kernel, the single prepared test image, smoke and the full
Orbis plan. The Mac orchestrates source transfer and evidence collection; it no
longer builds or prepares the remote gate image. This supersedes the earlier
Mac-built image transport. The existing runner, image/plan bindings and oracles
remain authoritative. Native exit statuses are preserved (0 full pinned pass,
1 failure, 3 busy, 4 unpinned, 5 partial/skipped success); transport or missing
evidence is a failure. Logs, source identity, timings and Orbis evidence return
to the client. `--dry-run` prints the plan without executing the job.

Gate and dev share one reservation before source transfer or checkout changes.
A user systemd unit owns each long job and its cleanup, using a private helper
copy so later checkout changes cannot alter recovery. Stale reservations are
refused and require inspection; a lost client can leave the unit running.
Firmware-bearing gate staging is removed before completion evidence is
published. Dev deliberately retains its image cache. SSH, rsync, Git and systemd
wrap the existing runner rather than adding an agent or protocol (ADR-010).

Normal `python3 -B tools/gate_remote.py dev up` builds on the board on a cache
miss. The two-entry image cache covers kernel/runtime/image inputs, contract
locks, toolchain overrides and firmware identity; graphics-only edits reuse the
image. Only complete artifacts are published, and a failed rebuild preserves
the previous image. `dev backend` rebuilds the backend and restarts the session
with its saved image; `--rebuild-image` forces image rebuilding. An explicit
`--image-dir` can still upload a prepared image. This shortens graphics
iterations without reusing a previous gate image for a merge verdict.

KVM has exposed 24 translator exact-state FP divergences (`op-49p.14`) and one
IPMI two-process reject failure (`op-c1b.51`), tracked in beads. These are known
failures, not skipped checks or evidence of a full pass. Operational setup,
cache and recovery details: [tools/README.md](../../tools/README.md);
build-host policy: [chapter 13](13-environments-build.md).

## Amendment 2026-12-04 (op-c1b.38): quick development gate

`tools/check.sh quick [--base REF]` uses explicit first-match path rules in
`tests/orbis/impact.toml`. Its input is `REF...HEAD` (default `main`) plus staged,
unstaged and nonignored untracked paths, including both sides of renames.
Unknown paths delegate to the full gate. Documentation rules select host checks
only; graphics rules select graphics host checks plus `gc_boot` and
`codec_boot`; kernel/runtime rules select subsystem groups through the existing
runner's dependency closure. Host canaries for kernel image admission, GPU
capture bounds, XI execution evidence and selection rules always run; affected
loader/trace families add small guest canaries. This reuses existing host suites
and the locked partial/full gate, with no inferred coverage database.

Translator differential checks belong only to the full gate (owner decision
2026-12-04). The quick translator rule runs host checks and selects no translator
guest differential groups. Each plan prints matching rules, selections, canaries
and commands. `--dry-run` returns 0 for planning only; a successful focused or
host-only run returns 5 (4 when unpinned). A fallback full run retains full-gate
statuses. Quick success does not replace the required full gate before merge.
Rule and usage details: [tests/orbis/README.md](../../tests/orbis/README.md).

## Sources

- ps4-abi-console-run `docs/console-experiments.md`; orbsdk `tools/orbis-elf.py`.
- ps4-mesa-docs `cts.md`; unemups4 `tools/ps4-gnm-scrape`.
