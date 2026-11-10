# S32 M9a: Celeste to its title screen on arm64 under HVF

2026-11-10, op-xe1.26.12 (M9a), op-xe1.26.12.1 (dev session), spike branch `spike/s32-arm64`
(`f6ce36b4`, `0672272a`, `2d2862b4`). Celeste (CUSA11302, the owner's own dump, ADR-015 rules)
reaches its animated title screen on the Mac: x86-64 Sony userspace and the game run translated
by x86jit in an arm64 FreeBSD guest under HVF, and the game draws through the Mac GPU backend.
This note records how it was reached, what was measured and what stays open. Evidence (frames,
logs) is private under `/Volumes/Dane/orbkit-dev/private/s32/m9a-dev-01` and `m9a-dev-03`;
no Sony bytes, addresses or screenshots are in the repository.

## Path

On amd64, Celeste ran only through the S24 persistent development session (`syscore_explore.py
dev up --share-app ... --lnc-kick ...`, then `dev deploy`): the app tree is exported read-only
over virtio-9p and the original LNC launches it (ADR-014 requester). M8a had refused dev sessions
on arm64. M9a-1 admits them:

- `dev up --arch arm64` reuses the arm64 run path unchanged: HVF only, translation of every
  Sony image (`exec_translate_all`), the start flags (`--xlate-start-flags 0x160000`,
  interpreter-first with background tier-up at N = 32), the GPU module default, the pad-login
  heartbeat threshold and the arm64 deadlines. One startup budget serves the worker and the
  parent; the startup wall deadline ends at READY.
- virtio-9p-pci works unchanged on `-M virt`; the guest loads `virtio_p9fs`, which pulls in
  `p9fs`, as on amd64. The deployed eboot and the LNC requester are x86 fake SELFs and run
  translated like every other Sony image.
- The prison0 command shell has its own virtio serial port on arm64 (`/dev/ttyV0.2`,
  `org.openprospero.control`). The first run (r1) booted, logged in and drew 224 frames, but the
  host never saw `S24-DEV-READY`: QEMU discards guest writes to a `virtserialport` while no client
  is connected to its socket chardev, and the dev host connects only for each command. On amd64
  the COM2 UART keeps writing to the socket's logfile, so sharing one port works there. Results
  stay on the file-backed port 1 (`/dev/ttyV0.1`), as in bounded runs.
- Refused on arm64 with named reasons: `reload-kernel` and `--module` (the overlay preparation
  is amd64-only; rebuild the image and use dev down/up), window presentation, GPU byte captures,
  audio (no native HDA device), NP snapshots and pid-provider probes.

## Measured (r2, `m9a-dev-01`, pin `56dc9c2`; r3, `m9a-dev-03`, pin `bfc6930`)

| Step | r2 | r3 |
| --- | --- | --- |
| `dev up` to `S24-DEV-READY` (boot, pad login, home menu) | 215 s | 223 s |
| `dev deploy` (mount, LNC launch request) | 11 s | 11 s |
| Celeste registers its video output after deploy | +91 s | — |
| First Celeste frame drawn | +97 s | — |
| Title screen (logo, animated) | +183 s | — |
| GPU submits of the title context, steady state | about 3.7/s | 3.54/s |
| Title flips per second, last 300 s (r5, `OPGPU_PROFILE_SYNC=1`) | — | 1.77 |

The title keeps animating until the session ends (every 5 s sample differs). r5 (same image,
pin `bfc6930`) logs one line per submit and flip (`OPGPU_PROFILE_SYNC=1`, logging only, no added
synchronisation): Celeste makes two submits per frame and flips 1.77 times per second over the
last 300 s (3.54 submits per second, mean backend execute 120 ms per submit). A frame therefore
takes about 565 ms: about 240 ms of backend execution on the Mac GPU path and about 325 ms
elsewhere, mostly guest time (translation, interpreter, XI crossings). In r2, the mean cost per
title submit over the last 1000 was: backend execute 109 ms, of which fence waits 33 ms, tiling
15 ms, mirror refresh 12 ms and buffer allocation 10 ms; queue idle between submits 64 ms. For
comparison, S33 measured Celeste at the title under amd64 TCG on the Mac at about one flip per
second without drawing (`s33ndmac1`), so the translated arm64 guest already runs the title faster
while also drawing. Both halves need work for T8.

Translator memory per process is reported from r3 on through `XI_REPORT_MEM` (kind 59, x86jit
`Vm::memory_stats()`, `memory-xlate.json`). Dev sessions collect no XI trace, so r3's summary is
empty; in r4 a private deploy observer collected the records for 720 s (ShellUI at the home menu,
Celeste at its title, 100 translated processes). Per-field maxima:

| Process | Live compiled units | Code reserved | Code-map metadata | Interpreted IR |
| --- | --- | --- | --- | --- |
| ShellUI | 1,175,835 | 1243.5 MiB | 4248.1 MiB | 86.6 MiB |
| Celeste | 655,139 | 795.4 MiB | 2362.7 MiB | 41.1 MiB |
| orbis_audiod | 318,580 | 482.4 MiB | 1101.4 MiB | 3.0 MiB |
| SceShellCore | 107,592 | 124.3 MiB | 339.9 MiB | 48.3 MiB |

Two x86jit faults explain most of it. The fault-metadata code map takes about 3.7 KB per unit
and is never freed (x86jit xj-2jb.7, about 231 B per unit after the fix). Live units are 58 to
227 times the compiled cache entries while the background queue stays full: since x86jit xj-2qi
every invalidation advances the publication generation, including data writes to code pages that
hit no compiled block, so background completions are rejected, never freed, and the same blocks
are compiled again (x86jit xj-2jb.8). The second fault also costs guest CPU time. A lower tier-up
threshold makes it worse until the fix is pinned. The bitmap capacity (12 GiB per process) is
virtual and resident only where touched.

## Open

- Frame rate and frame-time split (op-xe1.26.12.2), translated execution speed (op-xe1.26.29),
  translator memory (op-xe1.26.28, x86jit xj-2jb.7), syscall overhead (op-xe1.26.20).
- Input in game, audio and the window on arm64 are not exercised.
- The observer's xi-report budget (4096 records) is shared with MEM records in bounded runs.
