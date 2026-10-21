# T1: `/dev/dipsw` and `/dev/console` for a title (op-gf6.12)

Scope: Orbis (PS4 11.00) processes in the jail `sony`. Before this change the PS4 host app
(`eboot.bin`, gate group `title`) opened `/dev/dipsw` 29 times on its start path and got `ENOENT`
every time (`docs/research/s05-init-libkernel.md` step 10, `s98-17-eboot-blockers.md` sections
17-18). The libraries printed `dipsw [0x06]: open failed, err = 0x80020002` (7 times),
`dipsw [0x07]: …` (once) and `isDevelopmentMode dipsw open failed ret = -1, errno = 2` (21 times),
then took their fallback. None of this was fatal.

Evidence classes as in `docs/research/m3-authinfo.md`: **READ** (disassembly of the decrypted 11.00
modules, read-only, outside the repository; no Sony code or disassembly is reproduced here),
**MEASURED** (PS4 11.00 console), **ASSUMED**. Image hashes (SHA-256): libSceDipsw
`ab03496f…fafa`, libkernel `b3e13917…7c2f`, libSceSysmodule `43c456e0…5c23`, libSceVideoOut
`33a6f163…e2c1`, libSceLibcInternal `f7e62574…58d1`. Export names come from orbdata
`external/ps4libdoc`; the `/dev/` string records and call sites from orbdata ATL-88.25
(`measured/ps4/*/kernel.json`, `strings` and `calls`).

## Who opens `/dev/dipsw`

Three kinds of caller, all READ:

1. **libSceDipsw** (`system/priv/lib`, loaded because libSceNpCommon needs it). Each export opens the
   device `O_RDWR`, issues one ioctl and closes it. On failure it prints
   `dipsw [0x%02x]: %s failed, err = 0x%08x`, where the number is the operation:
   0 `sceKernelInitializeDipsw` (0x140), 1 `sceKernelSetDipsw` (0x230), 2 `sceKernelUnsetDipsw`
   (0x310), 3 `sceKernelCheckDipsw` (0x3f0), 4 `sceKernelReadDipswData` (0x530),
   5 `sceKernelWriteDipswData` (0x620), 0xa module start (0x710).
   `sceKernelIsDevelopmentMode`, `sceKernelIsAssistMode`, `sceKernelIsDisableRazor` and the unnamed
   export `LLKjFBEhTrc` are `CheckDipsw` of switches 0, 2, 0x18 and 0x1e (0x820-0x855).
2. **Private copies** of four read functions, numbered 6-9 in the same message format, inside
   libSceSysmodule (0x4d10, 0x4df0, 0x4ed0, 0x4fb0), libSceVideoOut (0x111f0-0x11490) and, by their
   `/dev/dipsw` string records, libSceAudio3d, libSceHmd, libSceOrbisCompat(ForVideoService) and
   the web process images. They open `O_RDONLY`. `dipsw [0x06]` and `[0x07]` of the title log are
   these copies.
3. **libkernel**: `isDevelopmentMode` (0x2d1b0, cached, prints the `isDevelopmentMode dipsw …`
   lines), `sceKernelEnableDmemAliasing` (0x19810), the module loader (0x2bb20) and
   `sceKernelIsKratos` (0x1bd80). libkernel_web, libkernel_sys and libkernel_devtoollog hold the
   same code.

## Commands

All in group 0x88; the direction and size bits are FreeBSD's `_IOC` encoding, so the native
`sys_ioctl` copies the payload in and out (Orbis 54 passes through to it).

| Command | Payload | Callers (READ) | What the caller does with it |
|---|---|---|---|
| 0xc0088803 | `{u16 index, u16 pad, u32 value}`, in/out | libSceDipsw 0x441 (`CheckDipsw`, index < 0x100 checked in userspace); libkernel 0x1be36 (index 0x61) | value is the switch (0/1). libSceDipsw falls back to its cached bitmap when the open or ioctl fails. libkernel's `IsKratos` asks only when `machdep.idps` has product code 0x8101, so never on a retail console |
| 0x40048806 | `int`, out | libkernel 0x19845, 0x2d1e3; copies no. 6 (Sysmodule 0x4d43, VideoOut 0x11223) | development mode. Sysmodule compares with 1; VideoOut takes `> 0`; libkernel's loader compares with 1 and the dmem aliasing mode takes non-zero. Failure counts as 0 everywhere |
| 0x40048807 | `int`, out | copies no. 7 (Sysmodule 0x4e23, VideoOut 0x11303) | Sysmodule compares with 1 (meaning not established) |
| 0x40088808 | two dwords, out | copies no. 8 (Sysmodule 0x4f03, VideoOut 0x113e3) | the second dword; Sysmodule reads it only after development mode returned 1 |
| 0x40088809 | two dwords, out | copies no. 9 (Sysmodule 0x4fe3, VideoOut 0x114c3); libkernel 0x2bc94 | the second dword; libkernel's loader reads it only when development mode is 1 |
| 0x8010880a | `{u64 buffer, u64 size}`, in | libSceDipsw module start 0x75c and `InitializeDipsw` 0x196 | the kernel writes the switch bitmap (size 0x20 = 256 switches) to the buffer; module start returns the ioctl's error, so with no device the module start of libSceDipsw failed |
| 0x20008800 | none | libSceDipsw `InitializeDipsw` 0x172 | SysCore only (below) |
| 0x80028801, 0x80028802 | `u16 index`, in | `SetDipsw`, `UnsetDipsw` | SysCore only |
| 0x80108804, 0x80108805 | `{u64 buffer, u64 size}`, in | `ReadDipswData`, `WriteDipswData` | SysCore only |

Importers of the libSceDipsw exports (ps4libdoc): `CheckDipsw`, `IsAssistMode` and
`IsDevelopmentMode` are imported by system processes and by libSceNpCommon and libScePsm;
`SetDipsw`, `UnsetDipsw` and `ReadDipswData` only by SceSysCore; `InitializeDipsw` and
`WriteDipswData` by none of the listed images. So a title issues only the six read commands.

## Decisions

- **Values (ASSUMED, retail):** development mode 0, values 7, 8 and 9 zero, every switch off,
  bitmap 32 zero bytes. The names say what a retail console answers for the switches libraries ask
  about (development mode, assist mode, Razor, Kratos). For every caller on the start path this
  gives the branch it already took when the open failed, with one exception: libSceDipsw's module
  start now succeeds instead of returning `0x80020002`. No console measurement exists
  (`tests/experiments` and `docs/research/console-*.md` have none).
- **Strictness (ASSUMED):** index ≥ 0x100 for 0xc0088803 and any size other than 0x20 for
  0x8010880a fail `EINVAL`; no caller sends either. A bad bitmap buffer fails `EFAULT`.
- **Not implemented:** the SysCore-only commands and every unknown command fail `ENOTTY` (FreeBSD's
  answer for a command a cdev does not know) and log one line per command number
  (`sce: … unsupported dipsw: ioctl 0x…: not implemented, ENOTTY`). They get a meaning when the
  original SysCore runs (S22, S23), not before.
- **Isolation:** `/dev/dipsw` is created by the orbis module (`sce_dipsw.c`); open and ioctl from a
  non-Sony process fail `EPERM`; no state is kept. `config/devfs.orbis.rules` unhides it in the
  jail.

## `/dev/console`

READ: two openers.

- libkernel 0x332d0 (the thread library's process init) opens `/dev/console` `O_RDWR`, takes it as
  the controlling terminal (ioctl 0x20007461, `TIOCSCTTY`) only when `getpid()` is 1, as FreeBSD's
  libthr does for init. A title never takes this path.
- libSceLibcInternal 0x940 (libc init) opens `/dev/console` for a stream it names `DebugOut`, and
  `/dev/deci_tty6` (`TelemetoryOut`) for process types 0 and 1. A failed open leaves the stream's
  descriptor at -1 and init goes on; which functions write to `DebugOut` is not established.

**Decision: not exposed.** The FreeBSD console is the VM's root terminal: a jailed process that
could open it could read the input meant for the root shell, which is why FreeBSD's
`devfsrules_jail` leaves it out, and the jail ruleset does too (the devfs gate check now asserts it
is absent). Nothing on the start path depends on the stream. If a title's output through `DebugOut`
turns out to matter, the answer is a Sony-only sink that writes to the kernel log, not the host
console.

## Tests

- Guest group `dipsw` (`tests/orbis/images/dipsw.c`): both open modes, each read command with the
  callers' payloads and poisoned buffers, the `EINVAL`/`EFAULT` edges, `ENOTTY` for the SysCore-only
  commands and an unknown one; a native open fails `EPERM`; inside the jail `/dev/dipsw` exists and
  `/dev/console` does not. The devfs check of op-gf6.27 also lists both.
- Host `tests/orbis/test_dipsw.py`: the production command handler with replaced `copyout` and
  log (values, untouched bytes, log once per command), the contract record against the header, the
  ruleset, and a compile of `sce_dipsw.c` against FreeBSD's headers.

## Title run

Gate `tools/check.sh all` on this branch, 2026-10-21: PASS, 196 orbis checks, log
`obj/check/20261021-162432/` (title artifacts under `orbis/runs/title/`). hello601 still writes the
expected log. Compared with the previous run (`obj/check/20261021-160156/`), the failed-syscall
trace for `eboot.bin` has 8 failed `open` calls instead of 37 (the 29 `/dev/dipsw` opens now
succeed; the trace has no paths, so the remaining eight are not attributed here), and the
title output has no `dipsw [0x..]` or `isDevelopmentMode dipsw` line. The kernel log has no
`unsupported dipsw` line: the title issues no command outside the six reads. The rest of the trace
is unchanged.

## Console questions

1. From a retail title (and from a GoldHEN process for comparison): does `open("/dev/dipsw",
   O_RDONLY)` and `O_RDWR` succeed; the answers to 0x40048806, 0x40048807, 0x40088808 and
   0x40088809 (both dwords, poisoned buffer); 0xc0088803 for every index 0-0xff; the 32 bytes of
   0x8010880a.
2. The errno of 0xc0088803 with index 0x100 and of 0x8010880a with size 0x10; of an unknown command
   in group 0x88 and of another group; of 0x80028801 (`SetDipsw`) and 0x20008800 from a title
   (`ENOTTY` versus `EPERM`).
3. Does `open("/dev/console", O_WRONLY)` succeed in a title, and where does a write to it go
   (klog?).
