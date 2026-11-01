# S28 Orbis signal frame and sigreturn (op-gf6.22)

2026-11-01; branch `s28/shellui-appinfo`, based on main `b1de89bf` and
existing observer commits. Implements the signal-return prerequisite of
op-hdt.30. Updated after the supervisor's PS4 11.00 console measurements on
2026-11-01. This follow-up runs host checks/builds only; no VM, S24, console,
or retail-kernel inspection. No Sony binaries, raw dumps, disassembly, or
string tables are included here. Sony code
locations below are module-relative virtual offsets, never load addresses.

**READ** means inspected decrypted userspace or pinned FreeBSD source;
**MEASURED** means a check actually executed here or explicitly attributed
prior evidence; **ASSUMED** means a compatibility policy without a retail
signal-frame oracle. Host compilation is not a retail measurement.

## Userspace evidence (READ)

Inputs: decrypted firmware 11.00 `system/common/lib/{libkernel.sprx,
libkernel_sys.sprx,libmonosgen-2.0.sprx}` in the local firmware store.
Symbol identities are from orbdata `f35563c2bf5f`, its known-name/export
metadata and `measured/ps4/libkernel/{core,kernel}.json`. No retail kernel
was opened. The earlier context evidence is in
[t2-thread-suspend.md](t2-thread-suspend.md), op-mol.81.

### Signal registration and return

| Operation | libkernel | libkernel_sys |
| --- | --- | --- |
| public sigaction | +0xc220 | +0xcd90 |
| raw 416 stub | +0x2a50 | +0x35c0 |
| registered internal handler | +0xc430 | +0xcfa0 |
| internal application-dispatch helper | +0xc990 | +0xd500 |
| raw 417 stub | +0x670 | +0x6a0 |
| helper's 417 call | +0xcb05 | +0xd675 |
| public setcontext / raw 422 stub | +0xc8b0 / +0x2a30 | +0xd420 / +0x35a0 |
| public swapcontext / raw 423 stub | +0xc920 / +0x2af0 | +0xd490 / +0x3660 |
| getcontext export (raw 421) | +0x5c0 | not needed for this derivation |
| internal save helper | +0x272a4 | +0x27e14 |
| userspace restore helper | +0x2b08 | +0x3678 |

**READ:** sigaction stores the application's 32-byte action in a library
record. For an actual handler (as opposed to default/ignore), it substitutes
its internal handler, changes flags to `(flags & ~0x50) | 0x40`, and fills
all four mask words with ones before raw 416. It preserves the original
record for application dispatch and for queries of the old action.

**READ:** the kernel-visible handler receives signal number in EDI,
siginfo pointer in RSI, and ucontext pointer in RDX. It saves these values
across its bookkeeping. Its helper receives `(action, signal, siginfo,
ucontext)` in RDI/ESI/RDX/RCX. The helper reads all four saved mask words
at ucontext +0..+0xf, combines them with the application's action mask and
its NODEFER policy, then applies that mask with 340 before calling the
application. SA_SIGINFO applications receive `(sig, info, uc)` in
EDI/RSI/RDX. The old-style path receives `sig` in EDI, the 32-bit code from
siginfo +8 in ESI, uc in RDX, and address from siginfo +0x18 in RCX.

**READ:** after the application handler returns, the helper copies the
entire **0x500 bytes** of the edited context to a local context. It clears
bit 31 in the first mask word, with a cancellation-related path able to
set it again, restores its errno/bookkeeping, and calls raw **417 with
that local context pointer in RDI**. It does not call setcontext on this
path. Successful 417 does not return. A library epilogue exists if 417
fails, but that is not the normal signal-return protocol. A raw-416
application handler instead returns to the kernel-supplied trampoline.

**READ:** setcontext and swapcontext likewise copy 0x500 bytes and adjust
the first mask word before 422/423. Getcontext is a syscall wrapper; it
does not reveal the kernel's layout. The internal save helper independently
writes the GPRs, RFLAGS +0xf0, low CS/SS selectors +0xe8/+0x100, flags
+0xd0 = 0, length +0x108 = **0x480**, FP format +0x110 = **0x10002**, owner
+0x118 = **0x20001**, and FXSAVE at **+0x120**. It records its return PC
and post-return SP at +0xe0/+0xf8. The restore helper applies the mask at
buffer start with 340, reads the two FP tags, conditionally FXRSTORs
+0x120, and restores GPRs and PC/SP from the same offsets. These helpers
do not establish field meanings for **+0x10..+0x3f** or **+0x320..+0x4ff**.
A whole-buffer copy establishes extent, not the semantics of opaque bytes.
The save/restore helpers' +0x120 FXSAVE placement describes their own saved
contexts; the measured **signal** frame instead places XSAVE at +0x140.

### Mono conversion

**READ:** the SIGSEGV handler at `libmonosgen-2.0 +0xd52a0` keeps the
siginfo and context pointers separately. It reads the fault address from
siginfo +0x18. The PC helper +0x6b7e0 reads uc +0xe0. The converter
+0x2564c0 and reverse converter +0x256570 have exactly these 64-bit
context accesses; every row is read by the first and written by the second:

| Whole Sony ucontext offset | Register | MonoContext offset |
| --- | --- | --- |
| +0x48 | RDI | +0x38 |
| +0x50 | RSI | +0x30 |
| +0x58 | RDX | +0x10 |
| +0x60 | RCX | +0x08 |
| +0x68 | R8 | +0x40 |
| +0x70 | R9 | +0x48 |
| +0x78 | RAX | +0x00 |
| +0x80 | RBX | +0x18 |
| +0x88 | RBP | +0x28 |
| +0x90 | R10 | +0x50 |
| +0x98 | R11 | +0x58 |
| +0xa0 | R12 | +0x60 |
| +0xa8 | R13 | +0x68 |
| +0xb0 | R14 | +0x70 |
| +0xb8 | R15 | +0x78 |
| +0xe0 | RIP | +0x80 |
| +0xf8 | RSP | +0x20 |

**READ:** +0x6b6b0 invokes both converters, changing the saved SP and PC
before returning to its caller. The alternate exception setup at +0x6b7f0
reads uc +0xf8/+0xe0, invokes the forward converter at +0x6b843, and
writes uc +0xe0/+0xf8/+0x48/+0x50/+0x58 at +0x6b852..+0x6b868.
Neither converter accesses FPU, XSAVE, TLS, the opaque prefix, or the tail.
The SIGSEGV handler contains a successful return path at +0xd53ed.

**MEASURED (prior task evidence supplied with this task):** ShellUI
AppInfo.Update needs Mono to turn a null dereference into an exception
caught at `app.exe.sprx +0x11ff01b`. This task does not rerun that workload
or claim that it now reaches that catch.

## Retail measurement

**MEASURED (supervisor, 2026-11-01):** three runs on a PS4 11.00 console,
using our own payload [s28_signal_frame.c](../../tests/experiments/s28_signal_frame.c).
Private raw logs are at
`/Volumes/Dane/orbkit-dev/private/console-2026-11-01/s28_signal_frame-{1,2,3}/captures/*.log`;
run 3 contains the full nonzero dump. These observations were supplied by
the supervisor; this worker did not rerun the console or inspect a retail
kernel. All offsets below are relative to the start of the ucontext.

**MEASURED:** handler recovery works. Siginfo code is 1 and its address at
siginfo +0x18 is 0. Saved RIP +0xe0 and RSP +0xf8 are correct; editing RIP
and returning resumes at the edited location. XMM15, full YMM15 including
its upper half, and the signal mask are restored. Siginfo begins exactly
at uc +0x500. The ucontext address modulo 64 is **0x10**.

| Ucontext offset | Observation (MEASURED unless explicitly qualified) |
| --- | --- |
| +0x000..+0x040 | Zero with an all-zero signal mask: 16-byte mask followed by 0x30 zero bytes. |
| +0x040..+0x108 | Native mcontext register order. Low u32 `mc_flags` +0xd0 is **1**, without `_MC_HASFPXSTATE`; ES/DS are 0x3b. Trapno 0xc, FS 0x13, GS 0x1b occupy +0xc0..+0xc8; error +0xd8 is 4. CS 0x43, RFLAGS 0x10246, SS 0x3b. |
| +0x108 / +0x110 / +0x118 | Length **0x480**, FP format **0x10002**, owner **0x20001** in runs 1/3 and **0x20002** in run 2. |
| +0x120..+0x140 | 32 bytes, nonzero and different in every run: +0x120 is 0x9150 (run 1), 0xd161 (run 2), 0x11160 (run 3); run 3 also has 0x1119c / 0x40e at +0x128 / +0x130. Meaning **OPEN**; our delivery writes zero. |
| +0x140..+0x480 | Full **standard, non-compacted XSAVE** image, size 0x340. FCW 0x37f at +0x140; MXCSR 0x9fc0 and MXCSR_MASK 0x2ffff at +0x158/+0x15c; x87/XMM registers, including XMM15 at +0x2d0. |
| +0x320..+0x340 | Legacy reserved bytes are zero. |
| +0x340 / +0x380..+0x480 | XSAVE header `XSTATE_BV` **7**; YMM_Hi128 follows, with YMM15's upper half at **+0x470**, inside the frame. |
| +0x480 | Equals the thread's `%fs:0` TLS self pointer: FSBASE. |
| +0x488..+0x4c0 | Zero. GSBASE at +0x488 is **INFERRED**, measured value 0; its identity remains **OPEN**. |
| +0x4c0..+0x500 | Native ucontext tail: link 0 at +0x4c0; stack SP 0, size 0, flags **4 (SS_DISABLE)** at +0x4c8/+0x4d0/+0x4d8. |

**MEASURED:** no pointer to an out-of-frame extended-state area exists
anywhere in the frame.

**Superseded assumption:** the earlier **ASSUMED** FSBASE/GSBASE/XSAVE
pointer/length placement at +0x320/+0x328/+0x330/+0x338, with an
out-of-frame XSAVE allocation, is disproved by these measurements. +0x320
belongs to the inline legacy save area. Signal delivery/417 no longer use
that placement. The userspace helper's +0x120 FXSAVE placement is also not
the signal-frame placement.

## Implementation and explicit policies

**READ (pinned FreeBSD `03d26200a599`):** amd64 `exec_machdep.c` supplies sendsig,
get/set_mcontext, get/set_fpcontext and sigreturn; `sigtramp.S` calls the
frame's handler, computes the context pointer, then invokes 417. The
handler is at frame +0 and context at +0x10. The trampoline's executable
code does not interpret mcontext fields. Static assertions bind our frame
to those two native offsets, siginfo to uc +0x500, the register/tag block
to native mcontext, and the measured XSAVE/base/stack offsets. Native
processes retain their existing vector. The separate 632/634
`sce_thread_context` snapshot layout is unchanged.

**ASSUMED:** retain that native trampoline for raw handlers. Its native
DWARF register descriptions do **not** describe the Orbis frame. Mono's
explicit conversion does not use those descriptions; general unwinding
through this trampoline remains unvalidated. Libkernel's normal path
calls 417 itself.

Delivery copies the native register/tag block to +0x40, sets length
0x480, clears `_MC_HASFPXSTATE`, zeros +0x120..+0x140, and places the
512-byte native savefpu at +0x140. The native extension follows at +0x340,
up to 0x140 bytes (0x340 total including legacy). The header is standard,
with reserved/XCOMP bytes zero. Bases occupy +0x480/+0x488. The native
link/stack tail starts at +0x4c0; link remains zero and stack fields come
from `td_sigstk`, with the native enabled/onstack/SS_DISABLE calculation.
There is one frame copyout and no external state allocation, copyout or
pointer. Aligning the frame start to 64 puts uc modulo 64 at 0x10.

**ASSUMED on hosts with larger state:** export only components 0–2 and
mask outgoing `XSTATE_BV` to 7. On XSAVE hosts, incoming bits above
component 2 are rejected with EINVAL before FPU restoration, so the short
buffer cannot advertise missing components even if the host supports them. This policy
has no AVX-512/PKRU retail oracle.

**READ (non-XSAVE path):** `get_fpcontext` first calls `fpugetregs`, copies
the 512-byte legacy image and calls `fpuformat`, which returns
`_MC_FPFMT_XMM` (0x10002) on pinned amd64 even when `use_xsave` is false.
It returns a NULL extension and length 0 if XSAVE is disabled or the
maximum state size is no larger than savefpu. We preserve its format and
owner, leave the inline extension zero, and restore with NULL/0 rather
than presenting a synthetic extension to a non-XSAVE FPU. `set_fpcontext`
keeps native semantics: NODEV returns success, a non-XMM format fails,
owner NONE drops the state, and owners FPU/PCB call `fpusetregs`.

**READ (native security), ASSUMED retail error policy:** 417 copies the
entire 0x500-byte context once, requires length 0x480 and the native flag
mask, validates RFLAGS with EFL_SECURE, checks unsigned 16-bit CS/SS, and
uses native SIGBUS/T_PROTFLT for privileged CS. It calls the exported
`set_fpcontext` directly with the native legacy area and the **kernel
copy** of the inline extension, bounded by both 0x140 and the host's
extension capacity. It never calls `set_mcontext` and never interprets
frame bytes as an extended-state user pointer. After success it restores
the whole trapframe, updates both PCB bases unconditionally, restores
COMPAT_43 onstack, applies `kern_sigprocmask`, and returns EJUSTRETURN,
in the native `sys_sigreturn` order. It does not mutate `pcb_tlsbase` or
add setcontext's separate register/TLS policy. Native FRED selector metadata
is excluded from delivery's CS/SS slots.

**READ (pinned `sys/amd64/amd64/fpu.c`, `fpusetxstate`/`fpusetregs`):** a
NULL extension is accepted. A non-NULL extension without XSAVE returns
EOPNOTSUPP; lengths smaller than the 64-byte header or larger than
`cpu_max_ext_state_size - sizeof(struct savefpu)` return EINVAL. Bits
outside the host `xsave_mask` return EINVAL. A **short** extension is
accepted: only its `XSTATE_BV` and payload after the header are copied to
the PCB; the other caller header bytes are ignored. There is **no
per-component size validation** and no clearing of payload bytes past the
provided length. Our component-0–2 restriction is therefore necessary on
larger hosts. Clearing higher bitmap bits makes XRSTOR initialize those
components instead of using the retained, inactive PCB bytes.
`fpusetregs` masks MXCSR with `cpu_mxcsr_mask`, calls `fpusetxstate` before
copying legacy state, then either immediately restores the current FPU
owner or marks PCB state initialized for later restoration. Validation
errors precede the legacy copy and our trapframe/base/mask changes.
No hardware restore is performed directly from the unaligned frame copy.

**ASSUMED retail policies, matching native amd64:** alternate-stack
selection and nested/on-stack handling, 128-byte regular-stack red zone,
SIGILL on frame copyout failure, old-style raw-handler arguments, and
unmaskable-signal/pending-AST rules. Siginfo code +8 and address +0x18
are READ and now measured; its other fields and 80-byte extent remain
ASSUMED. Handler-start MXCSR 0x9fc0 remains an existing compatibility
policy; the measurement above establishes saved MXCSR.

417 remains **partial** in the contract: unknown bytes, larger-host
behavior, retail rejection semantics and unwind details remain open. No
contract promotion is claimed by this follow-up.

## Tests and console experiment

The `signal_frame` VM group runs our authored Orbis process through raw
416 and, with existing title/firmware staging, real libkernel sigaction
(`signal_frame_public`). The updated handler checks the measured layout:
inline XMM15 and YMM15 upper half, mc_flags 1, FSBASE +0x480, disabled
stack flags +0x4d8, uc alignment and siginfo adjacency, native format/owner,
and zero unknown bytes. It edits RIP, destroys the live vector, and
changes its current mask; return must recover the original vector/mask
and PC/SP. The assembly checks callee-saved GPRs and the red zone.
AVX is checked with CPUID/XGETBV, with an explicit XMM-only fallback.
A second SA_ONSTACK handler checks the saved stack description and returns
normally after 433 targets self. Rejection cases cover the context pointer,
length, reserved flags, selector widths, IOPL changes, FP format/owner and
an `XSTATE_BV` component outside the inline layout. Obsolete external
pointer/length rejection cases were removed. Both paths were cross-built;
**neither VM path was executed in this follow-up**.

Host tests compile the pinned native context/frame definitions and actual
adapter/417 C body under ASan/UBSan. They test 256 patterned register/FPU
edits for each of no extension, header-only, AVX, and larger-host state;
zero unknown/reserved bytes; bounded inline copying and bitmap masking;
helper error propagation; selector/flag security; frame/bases/mask/onstack
restoration; and no TLS-base mutation. The 417 shim asserts exactly one
0x500-byte copyin per invocation and no native user extension pointer,
checks edited inline YMM15 bytes at the helper boundary, and exercises
host extension capacities 0, 64, 320 and larger than 320. It does not
emulate the native hardware FPU restoration.

The own-payload experiment `tests/experiments/s28_signal_frame.c` was
refined and committed before this follow-up. Its supervisor runs supply
the retail evidence above. This task does not modify or rerun it.

## Remaining work outside this task

- **37 kill:** remains UNIMPL. Establish/check Sony-visible permission,
  process selection and errors, then add delivery, process/jail isolation,
  fatal and returning-handler tests before enabling it.
- **456 sigqueue:** remains UNIMPL. Establish queued siginfo/value fields,
  queue/error semantics and permission/isolation behavior; test returning
  handlers and queued-value delivery before enabling it.
- **461 kmq_notify / signal notification:** remains UNIMPL. Establish the
  notification/sigevent contract, registration ownership, one-shot delivery,
  teardown and SIGEV_NONE versus signal behavior. The frame alone is not
  evidence for those semantics.
- **OPEN: +0x120..+0x140** has varying nonzero contents with unknown meaning;
  delivery writes zero pending an oracle for their semantics.
- **OPEN: GSBASE +0x488** is inferred from the native order and the measured
  zero; a nonzero GSBASE measurement is still needed.
- **OPEN: AVX-512/PKRU hosts** have more state than this frame can hold. The
  component-0–2 truncation/restoration policy above is ASSUMED; exercise it
  on suitable hosts before claiming broader compatibility.
- 421/422/423 and 635 remain outside this implementation. Retail
  selector/error behavior and trampoline unwind requirements still need
  validation before promoting the 417 contract.

## Local validation (MEASURED)

The original implementation's checks passed before the retail refinement
(937 host tests, 10 prerequisite skips; contracts 366 syscalls / 43
structures; both modules built). Its old artifact hash described the
superseded frame layout.

| Follow-up command / check | Outcome | Log / artifact |
| --- | --- | --- |
| `python3 -m unittest discover -s tests/orbis -p 'test_*.py'` | **937 tests OK, 10 prerequisite skips**, 138.320 s | `/private/tmp/s28-sigframe2-orbis.log` |
| `python3 tools/contracts/contracts.py check` | **PASS**, 366 syscalls / 43 structures | `/private/tmp/s28-sigframe2-contracts.log` |
| `python3 tests/vhost/build_nodraw.py --out /private/tmp/s28-sigframe2-modules` | **PASS**, both modules compile/link | `/private/tmp/s28-sigframe2-modules.log`, requested output directory |
| Focused layout/actual-417 ASan/UBSan, raw/public guest builds and runner checks | **4 tests OK**, 0.559 s | `/private/tmp/s28-sigframe2-focused.log` |
| `git diff --check` | **PASS** | working diff |

Final `orbis.ko` SHA-256:
`18f7c3a9fcf6f9f7199ae0e779457b07cb751e60774444c8a13228de6cf4d7fa`.

The unit suite emits existing build-helper ResourceWarnings; there are no
failures. Host test success and module compilation do not establish VM hardware
restoration or the original ShellUI catch. Retail restoration evidence is
attributed only to the supervisor's own-payload runs above.

No `tools/check.sh`, VM, S24, console run, commit, push, or bd operation is
part of this work.
