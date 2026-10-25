# T2 / S26: compositor GC/gbase/DCE boundary

2026-10-25, `spike/s26-gc-dce`, follow-up to `0f94cdf` (base `af7bda4`). Observation prototype;
no GPU executor, completion producer, or architecture change.

**Result (MEASURED, supervisor S24 r71-s26):** the original GnmCompositor
publishes **`SceBootStatusFlags 0x4` itself** at 6.666 s, with this inert
prototype and **no GPU execution or kernel label writes**. ShellCore publishes
`0x80` at 9.006 s. The compositor survives until harness shutdown.

The new regression is a missing **gbase memory-pstate query**, not an observed
VirtualQuery failure: newly successful gbase open lets ShellCore's power-mode
path call SysCore, whose `sceKernelGetMemoryPstate` receives ENOTTY and aborts.
This follow-up implements the exact get/set contracts with bounded virtual
state. The repeating compositor EBADF is an optional **camera attachment poll**
against the fd left at -1 after `/dev/camera` failed to open. It does not block
boot-flag publication. A subsequent real S24 run is supervisor-owned; the fix
is validated below with host tests and a focused VM.

## R71 measured sequence and SysCore regression

Evidence read without running S24:
`~/src/orbkit-dev/obj/s24/runs/r71-s26/{trace,cores,console,klog,stdout,terminal}.txt`,
compared with `r70-s26` and `r69`. Runtime/module addresses below come from
`trace.txt` map records. Only decrypted **userspace** ELFs/SPRXs were read;
`libkernel_sys.sprx` is the userspace syscall library, not a kernel image.

| R71 time / trace lines | MEASURED observation |
|---|---|
| 5.968 s, 2197–2198 | Compositor PID 1061's `0xa` CPU EVF wait returns. |
| 6.646–6.648 s, 2389–2408 | GC fd 12 → gbase fd 14 → GRAPHICS `0x41` → gbase `0xc0304510` succeeds → GRAPHICS `0x84` → DCE fd 15. No doorbell/gbase mmap on this boot path. |
| 6.650 s, 2416–2422 | DCE op 0 opens **port 1**, assumed handle 2; op 9 → mmap offset `0x4000`, size `0x4000`; op `0x1f/12` registers labels at `0x8003f40a0`. No conditional external-provider `0xc0588212` request. |
| 6.655–6.656 s, 2457–2466 | Flip rate 0; DISPLAY idents **`0x7010000000000`** (vblank) and **`0x51000000000000`** (set-mode); blank-after-resume selector 2; pipe selector 9, port 1, mode 2. |
| 6.658–6.659 s, 2471–2487 | Attribute slot 0 → op `0xc` succeeds → 572 succeeds for each direct surface → buffers 0/1 registered; repeat attribute slot 1 and register **indices 8/9** over the same surfaces. Queries describe direct range `0xff2000000..0xff3200000`, offset 0, prot `0x33`, type 3, direct flag 2. Surfaces: `0xff2008000` and `0xff2800000`. |
| **6.666 s, 2519** | Original compositor EVF setter, pattern **`0x4`**, changes **`0x20264a → 0x20264e`**, errno 0. This is measured boot success for this flag. |
| 6.669 s, 2520–2522 | Pre-submit `0xc0088101` succeeds with input 3. First `0xc0108102` has **queue 3, count 3**, and is refused EINVAL by the queue-0-only observer. No accepted `gpu submit`/`gpu ib` records exist in r71. Rendering has not been implemented. |
| 8.689–8.692 s, 9209–9250 | Compositor recovery issues unsupported GC `0xc0088111`, reopens GC, re-registers events/clock query, and requests DCE op `0x15` (unsupported), then a flip. These are after the successful `0x4` setter. |
| **8.725 s, 9416–9420** | SysCore PID 1055 opens gbase **O_RDONLY, fd 0**, issues **`0x40084516`**, receives **ENOTTY 25**, then emits SIGBUS on the assertion path. |
| 9.006 s, 10922 | ShellCore PID 1062 sets **`0x80`** itself, `0x70265e → 0x7026de`. |
| 322.199–322.875 s, final compositor records | Camera poll continues until shutdown; main kevent is interrupted, compositor exits with reason 2 during harness teardown. It did not die with SysCore. |

### Cause: successful open exposed an incomplete pstate contract

**MEASURED:** r71 `cores.txt:152..200` identifies SysCore's crashing thread
`SceSysCoreIpcDispat`, RIP **`0x8000c5954`**. Map records at trace lines
598/600 place `libkernel_sys` at `0x800000000` and `libSceLibcInternal` at
**`0x800090000`**. Subtraction gives libc offset **`0x35954`**, inside the
exported **`abort`** at `0x35950`: **READ** instruction `int $0x44`, followed
by UD2. This is an explicit userspace abort trap, not evidence of a faulting
GPU or an invalid query mapping. The trace labels its resulting SIGBUS as
`signal-send 10`; no `kill` call is required by the read abort implementation.

**READ:** backtrace return PC `0x405825` maps to SysCore `0x5825`, immediately
after its imported `abort()` call at `0x5820`. Caller chain includes
`0x413c68 → 0x413a41 → 0x40e207`, matching the UMD memory-pstate IPC path.
At SysCore `0x5657`, `sceKernelGetMemoryPstate(&current)` is required to return
zero. Failure takes `0x565e → 0x57f5`, prints the assertion, then aborts.
`terminal.txt:168` records `umd_manager.cpp:1346`, `ret==SCE_OK`, actual
**`0x80020019`** (ENOTTY). This matches the immediately preceding gbase ioctl
failure, including the source errno. **No SysCore 572/vquery call is present
in this trace.** VirtualQuery's implementation is unchanged by this fix.

**READ:** `libkernel_sys.sprx` exported `sceKernelGetMemoryPstate` at
`0x1e5d0` opens `/dev/gbase` O_RDONLY (`0x1e5fc`), issues an **8-byte OUT**
**`0x40084516`** (`0x1e609/0x1e617`), copies the **low u32** to the caller
(`0x1e642..0x1e645`), then closes. Exported `sceKernelSetMemoryPstate` at
`0x1e520` opens O_RDWR and sends **4-byte INOUT `0xc0044511`** at
`0x1e55f/0x1e56e`, then closes. SysCore accepts current/desired states only
in **0..255** (`0x5601..0x5610`, `0x5667..0x5674`) and also aborts if its
later SetMemoryPstate call fails (`0x5761..0x5768`). Both requests are needed;
successful open alone was insufficient.

**MEASURED comparison:** r69 trace `9485..9487` and r70 trace `9419..9421`
show ShellCore's gbase opens failing ENOENT. Both terminal logs say
`Power Mode Change: NAVIGATION`, then `Cannot open(/dev/gbase). 0x80020002`;
SysCore never opens gbase in either trace and remains alive until normal
harness teardown (exit reason 2). R71's corresponding ShellCore open succeeds
at `9372`, followed by clock requests and a memory-pstate query at `9410`,
then its IPC request at `9412`. SysCore's fatal query follows immediately.
The changed availability of gbase explains the regression independently of
the compositor's successful flag publication.

**READ:** ShellCore `0x588fc0` opens gbase at `0x589014`; a negative fd
branches through `0x5893be` directly to its exit at `0x589846`, bypassing
power settings and the pstate IPC. With a valid fd, `0x589371/0x589411`
queries `0x40084516` and compares low u32 with the desired value. Mismatch or
query failure calls imported **`sceApplicationSetMemoryPstate`** at
`0x589388/0x589424` (PLT `0xe20a80`). Thus the older open failure was a
ShellCore early return, not an established graceful fallback inside SysCore.

**ASSUMED fix:** maintain one virtual platform pstate, initially **0**, under
the observer sx lock, shared across Sony files for the module's lifetime.
GET returns exactly `{current_u32, 0}`; the high word is assumed reserved,
since the wrapper only establishes the low word. SET records only values
0..255, preserves its input, and never changes clocks, voltage, memory or GPU
execution. The shared lifetime is necessary because both wrappers close
their fds. Reload resets it to 0. Native access remains refused. Unknown or
altered request identities remain ENOTTY. A zero reply also lets ShellCore
skip a redundant IPC when its desired state is zero; SysCore's own get/set
sequence now succeeds if reached. This is virtual observation state, not
retail power-management behavior. The fix's full S24 outcome is not yet
measured; no S24 was run for this follow-up.

### The repeating `ioctl(-1, 0xc0148e1e)` is camera polling

**MEASURED:** r71 compositor `trace:2180` fails
`open("/dev/camera", O_RDWR)` with ENOENT. The first repeating ioctl occurs
at **6.663 s** (`2505`), **before** the `0x4` setter; subsequent failures are
about one second apart through **322.070 s**. This is a separate thread: its
argument stack is `0x7fffffbf3f58`, while main initialization uses the main
stack near `0x7fffffffb...`.

**READ:** `libSceCamera.sprx` is mapped at `0x800340000` (trace `2174`).
Initializer `0x5d0` opens the literal `/dev/camera` at `0x638`, stores the
returned fd at **module+`0x1804c`** (`0x63f`), and on failure prints an error
and continues (`0x76d`). That stored fd is -1 in this run.
`sceCameraIsAttached(0)` at `0x7f80 → 0x7fa8 → 0x4240` issues the
**20-byte INOUT `0xc0148e1e`** at `0x4254/0x4272` using that fd. It returns
true only if ioctl succeeds and the first output u32 is 2; EBADF makes it
return false. The full 20-byte layout is not established by this read.

The compositor's optional camera worker is created by `0x35f0` before boot
publication. Worker `0x3680` calls `sceCameraIsAttached` at `0x3891`, sleeps
**one second** at `0x38a5`, and retries at `0x38ac` until attached. This
accounts for both the request number and timing. **MEASURED consequence:** it
does not prevent `0x4`, and main has already issued its separate GC submit.
**READ consequence:** camera background/frame acquisition cannot progress;
no GPU label, fence, event, or power-management reply is requested by this
ioctl. Creating a fake camera attachment would send it further into an
unimplemented camera path. Camera support is outside this regression fix.

## Evidence and execution limit

- **MEASURED, earlier runs:** S24 r68/r69 are recorded in
  [AV control](t2-av-control.md) and [GPU-only dmem](t2-dmem-gpu-map.md).
  DISPLAY `0x8` is published by SysAvControl; the compositor's `0xa` wait
  returns. Its private GPU mapping succeeds in r69, then GC open fails
  ENOENT. ShellUI still waits for `0x4`.
- **MEASURED, initial GC/DCE session:** attempting an exclusive scratch-file create
  at `~/src/orbkit-dev/obj/.s26-write-probe` failed with
  `[Errno 1] Operation not permitted`. This path resolves into
  `/Volumes/Dane/orbkit-dev/obj`, outside the writable sandbox roots.
  `syscore_explore.py image --kernel` both writes `<obj>/s24` and builds
  into the shared object tree. It was not run; neither was a substituted
  firmware/S24 image run. The requested fallback is a focused VM test.
- **MEASURED, supervisor r70-s26:** read-only evidence at
  `~/src/orbkit-dev/obj/s24/runs/r70-s26/{trace,cores,stdout,klog}.txt`.
  `trace.txt:2014..2016`: compositor PID 1059's `0xa` EVF wait returns;
  `2199..2206`: GC opens as fd 12, then `/dev/gbase` open returns ENOENT.
  `cores.txt:84..95`: SIGILL in assertion code, return PC `0x40af1b`,
  frames `0x40e7ec → 0x406a26 → 0x407fec`. These match the read path below.
  No compositor GC ioctl, submit or `0x4` setter is observed. `klog.txt`
  is a late ring snapshot dominated by ShellCore unsupported diagnostics;
  it does not preserve the early device inventory.
- **MEASURED, r70 VideoOut dependency:** SysAvControl's splash path admits
  attribute `0xc0308207` (`trace:352`), then op `0xc` fails ENOTTY
  (`353..355`), syscall **572 is ENOSYS** (`356..357`), and buffer
  registration returns `0x80290013` (`stdout:118`). That last error is
  produced by VideoOut's VirtualQuery/direct-memory checks, **not** a
  measured failure of the buffer ioctl: no `0xc0308206` was reached.
- **READ:** only decrypted **userspace** files under
  `~/src/orbkit-dev/obj/ps4fw-11.00/11.00` were disassembled:
  `system/sys/GnmCompositor.elf`,
  `system/priv/lib/libSceGnmDriver_sys.sprx`, and
  `system/common/lib/libSceVideoOut.sprx`. Import/export names were matched
  through their ELF symbol/PLT relocations and local orbdata's ps4libdoc
  NID names. No kernel image was opened or disassembled. Addresses below
  are module-relative virtual offsets; compositor offsets use the ELF
  load base, not the guest's relocated address.
- **MEASURED, S01:** title-context GC INFO16 returns
  `{0x200,0x200,0,0}`; pre-submit, empty submit, SubmitDone and real
  WRITE_DATA submits succeed. Undefined IB high bits are accepted.
  Standalone/root GC open fails. The DCE probe opens the node but port-open
  returns EBUSY. These distinct access contexts must not be conflated.
  Sources: `tests/experiments/s01_gc_{probe,submit}.app.expected`, their
  standalone `.expected` files, and `s01_dce_probe.expected`.
- **ASSUMED:** every virtual device reply beyond those measurements is a
  local observation policy. It does not describe the retail driver's
  hardware state. Layouts come from callers, not from guessed kernel structs.

## Original startup path (READ; r71 measurement above confirms the device sequence)

This table retains static caller offsets; the r71 table above supplies runtime evidence.
Concurrency can interleave the background event thread, AV and other services.

| Order | Caller and operation | Evidence / consequence |
|---|---|---|
| 1 | Compositor `0x7fde`: wait on `SceBootStatusFlags`, pattern `0xa`, AND, no timeout | CPU EVF wait for GPU `0x2` from SysCore and DISPLAY `0x8` from SysAvControl; no PM4 writes either bit. Earlier S24 measurement establishes this wait. |
| 2 | `0x69e0 → 0xb1f0`: allocate CPU/direct working memory and the private GPU-only region | Default private region: VA `0xffc000000`, 16 MiB, alignment 2 MiB, type 10; the earlier dmem note records exact mmap inputs. |
| 3 | `0xe7e0 → 0xac60 → 0x2cc20`: `sceGnmSysOpen` | System library `0x3470 → 0x4b50`, `open("/dev/gc", O_RDWR)`. This path does **not** issue INFO16 or mmap the doorbell. Those are separate GnmDriver paths, not measured compositor boot requirements. |
| 4 | `0xac91..0xace8`: create `SceCompositorGcEop`, publish `Sce.Debug:Gnm` property, create `SceCompositorCrashEventFlags` | Initialization/bookkeeping, no command execution. |
| 5 | `0xacfb`: `open("/dev/gbase", O_RDWR)` | **MEASURED r70 fatal blocker.** Negative fd branches to `0xaeb8`, calls `_Assert` at `0xaf16`, then UD2. This continuation adds the node/rule and shared-page observer. |
| 6 | `0xad1c`: `sceGnmAddEqEvent(kq, 0x41, NULL)` | `SceCompositorGcEop`; Sony GRAPHICS filter -14, existing event adapter. No registration ioctl. |
| 7 | `0xad3a`: gbase ioctl `0xc0304510` | 48-byte INOUT clock query. It reads u32 at outer +16, zero-extended into u64 `0xd7110`, used as a clock denominator. Ioctl failure logs and continues with stack content; blanket success/zero is not a coherent clock reply. Prototype returns **ASSUMED** 27,000,000 at +16, all other words zero. Only this field is established; the full clock layout, retail value and units remain unresolved. |
| 8 | `0xad7d → 0xe6b0`: `sceGnmAddEqEvent(kq, 0x84, NULL)` | Separate `SceCompositorProcEventHandler` queue, GRAPHICS subscription. Its worker was created earlier at `0xe2c9`; the idle worker is independent of initialization completion. |
| 9 | `0xe7ec → 0x8ec0 → 0x9010`: `sceVideoOutOpen(0, 2, 0, NULL)` | VideoOut opens DCE once per process. Public bus 2 maps to internal port 1 (`0x102e..0x1038`); the built-in provider id is 0 and skips the conditional public event-state page. Then port operation `0xc0308203` op 0 writes nested u64 handle through outer +32. Then op 9 writes nested offset/size through +16/+24; mmap SHARED, prot `0x33`; op `0x1f`, selector 12 registers mapped base+`0xa0`, 12 labels. |
| 10 | `0x9036`, `0x9063`, `0x9078`, `0x9087`, `0x90bf` | SetFlipRate(0): request op 6; create `SceCompositorVideoOut`; AddVblankEvent and AddSetModeEvent: kevent DISPLAY -13; blank-after-resume: op `0x1f` selector 2/value 1; pipe mode: selector 9 with port index and mode 2. Extra privilege call is conditional on Neo mode. |
| 11 | `0x8f34 → 0x92f0 → 0xa1e0`: allocate/register default two output buffers | `0xc0308207` attribute slot → op `0xc` pending-configuration query → syscall 572 per surface mapping segment → one `0xc0308206` per buffer. The detailed continuation below includes a second attribute set over the same two surfaces on the default mode path. These calls do not imply a flip. |
| 12 | `0xe7e0` finishes command-context initialization; `0x69e0` initializes resources, tables, listeners and event flags | Initializers build command words/resources on the CPU. Main render-loop entry is separate (`0x80b4 → 0x6dc0`). No submitted compositor stream was captured here. |
| 13 | `0x8018..0x8021`: set `SceBootStatusFlags` `0x4` if `0x69e0` returned zero | The original process owns this setter. The device never sets it. ShellUI's already documented `libSceComposite`/Psm wait can then return; no new ShellUI/VideoOut runtime execution is claimed. |

`libSceGnmDriver_sys`'s independent `sceGnmSysGetClientNumber` at `0x34f0`
uses **`0xc0048113`**, output u32. The prototype returns assumed client 1.
Do not mistake the title's INFO16 measurements for this query. System
`sceGnmInitialize` at `0x3650` is a trivial successful return.

### Lookahead inventory and what each call needs

**READ**, following `0x69e0` and its initialization callees through return to
`0x8018`. This inventory includes indirect CPU command builders separately
from submission; no direct GC submit call occurs in that initialization path.
The normal mode is 0; alternate mode 4 registers an extra output set first.
The event worker may interleave an idle wait, but no synthetic event is needed.

| Order after GC open | Request / caller | Required observer behavior and implementation |
|---|---|---|
| 1 | gbase open, compositor `0xacfb` | Sony-only fd, same opening-aspace/lifetime checks as GC/DCE; implemented. |
| 2 | GRAPHICS event `0x41`, compositor `0xad1c`, GnmDriver `0x1f20` | Existing idle kevent registration, no ioctl or completion; admitted. |
| 3 | gbase `0xc0304510`, 48-byte INOUT, `0xad3a` | Defined nonzero u32 +16 prevents division by zero at `0xad71`; added assumed scale 27 MHz, zero remaining words. Not an assertion of retail clock behavior. |
| 4 | GRAPHICS event `0x84`, compositor `0xad7d → 0xe6b0` | Existing separate process-event queue; admitted without producing an event. |
| 5a | Public VideoOut open `(0,2,0,NULL)`, compositor `0x9023`, VideoOut `0xaad0` | Bus 2 resolves to port 1 through provider id 0. **Correction:** `0xadac/0xade6` tests provider id, not port: the built-in DCE provider skips `0xae42`. For nonzero external providers the conditional DCE `0xc0588212` precedes provider-open: u32 op 0/+0, u32 port 1/+4; writes inline u64 mmap offset/+8 and size/+16. **Added conditional support:** distinct zeroed 16 KiB event-state RAM at offset `0x14000` for port 1; no event generation. That branch maps SHARED `0x33`; it is not an expected default compositor call. Op 1 releases admission; op 2 is a later event-data path, not required here, and remains unsupported. |
| 5b | Built-in provider VideoOut open `0x580` | Once-only library initialization opens DCE; using that fd → `0xc0308203` op 0 nested u64 handle → op 9 nested offset/size → shared mmap `0x33` → op `0x1f` selector 12, labels at base+`0xa0`; already implemented. For port 1 the assumed handle is 2 and label offset `0x4000`. |
| 5c | Optional provider-open feature setting, VideoOut `0xe78..0xea4` | AppInfo/SDK-dependent DCE op `0x1f`, selector 13, value `0x10000000`. **Added:** record only this exact mask. Ordinary system-open path need not take the branch. Optional AV metadata helper `0xdd50 → 0xd800` uses existing AV userspace/IPMI; its return is ignored by provider-open, no new GPU action. |
| 6 | SetFlipRate(0), `0x9036` | DCE op 6, admitted virtual state. |
| 7 | AddVblankEvent / AddSetModeEvent, `0x9063/0x9078` | Existing DISPLAY -13 kevent subscriptions; no DCE registration ioctl and no event generation. |
| 8 | SetBlankAfterResume, `0x9087` | DCE op `0x1f`, selector 2, value 1; already recorded. |
| 9 | Conditional AddBuffer4k2kPrivilege, `0x909f` | VideoOut `0x3c80` only changes its own privilege bit; no ioctl. |
| 10 | SetDcePipeMode, `0x90bf` | DCE op `0x1f`, selector 9, port and mode 1/2; already recorded. |
| 11a | SetBufferAttribute then RegisterBuffers, `0x92f0 → 0xa1e0 → VideoOut 0x7420` | CPU attribute construction, then `0xc0308207`: handle, byte +8 slot, +9 update flag, +12 format, +16 tiling, +20 pitch, +24/+28 width/height. Existing opaque slot admission suffices for the caller; no scanout promised. |
| 11b | VideoOut `0x6b84 → 0x3d30` after attribute | DCE op `0xc`, handle, nested output at +16, length 64 at +24. **Added:** exact 64 zero bytes, first u64 0 = no pending configuration. This exits at `0x3e92`; the op 8 apply/ack branch is unreachable under this reply. Size/pointer errors fail. |
| 11c | VideoOut `0x6f70 → 0x7050` before each buffer ioctl | **Added syscall 572 subset:** address, flags 0, output pointer, size 72. Return live direct alias bounds, synthetic direct offset, actual CPU plus recorded GPU permissions, memory type, direct bit 1 at +32. VideoOut requires that bit and GPU READ, checks contiguous direct offsets and 64 KiB low-bit agreement, then advances by returned end. It does not dereference an IB. |
| 11d | VideoOut `0x72c1` for each of two surfaces | `0xc0308206`, single buffer VA with index and attribute slot; already implemented. No array/count interpretation, pending flip or label write. |
| 11e | Compositor `0x96fd → 0xa1e0` when initial mode is 0 | Register the same two surfaces as a second attribute set (attribute option 7, index offset from compositor state +`0x12`; measured default offset 8). Repeats 11a–11d. Four attribute slots and 16 buffer indices already suffice. |
| 12 | Remaining `0xe7e0`, `0x11610`, `0x86b0`, `0x35f0`, `0xceb0`, `0x6ad0`, `0x4a00`, EVF/listener setup | CPU command/resource construction and optional worker, local socket bind/listen/nonblocking setup; no additional direct gc/gbase/dce ioctl found on the initialization path. Existing memory, IPC and HMD contracts can still expose independent failures. |
| 13 | Compositor `0x8021` | Original CPU setter publishes `SceBootStatusFlags` `0x4`; kernel observer does not set it. |

**READ, after the setter:** gbase `0xc0044512` at `0xa672`, called from
main-loop `0x7cbc`, carries a u32 mode 0/1. Pre-implemented as per-file
recorded state, invalid values refused. This extra admission does not execute
commands or supply an event. GC initialization/version replies listed below
remain available, but title INFO16/doorbell mmap are not newly invented
compositor boot calls.

The VirtualQuery implementation is deliberately a **partial prototype** in
`sce_gpu_query.c`. It returns only verified live direct aliases: metadata must
say DIRECT and the live VM object must be one of this aspace's dmem objects.
Its bounds are the intersection of the metadata and live VM entry; split
mappings preserve adjusted object offsets. CPU protection comes from the VM,
GPU bits/names from metadata, type from the dmem object (or explicit mtype).
Guards/submaps/holes/stale mappings fail; ordinary GPU RAM, flexible/pool/image
queries and next-range flags are unsupported. The 72-byte record is initialized
before copyout, and no host physical address is exposed. Fields through +32
are **READ**; name/padding layout and unsupported-error policy are **ASSUMED**.
This removes the concrete ENOSYS blocker without claiming a complete 572 ABI.

r70's global AV DCE ops `0xf/0x10/0x14` and ShellCore op `0x1e` are separate
caller paths, outside this compositor pre-setter inventory; they remain
unsupported. In particular there is no blanket success for group `0x82`.

### Correction to the S01 buffer-register reading

**READ:** VideoOut `0x7420` iterates the caller's address array itself;
`0x7595` loads one address and `0x7599` calls its inner wrapper. The ioctl
at `0x72c1` is **one buffer**, with handle +0, buffer index u32 +8,
attribute slot u32 +12, buffer VA u64 +16, optional right-eye VA +24,
u64 boolean +32 and trailing zero/padding +40. It is **not** an address-array
pointer plus count. S01's table is inaccurate at this point. The prototype
and its tests use the corrected caller layout; the historical note is unchanged.

Likewise op `0x1f` is a second multiplexer. Selector 12 is label registration;
selector 2 and selector 9 have different meanings. Accepting every `0x1f`
as a label pointer would misinterpret the original boot calls.

## Waits, labels and the execution boundary

**MEASURED:** r70 stopped before gbase; r71 reaches its first submit after publishing `0x4`, but that submit is refused (queue 3). No accepted real-compositor IBs are recorded.
There is no guest VA, submitted-IB index or dynamic PM4 offset to report.
The focused fixture below supplies its own small IB and establishes the
non-execution invariant only. The dynamic first GPU dependency beyond the refused submit remains unresolved.

**READ:** the earliest blocking wait in the documented boot path is the
`0xa` EVF wait above. Its writers are CPU services, not PM4. The early
background worker blocks at compositor `0xe385`, an infinite equeue wait
on `SceCompositorProcEventHandler`; this is an idle service thread, not a
fence blocking initialization. Its `0x84` GNM subscription does not itself
establish outstanding GPU work.

**READ, later main-loop candidate:** `0x7909` calls `0xf370` to append the
last packet of a DCB; `0x790e → 0xec60 → 0xbb90` flushes the descriptor
batch through GnmDriver. The regular submit wrapper is
`0xaf70 → sceGnmSubmitCommandBuffers`; foreign-client batches use the
separate `sceGnmSysSubmitCommandBuffersWithPid` path. At `0x7985 → 0xec70
→ 0xa6c0`, the compositor calls `sceKernelWaitEqueue` at `0xa715`, one
event, **2,000,000 microseconds timeout**, queue `SceCompositorGcEop`, whose
registered GNM ident is **`0x41`**. This is a concrete GPU-wait candidate,
not evidence that it was reached in S26. It precedes the loop's later
VideoOut wait (`0x7bb6 → 0x9dc0 → 0x9e22`), which drains pending flips and
observes set-mode events.

**READ:** the producer at `0xf370 → 0x18320` emits
`EVENT_WRITE_EOP` (type 3, opcode `0x47`, header `0xc0044700`), with:

- event type `0x14`, index 5; caller cache-action field `0x38`;
- address **`*(u64 *)(compositor_base + 0xe5280) + 0x208`**;
- `DATA_SEL=4` (GPU counter/timestamp), `INT_SEL=2` (interrupt after write),
  destination memory; the immediate data words are zero and are **not** the
  timestamp value;
- the address/control builder at `0x183b4..0x183dc` writes the six-word
  packet into the current DCB before the batch is submitted.

This timestamp area is an allocation initialized at `0xe8d0`, separate from
the DCE flip-label area. Completing it requires a stream executor's ordered
EOP action, followed by the GNM event. Writing 1 to all DCE labels would
neither implement that action nor establish the framebuffer's completion.
Other EOP timestamps target offsets +`0x100`, +`0x200`, +`0x210`, +`0x218`
in this working area; the actual first submitted batch must determine which
preceding commands, writes and waits are dependencies.

**READ, separate flip path:** the S01 GnmDriver prepare-flip patch writes
`WRITE_DATA` (opcode `0x37`, value 1) to the registered DCE buffer label
plus `8 * buffer_index`. A DCE flip token associates this with a GC submit;
no kernel-generated label write is required. An ordinary non-EOP flip,
including blank index -1, is a DCE request rather than that packet patch.
Do not conflate the EOP timestamp, a DCE flip label, SubmitDone, an event
registration, or a boot EVF bit.

### Minimum executor conclusion

**MEASURED r71 conclusion:** the original compositor publishes `0x4` before
its first GC submit, using the inert device contracts. The minimum GPU
executor needed **solely for this boot publication is none** in this run.
This confirms the earlier READ/ASSUMED prediction. It does not establish
successful rendering: queue 3 is still refused, no submitted stream was
accepted/executed, and no labels or completion events are produced.

For subsequent rendering, **READ** establishes a real need for ordered IB
execution, GPU timestamp EOP writes and requested GNM interrupts, plus
faithful DCE flip association/pending-state transitions. Shader draws,
register state, memory transfers, waits and cache ordering earlier in those
IBs cannot be silently discarded. **ASSUMED:** a synchronization-only
executor might advance a wait, but would not establish faithful rendering.
The exact minimal runtime opcode/shader set remains unmeasured until a
bounded dump of the actual submitted IBs is available.

## Prototype contract (ASSUMED unless marked otherwise)

Implementation: `kernel/sys/compat/sce/sce_gpu.{c,h}` and
`sce_gpu_query.c`; nodes GC, gbase and DCE are
0600 root:wheel, exposed in Sony ruleset 100 beside AV. Module load unwinds
all three nodes on failure. Open-file references block module unload, including
fds retained across native exec. Every implemented operation checks the
Sony sysvec and the opening address-space identity; no user pointer is
retained for later dereference. Last close releases per-file state and RAM;
VM object references keep already mapped RAM alive independently.

- GC INFO16 uses the **MEASURED S01** four words. The system client query
  returns 1. Known pre-submit, flush, SubmitDone and exception-enable calls
  succeed without generating a fence. Game-closed, submits-gated and
  SubmitDone-status replies are zero. Unknown full request identities,
  altered sizes/directions, compute queues, debugging and foreign-PID
  submits remain ENOTTY. No blanket group-`0x81` success.
- Gbase shares the bounded inventory, trace, isolation and lifetime policies.
  It supplies the two clock requests and the exact memory-pstate get/set
  requests described above; unknown or
  altered identities fail ENOTTY. A shared 16 KiB zero page at offset 0 is
  available even though no pre-setter gbase mmap was found.
- DCE has four virtual port slots per open, handles 1..4. Op 0 writes the
  nested handle; op 9 returns its own offset and 16 KiB area. Op `0x1f`
  selectors 2/9/12 record blank-after-resume, pipe mode and label admission;
  conditional selector 13 records the exact caller feature mask.
  Op 6 records flip rate; op `0xc` reports no pending configuration. Op `0x13` returns exactly 44 bytes of assumed
  1920×1080 geometry, refresh f32 59.94 (`0x426fc28f` at +16), no monitor
  size/extra flags. Attributes are opaque recorded slot admission, not
  interpreted scanout formats. Buffer registration checks slot/index and
  GPU-readable CPU VA; it does not claim a complete surface-size validation.
  DCE registration pointers retain their full width. **MEASURED-VM:**
  native ASLR placed a shared label area at `0x2f455b9ec000`, above 40 bits.
  This is valid CPU memory, unlike an encodable IB address. The observer
  admits its registration without truncation; it does not establish a GPU
  alias for that address. Real GPU mapping/placement for such areas remains
  unresolved; the focused IB fixture chooses VA `0x200000000` explicitly.
- Flip `0xc0488204` validates port/index/mode and returns nested 16-byte
  status `{0x58,0}` plus a unique nonzero EOP token when requested. Pending
  count increases and **never completes**. Status has current buffer -1,
  zero completion counter/timestamps and the actual pending count.
  Nonzero submit tokens must belong to a live DCE file in the same image
  and are single-use; malformed submissions do not consume them. Token 0
  is accepted as observed by S01. Copyout failure publishes no live token
  or pending flip, even if an earlier nested output was partially delivered.
- Mmap is through Orbis 477, SHARED only, exactly 16 KiB, non-executable.
  GC/gbase admit offset 0; DCE admits eight page offsets (128 KiB total).
  DCE op 9 uses pages 0..3 for labels; event-area allocation uses page
  `4 + port` for nonzero ports 1..3. The otherwise reserved page 4 is
  inert RAM. Event-area state is per file and independent of port-open. The objects are private
  per opening file and backed by zero-filled shared RAM (`OBJT_PHYS`),
  never MMIO or host physical addresses. Aliases of a file/offset share data.
- Submit accepts queue 0 and at most 256 snapshotted outer descriptors.
  Headers must be exactly `0xc0023f00` or `0xc0023300`; address is 40 bits,
  aligned to four; word count is masked to 20 bits and must be nonzero.
  Undefined high bits are masked as **MEASURED S01** requires. Whole IB
  extents must have GPU-read metadata and live, contiguous, non-guard,
  non-submap VM coverage; reservations/uncommitted pools are rejected.
  CPU PROT_NONE does not by itself reject a GPU-readable mapping. This is
  validation at observation time, not pinning/export for future execution.
- Valid submits retain the last sanitized descriptor list and cumulative
  submit/IB/byte counts; each descriptor's address and byte length is traced.
  **The kernel never reads a DCB/CCB stream, writes a GPU label, posts a
  completion event, executes a shader, or sets a boot flag.**
- Bounds: 128 live files total; 128 distinct full ioctl identities per node
  per module load; 32 input-summary bytes; 4096 driver ioctl calls and 128
  accepted submits per file; at most 128 pending flips per port and 128
  issued EOP tokens per DCE file. No record ring silently overwrites
  observations. New identities beyond the inventory ceiling fail ENOSPC,
  with one saturation message; exhausted call/submit/flip budgets fail
  EAGAIN. These are spike limits, not retail ABI claims.

### Tracing and reproduction

The kernel prints each distinct **full** ioctl identity once per node/load,
including size, direction mask and at most 32 input bytes in hex. OUT-only
commands have no input sample. Native ioctl copy/fd/encoding failures before
cdev dispatch cannot be inventoried by the driver.

`tests/orbis/syscore_guest.sh` now listens for `sce:::gpu-op` and
`sce:::gpu-event`, so a subsequent real S24 `trace.txt` includes open,
mmap, every admitted driver ioctl attempt and result (including unknown
requests), every DCE multiplexed request, accepted submits, sanitized IBs,
and original Sony graphics/display event registration identities.
`gpu-event` observes adapter input, not registration success; the existing
syscall failure trace supplies failures. SDT records carry pid/execname/tid
and a per-file ordinal; cross-CPU timestamps need not be a total order.

`gpu-op` has kind, phase, command and eight u64 words:

| Phase | Words 0..7 |
|---|---|
| ioctl | encoded size, direction mask, errno, call ordinal, first 32 input bytes |
| request | DCE op, handle, a, b, c, d, errno, call ordinal |
| submit | queue, IB count, flip token, submit ordinal, cumulative IB count/bytes, 0, 0 |
| ib | descriptor index, header, IB VA, byte size, submit ordinal, 0, 0, 0 |
| mmap | offset, size, native CPU protection, 0, 0, 0, 0, 0 |
| vquery (kind dce, command 572) | input address, errno, start, end, direct offset, protection, type, flags |

The supervisor owns subsequent S24 execution. This follow-up reads r69/r70/r71
output and decrypted userspace; it does not build, run or write the S24
object tree. The next acceptance observation is SysCore surviving the
previous pstate failure while the compositor still publishes `0x4`.
If a render-loop submit is reached, use `gpu ib` records for a bounded guest
memory dump and correlate EOP targets with stopped waits; no actual-compositor
IB dump has been taken here.

## Initial GC/DCE validation (before r70)

**MEASURED-HOST:** 632 Orbis tests pass, eight environment skips; 117
contract host tests pass. The production observer is executed with ASan and
UBSan against the existing VM/dmem doubles, covering masking, whole-range
GPU permissions, VM holes/guards, malformed/copy-fault requests, unchanged
inputs, failed-output state, token ownership/single use, isolation, object
and module lifetime, diagnostic and submit ceilings. After final observer
changes its focused two-test suite passes again. All 45 module translation
units compile/link with the existing real FreeBSD kernel flags/headers in
private scratch. No shared object tree or FreeBSD source was modified.
`contracts.py check`, shell syntax and `git diff --check` pass.

**MEASURED-VM:** final focused 8-CPU run:

```sh
IMAGE=/private/tmp/op-s26/openprospero.qcow2 \
QEMU=/private/tmp/op-s26/qemu-offline.py \
python3 tests/orbis/run.py --no-build --no-image --out /private/tmp/op-s26 \
  --only gpu_observer --only events
```

**11/11 runner checks pass**, including setup and existing S03 events;
**44 GPU guest assertion lines pass**. Exit 5 is the runner's successful
partial-run status, not a full merge gate. Verified actual shared zeroing,
aliases and last-close lifetime; exact reply extents; bad requests/pointers;
valid DCB/CCB descriptor recording and garbage-bit masking; rejected IB
ranges/counts; DCE single-buffer registration, token reuse rejection,
pending status, and idle event subscriptions. A valid fixture IB contains
WRITE_DATA targeting a DCE label; the label remains zero and its event
queue remains empty after submits. SDT open/mmap/ioctl/request/submit/IB
and graphics/display registration records appear in the guest trace.
Native GPU opens fail EPERM both outside and inside Sony.

The fixture uses read-only PRIVATE mmap to test EINVAL admission explicitly:
native cdev handling can reject writable PRIVATE with EACCES before dispatch.
Executable mmap is refused by either native NOEXEC admission (EACCES) or the
device callback (EINVAL); host handler tests require the latter precisely.
These native admission distinctions are not retail Sony errno measurements.

Final observer ASan/UBSan and guest-compilation rerun: **2/2** tests pass;
runner regression rerun: **38/38** pass. Final contracts check, shell syntax
and diff whitespace check pass. The VM shuts down cleanly without panic.
The QEMU wrapper disables host networking; only private UFS payload and
qcow2 overlay images were written. Both scratch images were deleted after
shutdown; their shared backing image was read-only.

Scratch source/disassembly, host logs, compiled module and focused VM logs
remain under `/private/tmp/op-s26/`; no firmware or binaries are added to
git. No bd, commit, push, pin/patch, FreeBSD-source, architecture or ADR
writes were performed.

## Gbase continuation validation

Results recorded below are focused prototype checks, not a measured original
compositor boot. The real S24 continuation remains supervisor-owned.

**MEASURED-HOST, final continuation:** all 632 Orbis host tests pass (8
environment skips), 117 contract host tests pass, and the production GPU/query
handlers pass ASan/UBSan. Tests cover three-node load failure/unwind, once-per-
identity gbase logging, exact clock/configuration extents, the conditional
event-area bounds/lifecycle, live direct-query identity/permissions/offsets,
guards, unsupported ranges/flags, nested faults and unchanged no-completion
behavior. All **46** module translation units compile and link with real
FreeBSD kernel headers/flags in `/private/tmp/op-s26/module`. Contracts check,
S24 guest-script shell syntax and `git diff --check` pass. The S24 object tree
was neither built nor run by this continuation.

**MEASURED-VM, final continuation:** the focused 8-CPU command above passes
**11/11 runner checks**, **70 GPU guest assertions**, existing S03 events,
three node modes, and native-open rejection both outside and inside the Sony
jail. This fixture selects internal **port 1** (the compositor's bus-2 target),
checks its label mapping at `0x4000`, and separately exercises the conditional
external-provider event page at `0x14000`; the built-in compositor provider
does not require that latter allocation. Shared gbase pages start entirely
zero, aliases share data and survive close. Direct-buffer 572 succeeds with
real dmem backing, follows live split protections/offsets, and rejects stale
mappings. SDT reports gbase ioctl/mmap and direct-query attempts. Accepted
submits still leave labels zero and completion queues empty. Exit **5** is
successful partial-run status. Logs: `/private/tmp/op-s26/gbase-vm-run.log`,
`results.log`, `gbase-host-all.log`, `gbase-contract-tests.log` and
`gbase-module.log`. No actual GnmCompositor execution is claimed by this VM
fixture. Subsequent supervisor r71 measured publication, as recorded above.

## R71 regression-fix validation

**MEASURED-HOST:** all **632 Orbis tests** pass (8 environment skips),
**117 contract tests** pass, `contracts.py check` and `git diff --check`
pass. The production GPU handlers run under ASan/UBSan. Regression assertions
exercise GET's exact 8-byte extent/reserved word, persistent values across
separate opens, 0..255 SET admission and unchanged rejected state, altered
size/direction rejection, once-per-request logging, native isolation, and
unchanged compositor clock replies. All **46** module translation units
compile/link with real FreeBSD flags and generated headers in private scratch.
No syscall 572, GC submit validation, device-open admission or event/label
completion behavior was changed.

**MEASURED-VM:** focused 8-CPU `gpu_observer` + existing `events` run passes
**11/11 runner checks** and **77 GPU assertion lines**, exit **5** (successful
partial run). The new regression sequence closes stdin, obtains a valid
**O_RDONLY fd 0**, performs the exact GET used by SysCore, closes, sets state
through another O_RDWR open, then reopens and reads the persisted value.
Invalid SET and altered request encodings fail; state reset to zero and the
compositor's clock query both succeed. Existing direct-buffer 572, port-1
VideoOut, native denial, shared RAM, IB validation and no-completion checks
still pass. No GPU label changes and no completion events were observed.

Artifacts: `/private/tmp/op-s26/r71-{host-all,host-gpu,contract-tests,module,
vm-run}.log` plus `results.log`. Scratch VM overlay/payload images are removed
after clean shutdown. These results establish the adapter regression fix;
**survival of the original SysCore in a real S24 rerun remains to be measured
by the supervisor**. This follow-up did not run S24 or modify its object tree.

## S24 r72 (2026-10-25, supervisor): result of the spike

Run `obj/s24/runs/r72-s26`, spike branch with the gbase memory-pstate replies. MEASURED:
SceSysCore survives the whole 300 s run; GnmCompositor sets SceBootStatusFlags **0x4** and stays
alive (its camera worker retries `sceCameraIsAttached` once per second); no PM4 is executed and the
kernel writes no label. ShellUI passes its compositor wait: `PsmFramework::Initialize` completes
(`Initializing PSM Graphics for PGraphics`, 646 ms), then `LoadModules`, AppDb, and fails in
`initializeSystem` with `LX_ISOK2::0x800d0203` and the assertion
`shell_ui_boot_manager_init.cpp(33)`. The first ShellUI instance froze for about 91 s before that
relaunch; its cause is not analysed here.

**Spike answer:** the hypothesis held. At boot the compositor needs gc, gbase and dce devices that
open, answer their configuration requests coherently and accept mappings and submits; it does not
need GPU execution to publish `SCE_BOOT_STAT_GNM_COMPOSITOR`. Execution (EOP/flip labels) is needed
later, by its render loop and by VideoOut users; that is T5.
