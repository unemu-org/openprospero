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
