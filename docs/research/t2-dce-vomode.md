# T2 DCE current mode (op-mol.79)

2026-10-26. **READ** means decrypted 11.00 userspace code, **ASSUMED** means
virtual policy, **MEASURED-HOST/VM** means our tests. No kernel image was read.

**OBSERVED (supervisor):** S24 r92-nodraw `trace.txt:205608–205774`,
`terminal.txt:1894`: ShellUI's PSM mode query gets ENOTTY, VideoOut maps it
to `0x802900ff`, and GraphicsDevice.GetVideoOutMode throws.

**READ:** orbdata `measured/ps4/libSceVideoOut/core.json` identifies NID
`UazrNFzZPRU` at `+0x4ba0`; its automated argument analysis stops at an
internal call, so the following comes from disassembly, not inferred arity.
`libSceVideoOut.sprx +4bec..4cdf` accepts public specifier `(0xff, bus, 0)`:
bus **0 → index 0**, bus **2 → index 1**, other buses fail in userspace.
Ioctl `c0308203` is `{u32 op=1e, pad, u64 handle=0, out, size=54h,
index, unused}`. The index selects the display, not a per-open DCE handle;
no port must be opened first. Public reply sizes 0x20/0x28 both request
the same 0x54-byte kernel record.

**READ layout:** SysAvControl `0x423327..0x42341e` constructs this record
for selector **0x0f**, providing a second view of the fields. All entries
below are little-endian u32 except the two u16s at +44/+46. Values are
**ASSUMED**, with timing constants copied from its **READ** row 8 at
`0x49df00 + 8*0x58` (`1080P_5994`), also used by the AV-control fixture.
Opaque fields are deliberately labelled; their full semantics remain open.

| Offset | Caller meaning/source | Virtual value |
|---|---|---|
| 00 | display selector, SysAvControl state `& 7` | 0 |
| 04 | opaque parameter, global 516bb8 | 0 |
| 08 | timing byte at 516b94, widened | 0 |
| 0c | timing-table index | 8 (1080P_5994) |
| 10 | pixel PLL, timing[0], 10 kHz units | 14836 |
| 14 | horizontal total minus one, timing[1] | 2199 |
| 18 | vertical total minus one, timing[6] | 1124 |
| 1c | active width, timing[2]−timing[3] | 1920 |
| 20 | active height, timing[7]−timing[8] | 1080 |
| 24 | scan selector from timing[13]==1; special stereo case sets 2 | 0 (progressive) |
| 28 | opaque boolean from 516bc1 | 0 |
| 2c | pixel encoding from 516bc2 | 0 (RGB444 policy) |
| 30 | depth from 516bc0 | 0 (24bpp policy) |
| 34 | caller literal zero | 0 |
| 38 | timing[11], float refresh bits | 426fc28f (59.94 Hz) |
| 3c | opaque colour boolean, 516bc4==1 | 0 |
| 40 | opaque parameter, 516bcc | 0 |
| 44/46 | timing[8] / round(refresh*50) | 41 / 2997 |
| 48 | mode flags from 516bdc | 0 |
| 4c/50 | caller literal zeros | 0 / 0 |

**READ consumers:** VideoOut `+4da0..5021` converts +2c through the byte
table at +1320c (0 → public encoding byte +6 = 1), and +0c through the
switch at +126e0 (8 → public u64 +8 = 3, +10 = 11). +3c distinguishes
some other timing cases. The public structure is zeroed and +0 becomes
0x20; the extended reply gets `raw[48] & 0x7f` at public +20, zero at +24.
PSM `+da3ac..da3e9` requests bus 0, size 0x28, and consumes only public
+20: clear bit 0 adds value 1, set bit 1 adds value 2. Flags zero therefore
produce PSM mode **1**, without the original exception. Other callers:
GnmCompositor `+a36f..a3b9` requests bus 2/size 0x20 and classifies public
encoding +6; ShellCore `+483a16..483a71` requests bus 0/size 0x28 and
checks the same encoding byte against 12..17. Neither needs a port handle.

**Implementation/policy:** `sce_av_file.active/staged` belongs to an AV
opening fd and exposes no global snapshot. DCE uses the permitted constant
fallback: both buses share the disconnected virtual timing; zero flags and
opaque fields do not assert sink presence, HDR or stereo. This describes a
virtual mode even while HDMI remains disconnected. Exact size, index and
zero handle are checked; nested copyout errors propagate. Existing shared
cdev personality/aspace gates still apply. No events/completions are made.

**Other selectors reviewed:** r92/r83 contain respectively 186/164 failed
`c0308203` envelopes (SysAvControl 152/162, compositor 13/1, ShellCore 17/1,
ShellUI 4/0). These traces omit selector arguments, so those counts cannot
be attributed individually. Their terminal logs identify FLIP_CONTROL start
and finish. **READ:** start `0x423474..423563` uses **0x0f**, handle zero,
84-byte input and option 1 (UPDATE_ONLY); finish `0x4221c9..4221eb` uses
**0x10**, zero arguments. Only the latter's empty virtual admission is
implemented, idempotently, without draining pending flips. Start stays
ENOTTY: its input layout is known, its global publication/flip-transition
effects and option contract are not. Recovery **0x15** (`0x429f2c..429f5b`)
has a 24-byte nested record and selector 0/1; completion effects remain open.
Colour/control **0x14/0x1d**, **0x23/0x24/0x25**, and unimplemented **0x1f**
subselectors in the SysAvControl wrappers remain ENOTTY; no zero-filled
capability result or successful state transition is invented.

**Validation:** MEASURED-HOST: 715 Orbis tests pass (8 environment skips),
117 contract tests and 89 experiment host tests pass; contracts check and
`git diff --check` pass.
All 59 module translation units compile/link with real FreeBSD kernel flags.
MEASURED-VM: focused 8-CPU TCG setup/graphics/AV/events run passes 11/11
runner checks (141 graphics assertion lines). New guest assertions cover both buses before port open,
84-byte guards, preserved envelope, mode fields, invalid handles/indices/
sizes/pointers, finish repetition, refused selectors and unchanged pending
flip/label/event state. Clean shutdown; scratch disks removed and shared
backing disk read-only. Logs/module: `/private/tmp/op-vomode/`. Uncommitted;
no bd, S24, architecture/ADR or protected-path changes.

## S24 re-run (r93-nodraw, 2026-10-26)

MEASURED (opgpu no-draw mode): no `GetVideoOutMode` exception; ShellUI logs `UI RenderingSettings
Resolution: Pixels2K[1920,1080]` and passes `UISystem.InitializeBeforeRendering`; it is still relaunched
(34 deletions); the compositor completes ~52,000 submits.

## PSM initialisation and first-frame status audit (op-mol.80)

2026-10-26. **OBSERVED (supervisor):** r93-nodraw
`trace.txt:187253–188441`: ShellUI's `GraphicsDevice.GetVideoOutStatus()`
throws `0x80290001` after DCE returns EINVAL. **READ:** PSM `+da410`,
call `+da452`, invokes `sceVideoOutSysGetResolutionStatus(2, out)`.
VideoOut `+9250..936b` maps bus 2 to **index 1**, constructs selector 0x13
with **handle zero**, and asks for **44 bytes**. The previous 44-byte
handler was behind the open-handle check: changing its geometry could not
fix this failure. The Sys request must be dispatched before that check.

Sources are the decrypted **userspace** `libScePsm.sprx`,
`libScePsmUtil.sprx`, `libSceVideoOut.sprx` and `GnmCompositor.elf` under
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/`. PSM/VideoOut SHA-256 identities
are respectively `3d706d9315e1216ed10e4b11ec177c66dc446533264f12e900427ff0efaf7664`
and `33a6f16349f07637e168db0d6338f0b2ae8aea626b86bc3d28325ecb5155e2c1`.
Export identities/addresses were cross-checked against
`orbdata@f35563c2bf5f:measured/ps4/libSceVideoOut/core.json` and
`external/ps4libdoc/known-names.json` at the contract lock. Code-derived
layouts below are **READ**, not console measurements. No kernel image,
Sony code, instruction listing or binary is included in this change.

### Call inventory

**READ scope:** all PSM VideoOut imports and their call references were
checked, then the GraphicsDevice/graphics-init and first-frame compositor
path was followed. PSM itself has only four called VideoOut imports:
resolution, mode, Sys vblank and Sys set-mode registration. Its fifth
import, `sceVideoOutUnregisterBuffers`, has a PLT entry at `+1d78` but no
code reference; it is not an initialisation call. PsmUtil imports no
VideoOut functions. PSM calls compositor init at `+d6317`, resolution at
`+d9530`, mode at `+d9acd`, and first-frame flip/flush at
`+1a6920/+1a6972`. Buffer registration/port opens/flip polling therefore
belong to the compositor process, not a newly opened ShellUI DCE port.

The table includes the related Sys/port status variants reviewed for the
requested query families; those rows explicitly say when PSM does **not**
call them. `V+` = libSceVideoOut; `P+` = libScePsm; `C+` = GnmCompositor.
Unless another command is named, the ioctl is **c0308203**, with
`{u32 selector, u32 pad, u64 handle, a, b, c, d}`. Sizes/offsets below are
hexadecimal; scalars are little-endian. `H` is an opened DCE handle,
`I` the bus index (public bus 0/2 → I=0/1), `O` a nested user output.

| Userspace call and READ site | DCE request / reply | Coverage and virtual policy |
|---|---|---|
| `sceVideoOutGetVideoOutModeByBusSpecifier_` (`UazrNFzZPRU`), P+da3d0; C+a38f; V+4bec..4cdf | 1e, handle=0, a=O, b=54, c=I; 54-byte timing record above | Existing; both buses, no port prerequisite; public 20/28-byte mode, PSM mode 1 |
| `sceVideoOutSysGetResolutionStatus` (`8XGijEoThE0`), P+da452; V+92d4..9302 | 13, handle=0, a=O, b=2c, c=I; resolution layout below | **Fixed global dispatch**, both buses before open |
| `sceVideoOutGetResolutionStatus`, C+a314; V+19e5..1a0a | 13, handle=H, a=O, b=2c; same raw layout, different userspace flag policy | Existing port form, now uses the same constant reply as Sys |
| `sceVideoOutSysAddVblankEvent`, P+27497, +bf204, +bf240; V+8f20..8fdf | No DCE selector: `kevent`, filter -13, ident `(63<<48) \| (1<<40) \| (1<<32)`, flags ADD, original udata | Existing equeue registration; bus validation is in userspace |
| `sceVideoOutSysAddSetModeEvent`, P+bf2ac; V+9170..919e | No DCE selector: same registration, ident `(51<<48) \| (1<<32)` | Existing; initialisation does not require an invented mode-change event |
| `sceVideoOutOpen`, C+9023; V+aad0..aeb2 → built-in +580..84e | 0, handle=0, a=port, b=0, c=O; nested **u64 handle**. Then 9 (two nested u64 offset/length), mmap labels, 1f/a=12/b=12-label VA | Existing; per-file port 0..3 → handles 1..4; no query-only open required |
| `sceVideoOutSetFlipRate`, C+9036; V+17b0..17eb | 6, handle=H, a=signed rate; no nested reply | Existing -1..2 admission, recorded rate |
| `sceVideoOutAddVblankEvent` / `sceVideoOutAddSetModeEvent`, C+9063/+9078; V+c7c0/c8c0 | No DCE selector: -13, ident `(7<<48) \| (port<<40)` / `(51<<48)` for built-in provider, ADD and supplied udata | Existing port registration |
| `sceVideoOutSetBlankAfterResume`, C+9087; V+3a00..3b08 | 1f, H, a=2, b=1; no nested reply | Existing recorded blank policy |
| `sceVideoOutAddBuffer4k2kPrivilege`, conditional C+909f; V+3c80..3cbf | No DCE ioctl; updates userspace privilege bits after permission check | No selector to implement; no 4K timing advertised |
| `sceVideoOutSysSetDcePipeMode`, C+90bf/+a1b4; V+56c0..576f | 1f, H, a=9, b=port, c=pipe mode; no nested reply | Existing matching port and mode 1..3 admission |
| `sceVideoOutSetBufferAttribute`, C+a236/+9c46; V+2860 | Writes caller's userspace attribute; no DCE ioctl | Existing userspace operation |
| `sceVideoOutRegisterBuffers`, C+a25e; V+b620 → +7420/+5fc0/+6f70 | **c0308207**, 30 bytes: H +0, slot byte +8 (high bits retained), format u32 +c, tiling +10, pitch +14, width +18, height +1c, remaining metadata through +2f. Then **c0308206**, 30 bytes: H +0, u32 index +8, attribute +c, u64 VA +10, right VA +18, stereo +20, reserved +28; one buffer per ioctl | Existing attribute/buffer state; first-word GPU mapping validation and runtime registration, no fabricated completion |
| `sceVideoOutSubmitChangeBufferAttribute`, C+9c55; V+b2f0 → +2470/+5fc0 | Same c0308207 layout, selected existing attribute slot | Existing recorded attributes |
| `sceVideoOutSubmitFlip`, C+9ad4/+9aef/+9bb0/+9bcf/+a089/+a0a4; V+b8a0 → +7770 | **c0488204**, 48 bytes: H +0, u64 buffer index +8, u32 mode +10, u64 argument +18, eop u32 +28=0, token-out +30, status-out +40. Nested status is two u64 `{58,0}` | Existing pending admission without runtime; with runtime only actual matching completion updates state |
| `sceVideoOutIsFlipPending`, C+9e41; V+bf10 → +1670..1700; `sceVideoOutGetFlipStatus`, V+ba20 → +1550..1625 (reviewed companion, no direct PSM call) | a, H, a=O, b=48; flip layout below; IsFlipPending sums three pending words | Existing actual pending/completion state |
| `sceVideoOutSysGetFlipStatus`, V+94c0..9577 (reviewed companion, no direct PSM call) | a, handle=0, a=O, b=48, c=I; same flip layout | **Added global form**; observes fd's bus-matching port, unopened bus is idle |
| `sceVideoOutGetVblankStatus`, V+bad0 → +1860..18ff (reviewed companion, no direct PSM call) | b, H, a=O, b=28; vblank layout below | **Added** snapshot of existing timer callbacks, zero with no runtime |
| `sceVideoOutSysGetVblankStatus`, V+9380..9463 (reviewed companion, no direct PSM call) | 12, handle=0, **a=I, b=O, c=28**; same vblank layout | **Added**; argument order differs from resolution/flip |
| `sceVideoOutSysUpdateScalerParameters`, C+999b → V+3d30..3e14 | c, H, a=O, b=40; 40-byte configuration starts with pending record pointer/identity +0, attribute u32 +8 | Existing zero record means no pending update; the branch issuing selector 8 is not taken |
| `sceVideoOutGetEventId`, C+9e2e/+9e9a; V+c530 | Decodes a delivered userspace event; no ioctl / reply record | Existing userspace operation |
| `sceVideoOutModeSetAny_` / `sceVideoOutConfigureOutputMode_`, C+9d25/+9d38/+9d56; V+d660/+4780 → +d780..dc83 | No DCE selector; constructs public 20-byte mode and uses AvSetting device 7000 IPC | Does not justify success for DCE global FLIP_CONTROL start 0f |
| `sceVideoOutClose`, C+9ef7; V+c0e0 → +5c40..5da3 | 1, H; no nested reply; userspace releases label mapping | Existing close refuses pending work and clears an idle port |

**READ port variants:** the one `sceVideoOutOpen` entry selects its
provider by bus type; its built-in selector at `+2ab0` maps public buses
0/2 to indices 0/1. These are not DCE handles. Its external provider path
(`+adec..ae70`, before the provider open callback) can issue **c0588212**,
58-byte inline `{u32 op,port; u64 offset,size,reserved[8]}`: op 0 obtains
the event RAM mapping, op 1 releases it. Both already work. Bus types
4..8 select other provider slots or fail in userspace; the audit did not
find a separate PSM SysOpen call. `sceVideoOutSysClose` is a userspace
alias of Close. This task does not make unsupported providers succeed.

**READ path exclusions:** GnmCompositor also contains command-driven
subwindow, zoom and cursor entry points (`+98a8`, `+9957/+99b1`,
`+9a05/+9a26`). They are gated by requested layout/zoom/cursor updates;
they are not emitted by the PSM default 1920x1080 graphics-init/first-frame
commands inspected here. Their selectors 15/20/18 are not status queries
and remain outside this implementation. Likewise port-info selector 19
is not called by these PSM paths. No unobserved capability/transition
success is inferred from a function's presence in the module.

### Status reply layouts and policy

Every offset in this table is **READ** from VideoOut's construction and
conversion code; the chosen constant/idle values are **ASSUMED**. Public
structures are **not** interchangeable with these raw ioctl records.

| Raw record | Offsets and interpretation | Virtual answer |
|---|---|---|
| Resolution, 2c bytes | u32 +0 full width, +4 full height, +8 pane width, +c pane height; u32 float bits +10 refresh; u32 +14 scan selector; u32 +18 flag bits; +1c..2b opaque/reserved | 1920,1080,1920,1080,426fc28f,0,0; remaining bytes zero, no sink size claim |
| Flip, 48 bytes | u64 +0 flip argument, +8 opaque/reserved, +10 completion count, +18 process time in microseconds, +20 TSC; u32 +28 current buffer, +2c pending, +30 GC pending, +34 other pending; u64 +38 submitted TSC, +40 reserved | Actual existing port completion/pending snapshot; initial current buffer ffffffff; unknown pending classes and reserved bytes zero |
| Vblank, 28 bytes | u64 +0 count, +8 process time in microseconds, +10 TSC; byte +18 flags; +19..27 reserved | Actual existing synthetic timer callback count/time/TSC; progressive flags zero; initial/without-runtime all zero |

**READ PSM conversion:** VideoOut `+3190..3235` copies the first four
resolution dimensions, converts float bits at +10 to the public **u64
refresh enum at +10**, and moves scan/flags into their public fields.
`+2fa0..3186`, table `+12f40`: float `426fc28f` → enum **3**, not the
timing-table index 8 or mode resolution value 11. PSM `+da45d..da542`
reads public width/height and that enum; enum 3 selects **59.94 Hz** and
updates its frame interval. The raw progressive zero does not set stereo
or interlace. Sys conversion passes its own public flag policy; no raw
HDMI-connected flag is invented to bypass an exception.

**ASSUMED isolation policy:** there is still no shared AV/display snapshot
available to DCE. Resolution/mode are constant across the two buses.
Global flip/vblank queries use this opening fd's matching port 0/1,
never another process's private display registry. Before open they return
an idle snapshot; after open they use the same counters as port queries.
The synthetic timer increments a saturating count only when its existing
callback runs. Reads do not post events, advance counters, consume tokens,
clear pending flips, or modify label/event RAM. Live image ownership and
detach errors still apply to activity snapshots. The outer cdev continues
to enforce personality/aspace ownership even for portless queries.

All new nested replies require the exact size and index 0/1; EFAULT from
copyout propagates. Selector 12 requires handle zero; selector b requires
an open handle. The existing port forms of a/13 continue to require open
handles. Pad/unused words are preserved rather than reinterpreted.

**Event limitation:** Sys registrations use event class **63** and a
system bit; they are not the existing port timer's class **7**. This
selector fix does not add a global display timer/event broadcaster or
claim that ShellUI has rendered frames. Registration already succeeds;
the existing runtime posts port events only. S24 remains the supervisor's
check of subsequent progress.

### Validation (op-mol.80)

**MEASURED-HOST:** full Orbis suite **715 tests, 8 environment skips**;
contracts suite **117 tests**; experiment host suite **89 tests**, all pass.
Commands: `python3 -m unittest discover -s tests/orbis` (Homebrew Python
3.14 for the full suite), `python3 -m unittest discover -s tools/contracts`,
`python3 -m unittest discover -s tests/experiments/host`;
`python3 tools/contracts/contracts.py check` passes (365 syscalls / 39
structs). Production DCE ioctl and timer/completion code run together
under ASan/UBSan in `test_dce_exec.py`; the graphics fixture additionally
checks outer personality/aspace gates. All **59** Orbis translation units
compile/link with the existing real FreeBSD kernel headers/flags; the
focused vhost build also compiles both current Orbis and opgpu modules.

**MEASURED-VM:** isolated 8-CPU TCG setup/graphics/AV/events run passes
**11/11 runner checks**, including **159 graphics assertion lines**.
New guest checks exercise handle-zero resolution on both buses before
open, exact output bounds/envelope preservation, 1080p/59.94 fields,
bad indices/sizes/handles/pointers, both status argument orders,
shared pending count, bus isolation, and unchanged label/event RAM.
Command: `python3 /private/tmp/op-dcestatus/focused.py`, which invokes
the repository runner's plan/checks for setup, gc_boot, av_devices, events
against a scratch overlay containing the new module and probes.

The additional live guest run passes:

```sh
python3 tests/vhost/run_nodraw.py --out /private/tmp/op-dcestatus/vhost \
  --skip-build --socketpair \
  --backend /Users/mikolajmikolajczyk/src/orbkit-dev/.worktrees/openprospero-integ/graphics/runtime/target/debug/opgpu
```

Its modules were first built from this worktree with
`python3 tests/vhost/build_nodraw.py --out /private/tmp/op-dcestatus/vhost/modules`.
The unchanged existing backend runs only our probes: **no Sony userspace,
SysCore, ShellUI or S24**. Both executions of dce_exec pass **28 assertions**
each, including live vblank count/time/TSC, Sys/port snapshot agreement
and preserved completed/pending flip state. Deterministic host checks
also cover query silence, counter saturation, copy faults, foreign image
refusal and detach. Both focused VMs shut down cleanly without panic.

Artifacts/logs: `/private/tmp/op-dcestatus/{host.log,contracts-all-host.log,
contracts.log,experiments-host.log,build.log,vm.log,focused/}` and
`/private/tmp/op-dcestatus/vhost/{results.json,execute.log,backend.log}`.
Scratch payload disks, overlays and vhost RAM file were removed after
shutdown; the shared backing image stayed read-only. `git diff --check`
passes. Changes are uncommitted; no bd, remote sync, architecture/ADR,
protected-path or S24 writes/runs occurred.

## S24 re-run (r94-nodraw, 2026-10-26)

MEASURED (opgpu no-draw): no VideoOut exception; ShellUI passes `InitializeGraphics` (26.2 s),
`PreloadSystemTexture` and `InitializeBeforeRendering`, and is still relaunched (34 deletions).
