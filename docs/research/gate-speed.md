# Gate speed (op-zt3)

The dominant avoidable cost is sending shell source through the UART at 10 ms per byte.
The original full run sends **59,396 bytes** across 109 commands: 23,377 bytes of test commands,
11,007 bytes of frame syntax, and 25,012 bytes of kernel-boundary/dmesg syntax. Pacing alone has
an ideal lower bound of **594.0 s**, before host scheduling, VM execution, boot or image creation.
There are 44 kernel-log steps. The snapshots themselves must remain fail-closed.

## Existing full-gate baseline

First inspected `~/src/orbkit-dev/obj/check/20261021-113559`, as requested. The logs have no
per-command timestamps. macOS file birth/last-write times bound the gate phases below; build
and smoke logs provide independent timers. These bounds are wall-clock observations, not
precise CPU accounting.

| Phase | Wall time (s) | Evidence |
|---|---:|---|
| Pins | 1.3 | `pins.log` birth to last write |
| Contracts | 8.6 | `contracts.log` |
| Incremental world + kernel | 66.1 | `build.log`; internal timers 57 + 9 s |
| First image | 111.7 | `mkimage.log`; internal timer 110 s |
| Smoke | 21.4 | `smoke.log`; login 16.2 s, shell 18.4 s, panic 21.0 s |
| Orbis, including payloads and second image | 922.9 | `orbis.log`, 176/176 |
| Payload build inside Orbis | about 5.5 | Orbis directory / nested image log birth times |
| Second image inside Orbis | 102.2 | `orbis/mkimage.log` |
| Orbis VM + host oracles | about 815.1 | second image completion to `orbis.log` completion |
| Entire gate | about 1132.2 (18 min 52 s) | gate directory birth to final Orbis write |

The first image contains no new test payloads and is replaced after smoke by a second image.
The new gate builds the payloads and command plan first, creates **one** image, then boots
that same image for smoke and Orbis. The snapshots remain separate: smoke deliberately panics.

## Changes and invariants

`run.py` traverses the same guest checks to collect a command plan without guest I/O. It packs
that source as `/root/orbis/f3-steps` through `IMAGE_EXTRA`. The login shell sources a copy with
a fresh random session nonce, then dispatches each command with `f3 <id>`. This reduces the
109 dispatches to **653 bytes**, or about 6.5 seconds of ideal UART pacing. Session setup adds
one short nonce-substitution/source command.

The dispatcher runs shell functions in the existing login shell: cwd, variables, `$$`, jobs,
controlling pty, line-buffered stdout and `-sh` exec diagnostics retain their old semantics.
The host checks the command-plan fingerprint at session startup and verifies each command
against the selected plan before dispatch. A mismatched image fails. The full table also
supports subsets without repacking just to change the selection.

Every original check remains. Nonce frames, whole-line status matching, COM2 single-writer
verification, console panic detection, dmesg boundary uniqueness and overwrite recheck, long
kernel-record rejection, bounded polls and shutdown-until-QEMU-exit remain. No refusal-rate-limit
sleep or synchronization wait has been removed. A replay of the original logs through the new
runner gives exactly the same 109 guest steps and 168 guest check verdicts; the other eight
checks are host postprocessing/oracle/contract checks.

## Selection and merge policy

**`tools/check.sh all` is mandatory before every merge.** A partial pass is only development
feedback, including when the chosen dependency closure happens to include most checks.

Examples:

```sh
python3 tests/orbis/run.py --only ipmi
python3 tests/orbis/run.py --only ipmi_client.c --only 594
python3 tests/orbis/run.py --only dynlib_load_prx
python3 tests/orbis/run.py --only 'tests/orbis/images/dmem.c'
tools/check.sh orbis --only 594 --only ipmi
```

Exact groups: `setup`, `syscalls`, `self`, `experiments`, `memory`, `dmem`, `ipmi`, `mname`,
`pages`, `events`, `namedobj`, `parallel`, `privileged`, `jail`, `clocks`, `start_syscalls`,
`sysctl`, `sandbox`, `authinfo`, `dynlib`, `trace`, `hardening`, `modules`.

Every selection includes setup. `trace` also selects all its producers (`syscalls`,
`experiments`, `events`, `parallel`, `dynlib`); `hardening` also selects `dynlib`, whose refusal
log it checks. Other groups retain their internal ordering and repeated lifetimes. The DTrace
job is stopped before shutdown/module unload even when its trace oracles were not selected.
Image selection includes every group that invokes the image, including callers that do not
collect `ok` anchors (for example `spin.c`, `crash.c`, and `pages_mprotect.c`). An exact group
name selects that group; use the `.c` name/path to select all callers of an image whose name
also names a group. Unknown or unrunnable selections fail instead of silently doing nothing.

The full contract oracle still requires the named check of every live record to have actually
passed in this run. A partial run checks live records belonging to its selected groups and
reports `contracts PARTIAL`, never the full-coverage pass. `coverage.json` records `full=false`,
`evaluated`, `not_evaluated`, and `unmet`. Planning never adds entries to `Run.passed`.

## Build and image reuse

There is no new persistent kernel/image cache. The kernel already rebuilds incrementally
(9 s in this baseline). Safely skipping it needs provenance for the complete source/configuration,
compiler, environment, obj path and output artifacts. The shared obj tree can be overwritten by
another checkout. A timestamp or command-source hash cannot prove those inputs match, and
hashing only local modules misses FreeBSD/world/tool changes. That risk is larger than the
small measured kernel saving.

The duplicate image is eliminated by construction, without a cache. `check.sh` invokes build
and image preparation from this same repository path with the same `FREEBSD_SRC` and
`MAKEOBJDIRPREFIX`, preserving the build-trap invariant. In particular, this change does not
pack a module built from another checkout just because its filename matches.

`--no-build --no-image --out <existing-output>` remains an explicit development override;
it can also be combined with `--only`. The caller must ensure the image's kernel and payloads
are current. The dispatcher fingerprint checks shell source, not kernel provenance. The full
gate never uses those overrides until its own image has been prepared successfully under the
image lock. No automatic reuse decision relies on that fingerprint.

## Timing format and validation method

`check.sh` writes `timings.tsv` with each phase's start epoch, duration and verdict.
`run.py` always writes `profile.json` (and `prepare-profile.json` for `--prepare-only`):

- `phase`: payload build, image build, boot/login, session setup, poweroff-to-uptime, `wait_exit`.
- `step`: group, command, ordinal/frame id, monotonic duration, measured host typing duration,
  wire bytes, and legacy command/frame/dmesg byte costs. COM2 receipt times estimate guest and
  dmesg-tail duration to the channel's approximately 50 ms polling resolution.
- `check`: name, group, last completed command ordinal, verdict and host completion time.
  Several check oracles share one command. Their completion intervals must not be presented
  as independent guest runtimes or summed with the command times.

For before/after transport measurements, the original installed image and payloads are reused
in isolated workspace copies. An additional image is repacked from that same installed tree
plus the dispatcher (and, for the final run, the parallel synchronization fix), without building a kernel or invoking the git/bd-based build scripts.
The repack takes 26 s; it excludes installworld/installkernel/distribution and is **not** a
replacement measurement of `mkimage.sh`. Both VM runs use the same baseline kernel and fixtures,
QEMU 11.1.2, TCG, four vCPUs and 4 GiB. A brief module-only probe overlaps the paced baseline; the timed
full packed run follows the baseline sequentially.

A new complete `check.sh all` is not claimed here: its pin/build/contracts commands invoke
git internally, and this task disallows git and bd. The shell gate ordering is tested with
command stubs; actual full Orbis runs validate the guest behavior.

## Measured before/after

The sequential timed runs took **813.8 s → 108.3 s** for the full Orbis
VM workload and host oracles (**7.52× faster**, 86.7% less time).
The packed run passed **176/176** checks. The paced baseline passed **175/176**: its only failure
was the pre-existing parallel personality sampling race described below. Neither timing includes
a kernel build, payload build or full image install.

| Measurement | Before (s) | After (s) |
|---|---:|---:|
| Total VM + host oracles | 813.759 | 108.267 |
| All step commands | 784.399 | 78.375 |
| Measured step typing | 711.538 | 7.753 |
| boot and login | 16.734 | 16.063 |
| session setup | 4.538 | 5.612 |
| poweroff to uptime | 2.949 | 3.073 |
| wait_exit | 5.047 | 5.047 |
| dmesg snapshot/check tails (COM2 receipt estimate) | not instrumented | 3.894 |

The measured image saving is the eliminated first baseline image: about **111.7 s**.
Applying the measured VM difference and that saving to the existing 1132.2 s gate gives
**about 315 s** for a comparable gate. This is an estimate, **not** a measured
post-change complete gate. The baseline pin/contract/build/smoke times and one image build
remain in that estimate. Kernel build caching is not included.

### Group totals

These command totals exclude boot, session setup, shutdown and host postprocessing.

| Group | Steps | Before (s) | After (s) | Before typing (s) | After typing (s) |
|---|---:|---:|---:|---:|---:|
| setup | 5 | 30.732 | 1.581 | 29.444 | 0.303 |
| syscalls | 1 | 1.775 | 0.124 | 1.716 | 0.059 |
| self | 31 | 325.923 | 46.822 | 280.865 | 2.130 |
| experiments | 2 | 17.511 | 0.364 | 17.186 | 0.148 |
| memory | 2 | 4.471 | 0.196 | 4.369 | 0.144 |
| dmem | 8 | 15.752 | 1.666 | 14.414 | 0.562 |
| ipmi | 9 | 105.537 | 1.164 | 104.997 | 0.639 |
| mname | 1 | 2.299 | 0.121 | 2.243 | 0.071 |
| pages | 8 | 44.266 | 1.540 | 43.310 | 0.576 |
| events | 1 | 1.761 | 0.125 | 1.707 | 0.071 |
| namedobj | 2 | 4.617 | 1.257 | 3.438 | 0.137 |
| parallel | 1 | 11.079 | 1.585 | 9.545 | 0.073 |
| privileged | 1 | 1.949 | 0.072 | 1.949 | 0.072 |
| jail | 3 | 17.315 | 1.800 | 15.661 | 0.218 |
| clocks | 1 | 1.941 | 0.128 | 1.889 | 0.074 |
| start_syscalls | 2 | 7.595 | 0.259 | 7.460 | 0.146 |
| sysctl | 1 | 6.416 | 0.128 | 6.366 | 0.073 |
| sandbox | 1 | 1.827 | 0.098 | 1.774 | 0.070 |
| authinfo | 1 | 12.714 | 0.178 | 12.609 | 0.072 |
| dynlib | 13 | 100.237 | 8.567 | 92.194 | 0.928 |
| trace | 2 | 6.721 | 2.859 | 3.394 | 0.143 |
| hardening | 12 | 52.016 | 7.476 | 45.271 | 0.963 |
| modules | 1 | 9.944 | 0.265 | 9.738 | 0.083 |

### Per-step and per-check data

[All 109 steps](gate-speed-steps.csv) include command source, group, total and typing times,
dmesg-tail estimate and serial byte counts. [All 176 checks](gate-speed-checks.csv) include
completion time, interval since the preceding check and the last completed command ordinal.
Intervals include shared command execution and, for the first check, boot/session setup;
a later check using the same output normally has near-zero incremental cost. These intervals
are not independent per-check guest runtimes. The dynlib oracles also reuse earlier command
output, so the last completed ordinal is a timeline reference, not a data-provenance claim.

### Parallel sampling race

The paced run's initial `ps -o emul` saw `FreeBSD ELF64 FreeBSD ELF64`: FIFO redirections
complete in the child shell before `jexec` execs the Sony image. The very next blocked-process
snapshot already showed `Orbis ELF64` in `kqread` beside `FreeBSD ELF64` in `piperd`. The fixed
`parallel.sh` takes the same emulation sample after the first existing `both_blocked` handshake
and before either token is sent. There is no new sleep, retry, or relaxed expected value.
The final packed full run uses this synchronization fix. All 176 original assertions remain.

## Validation

- Final full Orbis VM run: **176/176**, including full coverage of all 40 named live records.
- Earlier packed full run, before the parallel synchronization change: **176/176**, 109.5 s.
- `--only 594` on the same full image: **53/53**, 40.6 s; `full=false`, four named live
  records evaluated, 36 explicitly not evaluated, no unmet checks. The requested record 594
  itself has a file-level test reference rather than a named anchor.
- Module-only VM probe: **14/14**, including busy refusal, unload, failed exec without the module,
  reload and restored DTrace state.
- Smoke on the final image: boot/login and deliberate panic/backtrace passed (panic at 19.3 s).
- Host Orbis suite: **199 tests, 3 skipped**, passed. Includes dispatcher semantics, selection
  dependency closure, images without anchors, stale plan rejection, honest contract coverage,
  and real gate orchestration with stubs.
- Contract unit tests avoiding repository/git readers: **71 passed**. An earlier existing test
  unexpectedly invoked read-only git internally; it was excluded from subsequent validation,
  and a subprocess guard rejected git/bd during the final host runs. No git writes or bd calls.
- Shell syntax checks passed for `tools/check.sh`, `tools/build/mkimage.sh`, `parallel.sh`
  and generated full/partial dispatch tables.

Raw measurement profiles, VM logs and validation logs are archived locally under
`/private/tmp/openprospero-gate-speed-20261021-113559/`; temporary VM disks/staging trees were
removed. The CSVs above retain the complete measured step/check profile in the repository.
