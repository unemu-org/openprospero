# OpenProspero Loop — T4 game loop without graphics

The title portion of `op-gjz.3`, on `t4/loop-title`. This ordinary foreground
homebrew title exercises pad, audio, equeue timers, SaveData and memory for
90 seconds at 60 Hz, then exits with status 0. It has no rendering or VideoOut.
Only failure of the first log write returns status 1; subsystem errors continue
through the loop and cleanup.

| Field | Value |
| --- | --- |
| TITLE_ID | `TMPS10071` |
| Content label | `OPLOOPTITLE00000` (16 characters) |
| CONTENT_ID | `IV0000-TMPS10071_00-OPLOOPTITLE00000` |
| TITLE | `OpenProspero Loop` |
| CATEGORY / APP_TYPE | `gd` / integer `1` |
| DISP_LOCATION_1 / DISP_LOCATION_2 | integer `0` / integer `0`, four bytes each |

## Build and verify outside the repository

Follow `../menu_title`'s C-only kit build and directory packaging approach.
Run from this worktree's root in **bash**. All binaries, SDK private modules
and package artifacts stay outside the repository (ADR-016).

```bash
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="${OO_PS4_TOOLCHAIN:-$HOME/.local/opt/openorbis}"
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"
export LOOP_TITLE_OBJ=/private/tmp/claude-501/loop-title-build

python3 -B tests/titles/loop_title/test_runtime.py
python3 -B -m unittest discover -s tests/orbis -p 'test_*title_package.py' -v
python3 -B tools/no_sony_keys.py
cmake -S tests/titles/loop_title -B "$LOOP_TITLE_OBJ" \
  -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
  -DORBIS_COMPAT_DIR="$ORBIS_COMPAT_DIR"
cmake --build "$LOOP_TITLE_OBJ" -j4
python3 -B tests/titles/loop_title/verify.py "$LOOP_TITLE_OBJ"
find "$LOOP_TITLE_OBJ/pkg-stage" -type f -print
```

CMake refuses an in-repository build and forces `PS4_BUILD_PKG=OFF`, even if
explicitly enabled. The default build creates `loop_title`, `loop_title.oelf`,
`eboot.bin`, a generated 512x512 icon and this **`--title-app` directory**:

```text
/private/tmp/claude-501/loop-title-build/pkg-stage/
  eboot.bin
  sce_sys/param.sfo
  sce_sys/icon0.png
  sce_sys/keystone
  sce_module/libc.prx
  sce_module/libSceFios2.prx
```

`package_adapter.py` uses the shared stage-only adapter, discarding the kit
recipe's entire signing tail and adding the same display metadata as menu_title.
It generates the same OpenProspero-owned 96-byte keystone from the staged GP4's
32-character ASCII passcode using SHA-256. It contains no Sony secrets and a
console rejects it. This build stages a directory; it never generates a signed
package. Any separate console-package build must use the kit outside this repository.

`verify.py` checks the actual staged SFO identity and integer/string types,
keystone contents and regular-file status, icon dimensions, eboot consistency,
and module inventory. It checks the OELF's exact NID/provider import allowlist;
unknown imports, VideoOut, networking, `/data/` paths and generic abort reporters
fail verification. LibcInternal imports are exactly `malloc`, `free` and
compiler-generated `memset`. File imports are exactly the four direct libkernel
calls used within the returned SaveData mount. The configured-flexible getter
is the single runtime-resolved export described below.

## Deploy to the VM through the original Shell

Use the established original-home image and its normal
`tests/orbis/syscore_explore.py ... run` arguments, adding:

```bash
--launch mini --title-app /private/tmp/claude-501/loop-title-build/pkg-stage
```

Use a fresh run label and allow more than 90 seconds **after the title starts**.
Supply `--title-app` on every run: `system_ex` is disposable and is not saved by
`--save-baseline`. As with menu_title, a baseline must exclude `system_ex`
(`da0x5.crypt`); the runner refuses other baseline provider sets. The runner
reads TITLE_ID from the SFO and installs under `/app/TMPS10071/` before mini
mounts the image as `/system_ex`. An existing title ID is refused.

Register the title through the original DbRecovery/AppDb update flow before
saving a post-setup baseline, or run that original flow after staging. Merely
staging a new directory on a resumed baseline does not register it. Select
**OpenProspero Loop** in the original home row, or Library fallback, and press X.
Directly executing the eboot does not test the original Shell launch path.
See menu_title's README and the runner's `--help` for existing image and input
options. No frame presentation is expected from this title.

Search the existing VM captures:

```bash
rg 'loop:' "$LOOP_RUN_DIR/klog.txt" "$LOOP_RUN_DIR/trace.txt"
```

The log channel is `sceKernelDebugOutText(0, completed_text)`, exactly as in
menu_title. No separate logger initialization API exists here; the first write
is the logger check. Subsequent log-write failures do not stop the title.
Every line begins `loop:`. Initialization/cleanup calls use `second=0`;
per-second rows have `second=1` through `second=90`, followed by `exit rc=0x00000000`.
This build and host tests do not establish successful VM/service behavior.

## Workload and log contract

`rc` is the last return, `calls` the number of operations, `failures` the failure
count and `error` the last failing return in that reporting interval. Returns
and error codes use eight hex digits; named values use sixteen hex digits.
A later successful frame does not erase an earlier frame's failure count/error.
Skipped setup-dependent work keeps the setup error with zero frame calls.
Title-local validation/allocation failures use `0xffffffff` and a name ending
in `_local` (or explicitly mentioning local/error); this is not a Sony error.
Save/direct rows repeat their initial result each second without reinitializing.

For example, an authored host fixture produces:

```text
loop: second=3 pad rc=0x00000000 calls=60 failures=1 error=0x80020016 connected=0x0000000000000001 buttons=0x0000000000000000 changes=0x0000000000000003 valid=0x0000000000000001
loop: second=3 audio rc=0x00000000 calls=60 failures=0 error=0x00000000
loop: second=3 timers rc=0x8002003c calls=60 failures=0 error=0x00000000 events=0x0000000000000001 max_overrun_us=0x0000000000000000 skipped=0x0000000000000000
```

- **Pad:** initialize UserService and pad once, obtain the initial user, open
  once and read state each frame. `connected` and `buttons` retain the last
  successful sample; `valid` means at least one successful sample. `changes`
  counts changes of connection/buttons against the previous successful state;
  the first sample establishes the baseline. Failed reads do not consume output.
- **Audio:** initialize/open once, main port, system user `0xff`, index 0,
  256 sample frames, S16 stereo, 48 kHz. Each loop frame submits one generated
  1 kHz sine block, amplitude 4096, with phase carried between blocks. A small
  quarter-wave table avoids libm. This is one 256-frame API exercise per game
  frame, not a continuously filled 48,000-sample-per-second audio stream.
- **Timers:** create one equeue and add one periodic 1-second timer. Poll with
  an actual zero timeout pointer each frame. Expected no-event timeout
  `0x8002003c` remains visible as `rc` but is not a workload failure. Sum timer
  expiration counts from `event.data`, including coalesced expirations; an
  error event retains `fflags`. Polling occurs before the frame's sleep, so an
  expiration at a reporting boundary can appear in the following row.
- **Pacing:** deadlines are `start + floor(frame * 1,000,000 / 60)` from
  `sceKernelGetProcessTime`, with `sceKernelUsleep` only for remaining time.
  Early/interrupted sleeps retry the same deadline. `max_overrun_us` is the
  maximum lateness against that frame's deadline, including work and sleep;
  elapsed slots after a stall are skipped and counted, preventing a catch-up
  burst. Time is checked again after reporting. Delayed second rows are emitted
  in order, including the final row if reporting itself crosses 90 seconds.
- **Save:** initialize once, mount/create `OPLOOP` for the initial user with
  `RDWR | CREATE2`, 96 blocks. Retry `RDWR | CREATE` only for `0x809f0008`,
  using menu_title's documented old-SDK compatibility behavior. Read an eight-byte
  little-endian unsigned counter at `<returned mount>/counter.bin`; ENOENT alone
  starts at zero. Reject malformed/truncated/oversized reads and overflow.
  Write old+1 using native Orbis `RDWR | CREAT` (`0x202`), mode `0444`, the
  successful fallback documented by menu_title. Exactly eight bytes replace a
  valid existing counter. Log every file/close/unmount result. `new` is set only
  after a full write and successful close; unmount errors remain failures.
  Always attempt unmount after a successful mount, including malformed paths.
  No fallback directory or libc/errno file calls.
- **Direct memory:** query available direct size, configured flexible size and
  available flexible size once; all three queries are expected to succeed, and
  their values are logged. TITLE configured flexible size is 448 MiB (MEASURED);
  available follows the live ledger (S5). Allocate 2 MiB, type 3,
  alignment 2 MiB; map CPU read/write, fill/check every word with an indexed
  pattern, log physical offset and VA. Unmap and release at exit, including
  release after mapping failure. No GPU permissions or graphics API.
- **Flexible memory:** once per reported second, `malloc` 8 MiB, write/read a
  byte at a 4 KiB stride, covering every VM page and every Orbis 16 KiB page,
  then `free`. Volatile accesses prevent
  optimization of the touches. A NULL allocation is logged as a local failure;
  the loop continues. Heap allocation comes from the original LibcInternal PRX
  initialized by the loader. The narrow startup adapter bypasses musl startup
  and returns through libkernel `_exit`, following lnc_kick.

## ABI decisions and evidence

The installed kit's OpenOrbis headers and orbis-compat overlay supply the pad,
SaveData, audio, direct-map, clock and equeue declarations. The following
uncertainties were resolved locally, without reading a retail kernel. Addresses
are module-relative virtual addresses in **decrypted PS4 11.00 userspace**, under
`system/common/lib/`. Only derived ABI facts are recorded here; no Sony bytes,
disassembly or private SDK files are included.

| API / module / address | Decision |
| --- | --- |
| `sceKernelAvailableDirectMemorySize`, libkernel `+0x18fa0` | The installed header incorrectly declares its last two arguments as integers. The implementation preserves RCX/R8 as output pointers and writes 8 bytes to each on success at `+0x19015..+0x19027`. Use `(off_t start, off_t end, size_t alignment, off_t *offset, size_t *size) -> int32_t`. |
| `sceKernelAvailableFlexibleMemorySize`, libkernel `+0x19070` | The header incorrectly declares an integer argument. The implementation preserves RDI, requests an 8-byte sysctl reply and stores 8 bytes through the caller pointer at `+0x190df`. Use `(size_t *) -> int32_t`; no reading output after an error. |
| `sceKernelConfiguredFlexibleMemorySize`, libkernel `+0x19120` | Missing from the installed header and link stub. The implementation likewise preserves RDI, requests 8 bytes and stores through it at `+0x19172`. Use `(size_t *) -> int32_t`, resolving exactly this name with `sceKernelDlsym` on libkernel handle `0x2001` (the existing dynlib oracle's libkernel handle). Resolve failure or NULL is logged; other queries continue. No kit/stub changes. Export NID `n1-v6FgU7MQ` checked with the repository's name-to-NID oracle. |
| `sceKernelAddTimerEvent`, libkernel `+0x1af10` | Kit signature confirmed: 64-bit queue, signed 32-bit ID, unsigned 32-bit microseconds, opaque pointer. Converts usec to milliseconds; sets timer filter -7 and EV_ADD, without EV_ONESHOT. Use 1,000,000 us for a periodic timer. |
| `sceKernelWaitEqueue`, libkernel `+0x1acf0` | Reads a 4-byte timeout through R8; NULL takes an indefinite wait. Zero events writes count 0 and returns `0x8002003c` at `+0x1adc2`. Use a fresh zero timeout each frame. |
| `malloc` / `free`, LibcInternal `+0x28d60` / `+0x28d70` | SDK module headers contain void placeholders. Use standard `<stdlib.h>` signatures and explicitly link `SceLibcInternal` before static libc. Userspace entries forward the argument/return to allocator function pointers. The OELF verifier confirms both imports bind to this provider. No custom heap or uninitialized musl allocator. |
| `_exit`, libkernel `+0x28b0` | Use the established lnc_kick declaration `_Noreturn void _exit(int)`. Keep the SDK crt1 loader ABI/process parameters, then call `_exit(main())`. |

`abi.h` renames only the two bad SDK declarations during inclusion, then supplies
the corrected pointer signatures. It leaves the installed kit and compat tree
unchanged. The SaveData CREATE retry reuses menu_title's existing READ evidence
in `../menu_title/services_1100.h` and its README.

## Host validation

`test_runtime.py` compiles the production C sources with minimal host mocks,
ASan and UBSan. Its 39 scenarios cover 5,400 frames over 90 virtual seconds,
sine samples against an independent `sin` oracle, block continuity, bounded log
formatting, transient/permanent frame errors, failed setup without retries,
interrupted sleeps, overruns and coalesced timers, final-report stalls, memory
query errors, missing/NULL runtime exports, page touches, save creation and
existing counters, corrupt/overflow counters, failed/short I/O, malformed mount
paths and partial-initialization cleanup. There are no real sleeps or loaded
firmware modules. `tests/orbis/test_loop_title_package.py` inherits menu_title's
seven stage/keystone tests and adds SFO identity/type and import-policy checks.
These host checks are available through the same unittest discovery as the menu
package checks.
