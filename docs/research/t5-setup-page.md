# T5 controller setup — op-xe1.12

2026-10-27, round 9 based on supervisor commit `bbf0046`.
The supervisor reports 14 setup GPU checks passing on Metal for round 8.

**Current status: the execution root cause is OPEN, not fixed.** This round
establishes the fault/timeout/reset sequence, checks the descriptor units
against the userspace caller, and adds admission observations and regressions.
It does not change execution, synthesize a missing fence, extend an IB, or
accept the truncated NOP. Both modules were rebuilt from the current tree;
there is no new kernel execution change in this round. Earlier round statuses
below describe their respective implementations, not a successful live result.

## Round 9: the Hp3d wait and the post-reset display

Source: `/private/tmp/t5-setup-r8-s24/runs/setup-r8`, build `bbf0046`, and
`/private/tmp/t5-setup-r8-s24/frames`.

**MEASURED / READ userspace:** the compositor helper at module offset `0xa6c0`
sets a two-million-microsecond timeout and calls its kevent wrapper at `0xa715`
using the queue stored at module-global offset `0x570f8`. A negative result
takes the `Hp3d time out` path, then the reset routine at `0xa7c0`.
The only interrupt-enabled (`int_sel=2`) EOP in submit 524 is in **root 11**.
The root-5 packet fault prevents that packet, its label and the completion
interrupt from executing. No retail kernel was inspected.

| Guest time, ms | Observed action |
| ---: | --- |
| 195041 | Submit 523 completes; GRAPHICS filter -14 / ident `0x41` is delivered |
| 195051 | Submit 524 begins export/transport |
| 218070 | Submit 524 retires with BadPacket after 23,018,568 us; no completion interrupt |
| 220072 | The compositor leaves its wait and invokes its diagnostic path |
| 220073–220075 | Reset path: unsupported GC `0xc0088111`, exception/client requests, GC reopen and `SceSubmitDoneSystem` recreation |
| 220092 | Ordinary flip of index 0 |
| 220094–246820 | Valid submit 525 executes, including queued setup work |
| 246821 | GRAPHICS `0x41` is delivered again |
| 246841 | Ordinary flip of index 1; saved **frame 32**, the setup page |
| Following submits | Three-root compositor clears and alternating ordinary flips |

There is a 2,002-ms gap from fault retirement to the diagnostic/reset path,
with **no GRAPHICS delivery between 195041 and 246821**. `deci.txt` contains
exactly one `Hp3d time out 0x8002003c` and one reset message, in that order.
Together with the userspace wait and the captured interrupt packet, this
supports the withheld-fence/interrupt explanation. DECI itself has no timestamp;
the reset time above is the correlated syscall sequence, not a DECI timestamp.
The numeric queue descriptor and the exact delivered kevent payload are not
retained in this run. The old registration observer incorrectly selected
`GnmCompositor` instead of the actual `GnmCompositor.elf`; it now observes
bounded Orbis registrations without a process-name filter.

**Frame 32 is after the fault and after reset entry**, not a pre-fault frame.
Its file time is `05:32:10.629507`; the fault capture is `05:31:41.848772`.
This corrects any interpretation based solely on the consecutive frame numbers.
The context continues to execute and present; 525 can still draw the page.
After its queued work is exhausted, the original compositor sends its clear
program. This is a single reset followed by black rendering, not another reset
loop or a dead host context. The captures do not establish the application-side
ownership transition that prevents new UI work from replacing those clears.

The registered ctx-2 / VideoOut-1 addresses remain `0xff2008000` (index 0)
and `0xff2800000` (index 1). There are 3,185 retained ordinary flips after
the fault, split 1,593 / 1,592 between those indices. Their metadata-only join
is `/private/tmp/t5-setup-r9-flips-after-fault.csv`. Frames 33..409 split
193 / 184 between indices 0 / 1, and every one has zero nonzero RGB bytes.
The 47 scanout errors in this run all concern **ctx 1 / VideoOut 0**, the
separate AV buffers; none is a ctx-2 post-fault export loss.

## Round 9: descriptor units and the complete longer stream

**READ userspace:** the `libSceGnmDriver_sys.sprx` descriptor builder at
`0x8c0` takes bits 2..21 of each caller-supplied DCB byte size, puts that
20-bit **dword count** in the fourth descriptor word, and uses bits 32..39
of the address. Its helper at `0x4cf0` passes queue, descriptor count and
the descriptor-table pointer to `0xc0108102`. This agrees with our
`orbis_gc_submit` layout and `gc.c` copyin/masks. `gc_exec.c` passes the
sanitized count unchanged to protocol SUBMIT. The runtime multiplies by four
once when acquiring bytes. No plus-one size convention was found.

The new private CPU regression uses the complete `draw-textures-04.opgpdump`
for submit 524, not just the short fault file:

- Root 5 names `0x1000100900`, **670 dwords**, kind 0. Its bytes equal both
  the admission and consumed fault copies and end in the same truncated NOP.
- Reading **1330 dwords at that same address from the pre-execution MAP dump**
  yields a complete stream with completion packets beyond byte 2680. Thus the
  longer generation was already present before execution; retrying the same
  670-dword fetch would not supply a missing body within the submitted extent.
- Its bytes 2612..2679 equal the next complete same-address admission. The
  later CPU changes visible in the short prefix affect relocation/timestamp
  fields, not that tail. Prior runtime label-write provenance does not identify
  a writer of the replacement tail.
- R8's other long root, root 8, is at **`0x1000000500`**, not the fault address.
  R7 really did contain both lengths at the same address in one batch; these
  two observations must not be conflated.
- All twelve roots are kind 0 and contain no indirect calls or chains. There
  is no captured in-stream size-patching packet explaining this boundary.

This is evidence of a descriptor/content generation mismatch, not proof of
the particular writer or ownership defect. The run lacks the **raw descriptor
table at ioctl entry** and a **CPU-view tail before export**. Consequently it
does not distinguish a stale table already supplied by userspace from a change
while awaiting admission, or a CPU-view/exported-page disagreement. It also
does not establish a legitimate submitted-root size-patching contract. The
runtime owns root descriptors by value; GPU writes to future root commands
through aliases are covered separately. No guessed larger extent is used.

[AMD's gfx7 emitter](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/amd/amdgpu/gfx_v7_0.c#L2124)
uses `length_dw`; its ring padding uses the header-only count-`0x3fff` NOP.
The local mesa-ps4 `src/gallium/winsys/amdgpu/drm/amdgpu_cs.cpp:353–379`
also distinguishes ordinary NOP bodies from that header-only padding encoding.
These conventions do not establish permission to overrun an IB with an
ordinary count-zero NOP. **NOP-past-end remains OPEN**, with the console probe
specified below; malformed packets remain rejected.

## Round 9: observations added at the missing boundary

`--opgpu-capture-admission-tails` is an opt-in S24 observer, with no kernel
PM4 fetch/decoder or execution-policy change. It records:

- The raw descriptor table at `graphics_ioctl` entry, **before graphics_lock**,
  including the original high/address and size/control padding bits.
- Each validated IB's last 64 CPU-readable bytes at `ib-admit`, **after the
  production descriptor copy and before pinning/MAP/host execution**.

Both records share pid/tid/entry sequence and retain guest milliseconds.
They enter the existing `gpu-captures.json` schema as `gc_descriptors` and
`gc_tail`, with explicit capture-stage metadata. Truncated/dropped reads stay
incomplete. A CPU-PROT_NONE tail can fault this observer; it never broadens
permissions or changes execution. Per-CPU reservations cap the sum at 8,192
tables of at most 4,096 bytes and 32,768 tails of at most 64 bytes. A hot CPU
can exhaust its share early; the budget aggregates and DTrace errors remain
part of the evidence. The doubled table/tail budgets leave room for submit
524 even if all compositor work stays on one of the run's eight CPUs.

This is preparation for locating the defect, **not a black-screen fix**. The
next comparison is entry-table size/control → admitted size/CPU tail → host
admission/consumed bytes. A complete longer stream must not be substituted
for an older submitted extent. The authored default regression checks precisely
that refusal and then recovery on a subsequent correctly sized submission.

### Round 9 validation and commands

- Runtime CPU suite: **111 passed**; the new R8 private evidence test also passes.
- Observer/parser/composition/launcher suite: **30 passed**. This checks the
  opt-in wiring, stage identities, capture bounds, incomplete dumps and composed
  DTrace pointer types. Guest DTrace/CTF compilation of the new observer and a
  live Metal rerun are still required; host composition is not that validation.
- Both modules: **63 C translation units**, compile/link PASS, outputs under
  `/private/tmp/t5-setup-r9-build`. The build uses the same installed FreeBSD
  cross-toolchain/generated headers and private build procedure as round 8.
- No GPU execution assertion changed. No Sony bytes/binaries/disassembly were
  added to git; no architecture/ADR, pins, patches or FreeBSD source was edited.
  No commit or bead closure; Beads storage remains unavailable through its lock.

```bash
python3 /private/tmp/t5-setup-r9-build/build_modules.py
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
PYTHONPATH=tests/orbis python3 -m unittest \
  test_gpu_capture test_gpu_ipc_trace test_syscore_trace test_s24_nodraw
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
OPGPU_SETUP_R8_DIR=/private/tmp/t5-setup-r8-s24/runs/setup-r8/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r8_descriptor_extent_and_withheld_interrupt -- --ignored --exact --nocapture

# Metal:
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --nocapture

MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r9-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r9-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r9 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r9-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

## Round 8 implementation record

2026-10-27, `t5/setup-page`, round 8 based on supervisor commit `97a5caf`.
The supervisor reports all 19 setup GPU checks passing on Metal for round 7.
Private captures, shaders, images and binaries remain outside git. No commit,
bead closure, architecture/ADR edit, pins, build patches or FreeBSD source edit.

**Status:** implemented the closed-status query that caused false compositor
resets, retained exports after confirmed recoverable packet faults, and shared
all six protocol error constants between guest C and host Rust. Host regressions,
private CPU evidence checks, contracts and both module builds pass. The
strengthened GPU recovery/scanout check and live S24 need a Metal rerun. The
ordinary NOP remains strictly rejected; its hardware overrun question remains
OPEN. The new captures establish a stale short descriptor applied to a complete
longer command generation, without identifying the individual CPU writer.

## Round 8: what the display actually shows

Source: `/private/tmp/t5-setup-r7-s24/runs/setup-r7`, build `97a5caf`, with
frames under `/private/tmp/t5-setup-r7-s24/frames`. These observations correct
the earlier attribution of the reset loop solely to the submit ioctl's errno.

**MEASURED:** `console.log` contains no reset messages, but **`deci.txt` contains
3,765** `GnmCompositor Reset Sequence Start` messages and 3,764 `Game Close
detected` messages. The output channels must be checked separately. Repeated
`/dev/gc` reopening, `SceSubmitDoneSystem` recreation and the same status-query
failure already occur at about 15 seconds, before the truncated submit.

Registered compositor output, ctx 2 / VideoOut 1:

| Index | VA | Pitch | Format | Display tiling |
| --- | --- | ---: | --- | ---: |
| 0, alias 8 | `0xff2008000` | 1920 | BGRA8 sRGB | 1 |
| 1, alias 9 | `0xff2800000` | 1920 | BGRA8 sRGB | 1 |

There are 3,123 retained trace flip records after the fault: 1,562 name index 0
and 1,561 name index 1. Every corresponding retained flip-context record has
`eop=0`; submit 485 itself has `flip_token=0`. These are ordinary flips with
no dependency on the faulted submit. An exhaustive metadata-only join is saved
privately as `/private/tmp/t5-setup-r8-flips-after-fault.csv`.

The crucial sequence is:

| Guest time, ms | Action | Outcome |
| ---: | --- | --- |
| 187909 | Flip index 1 after submit 484 | Visible setup work |
| 212531 | Submit 485 faults at root 5 | ERROR; no SubmitComplete |
| 212550 | GC retirement of 485 | Old round-7 path revokes all exports |
| 214570 | Ordinary flip index 0 | Presenter records ctx-2 `BadAddress: unmapped` |
| 232668 | Submit 486 completes | Another complete UI batch executes |
| 232687 | Ordinary flip index 1 | **Frame 37**, the setup page |
| 232819 onward | Submit 487 and subsequent compositor clears | Later saved frames are black |

Frame 37's file time is about **20 seconds after** the fault files. It is not
an image proving only pre-fault rendering. The valid submit 486 targets
`0xff2800000`, the registered index-1 buffer, with tile index 10. Submit 484
also uses an offscreen tile-14 target at `0x1080a00000`, then samples it into
index 1. The private clear-program CPU regression derives the captured driver
clear, verifies black RGB exports and checks its target address and tile
addresses against the registered scanout layout. It finds no target/display
tiling disagreement.

All 773 retained submit descriptor records for submits 487 through 1259 have
exactly the three-root sizes `(144, 1024, 880)`, the compositor-clear shape.
The backend's final counters show the dominant original clear shader class
and 3,599 executed draws, including 49 textured draws. Eleven intermediate
summaries after the error repeat the same cumulative 285 executed draws and
485 submissions; they are not eleven batches of new rendering. For saved
frames 38..436, 357 name index 0 and 42 name index 1; every one has zero RGB
nonzero-count. The supported explanation is ongoing reset clears, not an
uncompleted flip dependency or a permanently dead runtime context. The
withheld submit-485 suffix was not needed to render and flip the subsequent
complete setup batch. No replacement label or completion is justified.

## Round 8: false closed-client status is the reset trigger

**READ, userspace only:** the 11.00 `libSceGnmDriver_sys.sprx` export
`sceGnmSysIsGameClosed` (local orbdata name `hwzBUHtAZeE`, entry `0x35d0`)
calls the helper at `0x5490`. That helper submits **`0xc0048115`** with a
four-byte output. It copies the result to its caller only if ioctl succeeds.
The export ignores the helper's success result and returns its local output
word. On ioctl failure that word is unwritten. The compositor calls this
export at module offset `0xa731`; a nonzero result enters the `Game Close
detected` / reset path. No Sony kernel was read and no code bytes or
disassembly have been added to this repository.

**MEASURED:** our exact query returns ENOTTY repeatedly, starting at guest
15023 ms, leaving that wrapper without its required output. This is an
independent defect preceding submit 485. The previous round's errno correction
could not fix it. The host regression poisons the output, then exercises the
production ioctl to verify a complete four-byte open-status reply, canary
preservation, quarantine status, interrupt propagation and owner isolation.
The authored guest boot probe also checks the reply and an invalid pointer.

**IMPLEMENTED / ASSUMED virtual-client lifecycle:** the existing single virtual
GC client reports open while its address space retains execution authority,
including after a recoverable BadPacket. It reports closed after the address
space is quarantined. The query uses the address-space gate and changes no
fences, buffers or GPU state. This supplies meaningful status rather than
leaving the output untouched. Cross-title closure notifications are outside
the existing per-address-space virtual-client model; this is not a claim to
have measured the retail system-wide client lifecycle. The name/envelope are
READ facts, while that virtual lifecycle remains explicitly ASSUMED in the
contract. No process-name or shader-identity execution policy was added.

## Round 8: fault retirement and shared errors

The review of `gc_exec.c` confirms a round-7 defect: it converted the errno only
**after** revoking every export. The runtime had explicitly retired execution,
so that revocation was unnecessary and made the first ordinary post-fault
scanout fail. `gc_retire_submit` now classifies the matched error before deciding
to revoke. A confirmed recoverable BadPacket releases `gpu_busy` but retains
the same export objects, confirmed MAP extents and page holds. Subsequent valid
submits reuse them. A real VM revoke still unmaps and releases them exactly
once. Unmatched/malformed errors, BadAddress, transport errors, timeouts and
failed cleanup retain the existing revoke/quarantine path. The host test runs
the production retirement helper and checks those references, holds, MAP-send
counts and the subsequent legitimate revoke.

There is also a cancellation distinction: removing a failed submit's pending
flip token is successful **cleanup**, without sending FLIP or FLIP_DONE.
`orbis_dce_finish(..., false)` now returns zero after that cancellation, so it
does not replace a recoverable packet fault with a new cleanup EIO. Invalid
or repeated tokens still fail; a requested presentation on an inactive output
still fails. The DCE test checks queue retirement, unchanged send/event counts,
duplicate cancellation and inactive-output failure. No flip was associated
with the fault in this particular capture.

[Protocol errors.h](../../graphics/protocol/errors.h) is the single definition
of all six v1 ERROR codes. Both C modules include it; a dependency-free Cargo
build step generates the Rust protocol constants from it. Runtime fault
encoding and guest decoding/retirement use these names. A wire-ABI test checks
that the catalogue still has the documented values. This adds no transport
message or error code.

Proposed chapter-09 amendment text: protocol-v1 ERROR values have one shared
C header; the existing host Cargo build generates its Rust constants from that
header without adding a dependency or a protocol message. This removes duplicate
wire definitions rather than adding another source of protocol knowledge.

## Round 8: what the later IB generation proves

At submit 485 admission, the 670-dword root-5 copy is **byte-identical to the
prefix** of the complete 1330-dword same-address root-11 copy. Its NOP at byte
2676 is a valid interior packet of that longer stream, but is truncated by
the earlier descriptor. The next complete same-address admission, submit 486,
has the same final 80 bytes of that short prefix. Both longer streams parse
completely and contain completion packets beyond the short descriptor's end.
The new private regression checks these facts and continued strict rejection
of the short stream.

This establishes a command-generation/descriptor mismatch already present at
admission, with a complete longer generation present in the same batch. It
rules out a general dword-count conversion error and does not support accepting
an ordinary NOP past an IB boundary. Eight earlier recorded runtime timestamp
writes overlap part of this region; **none matches admission**, and none
explains the replacement tail. The capture does not identify the individual
CPU writer's PID or instruction address. False reset/reinitialization gives
a concrete lifetime disruption to remove, but attributing this particular
CPU write to a specific reset remains an inference pending another run. No
padding exception, guessed size, packet repair or fabricated EOP was added.
The console experiment under **NOP past the IB end — OPEN** below is unchanged.
Live text quality likewise needs the new S24; no stencil enable was inferred
from inactive stencil masks.

### Round 8 validation and exact commands

- Full runtime suite: **110 passed**, GPU/private checks ignored.
- Host transport/export/GC/DCE suite: **7 passed**, with ASan/UBSan C harnesses.
- Vhost library: **26 passed**, including the shared error-code wire ABI.
- Both round-7 private CPU evidence checks pass (longer generation and black
  clear shader/scanout layout).
- Contract check passes. Both modules compile/link from **63 C translation
  units**, using the same installed cross-toolchain and generated headers as
  round 7, with all outputs under `/private/tmp/t5-setup-r8-build`.
- The GPU recovery test now also reads the registered scanout and compares its
  complete RGBA image with recovered guest target memory. Its new assertions
  require the Metal run; this sandbox cannot create a Vulkan instance.

```bash
PYTHONPATH=tests/orbis python3 -m unittest \
  test_opgpu_events test_opgpu_batch test_gc_exports test_gc_boot test_dce_exec
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/transport/vhost/Cargo.toml --lib
python3 tools/contracts/contracts.py check

OPGPU_SETUP_R7_DIR=/private/tmp/t5-setup-r7-s24/runs/setup-r7/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r7_short_descriptor_already_names_the_longer_generation \
  -- --ignored --exact
OPGPU_SETUP_R7_DIR=/private/tmp/t5-setup-r7-s24/runs/setup-r7/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r7_driver_clear_targets_registered_layout_and_outputs_black \
  -- --ignored --exact

RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_gpu_fault_then_valid_draw_and_flip_recovers -- --ignored --exact --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --nocapture
```

Fresh S24 uses both rebuilt modules. Dependency capture starts immediately,
since removing resets can change submit numbering:

```bash
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r8-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r8-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r8 --wait 600 \
  --module /private/tmp/t5-setup-r8-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r8-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r8-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0
```

Beads remains inaccessible through the shared Dolt lock permissions. No bead
was closed, and no commit, push or Dolt sync was attempted.

## Round 7: generation evidence and compositor recovery

Source: `/private/tmp/t5-setup-r5-s24/runs/setup-r5`, build `d376602`.
Frame 37 shows the setup page; subsequent frames are black.

**MEASURED:** the eight preceding same-address admission captures are complete
and parse without a terminal packet error. Submits 495, 492, 488 and 487 each
use the same 670-dword length as the faulting submit 502. The other four
preceding captures use 548 dwords. All are root kind 0, with no chain involved.
In each preceding 670-dword stream, an EOP ends exactly at dword 670. In submit
502 that epilogue has been replaced with additional shader-register setup,
ending in an ordinary COUNT=0 NOP at dword 669 whose body is outside the descriptor.
Only 21 dwords differ from the saved submit-495 stream; the replaced epilogue
starts at dword 653. This is changed buffer content, not evidence for a general
plus-one or byte-versus-dword size rule.

Admission and consumed bytes agree (FNV-1a64 `9573ab9888d67bc1`). The final
80 bytes also agree with the fault-time reread. The runtime's recorded writes
do not account for the replaced tail. Therefore this submit did not acquire a
valid tail and subsequently corrupt it with its own timestamp write. It
acquired an already mismatched buffer/length generation. These snapshots still
do not identify the producer write, distinguish unfinished construction from
recycling before acquisition, or prove that the *particular* producer descriptor
length was correct. A root fix for that ownership boundary is **OPEN**.

The ordinary capture file budget had already expired: submit 503's later
5320-byte same-address admissions have metadata but no bytes. Capture now
saves every matching descriptor from the **next two** same-address submissions
as `fault-NN-following-MMM.bin` and `fault-NN-following.jsonl`, independently of
that exhausted budget. This permits a direct comparison with the next longer
complete generation. It is bounded by the existing 16-MiB admission limit and
eight-fault limit; it never repairs or supplies execution bytes. The synthetic
capture regression checks both descriptor occurrences, the two-submission
limit, valid later tails and reset. The private round-5 regression independently
checks the preceding complete streams and continued rejection of the malformed tail.
The separate NOP-past-end hardware question and console probe below remain **OPEN**.

**MEASURED black-screen path:** `trace.txt` records submit 501 taking
27,076,944 microseconds, submit 502 taking 24,445,455 microseconds, then
`/dev/gc` submit ioctl returning errno 22 at 209199 ms. `deci.txt` subsequently
contains repeated `GnmCompositor Reset Sequence Start`, reset flags and
SubWindow error `0x802900ff`. Submit 503 succeeds; later submits execute the
compositor's simple clear. The runtime context was not dead. The guest keeps
submitting black reset output after the synchronous ioctl error.

**IMPLEMENTED:** transport RX delivers a matched execution ERROR to the owning
GC callback, once. The callback records and prints its context, submit and
fault code. GC distinguishes that confirmed execution failure from an ioctl
admission failure. A matched BadPacket still aborts execution, emits
ERROR, withholds later EOPs and SubmitComplete, cancels a submit-associated
flip and retires/revokes backing safely. Its admitted ioctl returns zero and
the context remains available. MAP errors, invalid requests, mismatched IDs,
transport loss, timeouts, BadAddress and failed cleanup retain error returns. An ERROR
arriving after terminal completion cannot change the outcome.

The admission/execution distinction is supported by the independent retail
S01 observation in [s01_gc_submit.app.expected](../../tests/experiments/s01_gc_submit.app.expected):
an unmapped IB passed the submit ioctl, then faulted asynchronously. That
measurement killed the title; it does **not** establish retail recovery from
malformed PM4. Keeping the context alive here is the explicitly requested
emulator policy, not a claim about unmeasured retail NOP or reset behaviour.
No successful GPU completion or replacement fence is manufactured. The existing
BadAddress error policy is unchanged; this change is scoped to malformed-packet
execution faults.

## Round 7: text evidence

The 28 no-output draws are not stencil-mask writes: `DB_DEPTH_CONTROL =
0x00700794` has STENCIL_ENABLE and Z_ENABLE both clear. The nonzero stencil
reference/write masks do not enable stencil, and these draws have no bound DB
target. The associated visible UI draws likewise have inactive depth/stencil,
full-screen screen scissor, unrestricted window/generic/viewport scissors, and
clip-rectangle rule `0xffff`. Implementing stencil would not affect this state.

The older full dependency captures under
`/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs` contain the text
source images. A private detile inspection confirms complete, correctly paired
sentences. They are separate R8_UNORM line textures with 48-pixel height; their
CPU vertex/fragment execution yields adjacent first/second-line rectangles,
white RGB and varying glyph alpha. The new private CPU check verifies those
properties across the saved line draws. No captured text images enter git.

The new GPU comparison executes twelve distinct captured line draws once from
their register snapshots and compares GPU pixels with interpreter samples at
each line's own coordinates. It deliberately avoids patching original IB bytes:
multiple root descriptors alias the same command storage, so patching one root
occurrence also changes the others. It detects position/texture mismatches that
the existing nonuniform-pixel and label-ordering tests cannot establish.

**OPEN:** the round-5 run did not select full texture dependency dumps, so it
has no contemporaneous vertex constants or texels for the live interleaved
frame. The old immutable captures cannot determine whether the live draw read
another resource generation during the multi-second submit or whether a GPU
lowering error caused the displacement. There is no substantiated rendering
fix for this issue yet. The GPU comparison and the delayed dependency capture
below distinguish these cases without widening draw admission.

### Round 7 validation and exact commands

Host transport, batch, export and DCE checks: five tests pass, including
ASan/UBSan C harnesses. Both changed kernel translation units and complete
`orbis.ko`/`opgpu.ko` compile and link with the installed FreeBSD cross toolchain
(63 C translation units); outputs are private under `/private/tmp/t5-setup-r7-build`.
The full runtime suite passes 110 checks, with GPU/private checks ignored.
Both new private CPU evidence checks pass. The new GPU comparison reaches
execution but cannot create Vulkan here (`ERROR_INCOMPATIBLE_DRIVER`); its
pixel assertions are unverified on Metal.

```bash
PYTHONPATH=tests/orbis python3 -m unittest \
  test_opgpu_events test_opgpu_batch test_gc_exports test_dce_exec
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml

OPGPU_SETUP_R5_DIR=/private/tmp/t5-setup-r5-s24/runs/setup-r5/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r5_generations_reject_replaced_truncated_tail \
  -- --ignored --exact

OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_text_lines_have_paired_geometry_without_stencil \
  -- --ignored --exact

RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --nocapture

OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_text_gpu_matches_cpu_line_positions_and_samples \
  -- --ignored --exact --nocapture
```

S24 must use **both rebuilt kernel modules** for the fault-admission fix:

```bash
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r7-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r7-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r7 --wait 600 \
  --module /private/tmp/t5-setup-r7-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r7-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r7-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 480
```

Beads remains unavailable in this sandbox (`openat LOCK: operation not permitted`
for the shared Dolt database). No bead was closed or exported and no git commit
or remote sync was attempted.

## BadPacket: timestamp publication into recycled command storage

**MEASURED, private captures:** this is not a missing register window or a PM4
length-decoding error. The runtime's previous timestamp occupies the next
command generation's packet header before admission. Admission and consumed
bytes agree in all three relevant captures:

| Run | Fault submit | Root length | Bad header byte offset | Admission FNV-1a-64 |
| --- | ---: | ---: | ---: | --- |
| setup-capture | 657 | 670 dwords | 2164 | `dd8ef19553e2ada5` |
| setup-provenance | 498 | 670 dwords | 2164 | `57ea2c609f0f5161` |
| setup-layouts | 548 | 1576 dwords | 2652 | `07e17c0bc0b2fa80` |

All use root VA `0x1000000500`. In the first capture the walker sees a Type0
write to register dword 1. The eight-byte timestamp spans a NOP payload at byte
2160 and the following header at 2164. That header should be public
`SET_SH_REG`, base dword `0x2c00`, offset `0x14`, four PS sampler user-data
words. The damaged high timestamp dword is not a legitimate SET register packet.
SHA-256 of that admission copy is
`d9e438e13f938bf7643252e3e79095847ef5db0dbbf90f4430531dc9bafb9adc`.

In setup-provenance, physical overlap and exact value identify submit 497's
EOP at `0x1000000d78`, destination `0x1000000d70`, width eight. Its old root is
2192 bytes, whereas submit 498's new generation is 2680 bytes. In setup-layouts,
the provenance identifies submit 546's timestamp at byte 2648 overlapping the
later header at 2652. The new fault also includes two physical MAP fragments;
the timestamp does not straddle their boundary. No register table was widened.
The already-corrupted bytes still fault; production never repairs a header.

**FOUND in the shared-RAM adapter:** `GuestRam::write` stores one volatile byte
at a time. The previous completion path used it for labels/timestamps, then
issued a release fence *after* the bytes. A guest polling a low word/nonzero
completion can observe completion before the high word is stored. It can write
the next header, which the remaining timestamp bytes then destroy. A fence
after those stores cannot make the scalar indivisible or prevent that reuse.
This is a reproducible publication defect matching the capture geometry;
end-to-end disappearance of the S24 fault remains a required measurement.

**IMPLEMENTED:**

1. Flush and wait for preceding draws, including guest colour/depth writeback.
2. For timestamp EOPs, sample the clock after that completed prefix.
3. Validate the entire label mapping before touching bytes. Pass all MAP
   fragments together through `Backing::write_release` and `CommandBacking`.
4. The real RAM adapter publishes one aligned native 32/64-bit atomic release
   store. Adjacent physical/host fragments are checked for contiguity. No
   timestamp byte is written after that publication, LABEL or SubmitComplete.
   Subsequent owned-root patching is private bookkeeping, not another RAM store.

Serialized replay backings retain their ordinary synchronous writes. Existing
ordered alias writes into pending command roots still work. Labels, timestamps,
interrupt selectors and malformed-stream faults have not been suppressed.

The two private regressions now include a positive immediate-recycle case and
a deterministic negative control modeling the old low-word/high-word store.
Their test-only counterfactual reconstructs the independently proved public
header; no captured bytes enter git. A 100,000-iteration real `GuestRam`
producer/publisher test checks the old timestamp cannot overwrite a recycled
header and that completed work is visible through release/acquire publication.
An ignored GPU test checks timestamp sampling sees completed target writeback.

## Setup rendering dependencies and noise

**MEASURED:** `/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/` has
721 submits, 694 executed draws, 249 textured draws, one error, three image-type
refusals, 88 depth/stencil refusals and 28 no-colour-target refusals. The captures
show these relevant resources; none is a cube/array, compressed image, thick
macro tile or nonzero mip view:

| Use | Image type/format | Layout |
| --- | --- | --- |
| Background and controller shading lookup | non-array **1D**, RGBA16_FLOAT (`DFMT=12`, `NFMT=7`) | linear aligned tile 8; 2160/4320 texels, pitches 2176/4352 |
| Console/cable/controller art | 2D RGBA8_UNORM | 1D thin micro tiling, tile 13 |
| Text masks | 2D R8_UNORM | tile 13, height 48, varying widths/pitches |
| Offscreen colour subsequently sampled | 2D RGBA8_UNORM | thin macro tiling, tile 14, 1920x1080 view, pitch 1920, allocation height 1088 |
| Display colour | BGRA8_UNORM component order | display macro tiling, tile 10, pitch 1920, height 1088 |
| Depth | D16_UNORM, stencil invalid, HTILE disabled | depth tile 0 with split microtiles, pitch 2048, height 1152 |

The PS with 177 dwords samples the same offscreen allocation that the preceding
background/controller passes target. Those producing passes were refused;
sampling the stale allocation explains the coloured blocks. The text shader
(67 dwords) produces white RGB with a varying alpha mask; it cannot generate
those coloured RGB blocks. The previously passed GPU layout differential
already covered linear, micro and macro colour-texture addressing. This round
adds RGBA macro-target writeback/feedback and D16 regressions, rather than
changing the checked tiling formula without evidence.

The full-screen background PS (131 dwords) was also refused for its 1D image.
Its `NUM_INTERP=0` shader reads pixel X/Y; this exposed a separate ABI bug that
made FragCoord unavailable without interpolants. Without the opaque background
refresh, prior text remains underneath subsequent scroll positions. In the
captured text submit, CPU vertex execution gives disjoint 48-pixel-high line
rectangles starting at Y=131, 179, 275, 323, 419, 467, etc. Viewport/window/
generic scissors cover the screen; there is no missing narrow scrolling scissor
to invent. The private audit asserts non-overlapping geometry within each text pass
and white source RGB. Submit 536 batches five frame groups and repeats two
IB addresses; background/composition draws separate those groups. A GPU regression refreshes an initially coloured target through the 1D
background after a texture update and checks that no old content survives.
Final visual confirmation is still required.

## Implemented rendering paths

- 1D image admission and descriptor-dependent MIMG operand counts in both CPU
  interpreter and SPIR-V lowering. X is followed immediately by explicit LOD;
  there is no fictitious Y coordinate, Y derivative, Y offset or Y border tap.
  Filtering, comparison, offsets and mip selection retain the existing rules.
- Pixel X/Y without interpolants, four consumed mesh parameters from five VS
  exports, and FRONT_FACE_ALL_BITS. Unused VS exports retain private storage;
  only consumed parameter triples cross the Vulkan interface.
- VOP3 comparisons writing an SGPR mask pair; CNDMASK ABS/NEG data modifiers
  preserve raw NaN/denormal bits. A nested EXEC complement is admitted only
  when its first mask belongs to the current outer visit: A & ~B is a subset
  of A. Existing cross-region/widening failures remain rejected.
- In-range scalar buffer loads can overwrite a prior mask destination. If the
  OOB path would require an unavailable whole-wave old value, it terminates with
  the existing named scalar-OOB refusal before any placeholder can affect pixels.
- Native D16 attachment LOAD, all eight comparisons and conditional writeback.
  Captured controls include `0x76` (ALWAYS/write), `0x16` (LESS/write), `0x52`
  (NOTEQUAL/read-only) and `0x22` (EQUAL/read-only). Depth-only prepasses rasterize
  with colour writes masked; colour+depth draws use the same guest depth plane.
  CPU tiling preserves the larger allocation's padding. Guest depth writes are
  committed only after shader status succeeds; a refused draw discards both
  scratch attachments. Colour aliases are flushed before loading a depth plane.
- NORMAL RGBA offscreen targets convert to/from Vulkan's retained BGRA image.
  Resident identity includes component order. The captured `0x40000504` blend
  uses SRC_ALPHA for alpha too; `0x65010504` retains separate alpha factors.
- The capture audit observes 28 colourless draws with inactive DB. Round 4
  incorrectly treated the preliminary instruction filter as proof of a complete
  no-effect contract. Round 5 explicitly refuses these draws with
  `skipped_no_output_contract`; it does not count them as executed. They remain
  distinct from real, supported depth-only prepasses.

Across the nine selected snapshot files (which repeat some submit classes), the
CPU audit admits every fixed state and program, validates 18 distinct modules
in native and spill form, and observes 28 no-output draws, nine depth-only draws
and 27 colour+depth draws. It also verifies the render-target-to-texture link.
There is no need to extend the texture selector for this evidence.

Supported depth is deliberately D16, one slice, one sample, without HTILE or
stencil. Separate depth read/write allocations on a writing draw and the
unproven bound-target disabled-Z/write combination remain named refusals.
Array/cube, compressed and thick/mip modes not used here remain explicit image
admission errors; they are not silently treated as 2D.

## Round 4: shader Memory fault in the depth-only pass

**MEASURED before the fix:** the supervisor's Metal/MoltenVK replay failed at
ctx 2, submit 534, IB 4, packet byte offset 3120, on the 52,374-index depth-only
draw. The new CPU interpreter test independently fails in its VS at vertex 0,
instruction dword offset **13**, opcode **`buffer_load_dword`**. Its computed
address is **`0x701081366030`**, length four. This instruction reads a V# in
`s[0:3]`, stride four, indexed by a VGPR whose current value is 12. The
descriptor allows that index; this is not descriptor OOB. The corresponding
four bytes at **`0x1081366030`** are readable through the captured MAPs.
The captures remain at `/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs`.

The exact fault chain is `gcn-spirv/src/mem.rs::buffer` → `read_bits` →
`translate`/`GraphicsAbi::mem_word` → `map_walk`. A 40-bit VA walk rejects the
fabricated high address and returns zero; `read_bits` calls
`fault_stop(Fault::Memory, instruction_offset, bad)`. `GraphicsAbi::fault`
atomically records `Fault::Memory.bit() == 16` in the draw status. After the
draw the executor turns that status into the reported `BadPacket`. This
explains the actual shader bit; native depth attachment/view errors use a
different path. Reading the captured index stream itself succeeds on the CPU.

**Root cause:** all three buffer base decoders used the generic SI/Mesa
48-bit field. The captured descriptor carries `0x70` in bits 47:40, which
therefore became spurious VA bits. Liverpool's buffer byte base uses bits
39:0. The public [shadPS4 buffer descriptor declaration](https://github.com/shadps4-emu/shadPS4/blob/main/src/video_core/amdgpu/resource.h#L13)
independently specifies a 40-bit base followed by eight padding bits (checked
2026-10-27). The generic [AMD SI guide, table 8.5](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/southern-islands-instruction-set-architecture.pdf)
does describe 48 bits; applying it unchanged to this target was the mistake.
Only field facts were used from the independent implementation; no code was
ported. The capture measures this particular nonzero padding value, not a
hardware sweep of all unused bits.

**IMPLEMENTED:** decode only word1[7:0] as base high in the interpreter's
`VSharp`, the recompiler's `VSharp::read` and `drawstate::BufferRsrc::base`.
This covers MUBUF, MTBUF and scalar `s_buffer_load_*`, including descriptors
loaded from guest memory. Decode precedes all offset arithmetic and resource
range checks. The generated Mesa register fields retain their generic layout;
plain `s_load_*` pointers and the final VA walk retain their original checks.
No draw is bypassed and no fault bit is suppressed.

**Regression evidence:**

- `private_setup_vertex_memory_without_gpu` reads the real index buffers and
  runs every distinct vertex of all depth-enabled draws in snapshots 00–07,
  with captured user SGPRs, MODE, register allocations and vertex IDs. It
  reproduces the original fault without Vulkan. With the fix: **36 draws,
  260,964 vertex executions** (indices deduplicated per draw), no interpreter
  memory errors. This includes nine depth-only and 27 colour/depth draws.
  The oracle models the captured single-instance launch, not rasterization.
- Authored CPU tests sweep all 256 padding combinations with nonzero high VA
  and stride, checking known words through MUBUF, MTBUF and scalar buffers.
  Negative controls preserve descriptor-OOB zeros, in-range unmapped faults,
  unmodified plain scalar pointers, and a final address of `2^40` that must
  fault even though the wrapped low page is mapped.
- Authored depth-only fixtures cover user SGPR and dynamically loaded V#s.
  CPU positions equal the unpadded control; native and spill SPIR-V validate.
  An ignored GPU regression compares the complete D16 allocation with the
  unpadded draw, asserts actual depth writes and preserves labels/completion.
- An ignored recompiler GPU test covers known scalar/untyped/typed loads with
  five padding values, direct and loaded descriptors, plus the final-VA
  overflow negative control. It is compiled and Clippy checked here, not run.

Round 4 validation: full runtime suite **102 passed, 51 ignored**; full GCN
suite **59 passed, three ignored**; full drawstate suite **46 passed, two
ignored**; private vertex audit and existing private layout/native/spill audit
passed. Recompiler named-error checks, runtime and GCN Clippy on all targets,
recompiler buffer-test Clippy, formatting, release backend build and
`git diff --check` passed. No GPU was created for these checks.

CPU reproducer:

```sh
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_vertex_memory_without_gpu -- --ignored --exact --nocapture
```

Exact Metal/MoltenVK reruns, from this worktree:

```sh
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_submissions_gpu_check_admission_and_label_ordering \
  -- --ignored --exact --test-threads=1 --nocapture
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test buffer_rules setup_liverpool_buffer_bases_gpu_match_known_addresses \
  -- --ignored --exact --test-threads=1 --nocapture
```

The first command isolates the supervisor's failure; the second includes that
same private replay, the new synthetic depth-write regression and all previous
setup tests. GPU results remain unmeasured in this sandbox.

Proposed chapter 09 clarification for the supervisor: distinguish Liverpool's
40-bit V# byte base from the generic SI/Mesa 48-bit descriptor field. Decode
that field before offset arithmetic; retain final-address rejection rather
than folding arbitrary accesses into the guest aperture. No architecture or
ADR file was edited. `bd prime`/`bd show op-xe1.12` could not open the shared
Dolt database (`openat LOCK: operation not permitted`); no bead was closed.
Round 4 changes remain uncommitted as requested.

## Round 3 validation

CPU validation includes the full runtime suite (101 pass, 49 ignored), both private timestamp cases,
the private setup layout/module audit, vhost tests (25), all gcn tests (57),
the images suite (15 pass, six GPU tests ignored), CNDMASK payload/MODE checks and
the nested EXEC proof with eight existing rejection cases. Runtime/Vulkan/recompiler
Clippy, formatting, release backend build and `git diff --check` are checked.

One older aggregate `review_regressions_are_named_errors` unexpectedly invokes
its R2 GPU case after the CPU rejection cases. It stopped at Vulkan instance
creation with `ERROR_INCOMPATIBLE_DRIVER`; no GPU rendering ran. The new
CPU-only rejection test passes. All new GPU tests are explicitly ignored and
must be run by the supervisor; CPU/SPIR-V validation does not establish pixels.

Useful CPU reruns:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
OPGPU_SETUP_FAULT_DIR=/private/tmp/t5-setup2-s24/runs/setup-capture/opgpu-ibs \
OPGPU_SETUP_PROVENANCE_DIR=/private/tmp/t5-setup-provenance-s24/runs/setup-provenance/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_ -- --ignored --nocapture
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_layouts_validate_without_gpu -- --ignored --exact --nocapture
```

Metal/GPU commands, from this worktree:

```sh
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test images --test flow_regress --test valu_props setup_ \
  -- --ignored --test-threads=1 --nocapture
```

The first command includes complete private setup submit replays (snapshots 03,
05 and 07) with zero-refusal assertions, plus authored D16 comparisons,
depth-only/EQUAL prepasses, RGBA macro RTT feedback, alpha blending, 1D half-float
sampling, background refresh and timestamp-after-writeback tests. It also
reruns the two earlier setup GPU tests and the private CPU layout audit.

Fresh S24, using the existing kernel modules and the new release backend:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-final-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-final-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-final --wait 600 \
  --module /private/tmp/t5-setup2-s24/runs/setup-capture/iso/orbis.ko \
  --opgpu-module /private/tmp/t5-setup2-s24/runs/setup-capture/iso/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-final-s24/frames \
  --opgpu-capture-draw-class textures
```

Do not delay capture until submit 640: earlier runs showed that this misses the
first setup dependencies. Acceptance is no BadPacket or shader/image/depth
refusal, successful depth-only work, and clean controller-setup pixels while the
languages scroll. Keep all resulting captures and frames outside git.

In round 3, git staging was attempted and blocked by the sandbox: creation of the shared
worktree `index.lock` returned `Operation not permitted`. No commit or push was
made. Changes remain in the worktree; a review patch is also available at
`/private/tmp/op-xe1.12-setup-final.patch`.

## Round 5: review fixes and the round-4 live truncation

The preceding round's zero-refusal statements describe that implementation.
No-output draws now produce `skipped_no_output_contract`, including apparently
valid ones: output masks do not prove shader support or valid accesses. They
increment skipped/refusal counters and are never reported as `draw_executed`.
Ordered subsequent labels and SubmitComplete remain possible, with the refusal
explicitly logged. The private GPU replay permits exactly this refusal and
rejects every other refusal; its new name is
`private_setup_submissions_gpu_check_admission_and_label_ordering`.

The other two blocking findings are fixed at their execution paths:

- `textures::discover_inner` uses the same 40-bit Liverpool V# base as the other
  decoders. Its regression loads both T# and S# with `s_buffer_load_*` and checks
  padding values 0, 0x70 and 0xff against the same mapped descriptor table. A
  separate ignored GPU test checks resulting pixels.
- Draw compilation passes `DB_SHADER_CONTROL.DEPTH_BEFORE_SHADER` into the
  graphics ABI. It adds `EarlyFragmentTests` to the fragment entry only, leaving
  the vertex entry unchanged. The authored textured regression kills the right
  half of a rectangle: early tests must retain D16 writes there; late tests
  must preserve its old depth. Both halves retain the ordinary colour-kill rule.
  CPU tests validate the native/spill modules and the emitted execution modes.
  Sources: [Vulkan fragment operations](https://docs.vulkan.org/spec/latest/chapters/fragops.html)
  and the independently implemented
  [Liverpool lowering](https://github.com/shadps4-emu/shadPS4/blob/main/src/shader_recompiler/backend/spirv/emit_spirv.cpp).
  The latter corroborates the mapping; no implementation was copied from it.

P2 is covered by a synchronous sink that reads both colour and D16 guest target
memory inside **every LABEL callback**. A reference run ends a submit after
every draw, forcing target publication independently of LABEL handling. The
original unsplit replay compares each LABEL-time target hash against that
reference. Moving publication after LABEL but before SubmitComplete changes
the memory seen by this sink. The synthetic killed-fragment test uses the same
checker and also asserts actual colour/depth pixels. These checks are authored
but their GPU execution still needs the commands below.

### What the saved buffer generations establish

Private source directory:
`/private/tmp/t5-setup-r4-s24/runs/setup-r4`.
No command bytes, shaders, images, or binaries from it were added to git.

| Submit | Root | Advertised bytes / dwords | Admission FNV-1a64 | Consumed FNV-1a64 | Fault offset |
| --- | --- | --- | --- | --- | --- |
| 522 | 5 | 2680 / 670 | c0877c3ecba7a520 | c0877c3ecba7a520 | 2676 |
| 523 | 11 | 2680 / 670 | dec03d2ed7ca2f69 | 0505da5902907bff | 2676 |

Both are root IBs at VA `0x1000100900`, kind 0, depth 0. A bounded walk of
each **admission** copy already ends at the ordinary type-3 NOP at dword 669,
with one required body dword and zero available. The final 80 bytes are
identical between admission, consumed and fault-time reread, for each fault.
The two admissions differ in only five dwords, all earlier than that tail.
The whole-buffer reread hashes differ, so the entire allocation is not stable;
those hash differences do not prove an overwrite of this tail. The recorded
runtime label-write provenance has no write covering the truncated header or
its absent body. Submit 523 does patch the early timestamp payload at byte 32;
that accounts for its admission/consumed hash change, not this terminal fault.

`gpu-captures.json`, `gpu-ib-decoded.txt` and `opgpu-ibs/captures.jsonl` show
reuse of the same VA with different lengths in one submit:

- submit 522: roots 5/11/17 have lengths 2680/5320/5320 bytes;
- submit 523: roots 5/11/17 have lengths 5320/2680/6304 bytes;
- earlier submissions used this VA with lengths including 2192 and 2680 bytes.

Unfortunately, all those ordinary capture records have `file:null` and zero
recovered bytes: the earlier file budget was exhausted. Only the faulting
short descriptors have complete admission/consumed/reread copies. Neither the
longer same-submit bytes nor the preceding complete short generation can be
reconstructed from the saved metadata. The evidence supports a buffer/length
generation mismatch as a hypothesis; it does **not** establish which producer
write caused it, or whether acquisition caught an unfinished generation.
The earlier timestamp-header corruption diagnosis must not be reused as a
proven explanation for this different fault.

Size and traversal checks: `gc.c` masks the public 20-bit IB_SIZE field and
forwards that dword count unchanged; `gc_exec.c` and the protocol do not add or
subtract one. The walker reads exactly four bytes per advertised dword. This
fault's root kind is `INDIRECT_BUFFER`, so CONST-engine handling and chained
IB traversal do not explain its descriptor length. The ordinary NOP asks for
one body dword with COUNT=0. Adding one to *every* IB size or consuming a body
from the next submitted root would violate the public packet convention and
has no supporting measurement.

The new ignored CPU regression
`private_setup_r4_truncated_nop_precedes_execution_and_context_recovers`
loads both admissions and consumed copies from the explicit external directory,
reproduces the same terminal fault, verifies Error with no successful completion,
and then successfully submits valid authored PM4 on that same context.

For the next S24 run, capture now retains up to 256 prior root acquisitions
within a 16-MiB history, in addition to the current bounded acquisition.
On a fault it saves up to eight preceding same-context/same-VA acquisitions
and every current same-VA descriptor, including different lengths, in mode-0600
`fault-NN-generation-MMM.bin` files and `fault-NN-generations.jsonl`.
This is opt-in diagnostic evidence only; these copies never replace execution
input. A synthetic regression proves that an earlier valid short generation,
a later malformed short descriptor, and the later full-length descriptor all
survive the ordinary file-budget exhaustion separately. History count/byte
limits and reset are also checked. This adds evidence collection, **not a
claimed fix for the unresolved malformed-admission cause**.

### NOP past the IB end — OPEN

No retail measurement establishes that an ordinary type-3 NOP may overrun its
IB. Keep it rejected. Check sources used in this round:

- Local `~/src/orbis-ports/mesa-ps4` at
  `fbae286fd75643f0ee99bfcd7d102f675cfd6996`,
  `src/amd/common/ac_orbis_drm.c`, `orbis_pad_ib`: uses an exact-sized NOP
  when at least two dwords remain, and type-2 padding for a one-dword hole.
  Its flattener's handling of reserved-space NOPs is a software transformation
  before submission, not evidence of a CP overrun rule.
- Local `src/gallium/winsys/amdgpu/drm/amdgpu_cs.cpp`,
  `amdgpu_pad_gfx_compute_ib`: sizes the complete variable-length NOP to the
  remaining padding. The special header-only `PKT3_NOP_PAD` is a different
  encoding from an ordinary COUNT=0 NOP. The
  [upstream amdgpu source](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/gallium/winsys/amdgpu/drm/amdgpu_cs.cpp)
  documents that distinction as well.
- `ps4-mesa-docs/docs/HANDOFF.md`, “What was fixed today”, records the port's
  tail-padding defect. It does not supply a controlled retail test of this
  ordinary NOP case.

Console probe to settle this when available: submit authored streams containing
an initial progress label, then an ordinary COUNT=0 NOP at the final advertised
dword; compare with a complete two-dword NOP, type-2 padding, and the special
header-only NOP. Put a separate body word and a sentinel WRITE_DATA *outside*
the advertised extent in mapped guard storage. Use an independent next root
with a completion label and a bounded watchdog. Check whether the next root
completes, whether the out-of-range sentinel executes, the returned fault/reset
state, and whether a subsequent valid submit/flip succeeds. Repeat with a
non-NOP truncated packet as a negative control, and separately vary declared
length by one dword. Record console/firmware, exact authored inputs and results.
No such probe was run tonight; no Sony kernel access is needed.

### Why black frames persist in this run

This is **not** a terminal ctx-2 fault in the runtime or kernel transport.
`trace.txt` records Error becoming `EINVAL` at the two GC ioctl returns
(lines 914601 and 978381), then submit 524 executing and completing normally
(lines 987425–987426). Backend shutdown reports 3343 submits, 3140 executed
draws and exactly two errors. `deci.txt` repeatedly reports “GnmCompositor Reset
Sequence Start”, “GnmCompositor set reset flag” and “Game Close detected”.
The later draw inventory is dominated by a three-vertex colour pass; textured
draws stop at 54. Taken together, the black frames are consistent with the
guest's reset/close loop replacing the UI, rather than a runtime context being
left dead. The logs do not establish which guest reset condition owns that
loop, so a fix for that guest behavior is not claimed.

`Runtime::submit` keeps mappings/register state after a fault, flushes the
completed prefix, reports Error and emits no SubmitComplete for failed work.
A later valid submit establishes a fresh successful display dependency.
The new default display regression checks Error, refusal of a flip depending
on the failed submit, then SubmitComplete and FlipDone for a new submit on the
same context. The ignored `setup_gpu_fault_then_valid_draw_and_flip_recovers`
regression additionally renders visible guest target pixels between the fault
and recovered flip. No labels, successful completion, or display dependencies are
fabricated to recover the guest. No retail reset-policy claim is made.

### Validation and exact reruns

Final validation: the default runtime release suite passes (108 passed,
55 ignored), including the new capture-history and display-recovery regressions.
The private round-4 CPU fault/recovery test, private setup layout audit and
private vertex-memory audit pass.
The new GPU test was attempted and stopped at Vulkan instance creation with
`ERROR_INCOMPATIBLE_DRIVER`. All GPU test code builds. Metal pixels and the
private LABEL checker remain unvalidated in this sandbox. `cargo fmt --check`
and `git diff --check` pass. Logs are under `/private/tmp/t5-setup-r5-*.log`.

From this worktree, run the private CPU evidence regression:

```sh
OPGPU_SETUP_R4_DIR=/private/tmp/t5-setup-r4-s24/runs/setup-r4/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r4_truncated_nop_precedes_execution_and_context_recovers \
  -- --ignored --exact --nocapture
```

Exact GPU commands, on the host with working Metal/MoltenVK:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_depth_before_shader_gpu_killed_fragments_and_label_ordering \
  -- --ignored --exact --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_texture_buffer_descriptor_gpu_ignores_padding \
  -- --ignored --exact --test-threads=1 --nocapture
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_submissions_gpu_check_admission_and_label_ordering \
  -- --ignored --exact --test-threads=1 --nocapture
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --test-threads=1 --nocapture
```

The last command includes the three new GPU regressions (descriptor discovery,
killed-fragment depth and fault-to-render/flip recovery), private replay and the
previous setup tests. Build the diagnostic backend with
`RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu`,
and keep the next live run's frames/captures under `/private/tmp`.

No commit, push, bead closure, architecture/ADR edit, or protected-path change
was made. Beads storage is unavailable here: `bd prime`/`bd show op-xe1.12`
report `openat LOCK: operation not permitted`, so issue notes could not be updated.


## Round 6: padded-descriptor GPU fault 0x100

**Root cause established without Sony data:** `0x100` is the recompiler's
existing `Fault::Interp`, not an undefined shader bit. The runtime diagnostic
listed only image faults and Memory, so it printed an empty name list for
this interpolation fault.

The new round-5 authored fixture widened PS user data from two SGPRs (a pointer)
to four SGPRs (a V#). `launch::pixel` consequently places PrimMask in `s4`
instead of `s2`. The fixture inherited `s_mov_b32 m0,s2` from the pointer-loading
shader; `s2` now holds `num_records = 48`. Thus M0 is 48 even with padding zero.
The production graphics interpolation ABI supports its explicit parameter
coefficient layout with M0 zero and correctly reports Interp otherwise.
This was an invalid test shader launch, not an additional padded-address bug.

The fix changes the fixture's initialization to `s_mov_b32 m0,s4`, before the
scalar buffer loads overwrite `s[0:11]`. The pointer fixture still uses `s2`.
No interpolation guard, V# limit, address mask, or memory permission check was
relaxed. The GPU pixel comparison now uses the ordinary pointer-loading fixture
as its independent reference and checks buffer padding 0, 0x70 and 0xff.

Why the earlier checks missed it: texture discovery tracks scalar values needed
for T#/S# resolution, without executing VINTRP. SPIR-V validation verifies a legal
module, not the runtime M0 value. The original new fixture's CPU check did not
execute its pixel shader. The added CPU execution regression now:

- obtains the actual launch and asserts PrimMask is in `s4`;
- interprets the real shader prefix through both scalar buffer loads;
- verifies its loaded T#/S# words and M0 zero for all three padding values;
- restores the old instruction as a negative control and reproduces M0 48;
- executes the complete pixel shader, including interpolation and sampling,
  comparing its probe coordinates and colours with the pointer fixture.

A second ignored GPU regression restores the old instruction and requires the
exact named `graphics shader fault mask 0x100 ["Interp"]` error. It also checks
that the refused draw preserves target bytes and emits neither LABEL nor
SubmitComplete. The GPU command below runs both the repaired comparison and
this negative control.

The runtime now uses the recompiler's complete `Fault::ALL` catalogue, including
all non-image faults, and includes runtime refusal names in combined masks.
Every set unassigned bit gets an explicit `Unknown(0x...)` entry. A default
unit test checks each defined mapping, disjoint masks, every single-bit input,
combined masks, and all 32 bits set.

| Mask | Name |
| --- | --- |
| 0x1 | DivScale |
| 0x2 | DivFmas |
| 0x4 | NoSubroutine |
| 0x8 | BadReturn |
| 0x10 | Memory |
| 0x20 | Resource |
| 0x40 | Format |
| 0x80 | Wave |
| 0x100 | Interp |
| 0x800 | ImageDescriptor |
| 0x1000 | ImageQuad |
| 0x2000 | ImageCoordinate |
| 0x4000 | ImageLod |
| 0x10000000 | UndefinedScalarOob |
| 0x20000000 | ResidentFeedback |
| 0x40000000 | LaneDescriptor |
| 0x80000000 | NonfinitePosition |

Bits 9, 10 and 15–27 have no defined production status meaning and are reported
individually by numeric mask as Unknown. The compute test ABI uses some reserved
positions for its own instrumentation; that does not give them production
runtime meanings.

Validation: the default release runtime suite passes (110 passed, 56 ignored),
including the full CPU fixture execution and all-bit diagnostic regression.
The general recompiler suite reaches GPU-dependent buffer-format tests and
stops with `ERROR_INCOMPATIBLE_DRIVER`; a separate CPU run passes both library
tests and all seven named-refusal tests. The focused
GPU rerun stops at the same Vulkan instance-creation error, so corrected Metal
pixels are not claimed. No S24 output was read and no console run was started.

Exact Metal command for both descriptor GPU regressions:

```sh
RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_texture_buffer_descriptor_gpu_ \
  -- --ignored --test-threads=1 --nocapture
```

No commit, push, bead closure, protected-path edit or Sony data was added.
Beads remains unavailable because opening its database lock is denied by the
filesystem sandbox. Full logs stay under `/private/tmp/t5-setup-r6-*.log`.
