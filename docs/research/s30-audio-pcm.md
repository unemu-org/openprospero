# S30: original AudioOut PCM through native FreeBSD sound

MEASURED: 2026-11-02, op-gjz.4, worktree `openprospero-s30`, branch `spike/s30`,
base `9bef02c2`. No Beads mutation, commit, console experiment, architecture/ADR
edit, FreeBSD-source edit or retail-kernel inspection was performed. The prototype
is branch-only reference material. Only this research note is proposed for merge.

## Question and evidence conventions

ASSUMED hypothesis: the original 11.00 audiod can feed the existing FreeBSD
sound(4) stack and QEMU's stock Intel HDA codec, with a small personality adapter
and no additional process, mixer, audio protocol or runtime component (ADR-010).
The experiment must distinguish successful AudioOut submissions from actual PCM
at a sink, and sample-rate correctness from full timing/latency equivalence.

READ locators in this note refer exclusively to these decrypted **userspace**
modules under `~/ps4-abi-store/ps4/firmware/11.00/`:

| Alias | Module |
| --- | --- |
| A | `system/common/lib/libSceAudioOut.sprx` |
| D | `system/sys/orbis_audiod.elf` |

READ address convention: `A+offset` and `D+offset` are ELF virtual addresses
relative to the first PT_LOAD. For audiod's usual fixed mapping, add `0x400000`
to D offsets (for example D+0x1c87a corresponds to 0x41c87a). Import identities
were resolved from the modules' dynamic symbol/relocation tables and OrbAtlas's
`external/ps4libdoc/known-names.json`. Annotated analysis remains outside git in
`/private/tmp/op-s30/`; no instruction listings or module contents are included here.

MEASURED means a host check, repository inventory, or VM observation, explicitly
identified below. ASSUMED marks a policy, interpretation, proposed change or an
unmeasured property. READ identifies original userspace behavior with module and
address; it does not establish the hidden retail driver's implementation.

## READ: title to daemon

| Class | Operation and evidence |
| --- | --- |
| READ | `sceAudioOutInit` A+0xd40 initializes Mbus (A+0xe27), creates the process control shm (A+0xe34), connects to `SceSysAudioSystemIpc` (A+0x4688..0x46f8), registers the process (A+0xe58) and requests its event flag (A+0xe68). The client opens `sceAudioOutMix%x`, with the PID formatted in hex, at A+0xe79..0xe9e. |
| READ | The control object name is `/shm_<decimal-pid>_C`, constructed at A+0x3f9e..0x3ff4. The requested logical size is 0xf28 at A+0x3ff9; A+0x3eec truncates it and A+0x3f1e maps it shared/read-write. The library advances its row base by 0x20 at A+0x401e. Audiod opens/maps the same control object at D+0xf7b0..0xf885, also advancing by 0x20. |
| READ | Port open enters A+0x420 -> A+0x440. Its service setup creates a per-port PCM shm object at A+0x3a84, followed by the service request at A+0x3a96. A+0x4080..0x4101 constructs `/shm_<decimal-pid>_<decimal-port>_A` and allocates/maps **0x10000 bytes**. D+0xf9a0..0xfa16 constructs the matching name and maps it through D+0xf2e0; D+0xf32c..0xf34f uses fstat length and MAP_SHARED with read/write protection. D+0xf379 unlinks the name after mapping. |
| READ | Control-plane IPMI uses methods 0x12340000 (A+0x7101), 0x1234000f (A+0x7911), 0x12340001 (A+0x7184) and 0x12340002 (A+0x7204) during the initialization/open path. The first two marshal a PID in a 4-byte input and a 4-byte result (A+0x70d0..0x7110, A+0x78e0..0x7920). Port setup uses the original service; the prototype supplies no service replies. |
| READ | `sceAudioOutOutput` A+0xb80 validates the handle, serializes on the library mutex and calls A+0x3cf0 at A+0xc46. A+0x3d38 tests the pending word in the shared control row; a nonzero word returns 0x80260002 (busy). |
| READ | On availability, A+0x3e1d..0x3e2a copies `configured-frame-count * bytes-per-frame` bytes into the mapped PCM buffer. A+0x3e53..0x3e71 publishes the pending token and returns the configured frame count. There is **no per-block IPMI sample payload** on this reached path. The client-side token is an availability marker, not a pointer the kernel must follow. |
| READ | Busy submissions release the mutex and wait on the process event flag, bit `1 << port`, mode 0x21, no timeout at A+0xca0..0xcbd. They retry A+0x3cf0 at A+0xcd8. A+0xcc6/A+0xd0a update the process-time field after the wait. The daemon creates the matching flag at D+0x106fa..0x1072a, records it at D+0x1075f, and signals consumed-port bits at D+0x5a89..0x5a96. |

READ: the control row stride is **0x250 bytes**: A+0x3d26 multiplies the port by
0x94 and accesses the result with scale 4; D+0xf5b0 computes the same index.
The following is a deliberately partial layout, sufficient to locate the PCM
handoff, not a complete ABI struct definition:

| Class | Offset from `control_mapping + 0x20 + port * 0x250` | Meaning and evidence |
| --- | --- | --- |
| READ | +0x00 | Pending token, published as a qword by A+0x3e5d; availability is tested as a signed word at A+0x3d38. Audiod tests the shared pending state at D+0x27e2. |
| READ | +0x08 | Format value copied at open by A+0x3b1a; consumed at D+0x2775 and D+0x29f9. |
| READ | +0x0c | Eight floating-point volume values, produced by A+0x3d66..0x3d84 and loaded by D+0x2a08. |
| READ | +0x40 | Process-time value written after a waited submission at A+0xd0a. |
| READ | +0x60 | Submitted frame count, written by A+0x3d58 and read at D+0x2a49. |
| READ | +0x90 | Operation/state word, set to 3 by the single-output path A+0x3da5 and inspected by D+0x2728. The multi-output path uses 4 (A+0x1d19). |

ASSUMED: the pending token should be treated as opaque. Sharing an address-shaped
value does not authorize translating the title's address in a kernel adapter;
audiod already owns a separate mapping of the PCM object. Retail cache ordering,
the complete row layout and every format/channel permutation need a separate
contract review before implementation.

MEASURED repository inventory: `sce_shm.c` already rounds Sony POSIX shm backing
to 16 KiB. The earlier failure when a 0xf28 control object's later channel row
crossed a native 4 KiB backing page is documented in
[t2-ajm-boot.md](t2-ajm-boot.md). S30 does not add another shared-memory transport.

## READ: daemon to the final kernel interface

READ: D+0x168c0..0x168e7 assigns the built-in unit numbers: analog 1, SPDIF 2,
HDMI **0**. This path does not discover HDMI by matching a QEMU codec description.
D+0x16900 does inspect `dev.pcm.%d.%desc` for a different device-discovery path;
it is not a reason to fake Sony PCI or codec names for the built-in HDMI route.

READ: D+0x147ae..0x147e1 opens the analog `/dev/aout%d` with flags 5
(write-only/nonblocking); SPDIF setup does likewise at D+0x149a0..0x149d2.
HDMI setup D+0x14af0..0x14d7b opens `/dev/aout0` with flags **1** at D+0x14cb3
(write-only, without O_NONBLOCK), then uses the OSS PCM controls below. The
separate `/dev/hdmi` and `/dev/av_control` AV nodes are not the PCM write sink
in this path.

| Class | Full request | Payload and audiod callsite |
| --- | --- | --- |
| READ | 0xc004500a | SETFRAGMENT, in/out i32; HDMI D+0x14cd9. Default LPCM/48 kHz/8-channel selection is 0x2000d: two fragments, requested exponent 13 (8192 bytes), from D+0x14c44..0x14c75 and table D+0x97290. |
| READ | 0x40045004 | GETBLKSIZE, output i32, D+0x14cf8. The query result is separate from format selection. |
| READ | 0xc0045005 | SETFMT, in/out i32, D+0x14d12. Default uncompressed selection **0x1000** (D+0x14bac) matches FreeBSD AFMT_S32_LE. Alternative branches select 0x10, 0x400 or 0x800 at D+0x14b73..0x14be1; those modes are outside this probe. |
| READ | 0xc0045002 | SPEED, in/out i32, D+0x14d2d. Default **48000**, set at D+0x14b24. Other branches select 44100 or configured rates (D+0x14b34..0x14ba2). |
| READ | 0xc0045006 | CHANNELS, in/out i32, D+0x14d47. Default HDMI **8**, set at D+0x14bb6; SPDIF default 2 at D+0x148eb. |
| READ | 0xc004505c | Sony UPDATE_TICK_PARAMS, in/out i32 initialized to -1, D+0x14d51..0x14d71. Error is logged at D+0x14dd5, then execution still publishes the fd at D+0x14d7b. No tick payload beyond that word is established here. |
| READ | 0xc048501c | OSS SYNCGROUP, in/out **72 bytes**: i32 group id +0, i32 mode +4, 16 reserved i32s. D+0x1503e..0x1507f initializes id 0/mode 2 (output) and passes the same group to HDMI then SPDIF. |
| READ | 0x8004501d | OSS SYNCSTART, input i32 group id, D+0x150c4..0x150d0. |
| READ | 0x20005000 | OSS RESET, no payload, D+0x15315..0x1533a. |
| READ | 0x4010500c | OSS GETOSPACE, output 16 bytes: four i32s (fragments, total fragments, fragment bytes, available bytes). D+0x1d20..0x1d41 queries space during the silence/prefill path; D+0x1d7e..0x1d88 writes the reported available byte count. |
| READ | 0x80085062 | Sony SETCONTROL, input pair of i32s. D+0x15234..0x1524e sends selector 4/value 5 (SYNC_SETSYNC); D+0x152bb..0x152c8 sends selector 5/value 0 (SYNC_START). Other selectors include 0/value at D+0x15141..0x15156 and 2/value at D+0x151a3..0x151ec. This is not the OSS SYNCSTART request above. |

MEASURED source comparison: native FreeBSD `sys/sys/soundcard.h` agrees with
the standard command identities, payload sizes and 0x1000 AFMT_S32_LE. Native
`sys/dev/sound/pcm/dsp.c` handles the standard controls, including native
format/channel conversion and OSS sync groups. Sony requests 0x505c and 0x5062
have no equivalent dispatch here and remain errors in this spike.

READ: the HDMI writer is D+0x1010 (`SceAoutWriteAll`, created at D+0x59f..0x5bd).
The normal UMD-dispatcher startup also reaches this creation block via
D+0x5d9..0x5fb -> D+0x596. It is not exclusive to diagnostic mode.
D+0x17ed calls the original mixing routine at D+0x1e20; that routine scans the
process/port state (D+0x2705..0x2a79), consumes PCM and signals the client flag
(D+0x5a96). The writer passes its HDMI buffer and byte count to ordinary
`write` at **D+0x16e6**, using the fd stored by D+0x14d7b. The SPDIF write
immediately precedes it at D+0x16d2 when enabled.

READ: the writer uses rotating buffer indices at D+0x176e..0x17e5. On a failed
write it sleeps **0x14d5 microseconds** (5333) at D+0x1764..0x1769. Suspend and
configuration use pthread conditions (D+0x1098..0x10c3). The explicit suspended
timing path uses process-time/usleep at D+0x1680..0x1699. These are separate
from the normal write-only HDMI open. The userspace READ does not reveal the
retail driver's interrupt implementation; no retail kernel was inspected.

ASSUMED interpretation: the normal PCM clock comes from bounded blocking writes
to the output device; the event flag is buffer-consumption notification to the
client, not proof that a sample has already left the DAC. The fallback 5333 us
sleep must not become a host-audio clock or an unconditional synthetic completion.

READ call chain, with asynchronous handoffs shown explicitly:

```text
title: sceAudioOutInit/Open
  A+d40 / A+420 -> IPMI SceSysAudioSystemIpc + control/PCM shm + named EVF
title: sceAudioOutOutput A+b80 -> A+3cf0 -> PCM copy A+3e2a -> publish A+3e5d
  [busy: A+cbd waits EVF, then retries A+cd8]
audiod: writer D+1010 -> mixer D+1e20 -> consume shared PCM -> EVF D+5a96
  -> next mixed output buffer -> write(D+16e6) on /dev/aout0
  [fd configured by OSS ioctls D+14cd9..D+14d47]
spike VM: Orbis open adapter -> native /dev/dsp0 descriptor
  -> unchanged native write/ioctl -> sound(4) feeders/buffers -> snd_hda
  -> QEMU intel-hda + hda-output -> wav audiodev
```

ASSUMED: the last two lines are the prototype mapping, not a statement about
retail hardware. A successful AudioOut return is acceptance into the userspace
handoff, not a host playback receipt.

## MEASURED: VM inventory before the prototype

| Class | Location | Existing behavior |
| --- | --- | --- |
| MEASURED | `kernel/sys/compat/orbis/orbis_sysent.c`, entries 4/5 | Native `sys_write`/`sys_open`; no audio path adapter. |
| MEASURED | `kernel/sys/compat/sce/sce_dmem.c:sys_orbis_ioctl` | Specific dmem/file/network adapters; other commands go to native `sys_ioctl`. Standard OSS commands need no ioctl-number translation. |
| MEASURED | `kernel/sys/compat/sce/sce_av.c`, `sce_av.h` | Headless `/dev/hdmi`, `/dev/av_control`, `/dev/mbus_av`; bounded control/query/event behavior, no PCM write sink. Unknown controls fail ENOTTY. |
| MEASURED | `kernel/sys/compat/orbis/dev/`, `contracts/orbis/devices.toml` | AJM boot/codec refusal and graphics/video devices; **no aout device or PCM contract record**. Existing HDMI and AV-control records do not describe `/dev/aout0`. |
| MEASURED | `sce_ipmi.c`, `sce_evf.c`, `sce_shm.c` | Original daemon/client IPC, named event flags and shm already run; no replacement AudioOut server. |
| MEASURED | `kernel/conf/OPENPROSPERO` -> native GENERIC | Includes `sound` and `snd_hda`. The image actually used here also contains `/boot/kernel/sound.ko` and `/boot/kernel/snd_hda.ko`. |
| MEASURED | `tools/qemu/run.sh`, `tests/orbis/syscore_explore.py` | No audio device/backend by default. Runner boots an existing image and optionally installs replacement orbis.ko into a private overlay before boot, because Sony exec needs the module preloaded. |
| MEASURED | `tests/titles/loop_title/main.c`, `runtime.h`, README; [T4 report](t4-loop-title.md) | S16 stereo 48000 Hz, 256 frames per output; one phase-continuous 1 kHz block (amplitude 4096) per game frame. Earlier VM return 256 establishes acceptance only. This workload is intentionally underfilled: at 60 calls/s it supplies 15360 frames/s, not 48000. |

## ASSUMED: branch-only prototype

ASSUMED policy: `sce_audio_spike.c`, wired into the Orbis open slot in sysvec
initialization, is disabled unless prison0 sets `kern.sce.s30_audio=1`. It maps
only the literal write-only `/dev/aout0` open to `/dev/dsp0`, preserving caller
credentials, jail, flags and native descriptor lifetime through `kern_openat`.
It rejects create/truncate/append and non-write-only access for that mapping.
Native callers and the original syscall sources are unchanged. It does not
create a data relay or follow a title's shared-memory pointers.

ASSUMED policy: formats, channel counts, rates, sync groups, buffers and every
PCM write are handled by the existing native descriptor. HDMI's default S32/8
stream can use sound(4)'s existing conversion to the stereo HDA sink. Analog,
SPDIF, USB, compressed passthrough, capture and Sony's extra controls are not
fabricated. This is a single-sink experiment, not the production device topology.

ASSUMED runner policy: `--s30-audio wav` adds stock `intel-hda` and
`hda-output,audiodev=s30audio`. WAV output is explicitly fixed to S16/stereo/
48000 Hz at `<run>/audio.wav`. `--s30-audio coreaudio` is the optional audible
backend; it was not used for acceptance. The runner refuses an in-repository
capture destination. `syscore_guest.sh` checks `/dev/dsp0`, loads `snd_hda` if
needed from the image's existing module directory, exposes `dsp*` only in this
disposable jail devfs mount, enables the spike and records native sound state.

MEASURED host validation: all **77** current personality translation units
compiled with the existing FreeBSD kernel flags/headers and linked into
a private build directory. Host-built `ctfconvert`/`ctfmerge` supply
the CTF metadata used by the runner's DTrace program. This used read-only FreeBSD
source/object headers; it did not run the kernel build or patch installation.

MEASURED host validation: 63 `test_syscore*.py` tests and six
`test_s24_nodraw.py` tests pass; shell syntax and `git diff --check` pass.
The WAV analyzer correctly accepts an authored sparse 1000 Hz sine (measuring
1000 Hz) and rejects authored silence and 440 Hz. The existing staged loop
title passes `tests/titles/loop_title/verify.py` against the README's package
contract. No full gate was run.

## MEASURED: VM experiment and capture

MEASURED environment: FreeBSD source `03d26200a59`; runner image
`/Volumes/Dane/orbkit-dev/obj/s27home4/image/openprospero.qcow2`; baseline
`/Volumes/Dane/orbkit-dev/private/baselines/home-menu3`; QEMU 11.1.2 vhost build,
TCG, 8 CPUs, 4 GiB. The existing opgpu backend/module from the T4 run supplies
graphics/service timing; it is not an audio runtime. QEMU HDA/audio are stock
devices/backends within that build.

MEASURED: `loop1` stopped before Sony startup because the first private module
lacked CTF definitions required by the existing DTrace program (`struct
ipmi_request`). HDA nevertheless attached as `hdac0`, `hdacc0`, `hdaa0`, `pcm0`.
The resulting 44-byte WAV has no PCM and is not a title-output result.

MEASURED: `loop2` uses the rebuilt module with CTF. Its setup records native
`pcm0` as `Generic (0x1af40012) (Analog Line-out)`, vchan S16LE stereo at
48000 Hz, conversion enabled (`bitperfect=0`). Both original HDMI opens reached
the adapter. The launch helper reached the requested 620-second point, but
UserService had no logged-in foreground user (`GetInitialUser=0x80940004`);
the helper exited 4 before calling LNC. This is a missing login setup in the
first S30 command, not an AudioOut result.

MEASURED timing observation: `loop2/results.log:448` samples audiod's
`SceAoutWriteAll` thread sleeping in native
`chn_write -> dsp_io_ops -> dsp_write -> devfs_write_f -> sys_write`.
This directly establishes native sound-buffer backpressure for that VM run;
it does not measure the retail interrupt period or physical playback latency.

MEASURED interface observation: `loop2/trace.txt:39108` records audiod opening
`/dev/aout0` as fd 16. The subsequent Sony 0xc004505c and 0x80085062 controls
return native **EINVAL** (:39109/:39111), without losing the output descriptor.
The missing SPDIF fd causes EBADF on its SYNCGROUP (:39112). There is no
recorded error for HDMI's standard format/rate/channels or SYNCSTART requests.
The negative launch run therefore still exercises a real native output channel.

MEASURED capture limitation: `loop2/audio.wav` is 155503496 bytes, but retains
zero RIFF/data lengths after QEMU exit. Its canonical 44-byte header specifies
PCM S16LE/stereo/48000 Hz and its remaining extent consists of complete frames.
The analyzer's explicit `--recover-to` option reconstructs only those two length
fields in a **new private file**, preserving the original capture and identical
PCM. `loop2/audio-recovered.wav` measures 809.9138125 seconds, peak 598, 42118
nonzero channel samples and no matching 1 kHz windows. This is not a loop-title
result because the title was never launched. The recovery assay also verifies
unchanged PCM, a 1000 Hz authored signal, unchanged input and overwrite refusal.

MEASURED correction: the successful T4 `loop2` capture's `iso/s24.conf` and
`pad-script-plan.json` include a login/navigation script starting with attach
at 60 s, PS presses at 130/170 s and Cross/Left navigation before launch.
The short T4 research note does not spell out that entire setup. S30 `loop3`
replays that exact script with the same test pad module, including its four
in-title button presses, and waits 800 seconds as that capture did. It still
uses `home-menu3`, `--launch-title TMPS10071 --launch-at 620` and the verified
loop-title stage. Result and timing limits are recorded below.

MEASURED launch result: `loop3/console.log:5162..5164` again reports
`GetInitialUser=0x80940004`, user -1 and requester exit 4. No `loop:` output
was observed at that point. Replaying the saved T4 script did not reproduce
its logged-in state in this run. The experiment therefore **does not establish
loop-title PCM, pitch, or end-to-end timing**, regardless of a valid WAV format
header. The native descriptor route and backpressure observations stand
independently of this launch failure.

MEASURED login diagnostics: all 31 `loop3/pad-script` steps completed with
rc 0; `pad-start` was uptime 41.206 s (T4's saved run: 38.875 s). These times
are relative script offsets, while LNC's 620 s is absolute guest uptime.
The corrected run's terminal reaches `UserSelectScene`, `SenAccountConfirmScene`,
`SenWebViewScene2`, then returns to `SenAccountConfirmScene` without reaching
the logged-in content area before launch. This narrows the reproduction gap
to original UI/login progress, not a failure to execute the authored pad script.

MEASURED WAV check: after QEMU exited, `loop3/audio.wav` has the
same unfinalized-header issue. Its private recovered copy
`loop3/audio-recovered.wav` measures **48000 Hz, stereo, S16 PCM, 44084440
frames / 918.425833333 seconds**, peak 1785 and 423695 nonzero channel samples.
The checker finds **zero matching 1 kHz windows**, exits **1**, and does not
report an estimated tone frequency. `/private/tmp/op-s30/wav-loop3-final.json` holds
the analysis. This duration covers the whole device capture, including setup
and diagnostics; it is not a 918-second title or a 90-second tone.

MEASURED prototype status: compile/link, HDA attachment, native OSS descriptor,
native write backpressure and a nonzero device capture are demonstrated.
Original loop-title PCM format fidelity, pitch, sustained rate, latency and
drift are **unverified** because the launch precondition failed. The S30
prototype is not an accepted implementation of op-gjz.2. No new runtime
component was added, and plan B was not selected on this evidence.

MEASURED runner result: both observation runs exit 1 for the failed development
launch requester; `loop3/lnc-kick-status.json` records exit_status 4 and
complete=false. No `loop:` line appears in its klog, terminal or trace exports.
QEMU exited after guest poweroff. The existing jail shutdown reached its
90-second rc.shutdown watchdog before disk sync/poweroff; this was not a clean
service-shutdown acceptance test. Private captures remain in
`/private/tmp/op-s30/vm/runs/{loop1,loop2,loop3}`.

ASSUMED disposition: keep the native-sound hypothesis open. The title-launch
precondition must be restored before accepting either native sound or plan B
as the complete AudioOut implementation. The cause of the missing login was
not isolated: enabling a sink and native backpressure may change boot/input
timing or expose a service dependency. Compare otherwise identical audio-off
and audio-on runs before declaring it unrelated. Do not infer a PCM-device
failure, or merge the prototype, from this failed launch/nonzero capture alone.

MEASURED reproduction command (existing verified title stage built as in its
README; all generated/staged firmware and WAV files stay outside the repository):

```sh
MAKEOBJDIRPREFIX=/private/tmp/op-s30/obj PYTHONDONTWRITEBYTECODE=1 \
python3 -B tests/orbis/syscore_explore.py --private-lock \
  --out /private/tmp/op-s30/vm run --label loop3 \
  --image /Volumes/Dane/orbkit-dev/obj/s27home4/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s27home4/image/retail \
  --baseline /Volumes/Dane/orbkit-dev/private/baselines/home-menu3 \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/op-s30/module/orbis.ko --launch mini \
  --launch-title TMPS10071 --launch-at 620 \
  --lnc-kick /Volumes/Dane/orbkit-dev/obj/lnc-kick/eboot.bin \
  --title-app /private/tmp/claude-501/loop-title-build/pkg-stage --wait 800 \
  --opgpu-draws --opgpu-module /Volumes/Dane/orbkit-dev/obj/t4-loop1/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t4-loop1/opgpu-live \
  --s30-audio wav \
  --pad-module /Volumes/Dane/orbkit-dev/obj/s27home3/s24_pad_test.ko \
  --pad-script '60:attach,130:press:ps,132:release:ps,170:press:ps,172:release:ps,210:press:cross,211:release:cross,240:press:cross,241:release:cross,270:press:cross,271:release:cross,320:press:left,321:release:left,325:press:cross,326:release:cross,380:press:left,381:release:left,385:press:cross,386:release:cross,440:press:left,441:release:left,445:press:cross,446:release:cross,610:press:down,613:release:down,630:press:cross,633:release:cross,650:press:up,653:release:up,670:press:cross,672:release:cross'
python3 -B tests/orbis/s30_wav_check.py \
  /private/tmp/op-s30/vm/runs/loop3/audio.wav
# Only if QEMU leaves the canonical header's two lengths zero:
python3 -B tests/orbis/s30_wav_check.py \
  /private/tmp/op-s30/vm/runs/loop3/audio.wav \
  --recover-to /private/tmp/op-s30/vm/runs/loop3/audio-recovered.wav
```

ASSUMED reproduction policy: use a fresh label for another run; the existing
runner removes its label's old directory. Absolute paths above identify the
actual local inputs, not repository dependencies or portable defaults.

## MEASURED: supervisor run with the title launched (2026-11-02)

The supervisor repeated the experiment with the launch recipe from
`t4-loop-title.md` (baseline `home-menu3`, LNC request for TMPS10071 at 620 s,
pad script ending before the launch) and `--s30-audio wav`, using this branch's
`orbis.ko` built by `tools/check.sh kernel`. The title logged
`sceUserServiceGetInitialUser rc=0`, `sceAudioOutOpen` handle 0x20000007 and
every `sceAudioOutOutput` returning 256, so the earlier `0x80940004` failures
came from the replayed launch conditions, not from the audio path.

QEMU again left the WAV header lengths at zero; `s30_wav_check.py --recover-to`
rebuilt a private copy: 48000 Hz, stereo, S16, 858.38 s. Over 560 to 800 s of
the capture the checker found **a 1000 Hz tone with 0.9998 of the fitted energy
at 1 kHz**, RMS 1239, in 4107 windows of 256 frames between 566.4 s and 655.7 s,
the title's lifetime offset by the guest boot time. The original audiod therefore
delivers the title's PCM through `/dev/aout0` to native sound(4) and QEMU's
stock Intel HDA. The hypothesis holds.

The tone is sparse (about 22 s of signal in an 89 s window) because the loop
title writes one 256-sample buffer per 60 Hz frame, about a third of 48 kHz real
time, and the frame rate under TCG is below 60. A continuously fed stream needs a
dedicated audio thread, as games use; the follow-up's continuous PCM probe
measures that case. Per-frame `sceAudioOutOutput` call counts dropped to 10 to 16
in the first seconds, which suggests native blocking backpressure reaches the
title; the follow-up measures it against the guest clock.

## ASSUMED: timing criteria and limits

ASSUMED acceptance: correlate title logs/launch with nonzero WAV PCM, a local
1 kHz spectral fit, a 48000 Hz stereo S16 header, and a bounded output envelope.
`s30_wav_check.py` scans 256-frame channel windows and reports fitted sinusoidal
energy, best local frequency, RMS, peak, first/last matches and file duration.
Its RMS >= 8 and fitted-energy >= 0.8 thresholds are experiment choices.
A positive fit alone cannot identify the producer or prove end-to-end latency.

READ arithmetic: a 256-frame quantum at D+0x2874/D+0x59b6 with 48000 Hz at
D+0x14b24 is 5.333 ms; S32/8 at D+0x14bac/D+0x14bb6 makes it 8192 bytes.
The default fragment request D+0x14c66 consequently asks for two such fragments
(10.667 ms of PCM capacity), before native sound and host backend buffering.
These are requested sizes and derived durations, not measured DAC latency.

ASSUMED: do not stretch each loop-title block to fill a 16.667 ms game frame;
that would lower pitch to roughly 320 Hz. Preserve the 48 kHz sample clock and
allow silence/underrun between its sparse submissions. A continuously filled
title must instead submit approximately 187.5 such blocks/s. TCG scheduling,
sound(4) conversion and QEMU's host audio clock introduce separate timing
effects; native HDA attachment and a correct header alone cannot validate them.

## ASSUMED: proposed chapter 07 amendment (supervisor applies)

ASSUMED adoption condition: the following proposed amendments are provisional
until the original-title tone and continuous-stream timing checks pass.

ASSUMED proposed text: "AudioOut remains the original userspace service. Titles
exchange PCM with audiod through the original POSIX shm/event-flag contract;
the personality does not add another mixer or audio service. Audiod's PCM
device interface uses OSS format, rate, channels, buffering, synchronization
and write operations. Prefer native sound(4)/snd_hda for the VM's QEMU Intel
HDA sink. Adapt the Sony device name/topology and only those additional controls
whose semantics have evidence. Successful output means actual queued PCM;
missing sinks and unsupported compressed/device-control operations are explicit
errors. Contract records must distinguish accepted client buffers, queued
native frames and hardware/host playback progress. S30 is a prototype, not
the hardened implementation of this contract."

## ASSUMED: proposed chapter 09 amendment (supervisor applies)

ASSUMED proposed text: "Audio does not require a second runtime alongside opgpu
when native sound(4) provides the output sink. The default VM experiment uses
stock QEMU intel-hda/hda-output with a WAV backend for objective checks and
CoreAudio for optional listening. Preserve the device sample clock independently
of game frame pacing; use existing kernel sound buffering and completion
mechanisms. Do not infer audio presentation timing from graphics fences or
AudioOut acceptance returns. Extending the existing opgpu transport to carry
PCM is a fallback requiring a measured reason that native sound cannot cover
the output contract."

## ASSUMED: follow-up implementation bead text (not filed)

ASSUMED proposed title: "Route original audiod PCM to native sound(4), with
reviewed topology, format and timing contracts". Parent: op-gjz; discovery:
op-gjz.4; implementation follow-up to the existing host-audio work op-gjz.2.

ASSUMED proposed description: "Use S30's branch prototype and research note as
evidence, not production code. Add OrbAtlas locators and contracts for aout
opens, OSS controls, Sony extra-control refusals and lifecycle. Replace the
literal-path/sysvec spike hook with the reviewed personality device mapping,
including dup/fork/exec/last-close, jail/devfs isolation, Capsicum and missing
sink behavior. Specify channel order and downmix policy; admit only tested PCM
formats/rates. Derive client availability from real consumption and preserve
native blocking/backpressure. Do not add another process or mixer. Review
the S30 findings before deciding whether 0x505c/0x5062 require implementation."

ASSUMED first validation dependency: reproduce a logged-in foreground user on
the `home-menu3` setup before the 620-second LNC request. S30's exact replay
failed that precondition twice. Use an audio-off/audio-on comparison to isolate
the cause, including original ShellUI's load/AudioOut workers and actual pad
delivery times; do not replace it with a fabricated UserService reply or
synthetic audio tone.

ASSUMED proposed acceptance: "Original audiod and unmodified loop_title reach
stock QEMU HDA; private WAV proves 1 kHz and correct format/rate without stretching
game frames. Add a continuously filled authored PCM probe and measure queue
depth, blocked-write durations, drift, underruns, stop/reopen, and latency
against the same guest monotonic clock. Validate native and Sony isolation,
partial writes/signals, missing audio backend, malformed ioctl identities,
unsupported compressed passthrough and multichannel channel order. Keep the
default runner unchanged unless audio is explicitly enabled; use appropriate
focused gates and independent review. No retail-kernel inspection."

## ASSUMED: plan B if the native-sound hypothesis fails

ASSUMED fallback: first localize failure to PCM availability, OSS negotiation,
HDA progress or clocking; an absent title launch or failed DTrace setup is not
evidence against sound(4). Prefer a bounded in-kernel personality adaptation
of a demonstrated mismatch before introducing another boundary.

ASSUMED fallback if native sound cannot represent the required timing contract:
extend the **existing** opgpu vhost-user transport and opgpu process with a
versioned PCM stream capability. Specify stream creation (integer/float format,
endianness, rate, channels/order), bounded shared-ring ownership, frame sequence,
guest timestamps, consumption acknowledgments, underrun/overrun, stop/drain and
reset. Completion must represent consumed frames, not packet receipt; bound
buffers and propagate disconnect/error. Keep PCM processing off graphics locks
and retain one clock-domain conversion at the host sink. Reuse the transport
and process; do not create an audiod proxy process or a second socket/protocol.

ASSUMED cost: plan B needs a justified protocol amendment, host audio backend,
clock/latency tests and a new implementation bead under T4 with
`discovered-from:op-gjz.4`; it does not follow merely from the absence of
virtio-sound in FreeBSD. No such bead or protocol change was made in S30.

## 2026-11-02: production device mapping (op-gjz.5)

READ: this review used only decrypted `orbis_audiod.elf@11.00` userspace
(the D-relative address convention above), including the private annotated
analysis at `/private/tmp/op-s30/audiod.annotated`. No retail kernel was read.
All new ABI facts are recorded with callsites in `contracts/orbis/devices.toml`.
The built-in assignment and HDMI evidence above stand. The complete open
inventory adds paths omitted by the single-sink prototype:

| Class | Node/selection | Open flags and locator | Production policy |
| --- | --- | --- | --- |
| READ | Built-in HDMI unit 0 | `O_WRONLY` (1), D+0x14cb3 | ASSUMED resolve to native default `/dev/dsp`. |
| READ | Built-in analog unit 1 | `O_WRONLY\|O_NONBLOCK` (5), D+0x147ce..0x147e1 | ASSUMED absent; no second analog endpoint invented. |
| READ | Built-in SPDIF unit 2 | `O_WRONLY\|O_NONBLOCK` (5), D+0x14995..0x149d2 | ASSUMED absent; no duplicate HDMI mix/passthrough endpoint. |
| READ | Discovered USB output unit, not a new fixed built-in number | D+0x14e00 takes the unit, formats `/dev/aout%d` at +0x14e27 and opens `O_WRONLY` (1) at +0x14e6d | ASSUMED absent. Discovery scans `dev.pcm.0..15.%desc` at +0x16960..+0x16a5e. |
| READ | USB input device selected by a nonzero low byte | D+0x24d8e..+0x24d9f, `/dev/aout%d` at +0x24da9, `O_RDONLY\|O_NONBLOCK` (4) at +0x24dc2..+0x24dcb | ASSUMED absent; no capture producer. The upper bound is the selected byte, not a claim that all 255 units exist. |

READ: USB output uses SETFRAGMENT/GETBLKSIZE/READ_BITS, conditional SETFMT,
READ_RATE/SPEED/CHANNELS at D+0x14e93..+0x14f6e. USB input queries channels,
rate and bits at +0x24de3/+0x24dfd/+0x24ec9, sets format/fragment/cooked mode
at +0x24f03/+0x24f31/+0x24f56, queries block size at +0x24f70, then enables
input with SETTRIGGER at +0x24fca. These are OSS identities. USB control
helpers also use Sony 68-byte GETDEVICECONTROL/SETDEVICECONTROL envelopes:
D+0x13d41..+0x13d61 resolves the discovered output fd stored by +0x14f78;
+0x140a6 sends 0xc044505d, +0x13e5e sends 0x8044505e. Startup additionally
issues 0xc0085063 on the analog fd: +0x468 opens analog, +0x46d calls
+0x30560, +0x30587..+0x30593 sends selector7/value0 and +0x305a9 tests a
returned bit. No successful driver semantics are inferred from these envelopes.
Those nodes are absent, so these controls cannot silently succeed on HDMI.

ASSUMED mapping design: `sce_audio.c` joins the personality module's existing
load/unload lifecycle. Other Sony devices (`dmem`, AJM, AV control) register
cdevs and expose them through ruleset 100; there is no general pathname
translator to extend. Audio instead uses FreeBSD's existing **dev_clone**
mechanism, already used by native `/dev/dsp`. On a devfs lookup of the exact
root device name `aout0`, the callback requires the Sony sysvec and the exact
`sony` jail, then invokes the existing native cloner with `dsp`. The target
cdev reference is transferred directly to devfs, which enforces its visibility
and permissions. No `aout` node or global symlink is created, and no sound
module dependency is imposed on personality loading. Relative `openat`,
normalized paths and symlink traversal use native namei/devfs; Capsicum has no
kernel-open bypass. Missing native clone leaves devfs to return **ENOENT**,
with one dedicated diagnostic per process image. Hidden targets and access
failures retain native errors.

MEASURED native source review: pinned FreeBSD
`sys/dev/sound/pcm/dsp.c:dsp_clone` returns a held default-unit cdev;
`sys/fs/devfs/devfs_vnops.c:devfs_lookupx` consumes that reference, selects the
returned device's own dirent and checks whiteout/prison visibility. It does
not install a dirent for the requested alias. Each later `aout0` lookup must
pass the personality/jail gate again. Native `devfs_open` and sound cdevpriv
own the resulting descriptor. Dup, fork, exec, close-on-exec, final close,
blocking writes, signals, poll, native OSS negotiation and buffer backpressure
therefore stay with sound(4); no personality file operations or PCM copies
are retained by the descriptor. Unload drains the eventhandler; descriptors
surviving native exec hold native sound operations only.

ASSUMED ioctl policy: the existing `sys_orbis_ioctl` native fallback is still
called exactly once with the original fd, request and user pointer. It now
observes failures of the two full READ HDMI Sony requests, 0xc004505c and
0x80085062. The pinned native driver refuses them (S30 MEASURED EINVAL);
there is no guessed reply, tick clock or synthetic sync. Only EINVAL/ENOTTY
get the dedicated diagnostic, atomically once per process image and request.
EBADF, EFAULT and capability failures retain their native results without
misleading unsupported messages. No second fd lookup or shared
`sce_unsupported` budget is used. All standard OSS controls pass unchanged.
The logger resets with the existing fresh Sony process state on fork/exec.

ASSUMED runner policy: `--audio wav|coreaudio` is opt-in, off by default.
It adds stock `intel-hda`/`hda-output` and an explicit S16 stereo 48000 Hz
QEMU audiodev. WAV goes to `<run>/audio.wav`; canonical/symlink-resolved
in-repository destinations are refused. The guest loads `snd_hda`, checks
for a real native device and unhides `dsp*` in its Sony devfs mount. Ruleset
100 carries the same visibility for new images. There is no spike sysctl,
no sysvec slot mutation and no `/dev/dsp0` literal in the mapping. The
`wav_check.py` port retains private non-overwriting header recovery and
sparse 1 kHz analysis; review added finite-interval and truncated-extent
refusals. Its unit fixtures are authored waveforms only.

MEASURED host validation: the production mapping callback runs under
ASan/UBSan with host eventhandler/devfs doubles (exact paths, recursive native
clone, credential/sysvec/prison isolation, missing sink/retry, native exec,
held cdev reference transfer, registration failure/drain and per-image ioctl
logging). Native-header syntax and both new guest probes compile. The real
ioctl dispatcher is exercised with original pointer/full command forwarding,
including sign extension and one native invocation. Module preload rollback
includes failed audio registration. The selectable guest `audio` smoke group
requires no native sound device, checks repeated Sony opens and relative
openat return ENOENT, checks unmapped analog/SPDIF, and runs native isolation
probes in prison0 and the Sony jail. A WAV capture is optional and is not a
CI gate requirement.

MEASURED validation limitation: `MAKEOBJDIRPREFIX=/private/tmp/op-gjz5-check
PYTHONDONTWRITEBYTECODE=1 tools/check.sh kernel` stopped in **pins**, before
build. The pin verifier's temporary-index `git apply --cached` needs temporary
backing files in the read-only FreeBSD checkout; the sandbox returned
`Operation not permitted` for systrace-abi-header,
macos-libsysdecode-mktables, umtx-copyops and in6-oaliasreq. The checkout was
not modified. A separate private build using existing read-only FreeBSD
object/generated headers compiled and linked all **77 personality C files**
with the existing kernel warning flags and CTF conversion/merge, producing
`/private/tmp/op-gjz5/module/orbis.ko`. This does not substitute for the
supervisor's kernel/full gate.

ASSUMED reproduction: the production VM run reuses the supervisor's saved
login-only pad plan (last release at 613 s, no in-title navigation), inputs
and 620 s LNC request. Use a fresh label before repeating; the runner replaces
its label's directory. All artifacts below are private.

```sh
MAKEOBJDIRPREFIX=/private/tmp/op-gjz5/obj python3 -B tests/orbis/syscore_explore.py \
  --private-lock \
  --out /private/tmp/op-gjz5/vm \
  run \
  --label loop1 \
  --image /Volumes/Dane/orbkit-dev/obj/s27home4/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s27home4/image/retail \
  --baseline /Volumes/Dane/orbkit-dev/private/baselines/home-menu3 \
  --firmware /Users/mikolajmikolajczyk/ps4-abi-store/ps4/firmware/11.00 \
  --module /private/tmp/op-gjz5/module/orbis.ko \
  --launch mini \
  --launch-title TMPS10071 \
  --launch-at 620 \
  --lnc-kick /Volumes/Dane/orbkit-dev/obj/lnc-kick/eboot.bin \
  --title-app /private/tmp/claude-501/loop-title-build/pkg-stage \
  --wait 800 \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/s30-audio1/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/s30-audio1/opgpu-live \
  --opgpu-frames /private/tmp/op-gjz5/frames \
  --opgpu-frame-interval-ms 5000 \
  --audio wav \
  --pad-module /Volumes/Dane/orbkit-dev/obj/s27home3/s24_pad_test.ko \
  --pad-script 60:attach,130:press:ps,132:release:ps,170:press:ps,172:release:ps,210:press:cross,211:release:cross,240:press:cross,241:release:cross,270:press:cross,271:release:cross,320:press:left,321:release:left,325:press:cross,326:release:cross,380:press:left,381:release:left,385:press:cross,386:release:cross,440:press:left,441:release:left,445:press:cross,446:release:cross,610:press:down,613:release:down
python3 -B tests/orbis/wav_check.py \
  /private/tmp/op-gjz5/vm/runs/loop1/audio.wav \
  --recover-to /private/tmp/op-gjz5/vm/runs/loop1/audio-recovered.wav
```

### MEASURED production validation results

MEASURED host results: **173 tests passed** across `test_audio`,
`test_wav_check`, `test_file_allocate`, `test_sce_preload`, `test_dmem`,
`test_emuldata`, `test_fork`, `test_gc_boot`, `test_syscore*.py`, `test_run`,
`test_selection` and `test_s24_nodraw`. After adding the maintained optional
sink probes, the affected audio/runner/selection suites passed again (52
checks; the final audio-only run passed 5). `python3 tools/contracts/contracts.py check`, shell syntax and `git diff --check`
passed. The kernel check limitation above remains; no full gate was run.

MEASURED VM: `/private/tmp/op-gjz5/vm/runs/loop1` booted the production
77-unit private module and the supervisor's exact login-only pad sequence.
Setup records default `pcm0`, S16LE stereo vchans at 48000, conversion enabled.
`trace.txt:43820` records original audiod's blocking `/dev/aout0` open as fd16;
`:43840/:43842` record the two known Sony ioctls returning EINVAL (22).
`console.log` contains one dedicated diagnostic for each identity for that
process. `final.txt` (also `results.log:448`) samples `SceAoutWriteAll` in
`chn_write -> dsp_io_ops -> dsp_write -> devfs_write_f -> sys_write`:
native buffer backpressure reaches the original writer through the cloner.

MEASURED launch limitation: the development requester again found no initial
user, `0x80940004`, and exited 4 before title launch (`lnc_kick.txt`). All
25 login-script steps applied, but that alone did not establish a logged-in
user. The runner correctly reports failure. This run **does not establish
production loop-title PCM or pitch**. The supervisor's earlier positive
prototype measurement remains evidence for the native sound path, not a
replacement positive result for this run. Shutdown waited for Sony jail
teardown, then powered off normally.

MEASURED WAV: direct checking returned 2 because QEMU again left the canonical
RIFF/data lengths at zero. Explicit recovery to the new private
`audio-recovered.wav` preserved the source and PCM. The checker returned 1:
**838.3314375 seconds, 48000 Hz, stereo S16, peak 598, 42118 nonzero channel
samples, zero matching 1 kHz windows**. This negative title result agrees
with the failed launch and is not an audio acceptance pass.

MEASURED focused guest checks: separate disposable boots of the prepared
module overlay ran the maintained probes without original service startup.
Without HDA, `audio_missing.c` passed initial/repeated opens, relative openat
and absent analog/SPDIF; the missing-sink diagnostic appeared exactly once.
`audio_native.c` passed in prison0 and in the Sony jail. With stock HDA,
`audio_sink.c` and `audio_sink_native.c` passed direct/relative opens, dup2,
OSS GETBLKSIZE after closing the original fd, fork inheritance, child close
without releasing the parent's file, Sony-to-native exec with the descriptor
retained, native alias refusal after that exec, and native final close.
Native alias refusal also passed in prison0 and the Sony jail while HDA was
present. Logs are `/private/tmp/op-gjz5/smoke/{console,sink-console}.log`;
the real gate's `dmem_ok` parser accepted every corresponding probe/rc pair.
The optional sink test is selected in the same `audio` group when `dsp0`
exists; otherwise that group requires the missing-sink checks. Neither path
requires a WAV capture or an original firmware service.

ASSUMED remaining validation: the supervisor must rerun the kernel/full gate
outside this sandbox, and repeat the title capture with an established
foreground user. CoreAudio listening, continuous-stream drift/latency and
multichannel retail ordering remain unmeasured; no claims about them are
added by the production mapping.

## MEASURED: production mapping with the title launched (supervisor, 2026-11-02)

After op-gjz.5's production aout0 mapping (branch t4/audio-out at 8cab6ea1, merged as 173c4662) the
supervisor ran the T4 loop title with `--audio wav` on baseline `home-menu3`, LNC request at 620 s,
pad script ending before the launch (run `audio3`). The title logged `sceUserServiceGetInitialUser
rc=0`, `sceAudioOutOpen` handle 0x20000007 and `exit rc=0x00000000`. `wav_check.py` on the recovered
capture (48000 Hz, stereo, S16) found a 1000 Hz tone with 0.9998 of the fitted energy at 1 kHz in
766 windows of 256 frames between 570.7 s and 660.4 s, inside the title's lifetime. The original
audiod therefore delivers title PCM through the production mapping. One earlier run of the same
recipe (`audio1`) stayed at the 'Create a User' screen and never launched the title (bead
op-c1b.27); an audio-off control on the same branch logged in normally.
