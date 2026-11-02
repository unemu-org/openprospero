# T4 game-loop title in the VM

2026-11-02, bead op-gjz.3 (T4, epic op-gjz). The homebrew title `tests/titles/loop_title`
(TMPS10071, "OpenProspero Loop") runs a 60 Hz loop for 90 seconds without rendering and logs
one `loop:` line per subsystem per second. This note records its first two VM runs. Private run
directories are not cited.

## How it ran

S24 on the original-home baseline (`home-menu3`), the main kernel at d2e6061c, the title staged
with `--title-app` and started by the development LNC request at 620 s guest uptime
(`--launch-title TMPS10071 --launch-at 620`). Run `loop2` scripted pad presses inside the
title's lifetime (about 630 to 723 s uptime): down, cross, up, cross.

## Results

| Subsystem | Calls | VM result |
|---|---|---|
| User service | `sceUserServiceInitialize`, `GetInitialUser` | success |
| Pad | `scePadInit`, `scePadOpen` (handle 0x10002), `scePadReadState` every frame | connected and valid; `loop2` saw every scripted press and release (buttons 0x40, 0x4000, 0x10, 0x4000) in the second it was sent |
| Audio | `sceAudioOutInit`, `sceAudioOutOpen` (handle 0x20000007), `sceAudioOutOutput` every frame | every output call returns 256 (samples accepted); no host audio sink exists yet (op-gjz.2) |
| Timers | `sceKernelCreateEqueue`, `sceKernelAddTimerEvent` (1 s), zero-timeout waits | events arrive once per second; empty waits return 0x8002003c (ETIMEDOUT) as expected |
| Pacing | `sceKernelGetProcessTime`, `sceKernelUsleep` | 34 to 60 frames per second under TCG on the Mac; some seconds stall completely (a frame overrun of up to 0.97 s at start) |
| Save | `sceSaveDataInitialize3`, `Mount2` (0x809f0008 without CREATE, as for menu_title), `Mount2` with CREATE, file write, `Umount` | counter written 0 to 1 on the first run of each disposable image |
| Direct memory | `sceKernelAvailableDirectMemorySize`, `AllocateDirectMemory` 2 MiB type 3, `MapDirectMemory`, pattern write/read, release | success; token 0xda00000 |
| Flexible memory | `sceKernelConfiguredFlexibleMemorySize`, `AvailableFlexibleMemorySize`, 8 MiB malloc/free per second touching every page | Configured 768 MiB (op-gf6.7.1); Available fails with 0x80020002 (op-gf6.7.3, waits for console experiments 5 and 6); malloc/free succeed |
| Exit | equeue delete, munmap, release | `exit rc=0x00000000` after 90 seconds |

## What T4 still needs

- Audio reaching the host (op-gjz.2): the VM accepts PCM but nothing plays it.
- Flexible Available and budget charging as on the console (op-gf6.7.3 after op-gf6.7.2).
- Real host input instead of authored pad scripts (op-hdt.7, op-hdt.19).
- The frame rate under TCG on the Mac is below 60 fps; the loop logic copes (it counts
  overruns), and this is a host speed matter, not a personality gap.
