# S28 — ShellUI survives a title launch (op-hdt.30)

2026-11-01; branch `s28/shellui-appinfo`, based on main `b1de89bf`. The fix
itself is op-gf6.22 ([s28-signal-frame.md](s28-signal-frame.md)); this note
records how the ShellUI crash was traced to it.

**READ** = decrypted 11.00 userspace; **MEASURED** = S24 runs with the
observer `tests/experiments/s28_lnc_events.d` (private artifacts under
`/Volumes/Dane/orbkit-dev/private/s28-lnc-r{1,2,3}` and `s28-sig-r{1,2}`, outside
the repository). Offsets are module-relative; no Sony bytes are included.

## Symptom

Every launch of the kit title TMPS10070 through the original launcher
(`lnc_kick` → `sceLncUtilLaunchApp`) crashed the original ShellUI at
`app.exe.sprx +0x11feee8` (`AppInfo.Update`, null Metadata). SysCore restarted
ShellUI, focused it, and the title lost the screen (S24 scan2, op-hdt.16).

## Hypotheses that the evidence refuted

- **`mdbg_service` op 0x18 (ENOSYS in our kernel).** READ: it is
  `sceKernelDebugGetAppStatus` (8 bytes of status bits, no title ID). ShellUI
  uses it in `IsDebugSuspending` and `AppFocusThread`; a failure yields false.
  It is not on the Metadata path.
- **Launch END arrives too late under TCG.** MEASURED (lnc1): START at
  627306 ms, ShellUI fault at 628037, END (app ID 0x60001306) at 628576. But
  in lnc2 ShellUI received END at 633915 and still faulted at 634357.
- **The START worker's lookup.** READ: Lnc event types 0x1/0x2/0x4 are
  AppLaunchStart/End/KillEnd. `BigAppContainerScene` (app type 5)
  `OnAppLaunchStart` → `Open` → `UpdateAppInfo` captures the START event's
  app ID, and START carries 0xffffffff by design: ShellCore broadcasts it
  before SysCore's createApp assigns the ID (READ, also on retail).
  MEASURED (lnc2/lnc3, registers at the fault): the closure's app ID is
  0xffffffff, the returned title is null, Metadata is null. `GetTitleId`
  maps an ID equal to ShellUI's own app ID to NPXS20001; ShellUI's own ID,
  from SceLncService method 0x30013, is 0x60000201 (MEASURED), so that
  branch does not apply.
- **A developer or debug setting gating the dereference.** READ: no such
  condition exists between `AppInfo.Update`'s entry and the dereference.

## Cause

READ: `AppInfo.Update` protects the dereference with
`catch (System.Exception)` (protected range `+0x11feee1..+0x11ff01b`).
Retail ShellUI therefore runs the same null dereference on every game launch.
Mono's SIGSEGV handler (`libmonosgen-2.0 +0xd52a0`) reads the PC from ucontext
+0xe0, turns the fault into `NullReferenceException`, edits the saved context
and returns. Our kernel delivered the native FreeBSD frame (PC at +0xb0), and
417 `sigreturn` was unimplemented, so Mono reported a native crash.

## Result

With the Orbis signal frame and 417 (op-gf6.22), MEASURED in S24 sig1
(native-shift layout) and sig2 (retail-measured layout): the fault at
`+0x11feee8` still happens, Mono handles it, ShellUI keeps running (no exit,
no restart), focus moves to TMPS10070, and the presenter keeps the title's
port selected to the end of the run (157 title frames in sig2). The title
menu follows the scripted pad input (`SELECTED 3` at the end of sig2).

## Start from the home-screen tile (op-hdt.28)

MEASURED, S24 tile3 (private `/Volumes/Dane/orbkit-dev/private/s28-tile-r3`,
kernel of main `e0ecd040`, baseline `home-menu3`, no `lnc_kick`): the authored
pad script dismisses the first-boot network error with X (560 s) and O
(620 s), moves left three times to the first tile (Store) so that the start
position does not matter, then right five times to the title's tile
("OpenProspero Menu", label "Start"), and presses X at 820 s. ShellUI launches
the title through the original launcher (`createApp TMPS10070`,
`AppFocusChanged [NPXS20001] -> [TMPS10070]`); ShellUI survives, the title
keeps the screen for the rest of the run (118 frames) and its menu reacts to
the pad. Two earlier attempts show why the script is built this way: the
network-error dialog appears at a varying time and swallows navigation
(tile2), and the initial focus is not always the same tile (tile1: What's New;
tile2: Store). A person with a real pad remains op-hdt.19.
