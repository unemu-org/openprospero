# T2: why ShellUI waits for the compositor (op-mol.64, 2026-10-25)

## Boot status flags in S24 (MEASURED)

A full 300 s S24 run with the precise evf trace (`tests/orbis/evf_trace.py`, worker scratch run,
branch t2/evf-trace) records every change of `SceBootStatusFlags`:

| Process | Set (544) / clear (545) | Bits after |
|---|---|---|
| SceSysAvControl | set 0x400 | 0x400 |
| SceSysAvControl | set 0x2000 | 0x2400 |
| SceSysCore | set 0x40, 0x2 (GPU), 0x200 | 0x2642 |
| orbis_audiod | set 0x10 | 0x2652 |
| SceSysAvControl | set 0x100000, 0x400000 | 0x502652 |
| orbis_audiod | clear 0x10 | 0x502642 |

Bit 0x8 (DISPLAY) is never set. GnmCompositor waits for 0xa (GPU|DISPLAY, AND) and ShellUI's
`PsmFramework::Initialize` waits for 0x4 (`SCE_BOOT_STAT_GNM_COMPOSITOR`, READ from the managed enum in
`Sce.Vsh.KernelSysWrapper.dll.sprx`). Both waits stay blocked until the run ends.

## Why DISPLAY is missing

- **READ:** SceSysAvControl sets 0x8 after mode setting completes: `avsetting_set_mode` starts the
  mode programming, a final task posts a user kqueue event, its handler marks completion, and the
  caller then sets the flag. The setter has no "HDMI connected" predicate; with no sink the code
  still attempts a default 1080p mode.
- **MEASURED:** SysAvControl opens `/dev/av_control`; ioctl `0xc0609a23` (`UPDATE_VMODE_PARAMS`)
  fails with `ENOTTY`, returning `0x802a0001` to the caller, which takes its fatal-notification branch,
  so the completion event never arrives. Earlier, independent failures: `/dev/dce` `ENOENT`, AV clock
  ioctls `ENOTTY`, an AvSetting kqueue registration `EINVAL`.
- **READ, next:** after 0xa, GnmCompositor maps direct memory, opens `/dev/gc` through
  `sceGnmSysOpen`, opens `/dev/dce` through VideoOut and registers EOP and flip events before it
  sets 0x4.

## Decision (owner, 2026-10-25)

Proceed in stages, starting with a headless `/dev/av_control` that presents a virtual display so
the original SysAvControl completes mode setting and sets DISPLAY. `/dev/dce` and `/dev/gc` are
separate later decisions (T5 territory).
