# T6: GNM title initialization on /dev/gc

2026-11-03, `op-q8o.11`, branch `t5/gnm-title-init`. Implementation and
userspace ABI reading; no VM/console runs, Beads operations, commits or pushes.

## Finding and provenance

The first Present fault is a **missing submit-status address**, independent
of the CU-mask error message. `0xc008811b` must return a userspace VA whose
first u32 can be read. Returning success with a zero inline reply would
preserve the crash. The implementation supplies actual read-only native VM
memory, with zero meaning submits allowed. The CU-mask reply is already
measured in S01; it must not be guessed from a CU count.

**Retail correction, 2026-11-03:** the owner's committed
[`t6_gc_title_init.expected`](../../tests/experiments/t6_gc_title_init.expected)
now measures **811f → ENODEV with untouched output**, **811b →
`0xfe0100000`, current protection R, initial u32 0**, and confirms the CU
masks. Gnm's own DT_INIT had already issued 811b before the probe used its
second fd: the address is reused across calls/fds, not freshly allocated.
The implementation creates one mapping at the measured address and returns
it on subsequent queries. Initial-collision error, mapping extent and
maximum protection remain ASSUMED; details and validation follow below.

Evidence labels: **READ** means permitted userspace or repository source;
**MEASURED-VM** means an existing owner capture; **MEASURED-CONSOLE** means
an existing console record; **ASSUMED** identifies virtual policy or an
unmeasured retail behavior. Addresses prefixed `G+` are module-relative ELF
virtual addresses, before relocation. No Sony binary, instruction bytes or
disassembly are included here. No retail Sony kernel was read or analyzed.

**READ source:**
`~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/libSceGnmDriver.sprx`,
SHA-256 `76323c6bd25c68f0559fb74d0a8cda4c9d799af333c4a70fccd9bbc3667223ef`.
Symbols were joined with `tests/orbis/dynlib_oracle.py:Image`/`nid` and
orbdata's `external/ps4libdoc/known-names.json`. The locked orbdata
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`,
`measured/ps4/libSceGnmDriver/kernel.json`, independently records the ioctl
sites below under `kernel.calls.found[at=...]`; its automated argument
analysis establishes commands and sizes, not the nested status memory or
retail responses. Layout and answer consumption below come from reading G.

Prior context:
[T2 gc devices](t2-gc-dce-boot.md),
[Celeste blocker 4, “T5 only”](t6-celeste-boot.md),
[library census](t6-library-census.md), and [S01](s01-gpu-videoout.md).
The earlier “non-fatal so far” classification describes initialization
continuing after an error; it does not imply safe later submits.

## Five requests: callers, layouts, results

All five full command identities encode **IN/OUT** (`0xc0`, group `0x81`).
Sizes below are both the kernel's inline copyin and copyout sizes. Logical
getter/setter direction follows the library's actual use. No inline field
is a pointer to an additional output buffer, except that **811b's returned
value itself is an address**; userspace supplies no nested pointer there.

| Command | Export or initialization path (READ) | Helper / ioctl call site | Inline layout and input | Answer consumption / failure |
|---|---|---|---|---|
| `0xc004811f` | `sceGnmGetNumTcaUnits` G+`0x760`; `sceGnmLogicalTcaUnitToPhysical` G+`0x6f0`; initialization G+`0x3919` | G+`0x64a0` / `0x64d2` | 4 B: u32 configuration @0, initialized 0 | Helper returns boolean 1 for ioctl rc 0 and copies the u32 only then; otherwise 0. Initialization's answer is stack-local and not used to fill a persistent global. Public helpers inspect **bit 0**, with fallback on failure; see below. |
| `0xc00c8110` | `sceGnmSetGsRingSizes` G+`0x5090`, invoked at G+`0x3947` with 4 MiB/4 MiB | G+`0x5ea0` / `0x5ecf` | 12 B: ESGS size u32 @0, GSVS size u32 @4, zero u32 @8; sizes divided by 256 | Setter, no returned fields consumed and no library global filled. Helper reports ioctl success as boolean, but the public wrapper ignores it and returns 0 for valid byte sizes. |
| `0xc0848119` | `sceGnmDisableMipStatsReport` G+`0x570`, invoked at G+`0x3970`. Other exports: `sceGnmSetupMipStatsReport` G+`0x470`, `sceGnmRequestMipStatsReportAndReset` G+`0x500` | G+`0x6570` / `0x65cf`; another internal route G+`0x63e0` / `0x645f` | 132 B: u32 operation @0 = `0x10001`; encoded address @4, limit @8, control @12; 116 reserved bytes @16. **Initialization: every byte after operation is zero.** | Setter, no output/global. Helper returns boolean; public disable converts failure to `0x8000000f`. Initialization ignores that result. Setup/reset and the other internal operation are distinct, unsupported contracts. |
| `0xc008811b` | No named GNM export issues this getter directly. Internal initialization G+`0x3997` supplies address of global G+`0x100e8` | G+`0x6130` / `0x6163` | 8 B: u64 **user VA** @0; helper initializes inline input 0 | On ioctl rc 0, copies all 8 B into G+`0x100e8`; otherwise leaves the destination untouched and returns boolean 0. Initialization ignores failure. Later submit paths dereference the returned VA as a **u32**. |
| `0xc010810b` | No direct named export; initialization G+`0x3b79`, after obtaining internal memory region 5 | G+`0x59c0` / `0x59f4` | 16 B: four raw u32 masks @0,4,8,12, helper input all `0xff` | Copies 16 B to the caller only on ioctl rc 0, returning boolean 1; failure returns 0. G+`0x3b83..0x3b9a` logs Get CU Mask Fails and sets aggregate error `0x8eee00ff`. Initialization nevertheless proceeds to its shuffle/store below. |

**READ, TCA:** G+`0x760` returns `2 - (configuration & 1)` on success,
and 2 on failure. G+`0x6f0` chooses physical-index nibble table `0x10`
when bit 0 is clear or the getter fails; bit 0 set chooses `0xf1`.
Thus configuration 0 means two TCAs with logical 0/1 mapping to physical
0/1. A return of 2 from the public getter alone cannot establish the
complete raw configuration word, or even distinguish ioctl failure.

**READ, GS sizes:** G+`0x5090..0x50d5` admits each byte-size argument from
4 through 8 MiB in 1 MiB increments, then shifts each right by 8. The
initial request is `{0x4000,0x4000,0}`. Although the wrapper passes another
register argument to its helper, the helper's third inline word is
explicitly zero; it is not that argument. No GS-ring allocation pointer
is returned by this ioctl.

**READ, MipStats:** setup constructs the encoded address from buffer VA
shifted right by 6, limit from byte size minus `0x20`, and control from high
address bits and option/enable fields. Reset shares the operation number
but supplies report parameters. Initialization's all-zero suffix is the
disable form. Internal G+`0x63e0` opens its own gc fd and sends operation
`0x18001` with an argument at +4. Its full semantics remain OPEN; it is
neither needed nor admitted for title initialization. No report memory
is read or written by the implemented disable request.

**READ, CU destination:** initialization obtains region 5 with G+`0x3a0(5)`
at G+`0x3b67`. The region descriptor at G+`0x6a40 + 5*8` gives offset
`0xfff0`, size 16, relative to the direct-memory base held in G+`0x10038`.
G+`0x3ba0..0x3bad` duplicates the **low halfword of each returned dword**
into its high halfword and stores 16 B to that region. The measured reply
therefore becomes dwords `{0x02000200,0x02000200,0,0}` in the library's
shared GNM data. These are masks, not integer CU counts. On failure the
caller's scratch is not a valid returned mask; continued initialization
does not make that scratch trustworthy.

**READ, initialization error tolerance:** ELF `DT_INIT` is G+0, which
reaches G+`0x3c10`, calls internal initialization G+`0x38c0`, then returns
0 unconditionally at G+`0x3c19`. Consequently even CU-query failure's
aggregate `0x8eee00ff` does not reject module loading. The first three
failed ioctls have tolerated/fallback paths; failed 811b leaves a latent
invalid address despite also being ignored at initialization.

## The Present fault, with addresses

**MEASURED-VM:**
`/Volumes/Dane/orbkit-dev/private/celeste12/observer5.txt:53` places G at
`0x800d28000` (handle 13). Lines 57–58 contain the CU error; lines
37881–37883 report SIGSEGV, si_addr 0, trap 12, RIP `0x800d294e9`,
RAX 0, RDI `0x800d380e0`, RBX `0x800061410`.
The five ENOTTY results come from the owner's measured initialization
inventory and the earlier blocker-4 capture; this private observer5 excerpt
does not itself dump those ioctl envelopes.

**READ:** `sceGnmSubmitAndFlipCommandBuffersForWorkload` starts at
G+`0x1410`. After argument checks it locks the mutex at G+`0x100e0`
(G+`0x14cb..0x14da`), loads the pointer from G+`0x100e8`
(G+`0x14df..0x14e6`), and tests the u32 **at that pointer** at G+`0x14e9`.
If nonzero it calls the wait helper G+`0x6250`, which issues
`0xc0048117`. Zero permits submission; it is not a GPU-completion flag.
`sceGnmAreSubmitsAllowed` G+`0x19d0` reads the same word.

| Item | Relative address | Runtime address in observer5 |
|---|---|---|
| Faulting flag read | G+`0x14e9` | `0x800d294e9` |
| Submit mutex object | G+`0x100e0` | `0x800d380e0`, matching RDI |
| **NULL pointer slot** | G+`0x100e8` | `0x800d380e8` |
| gc descriptor global | G+`0x100dc` | `0x800d380dc` |
| Getter called during initialization | G+`0x3997` → G+`0x6130` | `0x800d2b997` → `0x800d2e130` |

RAX is the pointer loaded from the slot, so its zero value explains the
fault address exactly. RBX comes from the imported stack-guard machinery
at G+`0xc060`; it is not the missing status structure. **811b should have
set the slot.** The CU getter fills different memory and cannot repair
this pointer. No Celeste code or retail kernel inspection is needed for
this conclusion.

## Console facts, assumptions, and safe next measurement

**MEASURED-CONSOLE:**
[`s01_gc_probe.app.expected`](../../tests/experiments/s01_gc_probe.app.expected)
G2, title TMPS10054, firmware `11.008.001 / 0x11008001`, returns rc 0,
CF clear and four dwords `{0x200,0x200,0,0}` for **810b**. The new handler
uses those exact values. The public S01 note predates this task.

**READ supporting reference, not a new measurement:** local mesa-ps4
`src/amd/common/ac_orbis_drm.c:6168..6235` explicitly labels its topology
provisional: two shader engines, one array each, nine CUs per array,
18 total; it warns this is not a hardware enumeration. It separately
records `sceGnmGetNumTcaUnits()` returning 2 on console. Neither its
`(1<<9)-1` active-CU bitmap nor a published total of 18 establishes the
raw GNM ioctl masks. Interpreting raw bit 9 in each of the first two
dwords as a disabled physical CU is consistent with that topology but
remains **ASSUMED** here; the ABI implementation relies on G2 instead.

| Request | Implemented virtual answer / scope | Evidence boundary |
|---|---|---|
| 811f | ENODEV (19), output unchanged | **MEASURED-CONSOLE**, T6 retail record; READ library fallback returns two TCAs |
| 8110 | rc 0, preserve envelope and record validated sizes per opening file | **ASSUMED** successful admission and malformed-request errors; no GS backing allocation or rendering capability claimed |
| 8119 | rc 0 only for operation `0x10001` plus 128 zero bytes | **ASSUMED** successful idempotent disable of an absent report producer; other report forms stay ENOTTY |
| 811b | rc 0, same `0xfe0100000` across calls/fds, readable initial u32 0 | Address/reuse/current R/first word **MEASURED-CONSOLE**, T6 after Gnm DT_INIT; 16 KiB extent, max R, later unthrottled state and initial-collision ENOMEM **ASSUMED** |
| 810b | rc 0, `{0x200,0x200,0,0}` | **MEASURED-CONSOLE**, T6 and S01 G2; no unmeasured alternate/Neo profile claim |

[`t6_gc_title_init.c`](../../tests/experiments/t6_gc_title_init.c) is a
**read-only** table-style probe, with explicit SAFETY LIMIT and a
10-second host budget. It opens its own gc fd, issues exactly the three
getters with the library's input initialization, records raw RAX/CF/errno,
guard integrity, exact widths and changed output. It optionally resolves
the already-loaded `sceKernelQueryMemoryProtection`, validates the returned
status VA's alignment and readable four-byte extent, then reads one u32.
It never writes/unmaps that VA, submits work, initializes GNM, or changes
privilege. Guard damage stops further queries; the owned fd is closed.
The owner ran it on 2026-11-03; its committed `.expected` is now the
**MEASURED-CONSOLE** retail record, superseding the original UNRUN plan.

**8110 and 8119 are setters**, despite their IN/OUT ioctl encoding, so the
read-only probe explicitly skips them. Their console return values and
side effects remain OPEN. A future explicitly authorized stateful probe
would be required to settle those, and the experiment must not be called
read-only if it sends them. Both setters remain skipped in the retail
record; their success is not established by this experiment.

## Implementation boundary and review

Chapter 09 / ADR-008 are followed: these fixed configuration/status
contracts live in `kernel/sys/compat/orbis/dev/gc/gc.c`, alongside existing
gc validation. Nothing requires a new runtime message. `gc_exec.c` still
owns forwarding actual submissions when opgpu is attached. No PM4 content,
shader, label, fence, completion or per-title behavior is implemented here.
`contracts/orbis/devices.toml` describes all five narrow requests; the
device remains partial. Unsupported encodings and MipStats operations
remain errors. Future GS-ring execution still belongs to the runtime.

The status address uses FreeBSD `vm_mmap_object` with anonymous/private,
current R and maximum R, at the measured `0xfe0100000` using
`MAP_FIXED | MAP_EXCL`. It never replaces existing memory. The first
successful creation sets `sce_aspace::gc_status_mapped` under the aspace
lock; subsequent queries across fds return the same address without a VM
allocation. Graphics sx → interruptible aspace sx → native VM preserves
existing lock order and fork admission. Errors leave output unchanged.

Native VM owns the zero memory, separately from the writable doorbell,
without retained page holds or cdev/module callbacks. It reclaims the
mapping with the process's VM at exit/exec; descriptor close does not
reclaim it. The presence flag has the address-space lifetime: copying
fork copies it with the native VM snapshot, RFMEM shares it with the same
VM, and exec starts a fresh aspace. Inherited descriptors retain their
existing owner check. As with Gnm's own initialization mapping, userspace
must retain this area; explicit unmap/replacement is outside the measured
getter contract and does not request a new status allocation.

If the native outer ioctl copyout fails after successful mapping, the
mapping can remain until normal VM teardown; no kernel-owned object or
retained user pointer leaks. The inline pointer must therefore not be
confused with a promise of transactional user-address allocation. The
zero status reports no submit throttling, not completed GPU work; transport
failure still follows the existing submission/quarantine path.

Review checked exact full command dispatch, initialized reply widths,
no nested arbitrary-pointer writes, no output on mapping failure, no
state changes on rejected rings/disable, protection ceilings, doorbell
separation, and inherited-file admission. No architecture/ADR files were
edited; this note is the proposed clarification of the former “T5 only”
initialization evidence.

## Validation

This records validation of the original implementation, before the owner's
retail getter run. The retail correction and its validation follow below.

**MEASURED-HOST:**

- `python3 -m unittest discover -s tests/orbis -p test_gc_boot.py`: **2/2
  pass**, including production gc/graphics handlers under ASan/UBSan and
  compilation/linking of both Sony and native guest fixtures. New assertions
  cover exact reply extents, every admitted ring-size pair, invalid rings
  without state mutation, MipStats disable/unsupported forms/reserved tail,
  all five altered identities and owner/native isolation, status mapping
  allocation failure and both interruptible-lock errors, and unchanged
  syscall return registers at the native mapping boundary.
- `python3 tools/contracts/contracts.py check`: pass, 366 syscalls / 43
  structs against locked orbdata/orbsdk/FreeBSD. Separate contract unittest
  discovery: **124/124 pass**.
- `python3 -m unittest discover -s tests/orbis`: **1,242 tests run, 10
  skips, 12 failures**, all in the unchanged `test_gate.Gate` fixture. Its
  fake repository copies `tools/check.sh` without
  `tools/test_no_sony_keys.py`; current check.sh invokes that file at its
  keys step, so expected successful/signal runs fail before the mocked
  contracts/build commands. This is a host gate-fixture failure, not an
  assertion failure in the graphics changes. The run is not reported as
  passing. Log: `/tmp/op-q8o11-orbis-host.log`.
- The six production graphics units `gc.c`, `graphics.c`, `gc_exec.c`,
  `gbase.c`, `dce.c`, `dce_exec.c` compile with real FreeBSD kernel flags and
  existing generated headers, entirely into
  `/tmp/op-q8o11-kernel-compile/`. `commands.json` there records the commands,
  adapted from the existing `obj/t5-async-build/commands.json` to this
  checkout and scratch output paths. This does not claim a module link or
  a full kernel build. Compilation caught and corrected the native pmap
  include dependency that the host doubles cannot detect.
- The experiment compiles separately with freestanding FreeBSD x86-64
  flags, `-Wall -Wextra -Werror`, using the local ps4abi runtime header;
  output `/tmp/op-q8o11-probe.o`. It was **UNRUN** at this stage; the owner
  subsequently supplied the committed retail record described below.
- `python3 tools/test_no_sony_keys.py`: **6/6 pass**, 943 code files clean.
  `git diff --check` passes.

`MAKEOBJDIRPREFIX=/tmp/op-q8o11-check-obj tools/check.sh kernel` returns 1
at **pins**: Git cannot create temporary backing files in the read-only
FreeBSD checkout (`unable to create temporary file: Operation not
permitted`). The subsequent “patch ... does not apply” messages do not
establish a pin mismatch. Keys/contracts/build are skipped by that gate;
the standalone contracts check above is independent. Log:
`/tmp/op-q8o11-check-obj/check/20261103-165655/pins.log`.

The guest additions exercise readable zero status memory, W/X protection
ceilings, separation from the writable doorbell, simultaneous repeat
mappings and lifetime after last descriptor close, plus ioctl copy faults
and the five reply/configuration shapes. They are compiled and linked but
intentionally **not run**. No claim that Celeste reaches or renders a frame
follows from host validation. No VM or console was started, and no
protected source tree, architecture, ADR, pins or patch file was edited.

## Follow-up: title submits and SubmitDone (2026-11-03)

### Result and evidence boundary

There are two independent admission gaps: **the title library submits on
ioctl queue 0, while gc admitted only queue 3**, and **SubmitDone's exact
`0xc0048116` identity was absent**. This follow-up admits queues 0 and 3
through the same validated graphics path, and implements the measured
zero-word SubmitDone form. No title name/profile, workload registration,
renderer switch or new runtime message is needed.

**MEASURED-VM (owner's Legion run, not rerun here):**
`/Volumes/Dane/orbkit-dev/private/celeste13/observer.txt`, Celeste PID 4054,
main TID 100765. G is again at `0x800d28000` (line 87). All five init queries
return 0 (lines 92–99). The owner reports initialization succeeds and the
loop advances through several Presents without the old NULL fault.

| Trace lines | Request / result | Library consequence |
|---|---|---|
| 6978–6987, 44276 ms | First Present; `8102` on fd 8 → EINVAL; then `8116` → ENOTTY | Internal submit error (0), submitAndFlip `0x80d110ff`, submitDone `0x80d110ff` |
| 7204–7215, 44419 ms | `8101` succeeds; VideoOut `c0488204` and `c0308203` succeed; gc `810c` → EINVAL; `8116` → ENOTTY | Same two GNM errors |
| 7259–7270, 44424 ms | Same prepare / VideoOut / combined-submit / SubmitDone sequence | Same errors |

These rows record outer ioctl arguments as addresses, **not their bytes**.
Queue 0 and the zero +24 field below are established by **READ** of the
library that constructs them, not claimed as a new payload capture. Actual
application DCB/CCB addresses, sizes, workload IDs and returned EOP-token
numbers are not present in this observer output and are not invented here.
The run's no-draw option and `t4-final` opgpu module are owner-supplied
context. No Sony title executable/PRX or retail kernel was inspected.

### READ: exported APIs and the three envelopes

Source G, hash, symbols and address convention are unchanged from the first
section. The command group/direction is again **IN/OUT** for every row.

| Request | Exported callers and helper sites | Request fields / result use |
|---|---|---|
| `0xc0108102`, 16 B | `sceGnmSubmitCommandBuffers` G+`0x11b0` → `sceGnmSubmitCommandBuffersForWorkload` G+`0xf80`; also the built-in state submit inside `sceGnmSubmitAndFlipCommandBuffersForWorkload` G+`0x1410`. Common IB builder G+`0x8b0`, dispatch G+`0xa40..0xa52`, ioctl helper G+`0x5880`, call G+`0x58ac`. | u32 queue @0, u32 **IB packet count** @4, u64 pointer @8 to count × 16 B root IB packets. A supplied nonempty CCB contributes its own `c0023300` packet before the matching `c0023f00` DCB. Counts are not simply the public API's DCB count. No token, flags or workload field. The helper returns boolean 1 only for ioctl rc 0. |
| `0xc020810c`, 32 B | `sceGnmSubmitAndFlipCommandBuffers` G+`0x1690` → `sceGnmSubmitAndFlipCommandBuffersForWorkload` G+`0x1410`; also the RequestFlipAndSubmitDone family through common builder. Builder dispatch G+`0xa70..0xa89`, ioctl helper G+`0x5940`, call G+`0x5974`. | Same first 16 B, **u64 EOP flip token @16**, **u32 zero @24**, unused trailing 4 B @28. G+`0xa84` explicitly supplies zero for +24. G+`0x5940` initializes through +24 but leaves +28 as stack data. Kernel already ignores +28 and checks +24. No workload field. Boolean result as above. |
| `0xc0048116`, 4 B | `sceGnmSubmitDone` G+`0x1720` → helper G+`0x6090`, call G+`0x60b9`; an internal GNM interface also reaches that helper at G+`0x16cd`. | One **u32 0** initialized at G+`0x60b2`. No buffers, queue, flip token, output pointer or workload. Helper uses only ioctl rc, consuming no reply fields. G+`0x178d..0x1799` returns `0x80d110ff` unless helper returns 1; on success it clears the library's state-submission flag G+`0x10078`. |

**READ, why queue 0 is certain:** G+`0x3860` returns 0 without consulting
authinfo, title identity or any global. The public submit paths call it
and pass the result to the common builder as its queue argument. The
builder preserves that argument at G+`0x8f1` and reloads it at
G+`0xa47`/`0xa77` for the two ioctl helpers. The built-in state-buffer
submission in G+`0x153d..0x1566` does the same. Prepare `8101` carries
`{u32 0,u32 0}`, and is already admitted. Queue 0 is not a compute queue
or a workload handle.

**READ, workload:** the `ForWorkload` variants accept a leading workload
argument, but their bodies do not serialize it into these envelopes or
derive the queue from it. G's workload-stream routines at G+`0x830`,
`0x850`, `0x860` and `0x880` operate locally on small identifiers; no gc
registration ioctl is involved. The existing runtime context is created
automatically by `orbis_gpu_context` when the first real submit reaches it.
Nothing in the refusing branches requires a missing title/GS/workload handle.

**READ, first Present versus later Presents:** G+`0x14fc` tests
G+`0x10078`. When clear, G+`0x1515..0x151c` sets the one-time CCB-use flag
G+`0x10079` and the state-submission flag **before** submitting built-in
hardware-state buffers at G+`0x1566`. That ordinary `8102` fails and
G+`0x1574` bypasses flip preparation. Thus a public submitAndFlip call can
first fail on **ordinary submit**, exactly as in the trace. Because the
flag was already set, later Presents skip that prefix and reach prepare
and the combined submit. A successful SubmitDone clears G+`0x10078` for
the next boundary; its current ENOTTY prevents that success path.

For the combined path G+`0x15c2` calls the flip-reservation helper
G+`0xcb0`. It checks the reserved tail NOP/magic, calls the imported
`sceVideoOutSubmitEopFlip` at G+`0xd8d`, obtains the buffer-label address
at G+`0xde1`, and patches a WRITE_DATA into the DCB. The returned EOP token
goes to the common IB builder at G+`0x1615..0x161a` and then to ioctl +16.
The successful VideoOut calls preceding both `810c` failures corroborate
this route. The gc ioctl does not contain a VideoOut handle or flip mode;
those belong to the DCE request. Kernel gc never inspects that PM4 content.

**READ, meaning of “Internal submit error (0)”**: G+`0xa8e..0xaac` prints
the helper's **boolean 0**, not native errno 0. The syscall really failed
with EINVAL, as the trace shows; the builder maps it to `0x80d110ff`.

**Correction to the older S01 shorthand:** `sceGnmSubmitDone` does not
unconditionally issue `8116` followed by `811d`. G+`0x174f..0x176d`
conditionally sends `811d` **before** `8116`, using the pending local
byte at G+`0x1007c` when G+`0x1007d` is set. No `811d` request occurs in
this title inventory. That optional control and `8117` remain unsupported;
the implemented status mapping stays zero/unthrottled.

### Exactly where the old implementation refused the forms

The pre-follow-up `orbis_gc_ioctl` admitted SUBMIT/FLIP, then immediately
tested `submit->queue != 3`. For G's queue 0, that is **unconditionally
EINVAL**, before descriptor copy/validation or `gc_exec.c`. The first
ordinary request has no other envelope control field to reject. The
combined request's zero +24 passes its existing check, while its unused
padding is ignored. The successful combined entry also demonstrates an
attached-device path: without one, `810c` would have returned ENOTTY.
`8116` fell through the switch's ENOTTY default.

Therefore the deterministic refusal is not a payload-size mismatch, title
authinfo gate, unsupported EOP flag, missing workload registration, or a
no-draw renderer limitation. `graphics.c` accepts only Sony sysvec and
the opening aspace for **all** clients; initialization on that same fd
already passes it. That admission policy stays in force.

`gc_exec.c` already constructs a zero-initialized wire SUBMIT with queue
0 and flags 0 for every admitted ioctl queue. The runtime's
`executor.rs::submit` accepts precisely queue 0 / flags 0 and 1..128 IBs.
Existing zero-work handling sends no malformed wire packet. Nonzero
flip tokens go through `orbis_dce_take`'s same-image/FIFO/active/unclaimed
checks and normal `orbis_dce_finish` retirement; token 0 is ordinary work.
Title presentation selection affects observation, not this gc admission.
No change to `gc_exec.c`, DCE token ownership or opgpu's protocol is needed.

### Console behavior, implementation, and remaining assumptions

**MEASURED-CONSOLE, existing records:** S01
[`s01_gc_submit.c`](../../tests/experiments/s01_gc_submit.c) constructs
queue **0** in S2/S3/S4; its
[`app.expected`](../../tests/experiments/s01_gc_submit.app.expected)
records successful ordinary submission, undefined-high-bit masking, and
combined submission with token **0**, with actual label stores. S01
[`s01_gc_probe.app.expected`](../../tests/experiments/s01_gc_probe.app.expected)
G9 records zero-word `8116` returning 0. These already establish the
needed positive admission cases without another console run.

The gc change accepts queues **0 or 3**, preserving existing count limits,
full IB-range validation, masked undefined bits, CCB/DCB ordering and all
transport errors. Other queues remain outside the implemented nonempty
profile. `8116` accepts and preserves exactly the known zero-word form;
nonzero input returns EINVAL (**ASSUMED** error for an unmeasured form).
No suspension is pending in the virtual client (**ASSUMED**); the request
does not send a runtime message, consume a token, advance submit totals,
write a fence/label, or post an event. Protocol SUBMIT_COMPLETE remains a
different operation, as specified in chapter 09 / `graphics/protocol/SPEC.md`.
The kernel and runtime completion path remains responsible for actual work.

This removes the proven front-door refusals. The capture does not establish
that every application IB subsequently passes export/PM4 validation or that
its frames can render. No-draw mode still does no rendering. Any later
execution error must be diagnosed on its own evidence, not turned into a
successful submit to hide it. No per-game policy or Sony bytes were added.

### Follow-up validation

**MEASURED-HOST, this follow-up:**

- `python3 -m unittest discover -s tests/orbis -p 'test_gc*.py'`: **5/5
  pass**, including ASan/UBSan execution of production gc dispatch and
  production forwarding/fork admission. New cases exercise both ioctl
  queues, combined token-zero/nonzero forwarding, preserved caller padding,
  sanitized CCB/DCB packets, malformed flags/queue/count/IB/copy rejection,
  native/foreign-aspace rejection, propagated transport errors without
  published snapshots/totals, and SubmitDone after failed submissions.
  The production wire boundary checks queue 0, flags 0 and the unchanged
  64-bit token. Both graphics-lock interruption errors still propagate.
- `test_dce_exec.py`: **1/1 pass**; `test_opgpu_events.py`: **1/1 pass**.
  Existing production token lifetime/ownership and actual-completion/event
  ordering regressions remain green. These tests use checked host doubles,
  not a live transport or renderer.
- Contract check passes, and `python3 -m unittest discover -s
  tools/contracts` passes **124/124**. The contract now explicitly records
  title queue 0, combined submission's exact fields, and SubmitDone.
- `python3 tests/vhost/build_nodraw.py --out
  /tmp/op-q8o11-title-submit-build` **passes**: **78 production translation
  units compile**, and both `orbis.ko` and `opgpu.ko` link against the real
  pinned FreeBSD headers/flags. `commands.json` and the modules stay under
  that scratch directory. This supported builder reads the source/pins
  and existing generated headers without modifying the FreeBSD checkout
  or shared obj. Log: `/tmp/op-q8o11-title-submit-module-build.log`.
- Guest `gc_boot`, `gc_boot_native`, `gc_exec` and `dce_exec` compile and
  link into `/tmp/op-q8o11-title-submit-guests/`, **UNRUN**. The inert boot
  fixture checks queue-0 IB admission, exact SubmitDone width/input/errors,
  copying-fork/native/Sony-exec isolation and shared-aspace admission. The
  live-runtime fixtures now check queue-0 WRITE_DATA/EOP delivery, title
  combined submissions including nonzero unused padding, real token
  retirement, and SubmitDone leaving pending tokens/labels/events intact.
  The old “queue 0 unsupported” negative fixture now uses nonempty queue 7.
- No-key check **6/6 pass**, 944 code files clean; `git diff --check` passes.

The earlier full-suite result above belongs to the initialization change;
this follow-up ran the focused suites and full module compile/link, without
another kernel gate or full host-suite run. No VM/console execution, Beads,
commit, push, architecture/ADR edit or protected-path write occurred. The
next title run remains the owner's step; no later frame/rendering outcome
is asserted here.

## Retail getter correction (2026-11-03)

### Committed console evidence and ENODEV handling

**MEASURED-CONSOLE:** the owner ran the read-only T6 getter probe in retail
title TMPS10054, process type 0, firmware 11.008.001 (`0x11008001`). The
committed [`t6_gc_title_init.expected`](../../tests/experiments/t6_gc_title_init.expected)
has both run markers and intact guards. It supersedes the earlier assumed
successful TCA-config reply and dynamic status placement:

| Request | Recorded result |
|---|---|
| `0xc004811f` | Raw 19, carry set, ENODEV; the four-byte output is unchanged. |
| `0xc008811b` | Success; address `0x0000000fe0100000`, queried protection 1, readable first u32 equal to zero. |
| `0xc010810b` | Success; `{0x200, 0x200, 0, 0}`, confirming the earlier S01 masks. |

**READ:** the TCA helper at G+`0x64a0` initializes a local word to zero,
issues the ioctl at G+`0x64d2`, and copies it to its caller only on success.
Any nonzero ioctl result returns false, without distinguishing errno.
Initialization sets its scratch word to zero at G+`0x3912` and ignores the
helper's result at G+`0x3919`. The boolean saved in EBX at G+`0x3910` and
tested at G+`0x3931` belongs to the earlier gc-open helper; it is not this
getter's result. Therefore ENODEV does not set the aggregate initialization
error. No special ENODEV exception needs to be added to the VM.

The public `sceGnmGetNumTcaUnits` at G+`0x760` takes its failure branch at
G+`0x7a3` and returns two. `sceGnmLogicalTcaUnitToPhysical` at G+`0x6f0`
takes its failure branch at G+`0x731` and selects the identity nibble table
`0x10`. The earlier two-TCA inference describes the library fallback;
it does not establish a successful raw ioctl reply of zero. The gc device
now returns ENODEV without writing its argument. CU-mask values are unchanged.

### The fixed virtual layout and the VM

**READ:** Gnm's pointer global G+`0x10038` initially contains the virtual
address `0xfe0000000`. Its helper at G+`0x2c0` allocates 64 KiB of type-3
direct memory, aligned to 64 KiB. At G+`0x31f` it calls
`sceKernelMapNamedDirectMemory` with that requested VA, length `0x10000`,
protection `0x13` (CPU read/write and GPU read) and flags zero; the returned
VA stays in the global. The helper then zeroes the buffer using `memset`.
Region 5 at offset `0xfff0`, length 16, holds the shuffled CU masks.
A later helper at G+`0x350` changes the 64 KiB buffer to protection `0x10`
(GPU read, no CPU access) using `mprotect`.

| Virtual address | Extent | Purpose and evidence |
|---|---|---|
| `0xfe0000000` | `0x10000` | Gnm direct-memory working buffer, READ above. |
| `0xfe0100000` | First four bytes established | Status word, MEASURED T6; VM mapping extent `0x4000` remains ASSUMED. |
| `0xfe0200000` | `0x4000` | Shared gc doorbell mapping, READ G+`0x5585`–`0x55b9`, consistent with S01. |
| `0xfe0300000` | `0x80000` | Flexible-memory debug area, READ G+`0x55ff`–`0x5621`. |

The status VA is 1 MiB above the direct-buffer VA, leaving 960 KiB after
the 64 KiB buffer. These addresses are near 63.5 GiB, below 64 GiB and
within the GPU's 40-bit VA space. They denote virtual locations, not
direct-memory pool offsets, physical addresses or host pointers. The VM's
direct-memory objects supply separate backing; its address-space metadata
tracks CPU/GPU protections, and opgpu's MAP table supplies GPU mappings
under chapter 09. This CPU-only status mapping needs neither a GPU mapping
nor opgpu forwarding. The native user VA space permits all these disjoint
ranges to coexist.

There is a chronology correction to the premise that Gnm maps the direct
buffer earlier: this library calls the status getter at G+`0x3997` before
calling the direct-buffer helper at G+`0x39b5`. The earlier gc-open helper
at G+`0x5530` maps the doorbell/debug areas. The post-startup retail getter
record does not establish when the status mapping was originally created.
The fixed ranges are disjoint regardless of their creation order.

The gc device now first requests native anonymous/private demand-zero memory
at `0xfe0100000`, with current and maximum protection read-only, using
`MAP_FIXED | MAP_EXCL`. Native VM checks exclusivity under its map lock;
an overlap fails without deleting or replacing the existing mapping. The
graphics/aspace/native-map lock order stays unchanged. The returned status
area remains separate from writable doorbell memory.

**MEASURED-CONSOLE repeat identity:** Gnm's DT_INIT had already called
811b before the owner's T6 probe opened its second gc fd, yet the reply
was still `0xfe0100000`. The previous fresh-allocation/dynamic-fallback
policy was therefore incorrect. The status getter now allocates once and
returns the same address on every subsequent query across fds. The
aspace lock serializes first creation with queries/fork; no global pointer
or per-open allocation survives process VM teardown.

**ASSUMED initial collision error:** an occupied slot before the first
successful creation fails ENOMEM with unchanged output and untouched
existing memory. There is no dynamic fallback. Failed creation does not
set the presence flag, so a later query may retry after the slot is freed.
Gnm's helper at G+`0x6130` copies the returned u64 into global G+`0x100e8`;
submit at G+`0x14e9` dereferences that pointer.

The record establishes address/reuse/current protection/first word. It
does not establish bounds, maximum protection, the remaining contents,
initial-collision error or future throttle updates. The 16 KiB extent,
maximum read-only protection, all-page zero contents and permanently zero
flag remain ASSUMED policies. Native VM cleanup follows the process VM's
lifetime. The probe and committed record are unchanged by this review;
neither setter was measured by the probe.

### Retail-correction validation

**MEASURED-HOST, original retail correction, before the review fixes below:**

- `python3 -m unittest discover -s tests/orbis -p 'test_gc*.py'`: **5/5
  pass**. Production handlers run under ASan/UBSan. Added cases check ENODEV
  with preserved nonzero and zero input, exact preferred VA and reply width,
  an occupied fixed slot surviving dynamic fallback, simultaneous repeated
  queries, reuse after unmap, two failed allocation attempts, other native
  errors without retry, and unchanged output on failure.
- `python3 tools/contracts/contracts.py check`: **pass**, 366 syscalls and
  43 structs against the locked sources. Contract unittests: **124/124 pass**.
  Getter contracts cite the committed retail record and mark the remaining
  mapping policies ASSUMED.
- `python3 tests/vhost/build_nodraw.py --out
  /tmp/op-q8o11-retail-gc-build`: **pass**, 78 production translation units
  compile and both `orbis.ko` and `opgpu.ko` link using pinned FreeBSD
  flags/generated headers. Outputs and `commands.json` stay under that
  scratch directory; log `/tmp/op-q8o11-retail-gc-build.log`. No source,
  pin or shared-object-tree write is needed by this supported builder.
- Guest `gc_boot` and `gc_boot_native` compile/link through the gc test
  suite, **UNRUN**. The updated fixture checks the measured getter replies,
  zero/read-only status memory, collision preservation and recovery, repeat
  query lifetime and separation from a synthetic GPU-visible anonymous
  neighbor at `0xfe0000000`. This neighbor exercises VA separation; it does
  not claim to reproduce direct-memory backing.
- The probe compiles with freestanding FreeBSD x86-64 flags and
  `-Wall -Wextra -Werror`, using the local ps4abi runtime header; output
  `/tmp/op-q8o11-retail-probe.o`. Only its comment header changed.
- No-key tests: **6/6 pass**, 944 code files clean. `git diff --check` passes.

No new VM or console run, commit, push, Beads operation or protected-path
write occurred. The full kernel gate was not rerun; its earlier sandbox
failure is recorded above. This correction uses the module build and
focused host checks, not a claimed full-kernel or live-title validation.


## Review fixes: status identity and title EOP routing (2026-11-03)

The owner clarified that the committed T6 getter is a repeat after Gnm's
DT_INIT on a different fd. The current status implementation and tests
above replace the earlier fresh-allocation policy. Host and guest expected
addresses are literal `0xfe0100000`, independent of the production macro;
protection, zero word, ENODEV and CU masks retain their measured values.
Host coverage asserts no allocation on repeats even with an injected
allocator failure, including close/reopen after both gc fds are closed.
Fork coverage checks presence inheritance and fresh exec metadata. Guest
coverage now expects identical repeat/second-fd addresses and retains the
mapping until process exit.

**READ/S03 title EOP evidence:**
[`s03_equeue_gpu.c`](../../tests/experiments/s03_equeue_gpu.c), header/G2,
registers filter **-14, ident/data 0x40** as `sceGnmAddEqEvent` with the
EOP id. [`s03-equeue.md`](s03-equeue.md), “−14, GPU”, identifies
`sceGnmAddEqEvent` at library G+`0x2280`: ident/data come from its event id,
with `sceGnmGetEqTimeStamp` consuming the high timestamp bits. The installed
retail title's [`s03_equeue_gpu.app.expected`](../../tests/experiments/s03_equeue_gpu.app.expected)
records successful G2 registration; its idle waits contain no EOP and do
not themselves measure EOP delivery. The compositor's **-14/0x41**
`SceCompositorGcEop` subscription and r71/r72 submit/interrupt association
are documented in [`t5-nodraw-executor.md`](t5-nodraw-executor.md), “EOP”.

The gc ioctl already admits title queue **0** and compositor queue **3**.
It now passes that queue through both ordinary and combined forwarding
into `gc_target::eop_ident`: queue 0 selects **0x40**, queue 3 selects
**0x41**. The callback uses the captured ident for both the kevent ident
and data's low 16-bit event type, retaining the existing timestamp packing.
It still targets the submitting process/image, after the actual selector-2
LABEL and before SUBMIT_COMPLETE. Wire SUBMIT remains queue 0/flags 0;
no protocol, PM4 interpretation, completion ordering or game policy changed.
The whole-aspace export/pin limit is unchanged.

Host forwarding tests cover both queue-to-ident selections and queue
preservation at the ioctl boundary. Production RX/callback tests check
both literal event ids and timestamp/type packing, duplicate suppression,
image/context/epoch isolation and actual-completion ordering. The guest
`gc_exec` fixture retains queue-3/0x41 coverage and separately subscribes
to queue-0/0x40; combined queue-0 `dce_exec` uses 0x40 as well. Guest
fixtures remain UNRUN.

### Review-fix validation

**MEASURED-HOST:**

- `python3 -m unittest discover -s tests/orbis -p 'test_gc*.py'`: **5/5
  pass**, including production dispatch/forwarding, allocation-count and
  collision checks under ASan/UBSan, plus boot guest compilation/linking.
- `test_opgpu_events.py`: **1/1 pass**, using production RX and callback;
  `test_fork.py`: **2/2 pass**, including copied/shared status state and
  fresh exec; `test_dce_exec.py`: **1/1 pass**.
- `python3 tools/contracts/contracts.py check`: **pass**, 366 syscalls and
  43 structs against locked orbdata/orbsdk/FreeBSD. Getter and submit
  contracts now record stable status identity and the two EOP ids.
- `python3 tests/vhost/build_nodraw.py --out
  /tmp/op-q8o11-review-gc-build`: **pass**, 78 production translation units
  compile and both `orbis.ko` and `opgpu.ko` link. Outputs and
  `commands.json` stay in scratch; log `/tmp/op-q8o11-review-gc-build.log`.
- Guest `gc_boot`, `gc_boot_native`, `gc_exec` and `dce_exec` compile/link,
  **UNRUN**. Executor artifacts are in `/tmp/op-q8o11-review-guests/`.
- No-key check: **6/6 pass**, 944 code files clean; `git diff --check` passes.

`MAKEOBJDIRPREFIX=/tmp/op-q8o11-review-check-obj tools/check.sh kernel`
returns 1 at pins: Git cannot create temporary backing files in the
read-only FreeBSD checkout (`Operation not permitted`). The resulting
patch-check errors do not establish a pin mismatch. Keys/contracts/build
are skipped by that gate; the standalone checks/module build above pass.
Log: `/tmp/op-q8o11-review-check-obj/check/20261103-185040/pins.log`.

No VM/console run, commit, push, Beads operation, architecture/ADR edit,
pin change or whole-aspace export-limit change occurred.
