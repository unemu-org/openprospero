# XI v5: Orbis personality and orbis-xlate interface (spike S32)

## 1. Purpose, authority and status

XI is our kernel-translator protocol, not a Sony ABI (ADR-018). The single layout/number
authority is [sce_xi.h](../../kernel/sys/compat/sce/sce_xi.h). The hand mirror is
[xi-abi/src/lib.rs](xi-abi/src/lib.rs); its C probe checks both FreeBSD amd64 and arm64
layouts, including every field and array element, field sizes and alignments, constants,
and the intentional C/Rust alignment difference. These portable checks establish no
arm64 execution support.

This is the M3t-3 packet A ABI frozen by packet Q on 2026-11-07, with the
supervisor's section 15 resolutions. Version 5 retains all v4 layouts and behavior
except the exact-version gate. It reserves lifecycle operations 9–13 and a separate
256-byte descriptor. CHECKPOINT, native signal policy, 32-event admission capacity,
FP publication/import, QUERY_FETCH and tokenized host recovery remain unchanged.

Packet A declares the lifecycle contract; it does not implement transactions, tickets,
role/phase checks or any new guest/native execution route. The decoder deliberately
returns EINVAL/CTL for operations 9–13 without accessing descriptors; their static
sysent reservations have narg3 and a refusal handler. The lifecycle rules below are
requirements for K/N/R/E integration, not claims of current execution support. The
generic `sv_sigadmit` hook is supervisor-owned and approved in ADR-011 on main; it is
outside Packet A. Engine ownership/reset and upstream continuation/disposal proofs
remain prerequisites for enabling copying fork. Host checks establish no live FreeBSD
lifecycle acceptance.

Kernel and translator accept exact version 5 only, without negotiation or prefix
compatibility. A v5 kernel rejects v4 (and every other version) before accessing
REGISTER_PROCESS arg4 as a descriptor. Start, registration, host-event and lifecycle
versions must equal 5. `xi_start` is 120 bytes, `xi_ctx` 1024, `xi_registration` 128,
`xi_host_event` 64, with all existing offsets unchanged. A 960-byte v2 context is
EINVAL. Descriptor/event sizes are exact. All pointers below are integer addresses,
not portable native context layouts. The existing 144-byte `sce_xi_proc` is
kernel-private; Packet A adds no private transaction fields.

The owner runtime thread uses volatile raw-pointer publication and retains no Rust
reference across a syscall. Kernel entry takes one local snapshot; there are no borrowed
mutable-user references across a call. Only synchronous owner calls publish guest
context, never raw host callbacks. Context/resources remain resident and live. Oracle
guest pointer corruption remains ADR-018's limitation; this protocol establishes neither
isolation nor execute-permission fidelity.

## 2. Wire conventions and constants

Fixed-width little-endian integers on amd64/arm64; no packing, bitfields, `usize`,
native pointer fields or Rust enum fields. Pointer values travel as u64 and are checked
before conversion. Signed host code and lifecycle native_error are i32. All input reserved/pad fields are zero; all
kernel outputs initialize reserved bytes. Array element alignment is its scalar
alignment; a byte array is alignment 1 even when its absolute address happens to be
16/64 aligned.

| Constant | Value / rule |
|---|---|
| XI_VERSION | 5; exact equality, no negotiation |
| XI_TAG_SHIFT / NATIVE / GUEST / CTL | 32 / 0 / 0x58490001 / 0x58490002 (unchanged) |
| XI_CTX_ALIGN | 64 registration address alignment |
| XI_CTX_FP | 0x1; only allowed `xc_flags` bit; mandatory on every GUEST/RAISE_TRAP/SIG_DELIVER/CHECKPOINT publication |
| XI_STATE_SYSCALL / TRAP / ASYNC | 1 / 2 / 3; meaning of `xc_state_kind`; not engine tiers |
| XI_HOST_FAULT / XI_HOST_ASYNC | 1 / 2; no SUSPEND reason |
| XI_HOST_EVENT flags | 0; no defined input/output flag bits in this slice |
| XI_GUEST_MC_FLAGS_MASK | 0x3 (HASSEGS=1, HASBASES=2); canonical XI state, not native host context flags |
| XI_GUEST_XSTATE_MASK | 0x7 (x87/SSE/AVX), standard non-compacted image |
| XI_HOST_STACK_SIZE | 65536 usable bytes, plus one host-page inaccessible guard on each side |
| XI_HOST_SLOT_SIZE / ALIGN | 64 / 64 |
| XI_ADMISSION_LIMIT | 32 per thread; fatal overflow below |
| CTL REGISTER_PROCESS / REPORT / RAISE_TRAP / THR_PREPARE | 1 / 2 / 3 / 4 |
| CTL HOST_SIGRETURN / SIG_DELIVER / QUERY_FETCH / CHECKPOINT | 5 / 6 / 7 / 8 |
| CTL LIFECYCLE_BEGIN / QUIESCE / ARM / FINISH / ABORT / COUNT | 9 / 10 / 11 / 12 / 13 / 14; COUNT is a bound, never an operation |

All existing tag, placement, REPORT kinds 1–17, EXIT kinds 1–8, INIT kinds 1–5, trap
forms 1–5, access values 1/2/4, refusal reasons 1–14, and C1 constants retain their
existing header values. No existing number is reassigned. No new REPORT kind is required
by this ledger. RAISE_TRAP returning successfully is no longer XI_EXIT_TRAP_RETURNED
termination.

Start flag numbers remain RET_IRET=1, SELFTEST=2, PUBLISH_FP=4, C1=8, SPEED=0x10,
TIER=0x20, REGION=0x40, COUNT=0x80, OBSERVER=0x100, DIAGNOSTIC=0x200,
M3_WITNESS=0x400, M3_INTERPRETER=0x800; C1_MASK=0x3f8, M3_MASK=0xc00.
Unknown knob bits are rejected. M3 requires WITNESS and excludes C1/SELFTEST.
Without C1, C1 subflags are invalid; C1 excludes SELFTEST, TIER requires SPEED,
REGION requires TIER, and nondiagnostic C1 requires FP and excludes COUNT/OBSERVER.
Normal start output sets PUBLISH_FP and RET_IRET. Signal-capable registration retains
its mandatory FP check; a diagnostic profile omitting FP cannot register (EINVAL).
There is no v5 mode disabling required suspension gates or FP, including
`debug.sce_xlate.guest_signals=0`. The 2026-11-09 amendment below permits
proven idle boundaries to skip service crossings.

### Ownership key

R = owner runtime thread writes before entering kernel; K = kernel output; R→K means R
input, K may replace only under the return bits specified in section 4. Kernel takes one
local snapshot on control entry; no references to mutable user memory or Rust references
survive a syscall. Writes to the shared context outside a synchronous owner call are
forbidden; raw host upcalls do not publish guest context. Context memory remains
resident/live by runtime contract; guest memory corruption remains ADR-018's oracle
limitation.

## 3. Complete shared-layout ledger

Each row gives decimal offset, size, C natural field alignment, owner. No implicit holes
are present except existing natural layout already represented by explicit pads. Struct
natural alignment is 8 unless stated otherwise.

### 3.1 `struct xi_start` / Rust `XiStart`

Size 120, C/Rust alignment 8. K initializes all fields on successful REGISTER/PREPARE;
caller supplies only destination storage and the separate size argument (not an input
`xi_start` image).

| Field | Offset | Size | Align | Owner / meaning |
|---|---:|---:|---:|---|
| xs_size | 0 | 4 | 4 | K:120 |
| xs_version | 4 | 4 | 4 | K:5 |
| xs_rip | 8 | 8 | 8 | K:guest entry |
| xs_rsp | 16 | 8 | 8 | K:guest stack |
| xs_rdi | 24 | 8 | 8 | K:guest argument |
| xs_rflags | 32 | 8 | 8 | K:main native entry flags; child 0, inherited runtime seed |
| xs_mxcsr | 40 | 4 | 4 | K:main 0x9fc0; child 0, inherited seed |
| xs_fpucw | 44 | 2 | 2 | K:main 0x037f; child 0, inherited seed |
| xs_pad0 | 46 | 2 | 2 | K:0 |
| xs_w_lo | 48 | 8 | 8 | K:guest VM minimum |
| xs_w_hi | 56 | 8 | 8 | K:guest VM maximum exclusive |
| xs_hole_lo | 64 | 8 | 8 | K:0x70000000 |
| xs_hole_hi | 72 | 8 | 8 | K:0x80000000 |
| xs_band_lo | 80 | 8 | 8 | K:0x7e0000000000 |
| xs_band_hi | 88 | 8 | 8 | K:0x7f0000000000 |
| xs_fsbase | 96 | 8 | 8 | K:main 0; child guest TLS |
| xs_flags | 104 | 4 | 4 | K:XI_START_* |
| xs_tid | 108 | 4 | 4 | K:host lwpid |
| xs_anon_base | 112 | 8 | 8 | K:existing Sony hint-less placement base |

### 3.2 `struct xi_ctx` / Rust `XiCtx`

Size 1024; C natural alignment 8, Rust `repr(C, align(64))`, registration address
alignment 64 on both. Bytes 0–959 retain v2 positions, not v2 registration
compatibility.

| Field | Offset | Size | Align | Owner / meaning |
|---|---:|---:|---:|---|
| xc_size | 0 | 4 | 4 | R:1024, K validates on each relevant call |
| xc_flags | 4 | 4 | 4 | R→K:FP=1, all other bits invalid |
| xc_gpr[16] | 8 | 128 | 8 | R→K:all GPRs, K only under CONTEXT |
| xc_rip | 136 | 8 | 8 | R→K:guest instruction position |
| xc_rflags | 144 | 8 | 8 | R→K:complete architectural flags including IF |
| xc_fsbase | 152 | 8 | 8 | R→K:FSBASE or CONTEXT output |
| xc_gsbase | 160 | 8 | 8 | R→K:CONTEXT only |
| xc_ret | 168 | 4 | 4 | R clears on entry; K return bits, published last; CHECKPOINT stays0 |
| xc_pad0 | 172 | 4 | 4 | R:0; K outputs 0 |
| xc_aux[2] | 176 | 16 | 8 | R:[prepared tid,0] only guest455, otherwise[0,0]; K:[0,COMMITTED] only successful guest417; CHECKPOINT[0,0] |
| xc_fx[512] | 192 | 512 | 1 | R→K:complete canonical guest FXSAVE; K under CONTEXT |
| xc_ymmh[256] | 704 | 256 | 1 | R→K:YMM0–15 high128, 16 bytes per register |
| xc_fault_addr | 960 | 8 | 8 | R→K:guest fault address, never host si_addr blindly |
| xc_err | 968 | 8 | 8 | R→K:guest architectural exception error |
| xc_trapno | 976 | 4 | 4 | R→K:FreeBSD amd64 guest trap number, not x86 vector |
| xc_mc_flags | 980 | 4 | 4 | R→K:canonical mask0x3, no native FP extension pointer |
| xc_cs | 984 | 2 | 2 | R→K:guest CS |
| xc_ss | 986 | 2 | 2 | R→K:guest SS |
| xc_ds | 988 | 2 | 2 | R→K:guest DS |
| xc_es | 990 | 2 | 2 | R→K:guest ES |
| xc_fs | 992 | 2 | 2 | R→K:guest FS selector, distinct from base |
| xc_gs | 994 | 2 | 2 | R→K:guest GS selector, distinct from base |
| xc_state_kind | 996 | 4 | 4 | R→K:1/2/3, provenance of current image |
| xc_event_seq | 1000 | 8 | 8 | R republishes current image's provenance; K sets on delivery |
| xc_xstate_bv | 1008 | 8 | 8 | R→K:only bits0–2, missing components have architectural init state |
| xc_reserved | 1016 | 8 | 8 | R:0; K outputs0 |

GPR element offsets (all size8/alignment8): RAX8, RCX16, RDX24, RBX32, RSP40, RBP48,
RSI56, RDI64, R8=72, R9=80, R10=88, R11=96, R12=104, R13=112, R14=120, R15=128. There is
no second RSP field. aux[0]=176, aux[1]=184. Byte element offset is array offset+i.

`xc_state_kind=1`: published guest syscall entry has RAX=guest number, RCX=guest R10,
R11=entry RFLAGS, RIP after 0F05. Kernel retains an immutable entry copy to construct
completion/restart. The Orbis native argument-fetch hook initializes syscall
trapno/addr to zero rather than exporting FreeBSD's uninitialized stack slots;
XI syscall publication mirrors those values and native tf_err=2. This defines
previously undefined personality output, not a value guaranteed by FreeBSD.
Trap and successful 417 images retain their own complete metadata until the
next syscall. `=2`: trap RIP and original architectural registers. `=3`: exact
stopped architectural image, imported handler entry or final completion. CHECKPOINT
publishes kind3 after completing the current engine/forwarding transaction; its
read-only observation may include fault-boundary PC/SP (section 5.1). Successful delivery/417
outputs kind3. `xc_event_seq` is provenance only, not a generation/authentication token;
initial execution is0, delivery is its record's sequence, 417 retains the current
handler image's sequence. Expected-next matching uses SIG_DELIVER's argument, not this
provenance field. Neither event provenance nor host sequence is a suspend request
identity or registration generation. New publications retain it until a new
entry/return replaces it.

FP format/ownership are deliberately not added to XI: every XI image materializes
current guest x87/SSE/AVX as canonical bytes. Sony frame export emits FPFMT_XMM=0x10002
and FPOWNED_PCB=0x20002. Guest 417 accepts NODEV as preserving current guest FP,
XMM/NONE as dropping guest FP to the native architectural initial state (MXCSR0x1f80,
FPUCW0x037f, unlike Orbis handler entry MXCSR0x9fc0), XMM/FPU or PCB as importing
validated bytes, other tags EINVAL. This follows the branches of
`FreeBSD:exec_machdep.c:804–823` without loading host FPU. Guest MXCSR reserved bits are
masked as native `fpusetregs` does (`FreeBSD:fpu.c:974+`), not newly rejected. Missing
xstate components initialize to x86 architectural init; no blanket `bv==7` requirement.
Canonical FXSAVE is always current even when a component's bv bit is0. Handler entry
follows native initial x87/SSE state with Orbis MXCSR0x9fc0, FPUCW0x037f and initialized
vector state; signal entry saves interrupted FP first.

XI v5's unchanged `xc_fx` is the REX.W FXSAVE layout: it has 64-bit FIP/FDP and no
FCS/FDS slots or separate selector fields. Runtime import retains the engine's
`fpu_fcs`/`fpu_fds` across the wide restore only for ordinary syscall returns
(including failed 417). Handler-entry and successful 417 imports use the wide
restore's zero selectors; this is required for handler FP initialization and
417 FPOWNED_NONE reset. Explicit import reasons select this policy; kind3 alone
cannot distinguish an ordinary completion from a signal context.
The engine also supports legacy-layout restore (`exec_fxstate_format` with
`wide=false`), but interpreting this wide XI image as legacy would truncate
FIP/FDP and read their high halves as selectors. It is not an ABI fix. Guest
417/signal context selector edits cannot cross XI v5; local retention does not
claim exact interrupted-selector restoration after a handler changes them.
A future explicit ABI extension needs review before that acceptance claim.

Guest selectors/bases are architectural metadata and engine state; fixed initial
selectors come from the same native `_ucodesel/_udatasel/_ufssel/_ugssel` policy as
current Orbis entry. They are never installed in host registers. Preserve selector
values in a runtime sidecar if the engine has no selector fields. Reject unsupported
execution modes (e.g. a non-64-bit CS) explicitly at 417; do not accept an edit and
silently ignore its semantics. Any native/translated acceptance difference is a named
validation gap, not evidence of correctness. Guest 417 validates full-width Sony CS/SS
before narrowing to u16. Guest context flags use pinned `_MC_FLAG_MASK=0xf` at the Sony
input boundary; normalize to XI bits0/1. The inline Sony adapter provides no guest
TLSBASE object; bit8 conveys no new host-TLS edit. No host xstate extension pointer is
copied into XI.

### 3.3 `struct xi_registration` / Rust `XiRegistration`

Size 128, natural alignment 8 in C and Rust. The descriptor itself must be 8-aligned,
readable, entirely in band; copied once, not retained as a live pointer. All below are R
input, kernel stores validated copies.

| Field | Offset | Size | Align | Meaning |
|---|---:|---:|---:|---|
| xr_size | 0 | 4 | 4 | 128 |
| xr_version | 4 | 4 | 4 | 5 |
| xr_ctx | 8 | 8 | 8 | 64-aligned, 1024-byte writable band context |
| xr_upcall | 16 | 8 | 8 | executable own host callback |
| xr_trampoline | 24 | 8 | 8 | executable own host entry/trampoline |
| xr_host_stack_lo | 32 | 8 | 8 | bottom usable page-aligned band address |
| xr_host_stack_size | 40 | 8 | 8 | exactly65536 |
| xr_slot | 48 | 8 | 8 | 64-aligned band slot |
| xr_slot_size | 56 | 8 | 8 | exactly64 |
| xr_reserved[8] | 64 | 64 | 8 | all0, elements64/72/80/88/96/104/112/120 |

Code entries must be readable+executable in translator image `[HOLE_LO, IMAGE_HI)` or
translator band; no guest mappings/shared trampoline accepted. Context, slot, stack
including guards and output xi_start are disjoint; stack/context/slot cannot overlap
code. Ranges checked with non-wrapping addition. Stack guards are inaccessible VM ranges
one host page below and above; body is RW, not executable. Descriptor may be temporary
once copied; it cannot alias writable outputs during registration. The output start
pointer is writable, natural-aligned and inside translator-owned hole or band.
Per-thread resources cannot be shared with another registered/prepared thread. Runtime
keeps resources mapped until deregistration through thread teardown (no CTL unregister
in v5).

Registration checks native frame size at runtime: `sizeof(struct sigframe) +
max(0,cpu_max_ext_state_size-sizeof(struct savefpu)) + 64 event bytes + alignment
slop(63+15) + 128 red zone + 4096 reserved callback stack <= 65536`. Reject with ENOMEM
if not. This is a necessary bound, not proof of callback stack usage; supervisor audits
emitted callback and runs guard tests. Source: `FreeBSD:fpu.c:326–343`: native size
comes from CPUID(0xd,0).EBX, not a source-constant maximum. A 64 KiB stack is not
guaranteed to fit every CPU's host xstate.

### 3.4 `struct xi_host_event` / Rust `XiHostEvent`

Size 64, natural alignment 8; copied to registered host stack. K writes all fields, R
reads only; host context has its own native ABI.

| Field | Offset | Size | Align | Meaning |
|---|---:|---:|---:|---|
| xh_size | 0 | 4 | 4 | 64 |
| xh_version | 4 | 4 | 4 | 5 |
| xh_reason | 8 | 4 | 4 | HOST_FAULT1 or ASYNC2 |
| xh_signo | 12 | 4 | 4 | raw host signo for fault;0 for coalesced async hint |
| xh_code | 16 | 4 | 4 | i32 raw host code for fault;0 for async |
| xh_flags | 20 | 4 | 4 | 0 |
| xh_token | 24 | 8 | 8 | nonzero opaque one-use host-return token |
| xh_sequence | 32 | 8 | 8 | per-registration monotonically increasing host upcall sequence |
| xh_tid | 40 | 8 | 8 | zero-extended native lwpid |
| xh_host_context | 48 | 8 | 8 | native ucontext pointer in this host stack |
| xh_addr | 56 | 8 | 8 | raw host fault address;0 for async |

Host `xh_sequence` and guest `xc_event_seq` are separate counters starting at 1, neither
wraps (terminal protocol failure at UINT64_MAX). A host token includes/binds kernel
registration generation, owner thread and current in-flight frame; never expose a kernel
pointer or accept sequence as token. Tokens are not an isolation boundary against a
malicious oracle process.

Callback is `void host_upcall(const struct xi_host_event *)` using native host C ABI.
Trampoline entry receives event pointer in RDI on amd64 (X0 on the A1 arm64 adapter),
selects registered slot through preinitialized initial-exec TLS, calls xr_upcall, then
performs tagged CTL5 with event token and context pointer. It never calls Sony/native
raw 417. Correct native stack call alignment is trampoline-owned; initial host frame is
16-aligned, entry stub establishes normal C entry RSP alignment before calling C.
Returning from CTL5 successfully never executes the following instruction. Error goes to
a nonreturning translator-failure routine using raw native exit 70; no allocator or
unwind.

Do not freeze native ucontext offsets in the XI header/Rust mirror. K/R include native
headers in their amd64 adapter and probe those separately. Native
sigframe/ucontext/xstate are host ABI objects, not XI structs or Sony contexts. Full
guest ksiginfo remains kernel-private, not truncated into this envelope.

### 3.5 Runtime slot and kernel-private records

The registration promises 64 bytes/alignment 64, not a Rust handle representation. The
portable ABI declares only the SIZE/ALIGN constants; **no public XiSlot, XiKernelEvent
or fixed sce_xi_proc layout expansion is part of Packet A**. R owns the C/assembly private
slot layout and access audit. Minimum logical contents: stable integer fault handle,
pointer to an already-owned ExitRequest adapter, atomic pending flag, depth guard,
stable owner identity. No clone/drop/allocation in callback; kernel does not dereference
these handles. R publishes slot/TLS/handles before registration/PREPARE eligibility;
VM/vCPU may be seeded from returned xi_start afterward, but no run starts until seeding
completes. Pending events in that interval remain hints and queued records.

Kernel-private record owns copied ksiginfo, origin, sequence, action snapshot, saved
returnmask, effective mask and trap metadata. Kernel-private registration stores copied
resource ranges, generation, in-flight token/context and sequence; per-thread guest
altstack is separate. Native kernel structs/pointers/locks are intentionally not
cross-language ABI and have no frozen user-space offsets. Existing `sce_xi_proc`
144-byte probe remains 144 if state is indirect; if K changes embedding, K updates its
host probe as an internal layout check. It is not lawful to pad a new private
implementation to a guessed numerical size merely to call it wire-compatible.

### 3.6 `struct xi_lifecycle` / Rust `XiLifecycle`

Size 256, natural C/Rust alignment and descriptor address alignment 8. No packing,
native pointers or enum-typed fields. All fields use the mandatory `xl_` prefix.
Both the scalar control version and `xl_version` must be5; both size argument and
`xl_size` must be256. Check full-width scalar version/size, alignment and nonwrapping
permitted range before one full descriptor copyin. Never retain a user descriptor
pointer as authority. Descriptors cannot alias active context, host slot/stack or an
output being published. Child registration uses the same resource validation as
initial registration; inherited mappings do not inherit parent kernel registrations.

| Field | Type | Offset | Bytes | Meaning / owner |
|---|---|---:|---:|---|
| xl_size | u32 | 0 | 4 | R:256 |
| xl_version | u32 | 4 | 4 | R:5 |
| xl_kind | u32 | 8 | 4 | R:FORK1/RFORK2/EXEC3; QUERY may0 |
| xl_command | u32 | 12 | 4 | R:operation-specific command |
| xl_image_epoch | u64 | 16 | 8 | K:current image identity, exact on mutation |
| xl_lifecycle_epoch | u64 | 24 | 8 | K:transaction identity; BEGIN input0 |
| xl_coordinator_tid | u64 | 32 | 8 | K:zero-extended coordinator lwpid |
| xl_coordinator_generation | u64 | 40 | 8 | K:registration generation |
| xl_participant_tid | u64 | 48 | 8 | R:ACK/REBOUND target lwpid |
| xl_participant_generation | u64 | 56 | 8 | R:exact target registration generation |
| xl_guest_number | u64 | 64 | 8 | R:2/251/59 matching published RAX |
| xl_guest_args[6] | u64[6] | 72 | 48 | R:RDI/RSI/RDX/R10/R8/R9, checked against publication |
| xl_phase | u32 | 120 | 4 | K:phase; R echoes expected phase on mutation |
| xl_outcome | u32 | 124 | 4 | K:outcome only |
| xl_status | u32 | 128 | 4 | R:ABORT reason only there; otherwise K:guest errno0 or positive |
| xl_participant_state | u32 | 132 | 4 | R:ACK/REBOUND claim; otherwise K output |
| xl_participant_count | u64 | 136 | 8 | K:frozen guest count, including coordinator |
| xl_quiescent_count | u64 | 144 | 8 | K:accepted guest records, not workers |
| xl_flags | u64 | 152 | 8 | R:defined assertions only |
| xl_continuation_id | u64 | 160 | 8 | R:opaque inventory ID, never pointer/CPU bytes/authentication |
| xl_registration_ptr | u64 | 168 | 8 | R:child FINISH fresh xi_registration only; elsewhere0 |
| xl_child_pid | u64 | 176 | 8 | K:actual child PID, child sees its own;0 before creation |
| xl_origin_image_epoch | u64 | 184 | 8 | K:parent image identity for child correlation |
| xl_native_error | i32 | 192 | 4 | K:native error; internal ERESTART diagnostic only |
| xl_reserved0 | u32 | 196 | 4 | R/K:0 |
| xl_reserved[7] | u64[7] | 200 | 56 | R/K:all0 |

Scalar alignment is4 for u32/i32,8 for u64; array alignment is8. Guest-argument
elements occupy72/80/88/96/104/112, reserved elements200/208/216/224/232/240/248,
each size/alignment8. No implicit padding is repurposed. Kernel outputs initialize
all reserved bytes; a fresh request zeros unused/output-only fields. Runtime reports
cannot supply guest errno, native error or PID.

## 4. Return flags and syscall results

| Bit | Name | K output allowed / R action |
|---:|---|---|
| 0x1 | XI_RET_FSBASE | only xc_fsbase changed; reload guest FS base after ordinary result handling |
| 0x2 | XI_RET_THR_EXIT | successful non-last guest 431; drop Rust owners and return to libthr/C |
| 0x4 | XI_RET_CONTEXT | import complete GPR/RIP/flags/bases/selectors/trap/FP image and provenance |
| 0x8 | XI_RET_RESTART | must accompany CONTEXT; guest instruction points at syscall, original number/arguments |

Allowed sets:0,1,2,4,12. FSBASE is redundant with CONTEXT and must not be combined.
THR_EXIT is exclusive. Unknown/malformed output is terminal protocol failure, never
guessed ordinary return behavior. K writes output payload then `xc_ret` last. Failed
control operations leave ret=0 and no committed payload/event/mask changes, except
actual process termination explicitly specified below. A destination made unwritable
during the final copy is a protocol failure: caller must not resume guest state from
partially copied bytes; no CONTEXT is committed. For guest 417 its mask/event commit
follows successful staged context copyout.

CONTEXT has precedence over all host RAX/RDX/CF/RCX/R11 guest fixups. CTL success
returns native RAX0/RDX0/CF0 unless specifically EJUSTRETURN; error is native RAX=errno,
RDX preserved, CF1. Host syscall scratch registers follow host ABI, never guest ABI.
Host EJUSTRETURN=-2 and ERESTART=-1 are kernel-internal values, never exposed as guest
errno. FreeBSD error numbers: EFAULT14, EINVAL22, EBUSY16, ENOMEM12, EPROTO92,
ECANCELED85, ENOSYS78, EPERM1, EINTR4.

For **all returning GUEST v5 calls other than THR_EXIT**, K returns CONTEXT, including
success and ordinary error; payload is the final complete guest result image. This
removes ambiguous dual ownership of restart completion. Ordinary guest result still
follows RET_IRET: RAX/RDX from result, on error RAX=errno/RDX entry value, CF
accordingly; RCX=entry R10, R11=entry flags, other GPRs preserved. Guest 165 SET may use
CONTEXT rather than separate FSBASE; FSBASE remains defined for legacy narrow uses but
is unnecessary on a complete image. Runtime may retain v2 ordinary-fixup code only for a
separate v2 path.

On guest ERESTART: K stages original entry GPRs (RAX number, argument registers), guest
RIP=published post-syscall RIP-2, guest entry flags; output CONTEXT|RESTART, host
success0 with no host PC rewind. Then drain events before running guest.
`kern_sigsuspend` invokes the retval hook with PROC_LOCK at an intermediate point
(`kern_sig.c:1640`); that hook may stage EINTR but cannot perform sleeping VM work or
treat that invocation as final completion. Its final EJUSTRETURN preserves EINTR in
`td_errno` through TDP_NERRNO; guest completion publishes that EINTR with CF set.
Tagged origin must be retained independently of mutable `td_sa` until final return.
Native calls retain native ERESTART rules
(`vm_machdep.c:563–600`).

## 5. Complete CTL operation ledger

Only the documented argument registers count. Numbers/versions/sequences are validated
full-width before narrowing; unused register contents are ignored, not extra reserved
arguments. Tagged operations never fetch guest arguments from host stack. All operations
are for a translated process; REPORT remains callable for initialization failures before
registration.

| Op / narg | Arguments in order | Success | Failure contract |
|---|---|---|---|
| 1 REGISTER_PROCESS /4 | `(u64 version, u64 start_out, u64 start_size, u64 registration_ptr)` | version5/size120; attach context/resources to main guest record, copy xi_start, atomically mark process+thread registered; native success 0 | EINVAL wrong version/size/descriptor/reserved/alignment/range/overlap/no main guest record/not translated; EBUSY already registered or resources owned; EFAULT unreadable descriptor/context or unwritable outputs/mappings; ENOMEM preallocation failure or host frame cannot fit. No partial live registration on error. |
| 2 REPORT /4 | `(u64 kind,u64 a,u64 b,u64 c)` | existing probes/rate-limited log; native success 0 | Preserve existing gates: kinds8–11 require C1+DIAGNOSTIC; kinds12–17 require M3_WITNESS and per-kind owner/payload validation below. Other kinds retain opaque diagnostic handling. No suspend readiness. |
| 3 RAISE_TRAP /3 | `(u64 form,u64 detail,u64 address)` | require exact current context kindTRAP; guest trap mapping; guest policy/admission; native success 0 if survives. ret=0 (delivery later), never terminal merely because it returned | EPROTO unregistered/no context; EFAULT snapshot failure; EINVAL malformed context/form/detail, unknown vector, EXC16 still unsupported, or PGFLT natively accessible (ACCESSIBLE reason14). DFL or forced ignored/masked guest traps terminate by guest native policy; not exit 70. |
| 4 THR_PREPARE /3 | `(u64 registration_ptr,u64 start_out,u64 start_size)` | full registration validation on internal host thread; reserve resources while sleeping; on adoption copy xi_start, attach resources BEFORE restoring guest mask/signotify, native success 0 | EINVAL no registered parent process, wrong size/descriptor or already guest thread; EBUSY duplicate prepared registration/resource alias; EFAULT copying; ENOMEM resources/frame; ECANCELED adoption failure/exit/interruption. Completion wins races as v2. Never ERESTART. Cancellation revokes resources/tokens and leaves thread internal/mask-blocked. |
| 5 HOST_SIGRETURN /2 | `(u64 token,u64 host_context)` | no guest snapshot access required; validate current in-flight native context, restore host registers/FPU via native validation, preserve LIVE guest mask; kernel EJUSTRETURN only | EPROTO process/thread has no v5 registration; EINVAL no active token, zero/mismatch/other owner/replay/stale generation, pointer not EXACT current frame context, malformed native flags/segments/FP/PC; EFAULT context/xstate copy; native validation errno propagated. Error leaves token live for diagnosis/fatal exit and does not restore a partial host frame/mask. |
| 6 SIG_DELIVER /1 | `(u64 expected_next_sequence)` | exact FP-current kind1/2/3 snapshot;0 means oldest available; construct ONE frame, output CONTEXT and event_seq, native success 0. Empty queue with expected0: ret=0/native success 0, no payload change | EPROTO unregistered/no context; EINVAL malformed publication or nonzero expected not equal next (including empty); EFAULT unreadable XI/context output. No consumption on these failures. Actual guest frame copyout failure follows native stack-failure SIGILL termination, not a recoverable success. |

| 7 QUERY_FETCH /1 | `(u64 guest_page)` | current map verdict in native RAX: ALLOW0/PROTECTION1/NOT_PRESENT2; native RDX independently valid-PTE P=0/1 | EPROTO unregistered/no owned context; EINVAL unaligned, not low-canonical, hole/band input. No guest publication, guest byte read/fault-in, queue acknowledgment or suspend readiness. |
| 8 CHECKPOINT /0 | no arguments; current owned context | exact ASYNC+FP observation and execution gate (section 5.1); native RAX0/RDX0/CF0, xc_ret0; no guest context replacement | EPROTO missing registered/adopted owner, active host token or incompatible call phase; EINVAL malformed envelope; EFAULT copyin; EINTR explicit retry before guest execution, without canceling the stop. |

CTL0,14+ return EINVAL/refusalCTL5. Packet A also refuses reserved lifecycle CTLs9–13
with EINVAL/refusalCTL5, regardless of registration/context, without descriptor access. Unknown tag ENOSYS/refusalTAG6. REGISTER wrong
version uses EINVAL, not ENOSYS or best-effort negotiation. Gate checks registered
process then owner context for RAISE_TRAP/SIG_DELIVER/QUERY_FETCH/CHECKPOINT; HOST_SIGRETURN checks registered
host transport even if no guest is currently running. Every opcode's narg entry is
static and exact. arm64 kernel paths remain fail-closed ENOSYS for unimplemented
execution, without claiming runtime support.

### 5.1 CHECKPOINT observation and execution gate

The adopted owner finishes normal engine/helper return, host recovery/CTL5, guest
completion import (including committed417), thread-preparation cleanup, coherence and
trap-policy processing before publishing. No guest instruction or handler body runs
in that processing. Startup seeds the CPU and binds retained handles first. No active
host token, borrowed vCPU alias or compiler/cache/fetch/coherence/preparation/report
or cleanup guard may remain. A callback, native wait, compiler observer, REPORT or
QUERY_FETCH is never a checkpoint. Raw callbacks only request exit and return normally.

R publishes its complete current guest image synchronously with volatile raw stores:
size1024, flagsFP1, kindASYNC3, ret0, pad0, aux[0,0], reserved0, MC bits within3 and
XSTATE bits within7. FP is canonical guest state; absent components are initialized.
Keep guest fault metadata and event provenance; invent no host snapshot, request ID,
return bit or host reason. No Rust reference survives entry. K takes one local owned
copy before acquiring PROC or waiting, then validates this envelope. No additional
per-checkpoint allocation or ENOMEM failure is specified.

CHECKPOINT uses observation-only validation: exact fault-boundary RIP/RSP may be
unmapped, excluded or noncanonical. They are retained as data, never installed in a
host frame or used to authorize resumption. Do not mechanically use the generic
resumability-address validator. Existing GUEST/RAISE_TRAP/SIG_DELIVER/417 security and
resume validators remain unchanged. Normalize FP only in K's private copy, without
rewriting CpuState. Preserve pending guest trap ordering; valid guest faults must not
become checkpoint protocol failures.

Under PROC, K revalidates live adopted owner, registration epoch, lifecycle and pinned
request identity. Without a request it returns success/ret0 and saves no future-ready
snapshot. An unready request freezes a kernel-rendered634 image plus current guest
mask/onstack, marks CHECKPOINT readiness, installs the execution gate and wakes632
atomically. An already ready entry/checkpoint image and its source remain immutable.
K waits on the existing request channel with only PROC passed to the atomic sleep;
recheck identities, cancellation, replacement and lifecycle after every wake. A new
request at this still-current boundary may receive a new snapshot identity and fresh
mask capture; an old generation never readies/cancels a successor.

Interruptible wait returns explicit native EINTR4 for EINTR/internal ERESTART without
canceling the stop or changing its frozen bytes. Do not rewind the host CHECKPOINT
instruction. R retries before signal drain/run; no guest instruction follows the retry
or any protocol error. EPROTO/EINVAL/EFAULT are terminal protocol errors for R and
cannot acknowledge an unready request. Native AST, SIGKILL, process stop and exit must
make progress; native `thread_suspend_check(0)` may not return, so no lock-bearing R
continuation may be held here. On633/cancellation, return native success with ret0;
no FP import, FXRSTOR, set_mcontext or vCPU reconstruction occurs.

### 5.2 Lifecycle contract (declarations only in Packet A)

| Op / narg | Arguments | Required integrated behavior |
|---|---|---|
| 9 LIFECYCLE_BEGIN /3 | `(u64 version,u64 descriptor_ptr,u64 descriptor_size)` | Registered coordinator, exact SYSCALL+FP entry; copy original operation/arguments privately, admit one epoch |
| 10 LIFECYCLE_QUIESCE /3 | same | QUERY0 / ACK1 / WAIT2 / REBOUND3 |
| 11 LIFECYCLE_ARM /3 | same | command0; coordinator authorizes one matching host fork or one tagged guest59 |
| 12 LIFECYCLE_FINISH /3 | same | COMMIT0 / ROLLBACK1; authoritative kernel guest completion |
| 13 LIFECYCLE_ABORT /3 | same | REQUEST0; revoke ticket, enter ABORTING, keep execution gate until FINISH_ROLLBACK |

All five controls normally return host RAX0/RDX0/CF0; host errno/CF1 on failure.
These host results are never guest results. CTL5 retains EJUSTRETURN. No lifecycle
control rewinds its host instruction on internal ERESTART; interruptible mutation
waits normalize it to EINTR and the caller QUERYs durable state before proceeding.
Only BEGIN's explicit GUEST_FAILED/SIGNAL_RETRY and FINISH's authoritative completion
permit guest import. CHECKPOINT stays observation-only. No new return bit, aux marker,
start flag, REPORT kind or refusal number is added.

The header constants use `XI_LIFECYCLE_KIND_*`, `PHASE_*`, `OUTCOME_*`,
`PARTICIPANT_*`, `F_*`, `QUIESCE_*`, `FINISH_*` and `ABORT_REASON_*` suffix groups:

| Group | Frozen values |
|---|---|
| Kind | FORK1, RFORK2, EXEC3 |
| Phase | IDLE0, PREPARING1, QUIESCING2, FROZEN3, ARMED4, COPYING5, REBUILDING6, RELEASED7, ABORTING8, EXECUTING9, CHILD_BOOTSTRAP10 |
| Outcome | NONE0, SIGNAL_RETRY1, PARENT2, CHILD3, NATIVE_FAILED4, ABORTED5, EXEC_REPLACED6, RUNTIME_FAILED7, GUEST_FAILED8 |
| Participant | NONE0, RUNNING1, SAVED2, ACTIVE_CALL3, HELD4, DETACHED5, REBOUND6 |
| Flags | SAVED1, ENGINE_INDEPENDENT2, TOKENS_DRAINED4, ENGINE_DISPOSED8, REBUILT16, EXEC_TERMINAL32; mask63 |
| ABORT reason | RESOURCE1 → kernel ENOMEM; INTERRUPTED2 → saved native interruption/restart policy, default EINTR; PROTOCOL3 → terminal XI_LIFECYCLE_PROTOCOL;0/others invalid |

Runtime flag assertions are not kernel observation of engine internals. They cannot
replace actual ownership/disposal evidence. Use one zero-initialized canonical request
builder per operation in the later runtime implementation.

| Operation/command | Allowed nonzero inputs beyond size/version/command |
|---|---|
| BEGIN0 | kind, image_epoch, guest_number, guest_args; all other fields0. QUERY image identity first |
| QUERY0 | all selectors0 for self/current discovery, or exact image/lifecycle/coordinator identity; optional target pair; no flags/claims/pointers/results |
| ACK1 | exact transaction identity, target pair, expected QUIESCING, state SAVED/ACTIVE_CALL/HELD, nonzero continuation_id, SAVED\|ENGINE_INDEPENDENT plus TOKENS_DRAINED when locally drained |
| WAIT2 | exact transaction identity and last phase; other claims0; wait for phase/membership change, cancellation or EINTR |
| REBOUND3 | exact identity/target, expected REBUILDING or ABORTING, state REBOUND, unchanged continuation_id, REBUILT\|ENGINE_INDEPENDENT |
| ARM0 | exact identity, expected FROZEN for copy with SAVED\|ENGINE_INDEPENDENT\|TOKENS_DRAINED\|ENGINE_DISPOSED; exec expected PREPARING with EXEC_TERMINAL only |
| FINISH COMMIT0 | exact identity, expected REBUILDING or CHILD_BOOTSTRAP, REBUILT\|TOKENS_DRAINED; child adds fresh registration_ptr and current child pair; no supplied PID/result |
| FINISH ROLLBACK1 | exact identity/ABORTING, REBUILT\|TOKENS_DRAINED; original undestroyed generation may count as rebuilt if proved usable; registration_ptr0 |
| ABORT REQUEST0 | exact identity and expected precommit phase, status=reason; no flags/claims/pointer/result |

Immutable fields from QUERY may be echoed only if equal to private kernel values.
An initial registered IDLE QUERY returns image_epoch/self generation, lifecycle0 and
counts0. Only the designated translated child bootstrap survivor may QUERY with zero
selectors before registration, then mutate using the fresh identities it discovered.
Inherited parent descriptors authorize nothing. QUERY grants no guest execution.
Image identities are nonzero kernel-issued identities, independent of PID/pointers;
lifecycle epochs start1 and registration generations remain independent. No identity
counter wraps or reuses; exhaustion is a named terminal protocol failure.

Copy flow is IDLE/RELEASED → PREPARING → QUIESCING → FROZEN → ARMED → COPYING →
REBUILDING → RELEASED. The child has fresh image/registration identities and
CHILD_BOOTSTRAP → RELEASED. Freeze guest membership after resolving/canceling all
PREPARE/adopt/exit work. ACKs bind pinned thread identity and generation, never TID
alone. Foreign forged SAVED ACKs fail; coordinator ACTIVE_CALL acknowledgment requires
kernel verification of the original active entry and a saved engine-independent
continuation. Every surviving parent member must REBOUND or be kernel-confirmed
DETACHED before FINISH; parent release never waits for child readiness.

Before copy, close engine leases/submissions, reach normal exits/recovery, save full
fieldwise runtime continuations, drain compiler queues/completions, stop/join workers,
clear handles, drain every host token AND in-construction frame, freeze transport,
and destroy every old engine owner without unmapping guest memory. Rebuild both
processes with fresh caches, approvals, workers and handles. Canonical XI/634 omits
latent engine state and is insufficient for reconstruction. Logical CPU IDs persist
through a runtime-owned allocator; rebuilding must not collide with later new-thread
IDs. Parent transport storage/registration generations and632 holds/frozen634 stay
stable; lifecycle service does not perform633. Blocked original guest calls stay
active with no hidden engine owner, replay or synthetic EINTR; completions enter an
engine-independent mailbox and are imported once after release.

BEGIN freezes new caught guest admissions before native dequeue/bookkeeping via the
approved generic admission boundary, retaining native pending/mask/action authority
and fatal/stop/debugger progress. Existing caller admissions cause SIGNAL_RETRY
before epoch/ticket: publish CONTEXT|RESTART, drain them, and retry via guest execution.
An active token or process guest-trap raising transaction yields EBUSY with no guest
completion. Gated RAISE_TRAP returns EBUSY without trap side effects; runtime retains
its exact pending trap and retries after release before any guest instruction. Host
recovery remains available until normal safe exit; frozen unexpected host faults are
named runtime failures. Callback hints remain bounded/nonparking, epoch-durable and
separate from guest signals/632. Child inherits caller guest mask/altstack and active
frames (returnable through417), never parent pending/admissions/tokens/suspend owners.
Its translated bootstrap status is installed before user return. Child admission and
delivery cursors are fresh even if an active copied frame has old provenance.

ARM mints one ticket bound to image/epoch/coordinator/immutable operation, consumed
atomically before dispatch, including native failure; it cannot be rearmed in the same
epoch. Both fork2 and copying rfork251 use actual host libthr fork() with host registers,
TLS and stack. Only normalized native SYS_fork (including native0/198 indirection) may
consume that ticket. Sony copying resource/dmem/GPU gates remain authoritative. Only
rfork RFPROC|RFFDG=0x14 and RFPROC|RFCFDG=0x1010 copy here; malformed shapes keep
EINVAL, valid RFMEM and vfork66 stay ENOSYS/ESCAPE. Guest0/198 and all unticketed native
process escapes remain refused. Packet A leaves the existing guest59 route unchanged;
the later E adapter must require the prepared terminal intent.

Kernel FINISH publishes parent RAX=actual child PID/RDX0/CF0 or child RAX0/RDX1/CF0,
using the saved guest syscall entry and preserving unrelated registers/FP/TLS. Errors
use kernel errno/CF1; saved ERESTART rewinds only guest RIP by2 with original arguments.
Host fork returns normally exactly once through libthr; internal ERESTART becomes host
EINTR for parent cleanup, then guest restart at FINISH if no child committed. Never
import host fork results or put guest state into a host trapframe. Child death before
parent FINISH still leaves the real successful parent PID result. Default SIGCHLD
policy retains ordinary waitability; native IGN/NOCLDWAIT auto-reap remains respected.

ABORT_REQUEST invalidates the ticket durably and enters ABORTING without opening the
guest execution gate, even if status copyout fails. Restore/rebuild/rebind the parent
before FINISH_ROLLBACK releases lifecycle gates. No abort-to-errno after child commit.
Exit/fatal kill/terminal revocation always preempts the protocol without cooperative
ACK, userspace lock, worker join or reconstruction.

Exec follows PREPARING → ARMED → EXECUTING with EXEC_TERMINAL, no full peer barrier
or engine destruction. Exact tagged59 consumes the intent. The adapter internally
finishes pre-replacement failure and returns one ordinary guest completion; no CTL12
follows returning guest59, and COMMIT accepts copying transactions only. Before tagged59
consumption, EXEC may ABORT/ROLLBACK. Successful replacement revokes the old image,
uses a fresh identity even with reused vmspace/sysvec/name, bypasses all old-context
publication/import and enters the new image. No userspace locks/destructors/joins
requiring stopped peers after native single-threading begins.

An explicit per-image destination manifest selects Sony TRANSLATED or NATIVE_ORACLE.
Unselected Sony routing follows the dated native-default amendment below: amd64 native
sources execute natively by default, while strict policy and translated-source exec
chains refuse with ENOEXEC before replacement. Native FreeBSD enters natively.
Bind explicit selection to the actual image under configuration locking, including
helper/self exec paths; basename spelling never selects a translator. Missing configured
translator is precommit ENOEXEC; translator failure found after replacement is terminal
native SIGABRT. Native fexecve remains refused. General precommit path/image/argument
errors resume the old engine and preserve existing holds; successful exec discards old
transport, admissions and guest altstack with native mask/pending/execsigs policy.

Preallocate outside PROC/sigacts locks, pin lifetimes and revalidate after unlock.
Stage/copyout outside locks before committing BEGIN/ACK/ARM; failed copyout removes
only provisional changes, preserving existing lifecycle/632 gates. BEGIN failure
removes its new gate. Syscall success authorizes progress, not output bytes alone.
FINISH publishes context body then xc_ret last, commits release only after revalidation;
completion-copy fault is terminal XI_LIFECYCLE_COMPLETION/SIGILL, never partial resume.
No ordinary no-child error may follow commit. Keep a release tombstone until next
BEGIN/exec/exit so lost responses cannot repeat a fork. QUERY is read-only and may
return a coherent older snapshot; mutation always revalidates.

Integrated host control errors: replay already committed EALREADY; stale image/epoch/
member generation ESTALE; wrong current phase/owner/claim EPROTO; conflicting lifecycle
EBUSY; bad enum/layout/reserved/flags EINVAL; copy EFAULT; allocation ENOMEM; absent
target ESRCH. Wrong/stale requests do not mutate state. Invalid guest operation/flags
at BEGIN produce kernel GUEST_FAILED with ordinary guest errno/CF and no epoch/ticket.
These validation paths belong to later packets and are not simulated by Packet A.

Named diagnostics use existing REPORT_EXIT: a=XI_EXIT_EXCEPTION4, b=0,
c=XI_LIFECYCLE_CHILD_REBUILD0x52310003 or PARENT_REBUILD0x52310004, then raw native
exit70. PROTOCOL0x52310001 and COMPLETION0x52310002 identify terminal kernel/runtime
protocol faults (SIGILL where specified); SHARED_VM0x52310005 accompanies ordinary
unsupported refusal, never success. SHUTDOWN0x52310006 identifies a failed consuming
`Vm::shutdown` (worker panic or live resource) before ARM/native fork, followed by
raw native exit70. Successful shutdown reports workers joined, jobs cancelled and
zero outstanding handles; zero workers is valid when none was spawned. These
constants add no REPORT/EXIT/INIT enum value.
Epoch/stage correlation stays in private observer records, without guest addresses.

### Amendment 2026-11-09: native default for unselected images

Supervisor decision: Packet E's requirement that every Sony executable have a
manifest entry was a contract defect. Titles, original services and basic gate
fixtures launch natively on amd64 without an exec manifest. Restore M3t-2's native
launch behavior without weakening explicit destinations or terminal transactions.

`debug.sce_xlate.exec_strict` is a prison0 integer policy knob, accepting 0 or 1.
On amd64 it defaults to **0**: an unselected recognized Sony vnode executes
natively with no translator, whether the translator is configured or absent.
At **1**, unselected Sony images return ENOEXEC before VM replacement, including
an initial native `jexec`. Selection snapshots strict policy, start flags and the
translator reference under the configuration lock. Explicit TRANSLATED still
requires a configured translator; an absent translator never falls back to native.
Explicit NATIVE_ORACLE still enters natively. Neither decision depends on basename,
path spelling or the strict default. Existing jail and ABI admission checks apply.

Once selected, translated and native-oracle Sony exec chains **always** require
explicit Sony destinations, even when `exec_strict=0`. Selection is retained
separately from translation state, snapshotted before VM replacement and installed
in the new image's XI process state; native-oracle activation must not erase it.
Fork descendants inherit selection too. Thus oracle → unselected and translated →
oracle → unselected both return ENOEXEC before VM replacement. Only never-selected
Sony processes receive the native default. Native FreeBSD destinations and every
lifecycle, precommit-error, postcommit-SIGABRT and old-image revocation rule remain
unchanged. The M3t-3 wrapper still saves, sets and restores `exec_strict=1` for
every leg, including native calibration of initially unselected launches.

Arm64 has no native Sony execution. Its current pre-M4 stub exposes the knob as
read-only **1** and continues to refuse Sony execution (no installed personality/
translated loader). Zero is unavailable there; it must never authorize native
execution. A future arm64 translated loader must preserve that strict default.

### 5.3 Existing trap and fetch policy

RAISE_TRAP keeps existing form/detail mapping in `kernel/sys/compat/sce/sce_xi_trap.c`
and the trap mapping below, including RIP-after versus faulting RIP conventions and
`vm_fault_trap` oracle. Kernel stamps guest ksiginfo metadata from mapping; it never
copies host trapno/err as a shortcut. `xc_err` is published guest architectural error,
checked against the trap form. PGFLT bits must follow the selected embedder
policy below; an unlabelled host record is not a guest architectural code. No new EXC16 support is claimed just
because guest FSW is present in FP bytes. If an engine lacks exact guest metadata, that
exact-state case stays blocked and goes upstream with authored reproducers.

At d284f58 (decision-14, xj-ir6.16), the runtime retains `RawHostFault` from
FreeBSD amd64's native ucontext via `classify_with_raw_fault`. The raw record
keeps mc_trapno/mc_err/mc_addr and the copied ksiginfo si_signo/si_code/si_addr
separately. FreeBSD mc offsets are 128/152/136, with uc_mcontext at16, asserted
against native headers in the C adapter. For a raw FreeBSD page fault (trap12),
this embedder's identity-backing policy projects P from error_code bit0,
sets guest U/S=1 and derives I/D from guest fetch intent. For HostAccess with a
known Read/Write/Execute transfer, W/R follows that failing guest transfer:
a crossing store's read/CAS preflight can fault on a host read, while the
guest store requires W/R=1. RMW faults on their initial read retain W/R=0;
the operand's ReadWrite intent does not override the transfer. Without this
qualified transfer evidence, W/R retains raw bit1. This is an embedder
policy, not an engine architectural-error-code guarantee; no other raw bits are
promoted. Rejected INT gates use metadata instruction_rip, including prefixes.

The supervisor-approved identity-view policy (2026-11-06) also supplies a complete
guest error for `FaultOrigin::GuestMap`, which rejects the access before any
host access. `identity_vm`/`view::guest_regions` tag every guest-accessible
host range in `[lo,hi)`, excluding hole/band. For an exact guest linear fault
byte outside that span in the low canonical half, the guest view is not
present: P=0, W/R from access kind, U/S=1, I/D from fetch intent, RSVD/PK=0.
CR2 comes from that metadata. This is an embedder layout invariant, not a
promotion of the engine's partial `page_fault_projection()`. Missing or
inconsistent GuestMap address evidence is a protocol error. A GuestMap fault
inside `[lo,hi)` outside hole/band without fetch-policy evidence is a protocol error (`XI_BAD_GUEST_MAP`,
EXIT detail `0x52300007`): later guest mmap changes host backing, while its guest
region is already tagged. Hole/band GuestMap faults use the unavailable-error
sentinel at CTL3. K owns the latched delivery mode: containment retains its
original excluded-range trap/report path, while enabled delivery refuses before
admission and R names `XI_GUEST_MAP_N2` (detail `0x52300008`), under N2 below. High-half
addresses are outside the user-view absence invariant and retain unavailable
page-error handling; noncanonical references retain #GP handling.

Packet U3 installs `Vm::set_fetch_policy` before the first vCPU runs, on guest
4 KiB pages. `CTL7 QUERY_FETCH(page)` requires the calling thread's XI owner,
an aligned low-canonical address and no hole/band overlap. It looks up the real
FreeBSD process VM map under one read lock: ordinary executable mapping →
`XI_FETCH_ALLOW=0`; mapped without X (including PROT_NONE) →
`XI_FETCH_PROTECTION=1`; absent/guard → `XI_FETCH_NOT_PRESENT=2`.
RAX carries this verdict; RDX independently carries hardware P (0/1).
P=1 requires nonzero map protection and a valid PTE, including a valid superpage,
as reported by `pmap_mincore(map->pmap, page, &pa) & MINCORE_INCORE` under the
map read lock. PROT_NONE and absent/guard pages give P=0. The query avoids
`kern_mincore`'s VM-object residency fallback: resident backing alone does not
prove a valid PTE. A demand-paged executable mapping remains allowed with P=0.
The query never reads guest bytes and does not acknowledge an async queue as a
dispatcher boundary. A control failure stops R; it never fabricates guest absence.

A policy refusal is `UnmappedMemory{Execute}`, GuestMap origin with an explicit
denial marker (the engine's provisional P encodes the verdict). Within the identity
span, R accepts that fetch-only evidence when the forwarder has installed this
policy. Before CTL3, its FreeBSD forwarder reissues CTL7 for current PTE validity;
a changed denial verdict is a protocol stop rather than stale projection.
R supplies guest U/S=1 and I/D=1, W/R=RSVD=PK=0, and P from that query.
CTL3 receives error20 (P=0) or21 (P=1), the exact fetch byte and instruction-start
RIP. `vm_fault_trap` still supplies ACCERR for protection denial and MAPERR for
absence, independently of P. Embedders without a PTE query conservatively use
P=0; they can diverge on a protection denial backed by a valid PTE. The production
FreeBSD forwarder always queries. This is a point-in-time PTE observation, not a
page pin: concurrent map changes or page reclamation after the observation are
not made atomic with CTL3. Unqualified GuestMap/data faults remain
subject to the earlier invariant. Hole/band N2 handling is unchanged.

Guest mapping syscalls, including73/74/477 and partially failing batch548,
already pass through R before invoking their original kernel handlers. On
return, the existing conservative whole-cache invalidation now also clears
approvals for every page queried since the last invalidation, under the cache
publication epoch, then invalidates backend links. This includes handler mapping
changes and is shared by all guest threads. Sparse page bookkeeping avoids the
terabyte-spanning bulk code-tag clear; in-flight policy generations are revoked
as well. As with existing mapping coherence, this does not recall instructions
already executing concurrently with a mapping change; coordinated cross-thread
mapping/quiescence remains outside this prototype's demonstrated guarantees.
The own `xlate_fetch_read`/`xlate_fetch_unmapped` fixtures warm an authored page,
then remove X/unmap it and jump back. Native and translated signals, status and
syscall streams must compare exactly. `xlate_fault_nx` and `xlate_fault_xu` also
now require XI execute-page-fault evidence; there is no NX advisory exception.

`XI_PF_ERROR_UNAVAILABLE` (UINT64_MAX) remains a CTL3-only sentinel when the
raw record/error is absent or has another platform/trap and the GuestMap policy
above does not apply; it is not architectural state.
With `debug.sce_xlate.guest_signals=0`, the kernel may
map/contain that trap using the existing native VM oracle; no guest frame is
built. With delivery enabled it returns EOPNOTSUPP/CTL and the dispatcher reports
`XI_PAGE_ERROR_UNAVAILABLE`. Outside the qualified identity-view policy above,
never infer absent evidence from a map or a host pointer.
The first successful resource reservation latches delivery mode for the process;
all sibling reservations inherit it while any registration/reservation is live.
Changing the sysctl affects new processes, not a live process's raw-trap,
CTL3 page-error or sendsig path. The admission guard still refuses the sentinel
in delivery mode.
Raw host traps bypass recovery with delivery disabled, preserving legacy native
signal/containment records and terminal status.

HOST_SIGRETURN must be an in-kernel staged restore, not `sys_sigreturn` on a pointer to
a modified user context: native `sys_sigreturn` re-copyins user memory and ends in
`kern_sigprocmask` from the saved frame (`FreeBSD:exec_machdep.c:278–369`). K validates
once, replaces its local saved mask with live td_sigmask while holding the commit
synchronization, and restores atomically with no intervening AST/user return. Native
host CS/SS/EFL/FP validation retained; extension bytes must stay within this active
registered stack and native CPU size. Do not let CS validation inject an unintended
guest trap on host-return error. Host FS/GS/TLS and unrelated context fields equal the
captured host values; ASYNC permits no register edits, HOST_FAULT permits only
classifier PC/SP/FP/RBX/R12–R15/R11 edits. Changed PC must be canonical executable own
translator image/band; bounds cannot authorize guest shared-page code. Token/frame is
consumed only on successful restore. Current host registration never authorizes
native417/setcontext/swapcontext.

`xc_aux[1]=XI_SIGRETURN_COMMITTED` is a kernel output only for a validated,
committed guest417. Input publication clears it; snapshots still require zero
on entry. Failed417 and ordinary syscall completion return zero. `xc_ret` stays
CONTEXT=4 in both cases. Host CF is transport status, and edited guest CF can
itself be set, so neither identifies successful sigreturn. R uses this explicit
output to select signal-context FP import and emit its M3 resume witness.

Guest 417 is GUEST, **not** CTL5. Takes one Sony context pointer through existing guest
ABI. Copy complete0x500 Sony context once; validate len0x480, flags, full-width
selectors, privilege/security, supported execution mode, bases, FP
ownership/format/xstate; stage exact XI output. EFAULT copy faults; EINVAL invalid
context, with no guest mask or context commit. On success copy staged XI first, commit
guest saved mask/onstack state, return CONTEXT with host success0. Never native
EJUSTRETURN. Preserve native unmaskable bits and schedule pending signals after mask
commit. Secure but unmapped edited RIP proceeds to guest fetch fault under the named
current NX policy; no host RIP edit. Transactional copyout failure prevents guest
resumption and leaves mask unchanged. Unsupported selector semantics remain explicit
failure/validation gap, never silently ignored.

## 6. Host recovery, admission and guest frames

### 6.1 Approved native boundaries and ownership

All guest dispositions, masks, native queues and action-sensitive observers stay native
and authoritative. No permanent caught trap surrogates are installed. Guest 416
queries/sets real dispositions, including pending deletion on IGN; wait selection,
restart and sigpending retain native policy.

`bool (*sv_trapsignal)(struct thread *, struct ksiginfo *)` is optional. It runs at
trapsignal entry after native VM/trap resolution has produced final ksiginfo, before
sigfastblock_fetch, PROC_LOCK or sigacts acquisition. Null or false leaves native
behavior unchanged, with no partial token/frame/guest-state effects. True means a
validated host upcall or terminal ABI fault; ordinary caller continuation and userret
checks still run. The callback acquires/releases its own locks and returns without locks
held. Resolvable page faults never become XI signals. This boundary covers ordinary
amd64 and FRED paths and all relevant trap classes, rather than only pre-resolution page
faults.

Compat validates user-origin native trap metadata, exact owner, live registration and
generation, plus the kernel-owned guest-RAISE_TRAP exclusion marker. That marker is
scoped around compat-generated traps (CTL3 and the dynlib lazy miss) and cleared
on every return. Signo alone or code>0 is insufficient. Raw
host recovery never admits a guest event, changes guest policy, or generates
NOTE_SIGNAL/ru_nsignals bookkeeping. Unregistered/internal traps, NOT_OURS, recursion
inside an active host upcall, and host-frame copyout failures are named terminal
translator failures, never guessed guest frames or retry loops.

Queue-only sendsig admission retains copied ksiginfo, origin, action, sequence, **the
supplied returnmask** (including sigsuspend oldmask), effective delivery mask and guest
trap metadata under PROC+sigacts locks. It does no user copyout, lock drop or sleeping
allocation. Native postsig_done alone applies catchmask, automatic deferral and
RESETHAND, and increments ru_nsignals. With no lock drop, its bookkeeping and the action
snapshot agree. No second mask/reset occurs at SIG_DELIVER. Later action edits affect
future admissions; IGN deletes only native pre-admission pending signals, not already
copied records.

`void (*sv_sigpost)(struct thread *)` is optional and runs immediately after each
postsig_done in both immediate trapsignal and queued postsig, with PROC+sigacts locks
held. It may construct one host notification after admission/bookkeeping, using native
sendsig lock-drop/copyout/reacquire discipline; it returns with the original locks held.
Native ABIs leave both hooks null. Registration and module lifetimes must satisfy the
sysentvec callback lifetime contract.

During tagged GUEST/CTL operations whose ordinary dispatcher return drains events, only
retain records/pending state. In particular, CTL3 must not replace an active host
syscall frame before final retval handling. Delivery interrupting host user code or
final user-return AST may arrange ASYNC. Kernel-owned origin/phase tracks this boundary
independently of stale host RAX/td_sa. Further admissions during one active upcall
append records without another host frame.

### 6.2 Capacity and notification

`XI_ADMISSION_LIMIT=32` counts copied events awaiting construction per thread.
Successful construction immediately frees a slot; active guest frames do not occupy
slots. Native queue limits/coalescing stay native and separate. The first admission that
cannot be retained (possibly after native dequeue) takes fatal SIGILL with named reason
`XI_ADMISSION_OVERFLOW`, an overflow diagnostic counter and private evidence. Never
overwrite, merge or drop copied events, emit success, or invent a signal-sender errno. A
cell reaching this limit establishes no native signal equality. This is an accepted
translator resource divergence, independent of finite guest signal stack space. Lossless
native-queue/AST deferral is M4. The reason/counter are private diagnostics, not a new
numbered REPORT/EXIT kind or public struct field.

### 6.3 Fault round trip

Host trap → post-VM-resolution pre-policy hook → host event/HOST_FAULT (live guest M
unchanged) → bounded classifier → CTL5 (live M preserved) → static landing/ordinary Rust
return or fixup error → dispatcher publishes exact guest TRAP+FP → CTL3 maps/adopts
guest trap → native guest disposition: fatal/ignore-forced per `kern.forcesigexit`, or
one caught admission changing M and reset → CTL6 constructs guest PROC_SIGCODE entry/FP
from exact image → execute guest trampoline/catcher → guest 417 validates/stages →
CONTEXT import, guest mask restored → drain newly eligible signals → resume edited guest
RIP. Native guest default/ignored/masked rules apply to the **guest** mapped trap, not
the earlier host recovery.

FreeBSD classifier allowlist at this pin: SIGSEGV11/code1 or2=Access;
SIGBUS10/code12=Access; SIGBUS10/code1=Alignment. SI_USER0x10001, SI_QUEUE0x10002,
SI_LWP0x10007 are positive and ASYNC, not faults. BUS2/3/100 and SEGV100 unsupported.
`vm_fault.c:717–725,766–805` confirms code12 and protection translation. With this
personality's p_osrel0, default auto mode produces BUS12 for protection failure. Hooks
must preserve final ksiginfo from native mapping. Unclassified/NOT_OURS fault or fault
inside active host upcall is fatal translator fault, never a guest context made from
host registers. Handle0 may recover opted-in Rust fixups; inactive/zero compiled handle
cannot.

### 6.4 Async during compilation

Native posting/queueing chooses eligible guest thread; actual caught admission copies
record and native postsig_done updates guest mask/reset under locks. Queue completion
schedules one host ASYNC hint without changing guest architectural memory. At most one
host transport is in flight; another signal may add records without stacking a second
hint. Callback only sets pending and invokes pre-obtained ExitRequest; CTL5 returns to
same host PC. Compiler/Rust releases locks normally; run exits or dispatcher reaches
boundary, publishes FP+exact kind3, drains CTL6 in sequence before next run, with v5
checkpoint gates as in section 6.8. Requests
before run persist; requests racing consumption recheck durable kernel queue and pending
flag. No PARK, longjmp or vCPU borrow. X1 upstream signal-safety confirmation remains an
enablement gate, not a missing XI field.

### 6.5 Two events in one AST, NODEFER and RESETHAND

Let initial guest state C0/mask M0. Admit A: saved returnmask M0 (or sigsuspend's
td_oldsigmask), effective M1; admit B only if native selection under M1 permits it,
saved returnmask M1, effective M2. Deferred CTL6(A) writes guest frameA saving C0/M0 and
returns entry CA; runtime imports and republishes CA+FP. CTL6(B) writes frameB saving
CA/M1 and returns CB. B executes first; 417(B) restores CA/M1, 417(A) restores C0/M0. Do
not restore either saved mask during frame construction. Host return between admissions
always preserves current M, including M2.

NODEFER suppresses only automatic addition of signo; an explicit action.mask containing
signo still blocks it. RESETHAND makes the next admission see DFL even if previous frame
has not been constructed. The already admitted action remains its snapshot; later
sigaction/IGN does not cancel it. Ignoring discards native pending events before
admission using native rules. Repeated same-number standard signals may coalesce before
admission only; never merge two copied records. Source uses native signal-priority/queue
order, not sender-arrival FIFO across different signal numbers. Sequence records native
admission order, which native calibration must verify.

### 6.6 Syscall interruption and 417

Before GUEST call retain syscall entry+FP. Native action determines EINTR/ERESTART
before return. Kernel constructs guest completion (EINTR: post-syscall RIP, errno/CF;
restart: syscall RIP, original registers), returns CONTEXT or CONTEXT|RESTART without
rewinding host PC. Runtime imports **first**, then builds deferred signal frames. Thus
handler sees exact guest completion/restart image and can cancel restart by editing
RIP/arguments. 417 restores edited guest state/mask, and reexecution happens only by
guest instruction flow. Ordinary host waits and native calls keep native restart
behavior.

### 6.7 Observers, thread routing and lifetime

The approved hook route retains real guest actions, native queues, masks and `sigtd`:
pending/sigwait and EVFILT_SIGNAL reuse native behavior instead of shadows.
`tdsendsignal` emits KNOTE before ignore/queue policy; raw recovery hook must emit
**no** NOTE_SIGNAL and subsequent guest trap must count as native would (native
immediate trapsignal bypasses KNOTE, queued traps go through tdsendsignal). Do not
double-count recovery plus RAISE_TRAP.

Internal translator/compiler threads continue all-maskable blocked
(`sce_thread.c:151–182`). Native sigtd has an arbitrary first-thread fallback when all
are blocked (`kern_sig.c:2184–2213`); process signals stay in process queue, not an
internal-thread guest context. Thread-targeted signals to an internal host tid remain
blocked/no guest admission; guessed native tids are not guest thread identities. At
adoption, attach complete host registration and guest record before copied creator
mask/signotify (`sce_xi.c:804–817`). An internal-thread synchronous unexpected trap is
fatal translator failure; it cannot be delivered as a guest frame.

Registration allocates all record/native scratch storage in normal context.
Admission/callback does no sleeping allocation, uses copied owned siginfo/action, and
never holds borrowed sigacts/ksiginfo pointers. Teardown first revokes guest
eligibility/tokens under lock, then R clears slot/handles before dropping vCPU, then
frees host resources after no callback can refer to them. CTL4 cancellation and failed
registration unwind all reservations. Exec/fork do not inherit host tokens; guest
fork/rfork/vfork remain refused in slice1. Guest altstack lives in guest per-thread
state, distinct from registered host stack; compute onstack from guest RSP; native
SS_DISABLE/EPERM-on-active and minimum-size rules apply to guest 53. Host builder never
uses guest SA_ONSTACK or PROC_SIGCODE. Guest frame builder never touches host
PCB/trapframe/TLS/FP.

### 6.8 Suspension, independent notifications and exact634

Kernel-private suspend state retains exclusive reference-counted owner/target requests,
registration/request generations, immutable original guest-call entry and readiness
source. No identity travels in xc_aux, xc_reserved, host flags, token or guest sequence.
An eligible target is an adopted live guest record; missing, foreign, internal,
prepared or revoked TIDs give ESRCH for632/633/634. Eligible self632 gives EDEADLK;
a duplicate request gives EINVAL. Native behavior remains unchanged.

Validated tagged GUEST entry and final leave serialize with632 admission under PROC.
An active original entry supplies immediate readiness without target acknowledgment,
wakeup, scheduler polling, wait interruption or replay. Keep it separate from mutable
staged completion and from sigsuspend's intermediate retval. The real syscall may
finish in K while held; R gates completion/import until633 releases the hold. All
returning GUEST operations retain CONTEXT completion, RESTART and committed417 rules.

A running/helper/compiler target remains unready until normal return, guard release
and CHECKPOINT. Translated MOD3 branches before native host mcontext capture/parking,
including SIG then MOD3 in one AST pass. Suspend hints use existing ASYNC2 with
signo/code/address/flags0, independent of guest queue count, masks and guest_signals0.
They consume no admission slot, emit no NOTE_SIGNAL/ru_nsignals and change no guest
mask or sequence. No second host token stacks and no callback parks/borrows CpuState.

Track unsent reasons and which request generation an in-flight ASYNC covers. After a
FAULT token returns, issue one ASYNC if that generation remains uncovered; after a
covering ASYNC returns, permit normal host-PC progress and guard release. Do not
immediately rebuild ASYNC merely because632 is still pending. Revalidate canceled,
replaced and newly coalesced reasons; every new request still needs fresh entry or
checkpoint acknowledgment. Kernel pending state is durable even if ExitRequest RMWs
coalesce; one exit per request is not guaranteed or needed.

Dispatcher ordering is kernel return/recovery/cleanup → CHECKPOINT → completion
import → execution CHECKPOINT → SIG_DELIVER;
after each imported handler entry, checkpoint again; after empty drain, checkpoint
immediately before run. EINTR/hints retry without guest execution. Never clear the
engine exit word during drain/pre-run. Caught admission/native mask bookkeeping may
progress while held; handler execution waits and the frozen634 mask stays unchanged.
Host return preserves the live mask. Default fatal/native lifecycle work must progress.

The completion checkpoint observes the process-owned mailbox in place, with
CONTEXT or CONTEXT|RESTART and SYSCALL/ASYNC state. It must not publish the
pre-import vCPU over that completion or import checkpoint output. CTL8 copies
and normalizes only its local observation; existing frozen634 bytes stay intact.
EINTR allows engine-free lifecycle service followed by retry of the same mailbox,
including after parent engine reconstruction. Only after CTL8 succeeds does R
mark CompletionReady and import once. Execution checkpoints retain ASYNC, ret0
and zero auxiliary fields; committed417 and THR_PREPARE completion metadata
survive the completion gate. REPORT17 distinguishes execution publication (c=0)
from the intact completion mailbox (c=1). Both start a checkpoint transaction;
the completion boundary never exports the old vCPU or counts as execution evidence.

K zero-initializes the distinct established0x500 thread context (len0x480), fills guest
GPRs/control/selectors, capture-time guest mask/onstack, FPFMT_XMM0x10002 and canonical
materialized FPOWNED_PCB0x20002, with512 canonical legacy FP bytes. Trap diagnostics,
flags, prefix padding and opaque tail remain zero. Do not cast the signal context or
invent bases/YMM/selector extension fields. Entry captures original mask/onstack before
sigsuspend's temporary mask; checkpoint captures live guest mask/onstack at readiness.
Ready bytes/source remain identical through completion, admission,417 and failed634
copyout.634 takes one immutable local copy under PROC then copies out unlocked;
EFAULT leaves the request intact.633 releases only the gate/request, never restores634
or aborts/replays an unfinished wait. Early633 cancels a pending632 with ECANCELED;
633 without a request or634 without readiness gives EINVAL. Owner death cancels owned
requests, target death/revocation yields ESRCH; stale TIDs/generations cannot alias.

Compare defined architectural FP payload/controls/pointers/XMM against calibrated
native XSAVE/AMD mode. Native lazy FPU/PCB ownership tags and reserved save bytes may
differ: report that representation difference explicitly, never claim raw equality.
Non-XSAVE native pointer layouts need separate calibration. Same-request634 still
requires byte equality across all0x500 bytes. YMM-high and retained AMD latent x87
pointers/selectors need runtime/continuation witnesses. CHECKPOINT never reimports
canonical bytes, so ES-clear exports do not imply latent state was lost. Existing
opaque-tail/selector transport and concurrent mapping limits remain named limits.

## 7. Compatibility and enablement

V2/v3/v4 traces and recorded fixtures remain labelled with their historical versions;
never relabel them v5 or relax capture versions/expectations. Rebuild authored sources
against v5 for new execution. Retained native-policy tests remain applicable. Native
416/340/53 remain
stateless libthr virtual calls (no real SIGTHR handler): 416 validates signal/flags and
copies a zeroed DFL action; KILL/STOP require DFL. 340 validates BLOCK/UNBLOCK/SETMASK
when a set is supplied and copies the real thread mask. 53 validates SS_DISABLE and
minimum size and copies an empty disabled altstack. These native calls never change real
actions, masks or altstack. Native 573/417/342/344/422/423 stay ENOSYS/NATIVE_SIG. CTL
registration/host return are the only host signal authority. Guest 417 routes
exclusively to the translated adapter. Guest 0/198 and fork 2/66/251 remain refused.
Existing translated632/633/634 and mandatory checkpoint routing remain unchanged.
Packet A adds no execution route. Full fork/lifecycle original-suite
acceptance remains blocked until M3t-3; core progress is separately attributable. No
native guest execution fallback exists.

Pre-enable review/tests include no-callback and unconsumed native behavior, resolved
faults, masked/ignored/default guest traps, user-sent same-number signals (including
ignored while blocked), native action query/set and pending IGN deletion,
sigpending/waits/restart, process/thread targeting, internal-thread exclusion,
immediate/queued trap paths, FRED, recursion/NOT_OURS, FP/TLS, oldmask, and no duplicate
NOTE_SIGNAL/ru_nsignals. Full combinations/lifecycle/debugger coverage remains M3t work.
Neither declarations nor deferred tests enable an unadapted operation silently.

Suspend validation must retain original core assertions/stress counts, including300
spin cycles,100 nanosleep cycles,300 indefinite CV and500 racing CV GC cycles,
30 cycles for each of eight wait families, and1000 EVF timeout/reentry/completion
races. Preserve assertion failures; only precondition misses may retry. Require real
compiled execution and actual compiler-guard deferral witnesses for their acceptance
cells; missing evidence remains NOT EXERCISED. Use a separate versioned m3t2 observer
grammar, leaving saved v3 captures unchanged. Latency distributions are compared with
the reported approximately1 ms retail reference, without an invented hard threshold.
Packet A's layout/version host tests establish none of these runtime acceptance claims.

Recovery uses x86jit decision 13 plus decision-14 raw records at pin d284f58:
compiler-described immutable access sites, one-frame static landing, and opt-in assembly Rust transfer fixups. The callback
copies every returned host recovery register, including scratch; it never longjmps,
reenters execution, allocates, locks, resolves dynamic TLS or mutates guest state by a
second path. Owning VM/vCPU/handle lifetimes stay live through landing/normal return.
X1 confirms the pre-obtained ExitRequest at 7f6ba66: `x86jit-core/src/vm.rs`
`ExitRequest::request_exit` retains fbad3bc's async-signal-safe contract. The build
records that literal pin; cloning/dropping handles stays outside the handler. API
availability is no actual FreeBSD landing/fixup proof. Record
recovered tier/instruction class, defined flags, partial stores and REP progress. Engine
exact-state gaps go upstream with authored reproducers, never local recovery rewrites or
silent region disablement. Raw contexts/traces and firmware-derived addresses stay in
the existing private S32 evidence store, not repository artifacts.

Inherited M3t-1 witnesses reuse CTL2 REPORT; their fields/numbers are unchanged by v5:

| Kind | a | b | c |
|---|---|---|---|
| 12 M3_RECOVERED | interrupted host PC | exact codemap guest site, or0 | landing1 / transfer fixup0 |
| 13 M3_EXIT | frozen start flags | registered XiCtx pointer | syscall0 / trap1 / HostAccess+raw3 / fetch-policy absent5 or protection7 |
| 14 M3_RESUME | registered XiCtx pointer | sizeof(XiCtx)=1024 | 0 |
| 15 M3_DELIVER | registered XiCtx pointer | sizeof(XiCtx)=1024 | delivered admission sequence |
| 16 M3_EXEC_SITE | interrupted compiled host PC | immutable codemap guest site | owning ASYNC host token |
| 17 M3T2_BOUNDARY | registered XiCtx pointer, exported from retained CpuState immediately before CHECKPOINT | sizeof(XiCtx)=1024 | 0 |

Packet H adds kind17 without changing kinds12–16 or any shared layout. It uses
the same per-exec witness gate, registered-context ownership and synchronous
kernel-copy path; kind17 additionally requires ASYNC state and c=0. R emits it
after publishing the actual retained CpuState, before each CHECKPOINT attempt,
after ordinary host cleanup and guard release. REPORT itself never acknowledges
suspension. H correlates this image with K's accepted checkpoint, frozen634
snapshot and actual copyout; it does not infer compiled-tier execution or actual
compile-guard deferral. U5 adds xj-ir6.18 fault paths and block interrupted-PC
proof below; compile deferral still requires xj-ir6.19.
The separate private `m3t2` v1 grammar is in `tests/orbis/m3t2/README.md`.

These reports are compiled into R but inert without XI_START_M3_WITNESS. K also
requires the frozen per-process flag and the calling thread's registered context.
Pointer reports copy exactly that owned context synchronously, validate size/FP
and payload, and expose a borrowed kernel snapshot via `sce:xi::m3-runtime`.
Scalar recovery reports do not read guest state in the callback. They bypass the
production REPORT logger; no pointers/images are retained. They do not mark a
dispatcher boundary or acknowledge queued admissions. Recovery rows require
a later successful owning HOST_SIGRETURN. Delivery reports follow actual vCPU
import, 417 resume reports follow import and re-export. Kernel probes remain the
source of admission/frame/417-commit/host-return evidence. Witnesses never alter
architectural state, dispositions, masks, or completion outcomes. The observer
uses kernel providers and a numeric M3_TARGET filter, never libproc -p or a
userspace provider. Begin writes only associate a cell; fixture stdout never
supplies state/path/recovery rows. H wire1 adds only `deliver sequence`, required
once per translated build in build order. Old captures without it stay incomplete.
For a faulting block profile, REPORT12's exact compiled access site must survive
its matching successful HOST_SIGRETURN and equal REPORT13's final guest RIP
with provenance3. K additionally requires a TRAP/trap12 image for provenance3.
GuestMap/GuestException provenance, speculative decode fixups, cache variants
and materialization callbacks alone cannot supply this profile. Several routed
recoveries may precede one guest admission; each needs its own successful host
token return and recovery row. The guest admission/417 counts remain exact.

Cycle10 adds REPORT13 provenance5/7 for an installed-policy fetch refusal.
R requires Execute access, GuestMap origin, no raw host fault, exact linear
byte and instruction-start metadata, FetchByte transfer and is_fetch/P
projection inside the identity span. K requires its owned TRAP/trap12 snapshot
with error20 for absence, error20/21 for protection. Cycle11 separates the verdict
from P. The observer emits `fetch-refuse next_event 1 denied_byte verdict
instruction_rip pf_error` (verdict1 protection,2 absent). H accepts
this alternative only for exact/fetch-straddle: one refusal before admission,
last-page-byte RIP, first byte of the next page, and matching saved RIP/address/
error and verdict-derived si_code. No host token/recovery may coexist on this path. Host-fault paths retain
their classifier/landing/fixup requirements. This provenance supplies no compiled
execution-site proof. Native/translated error bits still compare exactly.

M3_EXEC_SITE is scalar-only and additionally requires the current thread's live
ASYNC token in K. R obtains the guest site by allocation-free, lock-free codemap
lookup of the interrupted native PC; C never rewrites that ASYNC context.
Only the matching successful host return publishes its block profile. The
async matrix additionally requires the guest site to name an authored spin
boundary. A compiler/helper/syscall PC outside compiled code supplies no proof.
This witness proves no compilation critical-section deferral. Nonfaulting
syscall-boundary cells still need an engine execution-site callback; a cached
Compiled variant or materialization observer alone is insufficient.

M3t-1 signal behavior and the M3t-2 checkpoint implementation remain unchanged.
Packet A's checks add no live validation; copying fork/lifecycle enablement needs
the later M3t-3 packets. Vfork/shared-VM child execution stays M3t-4 and daemon
progression remains separate. M3t and carried M1t-b work stay open. C1/C2 performance
closure is M10; M3t measurements are diagnostic, without an early performance stop rule.
NX, oracle identity-backing and arm64 limits remain named; no broader
execution/isolation claim follows from successful layout tests.

## 8. Gate and address policy

On amd64, the gate inspects all of RAX without modifying it. Bits 63..32 are the tag and
bits 31..0 the code. The arm64 translator boundary preserves the same tags in X8; its
kernel personality remains future work.

| Tag | Routing |
|---|---|
| GUEST | Require registered process and a context block on this thread (EPROTO with UNREGISTERED or NO_CTX). Refuse 0/198 (INDIRECT) and 2/66/251 (ESCAPE), ENOSYS; preserve existing owned checkpoint/suspend routing. Out-of-table goes to Orbis nosys. More than six arguments is ENOSYS/NARG. Guest 417 uses only the translated adapter; otherwise use the original Orbis sysent. |
| CTL | Operations1–8 retain section5 behavior;9–13 reserve narg3 but remain EINVAL/CTL in Packet A;0/14+ are EINVAL/CTL. |
| NATIVE (zero) | Native `syscall`/`__syscall` take the code from RDI, with five register arguments and remaining arguments from the host stack. Apply native policy, then use the original native sysent. |
| Other | ENOSYS/TAG. |

Arguments use RDI, RSI, RDX, RCX (normalised from R10), R8, R9. Only native indirection
may fetch more arguments from the host stack. Guest calls retain their Orbis probes,
native calls their FreeBSD probes. There is no sysent copy. Static control/refusal
entries use `SY_THR_STATIC`. Refusals fire `sce:xi::refused(tag, code, error, reason)`.
Native ERESTART retains native host restart behavior. GUEST restart uses CONTEXT|RESTART
as specified above; it never rewinds host PC.

Native policy is applied after indirection (FreeBSD 15 numbers):

| Calls | Policy |
|---|---|
| 477 mmap, non-fixed | Rewrite hints outside the band to BAND_LO. On successful return require the whole page range in the band; otherwise unmap, set `td_errno = ENOMEM`, return ENOMEM/BAND_FULL. The already-fired mmap return probe can show success; BAND_FULL overrides it. Skip the post-check when PROC_LOCK is held. |
| 477 fixed; 73/74/75/250/65/203/204 | Page range must lie wholly within hole or wholly within band, otherwise ENOMEM/NATIVE_VA. Zero length passes to native validation. |
| 17/228/324 | ENOMEM/NATIVE_VA. |
| 5/499/97/135/542/362/583/41/90/30/541/571/298/504/577/585/457/603/604/471/506/507; 6/575 | EPERM/NATIVE_FD: descriptor creation or destruction. |
| 92 fcntl | EPERM/NATIVE_FD for commands 0/10/17/18/23, or `(cmd & 0xffff) == 24` (F_DUP3FD). Otherwise allowed. |
| 2/66/251/518/600/59/492/430 | ENOSYS/NATIVE_PROC: fork, exec and legacy thr_create. Native thr_new is allowed for host threads. |
| 416/340/53 | Stateless native signal virtualisation (section 7). |
| 573/417/342/344/422/423 | ENOSYS/NATIVE_SIG. |
| Others | Native table, subject to the harness's reviewed call census. |

Guest address-range operations reject overlaps with hole or band using ENOMEM/GUEST_VA:
fixed mmap (including 628 and batch 548), widened 16 KiB ranges for 73/74/379/588, and
the page range of guest 75. A non-fixed mmap hint in the band is moved to BAND_HI; hole
guards make first fit skip the hole. A pathological hint below the band may still place
there; the harness names this as a placement failure, without a kernel undo. Blockpool
654/655 are covered through their reservations.

## 9. Placement, guest view and ASLR (amd64)

| Region | Range |
|---|---|
| Hole | `[0x70000000, 0x80000000)` |
| Static translator | Starts at 0x70000000, ends at or below 0x7e000000. |
| Host stack | `[0x7f000000, 0x7f800000)` |
| Runtime band | `[0x7e0000000000, 0x7f0000000000)` |

Exec covers every free hole page with exclusive kernel guard entries after mapping image
and host stack. The band is a placement policy, not a reserved mapping. Heap, code
cache, context blocks and future host thread stacks belong there. Sony stack and shared
page stay at their existing high addresses.

`SPAN_CAP = 1 << 47`; the guest span is `hi = min(vm_map_max, SPAN_CAP)`. On the
family-17h amd64 oracle FreeBSD lowers `vm_map_max` by one 4 KiB page, giving `hi =
0x7ffffffff000`. This slice requires LA57 off. CONFIG reports `hi`, so the harness also
records `vm.pmap.la57` and `hw.lower_amd64_sharedpage` to establish the expected top.
The Sony stack and the one-page shared page are in view, including at the lowered top.

One sparse identity HostRam backs `[lo, hi)`, with `lo = max(xs_w_lo, 0x10000)`. Exactly
three RWX Ram regions describe guest reach:

| Guest region | Range |
|---|---|
| R1 | `[lo, xs_hole_lo)` |
| R2 | `[xs_hole_hi, xs_band_lo)` |
| R3 | `[xs_band_hi, hi)` |

The hole and band have no region tags. Fetch, interpreter accesses, Memory atomics and
`read_bytes`/`write_bytes` therefore return UnmappedMemory there. Compiled inline and
helper data accesses still use the identity backing's bounds and can reach translator
memory (section 12, N2). No Trap region is added.

Run every differential leg through `proccontrol -m aslr -s disable jexec ...` for
deterministic placements. The reused vmspace carries jexec's data base; `xs_anon_base =
round_page(vm_daddr + RLIMIT_DATA max)` states Sony hint-less placement. INIT/SPAN
remains a defensive check that this base lies below `hi`; ASLR off is a determinism
precondition now. The band separates translator mmap from Sony clustering.

`p_osrel` remains 0. READ: FreeBSD `vm_mmap.c:238,403`, `kern_sig.c:1258`,
`uipc_syscalls.c:1212`, `vm_meter.c:173,269`, `vm_fault.c:788`: the first two concern
zero-length/file mmap (unused by this translator), sigwait/shutdown/vmtotal are outside
its call set, and protection-fault SIGBUS is the intended Sony semantics. Native auxv
supplies AT_OSRELDATE to libthr. `exterrctl` remains allowed; copying error text to
translator TLS is harmless. The census catches new calls.

With SELFTEST, run these native checks after registration, before executing guest
instructions. Each probe has a native result different from the required policy result;
stop at the first failure with REPORT/SELFTEST and exit 70.

| Bit | Check | Required result |
|---|---|---|
| 0 | munmap(0x10000000, 0x4000), unmapped Sony page | ENOMEM/NATIVE_VA. |
| 1 | Fixed/exclusive anonymous private RW mmap at 0x10000000, length 0x4000 | ENOMEM/NATIVE_VA; undo immediately if it unexpectedly succeeds. |
| 2 | mprotect of the page containing `xs_rsp`, 4096, RW | ENOMEM/NATIVE_VA. |
| 3 | openat(AT_FDCWD, empty path, O_RDONLY) | EPERM/NATIVE_FD, rather than ENOENT. |
| 4 | sigfastblock(SIGFASTBLOCK_FETCH, word) | ENOSYS/NATIVE_SIG. |
| 5 | pdfork with flags `~PD_ALLOWED_AT_FORK` | ENOSYS/NATIVE_PROC, rather than EINVAL. |
| 6 | Anonymous private RW mmap(0, 4096) | Success in band; then munmap. |
| 7 | Native sigaction(SIGUSR1, SIG_IGN), then guest 416 query | SIG_DFL, one virtual(416). |

The harness expects bitmap 0xff, six refusals in order and one virtual probe. It
saves/restores the start-flags knob. PUBLISH_FP runs separately for the bench.

## 10. Guest trap mapping

RAISE_TRAP uses the native guest trap/fault RIP published in the block. The translator
normalizes x86jit's post-INT exit address to the INT instruction for a rejected
gate; the kernel uses that RIP unchanged for both si_addr and the saved context.
The translator converts exception vectors 1 and 3 from
F1/CC to EXC with RIP after; CD 01 uses INTN, CD 03 EXC or INTN. Other vectors
0/6/12/13/16 use EXC; other CD ib uses INTN. HLT uses PRIV with RIP minus one.
Noncanonical data references use EXC 13 (#GP), or EXC 12 (#SS) for implicit stack
accesses and RSP/RBP-based references, at the instruction RIP. Misaligned operands that
require alignment use EXC 13 there too. Unmapped noncanonical addresses still use
NONCANON for exits such as instruction fetch (`x86jit-core/src/vm.rs:1876-1879` at
69c0305); fetch reports its target RIP. Canonical unmapped addresses use PGFLT with
READ/WRITE/EXEC at the instruction RIP (the target for fetch).

| Form/detail | Signal, code, trap number, address |
|---|---|
| EXC 0 | SIGFPE, FPE_INTDIV, T_DIVIDE, RIP |
| EXC 1 | SIGTRAP, TRAP_TRACE, T_TRCTRAP, RIP after |
| EXC 3 | SIGTRAP, TRAP_BRKPT, T_BPTFLT, RIP after |
| EXC 6 | SIGILL, ILL_PRVOPC, T_PRIVINFLT, RIP |
| EXC 12 | SIGBUS, BUS_ADRERR, T_STKFLT, RIP |
| EXC 13; PRIV; NONCANON | SIGBUS, BUS_OBJERR, T_PROTFLT, RIP |
| EXC 16 | EINVAL/CTL (guest FSW needed). |
| INTN, DPL 3, vector 3/4 | EXC 3 / SIGFPE, FPE_INTOVF, T_OFLOW; RIP after. |
| INTN, DPL below 3 | SIGBUS, BUS_OBJERR, T_PROTFLT, RIP at INT instruction. |
| Other DPL-3 gate or unknown form | EINVAL/CTL. |
| PGFLT at/above maxuser | SIGSEGV, SEGV_MAPERR, T_PAGEFLT, fault address. |
| PGFLT in the hole or band | SIGSEGV, SEGV_MAPERR, T_PAGEFLT, fault address; no `vm_fault_trap` lookup, even on mapped translator pages. |
| PGFLT below maxuser outside the hole and band | `vm_fault_trap` with requested access gives signal/code, T_PAGEFLT, fault address. A successful lookup returns EINVAL/ACCESSIBLE (span limit). |

READ: FreeBSD `sys/amd64/amd64/trap.c:409,446-454,719-727` sets the #GP/#SS address to
RIP and publishes the native signal, code and trap number.

Gate DPL comes from the running IDT. The pure map takes it as an input. The caller
supplies SIGSEGV/SEGV_MAPERR for PGFLT in the half-open translator-only ranges
`[XI_AMD64_HOLE_LO, XI_AMD64_HOLE_HI)` and `[XI_AMD64_BAND_LO, XI_AMD64_BAND_HI)`: the
guest cannot own mappings there. It looks up other PGFLT below maxuser without locks,
emits `trap` and calls `trapsignal`. A caught signal is contained;
default/ignored/masked trap semantics follow the native kernel. A surviving RAISE_TRAP
return is native success with ret=0; the dispatcher then drains SIG_DELIVER.
XI_EXIT_TRAP_RETURNED remains a historical v2 number only. EINVAL after PGFLT reports
EXIT/UNMAPPED; after other forms EXIT/EXCEPTION. Unknown instructions report LIFT then
EXIT/UNKNOWN_INSN; port I/O and CD80 report their named exits. EXC16 still needs its
guest-FSW adapter.

A registered coredumper first tests the Sony sysvec, then translated state. Its
non-sleeping probe chooses high priority; its handler drops PROC_LOCK and returns EPERM
before any core file is created. It unregisters at module unload.

Signals the translator raises itself act under the guest's dispositions and mask. READ:
FreeBSD `lib/libc/stdlib/abort.c:61-74`: abort with guest SIG_IGN on SIGABRT ends in
exit(1). The translator panic hook reports and exits 70 instead.

## 11. Native frame and ELF rules

### Native frame on the host stack (written by `sce_xi_exec_map`)

`host_ap = XI_AMD64_STACK_TOP - 256 = 0x7f7fff00`. The initial `rsp` is
`((host_ap-8)&~0xF)+8 = 0x7f7ffef8`, the same formula `exec_setregs` uses.

| Offset | Value |
|---|---|
| +0 | argc = 0 |
| +8 | argv[0] = NULL |
| +16 | envp[0] = NULL |
| +24 | `AT_PHDR` (3) = VA of the program headers (finding below) |
| +40 | `AT_PHENT` (4) = 56 |
| +56 | `AT_PHNUM` (5) = e_phnum |
| +72 | `AT_PAGESZ` (6) = 4096 |
| +88 | `AT_BASE` (7) = 0 |
| +104 | `AT_FLAGS` (8) = 0 |
| +120 | `AT_ENTRY` (9) = e_entry |
| +136 | `AT_OSRELDATE` (18) = kernel `osreldate` |
| +152 | `AT_NCPUS` (19) = `mp_ncpus` |
| +168 | `AT_USRSTACKBASE` (35) = `0x7f800000` |
| +184 | `AT_USRSTACKLIM` (36) = `0x800000` |
| +200 | `AT_NULL` (0) = 0 (frame ends at +216) |

Auxv type numbers: READ `fbsd/sys/sys/elf_common.h:994-1035`.

Deliberately absent:

- `AT_BSDFLAGS`, so libthr does not use `sigfastblock` (the native signal policy above);
- `AT_TIMEKEEP` and `AT_FXRNG`, so libc falls back to syscalls;
- `AT_CANARY`, `AT_EXECPATH` and `AT_PAGESIZES`;
- `AT_HWCAP`/`AT_HWCAP2`, which the native amd64 auxv does not have either: amd64 sets no
  `sv_hwcap` (MEASURED: grep in `fbsd/sys/amd64/amd64/elf_machdep.c`; the writer is
  `fbsd/sys/kern/imgact_elf.c:1521-1524`).

The Sony auxv on the Sony stack is exactly today's.

### Translator ELF rules (checked by the kernel at every translated exec)

- **Header.** `ELFMAG`, `ELFCLASS64`, `ELFDATA2LSB`, `EM_X86_64`, `ET_EXEC`,
  `e_phentsize == sizeof(Elf64_Phdr)`, `1 <= e_phnum <= 16`. No `PT_INTERP` and no `PT_DYNAMIC`.
- **Each `PT_LOAD`.**
  - `p_filesz <= p_memsz`;
  - `p_vaddr % 4096 == p_offset % 4096`;
  - its page range lies within `[XI_AMD64_HOLE_LO, XI_AMD64_IMAGE_HI)`;
  - page ranges are disjoint (lld's default layout bumps the VA of each new segment to a new page,
    ASSUMED);
  - file size at most 128 MiB in total.
- **Entry.** `e_entry` lies in a `PF_X` segment.
- **Program headers.** `[e_phoff, e_phoff + e_phnum*56)` lies in the file range of one `PT_LOAD`,
  and `AT_PHDR` = that segment's `p_vaddr + (e_phoff - p_offset)`. lld puts the headers in the first
  `PT_LOAD` when no `SECTIONS` script is used (ASSUMED; W2's `build.sh` checks it).
- Any violation is ENOEXEC with one `uprintf("imgact_sce: translator: <reason>\n")`.

## 12. Guest reach and named divergences

The translator always tags `(guest_rax & 0xffffffff)` as GUEST, so guest code cannot
produce CTL or NATIVE. Indirection, escaping calls and more than six arguments fail
visibly through refusal probes.

The Sony stack and shared page are in view (section 9). Fixed guest maps into hole/band
fail ENOMEM where native may succeed; non-fixed hints there move past the region. Guest
syscall pointer arguments into either range still reach translator memory. The named
divergences below apply to the M2t-1 oracle; a green syscall differential makes no
general CPU-equivalence claim.

- **N1 — MXCSR exception reporting.** Pin b874ce2 removes the fixed-0x1f80
  STMXCSR/ignored-LDMXCSR divergence (G5): MXCSR is architectural per-vCPU
  state and RC/FTZ/DAZ govern SSE/AVX arithmetic. Arithmetic still does not
  generate the six sticky exception flags, and unmasked SIMD exceptions
  (#XM) remain deferred upstream (`backlog/docs/deferred.md`, MXCSR entry).
  Written masks and flags round-trip. `xlate_mxcsr` compares entry 0x9fc0,
  RC-up arithmetic and separate DAZ-input/FTZ-output witnesses in gradual
  and flush modes, including complete STMXCSR words. It pre-sets all sticky
  bits before arithmetic to test preservation with equal native/translated
  results; it does not claim fresh arithmetic-flag or exception equivalence.
- **N2 — Hole/band data accesses.** Compiled inline accesses and the RawFpMem/
  RawStrMem helpers can reach translator memory in either gap, silently or with
  a host fault carrying translator register state. Only fetch, interpreter,
  Memory atomic and byte-copy accesses consult the region tags. This is the
  oracle-only acceptance in ADR-018 decision 5 (2026-11-05 amendment); x86jit
  excluded-range support (X4) is deferred. The old 2^40 single-region view
  already exposed the hole to every access class; the three-region split first
  excludes it from fetch and the other region-checked classes.
  GuestMap exits naming either gap keep legacy CTL3 containment when delivery
  is disabled. Enabled delivery refuses the unavailable error before admission
  and R reports `XI_GUEST_MAP_N2`; no P=0 equivalence with native mappings is
  asserted. This refusal covers fetch as well as region-checked data accesses.
- **N3 — Reference CPU and topology bounds (M2t-3; V pending).** Runtime
  identity now comes from the embedded `profiles/reference.cpuid`, with its
  hash/provenance checked at startup. The host must match that effective O6/S24
  profile and XCR0 under the inactive-XSAVE rule below; a refused mismatch fails
  before guest execution. Each
  execution context uses modeled slot `source_id % 8`: leaf-1 initial APIC ID,
  all materialized topology EDX fields through subleaf 255 (including tails),
  and RDTSCP AUX agree. A new thread retains its fresh identity after inheriting
  register/FP state. Absent topology leaves are not invented; QEMU overflow
  redirects to the highest basic leaf with ECX preserved. The topology fallback
  above 255 remains the captured fixed invalid reply. Full 32-bit topology
  input coverage remains an upstream limitation. The S24 signatures and 2026-12-04
  RDSEED/MONITOR/X2APIC/VME/SVM alignment, zero accelerator leaves, explicit
  guest physical width and zero terminal basic leaf E are
  labelled ASSUMED in the data until supervisor V validates it; see
  `profiles/README.md` and `profiles/reference.meta`. Round 3 admits an inactive
  XSAVE component (D/n, n >= 2 absent from both reference D/0 and D/1 supported
  masks) only when the host returns the reference tuple or all zeros, and passes
  that host reply to translated CPUID, including after exec. D/0, D/1 and every
  active component remain strict. The supervisor's `kvm-supported.json`
  (`collect-kvm.py`) supplies MEASURED board support mask 7 and zero rows
  D/3..7 and D/9. Every refused mismatch is reported before exit 70.
- **N4 — Oracle CPU state (M2t-3; V pending).** The amd64 counter remains the
  native VM TSC, read with RDTSCP or LFENCE;RDTSC, without a clamp, inflation,
  epoch reset or offset. RDTSCP AUX now identifies the modeled slot above.
  Kernel PTC projects the FreeBSD process-birth timestamp once into that same
  counter domain; clock 15 uses `(TSC - PTC) / F`. Adjacent counter equality is
  allowed; strict progress follows a bounded step. Arm64 counter scaling and
  cross-architecture metadata remain future work, with no XI v2 layout change.
  The main vCPU gets host selectors and verified reference XCR0; child vCPUs
  inherit register/FP state while preserving their new identity and overrides.
- **N5 — Random instructions.** One host RDRAND of the requested width supplies
  each amd64 sample; arm64 uses OS entropy. CF reflects success/failure.
  O6 disables RDSEED as of 2026-12-04; neither host source supplies an RDSEED
  sample, even on a capable host. The pinned engine still returns CF=0 for
  that unadvertised guest instruction instead of native #UD: `random_run`
  interprets `None` as sample failure, and lifting does not enforce CPUID.
  This remains an open correctness gap for `op-49p.11`; changing only CPUID
  or the entropy source cannot close it. No retries are added.
- **N6 — Fault and privilege state.** Exact host-fault RIP/GPRs use recovery integrated since v3;
  x86jit has opt-in FreeBSD fault recovery (292970d), but XI v2 does not use it.
  Packet U3 enforces execute permission through the host-map fetch policy above. G13 misaligned vector
  operands raise #GP, and RSP/RBP-based noncanonical accesses give native #SS.
  CD 00/06/0C/0D/10 is ambiguous until x86jit reports instruction start; in/out
  lacks exact RIP. #MF needs guest FSW, CD 80 lacks the syscall latch, and
  noncanonical execute reports the target instead of branch RIP. CLI/STI still
  lift only in Real16 (`x86jit-core/src/lift/mod.rs:3704-3711` at 69c0305), so
  64-bit mode gives unknown instructions instead of native SIGBUS until a D
  task maps them. For `xlate_trap_ss`, the QEMU TCG noncanonical SS divergence
  accepts only native `(10, 3, 9, 0x400126)` from QEMU 11.1.2
  `target/i386/tcg/system/excp_helper.c:588-597` instead of hardware
  `(10, 2, 27, 0x400126)`, while translation must report
  `xi trap 1 12 0x400126` and the exact hardware signal tuple.
- **N7 — Excluded-range faults and placement.** With the matching M2t-1 kernel
  rule (worker K), a RAISE_TRAP PGFLT in the hole or band gives
  SIGSEGV/SEGV_MAPERR without vm_fault_trap. Native gives the same only because
  a translated guest cannot own a mapping there; placement near either range
  may differ. An older kernel still refuses ACCESSIBLE and translation exits 70.
- **N8 — Thread exit stream.** Successful non-last `thr_exit` returns are removed
  from the translated run (section 4).
- **N9 — x87 defects.** Pin b874ce2 fixes TASK-339 (`fist`/`fistp`/`fisttp`
  integer indefinite and IE, db01b18). TASK-340 (`fst`/`fstp` rounding and PE)
  and TASK-341 (`fnstenv` masked #MF) remain: their store/exception paths are
  unchanged. These lifted forms can differ from native; the verdict sees
  their results only if they reach a syscall. The pin also adds fcmovcc,
  fsqrt, fprem1, fscale, fcom/fucom/ftst/fxam, frndint, fxtract, constants,
  non-pop fist, stack control and FWAIT's pending-#MF check (3af0395, a705086).
  No existing own fixture has an x87-specific expectation to revise, and the
  `xlate_trace.py` no-x87-equivalence verdict remains valid. X8 and the
  remaining x87 defects must be resolved before an x87-equivalence claim;
  XI's missing guest-FSW #MF adapter also remains (N6).

The instruction-fence gap is closed by xj-0w3.1. Pin 34ceea8 includes
287061e (xj-0w3.6): interpreter, helper and replay accesses now honour the
configured consistency tier. `identity_vm` selects `MemConsistency::FullTso`
through `c1_embed::consistency()` on arm64 as well as amd64; plain HVF does not
supply hardware TSO. This removes the ordering-only exclusion for ordinary
multi-threaded fixtures. Restricted `child::step` ordinary-access ordering is
still upstream xj-ir6.25; its LOCK atomics are separately ordered at this pin.

## 13. C1 test-only measurement extension (S32 M2t-2 packet H)

The historical v2 extension kept XiStart=120 and XiCtx=960 bytes. Its test flags,
numbers and diagnostic report meanings are retained in v5 with the layouts above; v2
captures retain their original version. The amd64 identity VM remains ordinary eager
execution unless C1 is explicitly selected. No arm64 XI path is supplied. Existing M2t-1
STATS, CONFIG FP bit and write(-1) differential marker keep their meanings; their
first-light timing lines remain “not C1.”

`debug.sce_xlate.start_flags` allow-lists these additional bits in the kernel and
xi-abi. `xi_start_flags_valid` / `start_flags_valid` reject unknown bits and invalid
combinations before exec; H also validates before VM launch.

| Start flag | Bit | Meaning |
|---|---:|---|
| C1 | 0x8 | Enable explicit test configuration; baseline E0 |
| C1_SPEED | 0x10 | E1, eager Speed |
| C1_TIER | 0x20 | T, foreground tier threshold 50; requires SPEED |
| C1_REGION | 0x40 | R, background regions at threshold 50, caps 16 blocks/256 instructions; requires TIER |
| C1_COUNT | 0x80 | Executed guest instruction counter, diagnostic only |
| C1_OBSERVER | 0x100 | Successful block/region/host-byte observer, diagnostic only |
| C1_DIAGNOSTIC | 0x200 | Separate instrumented run; absent means primary timing |

C1-specific bits require C1. C1 forbids SELFTEST. Primary timing requires PUBLISH_FP and
forbids COUNT/OBSERVER. FP-off diagnostic comparisons remain v2-only; v5 signal-capable
registration requires FP and rejects an FP-omitting diagnostic profile with EINVAL.
RET_IRET remains a kernel-supplied property, never a writable knob. Oracle ordering is
explicitly FullTso; this adds no EnTSO claim. CONFIG c retains the FP bit 0x1 and
carries start bits 0x3f8 verbatim. Native legs record the matched requested
configuration but do not run a JIT.

Diagnostics issue the following ordered triplet on one thread, just before forwarding
each own marker and before exit(1)/thr_exit(431):

| Kind | a | b | c |
|---|---|---|---|
| C1_PHASE (9) | diagnostic schema version 1 | phase 1 ready / 2 start / 3 end / 4 thread exit | dispatch-local cumulative guest calls, including incoming call |
| C1_COMPILE (10) | backend cumulative compile ns | successful blocks | successful regions |
| JIT (8) | successful units = blocks + regions | generated host bytes | this vCPU's cumulative executed guest instructions |

The parser groups triplets by PID/TID, checks monotonic phase/counter order and marker
attribution, and requires all main-thread phases. Different threads may interleave. Kind
8 is the retained JIT tuple; kinds 9/10 and version 1 freeze its phase association.
UINT64_MAX means UNMEASURED for a disabled counter, never measured zero. Unknown
versions/kinds and incomplete triplets invalidate diagnostic captures. Primary runs emit
none of these triplets. The kernel refuses kinds 8–11 without C1 plus C1_DIAGNOSTIC in
the process's start flags. These reports are once per boundary, never once per compile.

Units/bytes and compile_ns have shared backend/process scope. Instructions and calls
have per-thread/vCPU scope. Compile ns includes observer time and lock wait and may
overlap guest execution. Never sum shared snapshots across threads, phases or STATS
records; never subtract compile_ns from wall time as pure guest execution. H reports the
maximum observed STATS compile sample, explicitly not a final drained total. A
main-thread STATS sample after END is required; worker samples cannot replace it.
UINT64_MAX in any STATS compile sample makes the aggregate UNMEASURED, and an
unavailable phase endpoint makes its delta UNMEASURED. The main exit-phase header must
follow END. Per-thread phase deltas give compile work over a bracket, not proof that
compilation blocked its critical path. Observer counters and compile_ns are not an
atomic joint snapshot during background work. Recompiles count as events, not unique
guest blocks. Failed attempts remain UNMEASURED.

The diagnostic adapter shares observer counters with adopted threads through
ThreadForwarder. Disabled instrumentation performs no observer allocation, callback,
timer or histogram work. Normal STATS continues reporting the existing dispatch-local
calls and shared compile snapshot before guest exit(1).

The x86jit pin 7f6ba6661d1d6d3660823148a5e4f36dbb6a2475 retains compile-lock telemetry.
It is enabled only for C1_DIAGNOSTIC, regardless of COUNT/OBSERVER; ordinary runs and C1
primary timing leave it disabled. At phase 4 only, the adapter takes one coherent
`JitBackend::lock_telemetry()` snapshot and emits 106 C1_LOCK (11) reports after the
phase triplet, before STATS when present. The fields are `(tag, b, c)`:

| Tag | b | c |
|---|---|---|
| 0 | lock protocol version 1 | empty snapshot (0 or 1) |
| base | completed acquisitions | reserved 0 |
| base + 1 | total hold ns | total wait ns |
| base + 2 | maximum hold ns | maximum wait ns |
| base + 3 + i, i=0..31 | hold bucket i | wait bucket i |

`base = 1 + 35 * group`, where groups 0, 1, 2 are compile_serial, default-MXCSR module
and non-default-MXCSR module. Tags must appear exactly once in order 0..105 for each
reporting thread. A main-thread exit snapshot is required when any lock reports are
present. Absent lock reports remain UNMEASURED for compatibility with older captures.
The parser uses only the main-thread sample; shared worker snapshots are never added.
Its output schema is `openprospero.c1-lock.v2`; the previous prospective v1 JSON adapter
remains separate from this numeric transport.

All counters, including histogram buckets, saturate at UINT64_MAX. This is a measured
lower bound for lock counters, distinct from the compile/observer UNMEASURED sentinel.
Saturated distributions are labelled; saturated acquisition counts cannot provide
quantiles. Bucket 0 means 0 ns, buckets 1..30 mean [2^(i-1), 2^i) ns, and bucket 31
means >= 2^30 ns. Exported finite quantile bounds are inclusive integer ns (2^i - 1);
overflow is UNBOUNDED and an empty sample's quantiles are UNMEASURED. Empty entries
retain explicit zero counts/totals.

These are process-cumulative completed acquisitions, including lazy creation,
invalidation and failure/unwind paths, across foreground/background workers; the API
does not split those workers or count compile failures separately. Active guards and
records still being published are excluded: **not drained**, not an atomic joint sample
with compile/observer counters. Serial holds contain module waits/holds, so **never add
lock groups** to estimate elapsed time. Wait and hold stay separate. No reset occurs
during execution. Quantify diagnostic overhead and recollect matching cells at this pin
before interpreting measurements. R's compute runner and G's native proxy still report
lock hold/wait UNMEASURED.


## M2t-3 fixture integration (2026-11-06; supervisor V pending)

`tests/orbis/xlate_trace.py` registers six dynamic executables as eight firmware
checks: the two M2t-1 regressions, time, MXCSR, CPU identity, and three fresh
processes for lazy observe/forged/real. Together with the 41 static fixtures,
smoke, calibration, self-test, census and bench, these retain 54 checks. M3t-1
adds 24 exact-state fixture checks and the complete raw/public matrix check,
bringing the combined xlate group to 79 checks. M3t-1 captures and authored M2t-3
expectations used XI v3. New execution uses
matching v5 artifacts; historical v2/v3 captures and their observer grammar retain
their original labels.
Every dynamic check collects native/native calibration and translated evidence.
Its legs have 300-second timeouts, a 1140-second inner session watchdog and a
1260-second outer command budget. The existing staged `/system` restoration
and DTrace cleanup remain shared. The first translated startup validates the
full host/profile correspondence before executing guest instructions.

Named validators require complete records and successful writes. Time's 42-u64
record checks fixed PTC/F, lookup/error handling, ordered thread handoffs,
non-decrease and strict post-step progress, plus nine conversion intervals with
width and distance capped at 1 ms. Only those validated width/distance metrics
vary across signatures; sysctl arguments, values in registers, waits, return
slots and signals remain subject to the existing full comparisons.
The fixture takes four samples per kind/phase regardless of speed, retains the
first usable pair, rejects every narrow sample outside the distance cap and
requires at least one narrow bracket. Its three progress sleeps are fixed.

MXR1 requires 39 u64s: main/child `0x9fc0/0x037f`, completed child, binding to
original libc RX text, exact saved-state restoration, zero failures, and the
four exact same-site numeric/control rows. N1 still applies: post-strtod sticky
bits and their checked PS4-match bitmap are retained privately and reported
separately; they are the only MXR1 fields excluded from equality. The existing
nine-word assembly MXCSR oracle remains exact. This makes no fresh-sticky or
full t1/x87-equivalence claim.

XCP3 requires four complete 200-byte samples after its 16-byte header. Every
non-identity bit and XCR0 matches P's hashed reference data. Each native bracket
must agree internally across AUX, leaf 1 and materialized topology; migration
between brackets is allowed. Translated parent/child samples require stable
slots 0/1, including topology terminators/tails, with the main marker present.
Only those validated identity fields vary across record equality. The original
APIC-masked assembly rung stays registered.
CPU stage handoffs use acquire/release polling without sleep syscalls, with a
published child-failure stage and the session watchdog bounding lost handoffs.
After the final child handoff, the parent makes one fixed one-second grace
sleep and requires a signal-zero TID probe to return ESRCH before joining.
Successful runs therefore cannot race join against a live child's teardown;
a still-live child or failed sleep/probe fails without a record. This adds no
retry loop or syscall normalization. The changed protocol awaits VM evidence.

The named comparison rule is **reference-slot-topology-v1** (M2t-3 design,
section 4): the guest sees the embedded reference, with modeled context slots;
the native oracle runs on the matching VM CPU with scheduler-selected IDs.
Leaf 1 EBX[31:24] and EDX on materialized B/1F topology levels (including
terminators/tails) must equal the sample's bracketed AUX in each leg. Absent
leaves and redirected out-of-range replies remain exact reference data. For
in-range AMD leaf 8000001E, native QEMU emits its processor/core IDs even when
TopoExt is disabled: EAX and EBX[7:0] must equal native AUX. Translation applies
those overrides only when the reference advertises TopoExt; otherwise it must
retain the captured reference reply. Node ID remains zero on this one-package,
eight-core, one-thread/core reference. Every other field remains exact. Only
after validating those relations does the differential replace ID fields with
the reference values. This neither projects host IDs into the guest nor accepts
arbitrary topology bits, and does not change the profile or its hash.

The three create/join fixtures reuse **join-exit-word-wait-v6d**. They retain
the child completion and return-value checks. Normalization requires one
successful creation, that child's nonzero exit destination and exact completed
state write, and successful null-timeout WAIT calls on that word/TID with
preserved caller RDX. Only a contiguous suffix immediately before each authored
post-join boundary may vary: time's final-phase sysctl, MXCSR's module-lookup
proc-param call, or CPU's unique 816-byte stdout record. M2t-1 retains its
pre-marker boundary.
Other waits, operations, arguments, returns, sleeps and surrounding calls remain
exact; original trace events are preserved.

Lazy modes share one original-libkernel executable and one own PRX with a
single absent strong FUNC/JMP_SLOT import. The provider is built solely to
produce isolated import metadata and is never staged. The finished consumer's
metadata is checked before staging. Observe exits 0 with no OPLT; forged OPLT
from own text must return EINVAL without admission or a signal. Real requires
one own-import diagnostic, guest RIP `resolver + 21`, and exactly terminal
SIGBUS/BUS_OBJERR with trap 9 at `resolver + 19`. FBT records the guest accessor
result, host tf_rip and lazy admission result; missing probes fail evidence.
The translated host RIP must lie inside an executable PT_LOAD range generated
from that build's own static translator, in the XI hole. No lazy address,
syscall argument or signal is masked. Only real mode permits that terminal
signal; exit 70 is always failure. Raw addresses and kernel excerpts stay in
the private `xlate-checks.log` artifact.

Full signatures, same-run RDX preservation, per-thread identity evidence,
placement/census and first-divergence diagnostics still apply to every fixture.
No new accepted stop is introduced. The measured join-wait normalization is
limited to the four fixtures and their respective boundaries listed above;
it does not apply to M3t-1 fixtures. A nondeterministic new wait/syscall stream
outside those boundaries fails calibration and needs supervisor investigation.
The validation record and proposed amendment text are in
`docs/research/s32-m2t3-results.md`; no gate or VM result is claimed here.


Packet U3 configures `X87PointerModel::Amd` beside the reference CPUID table,
before creating vCPUs. FXSAVE/export writes FOP/FIP/FDP as zero with ES clear,
and the recorded values with ES set; FNSTENV remains unconditional. The H
comparison retains every defined pointer/opcode bit exactly. An ordinary syscall
has no native FXRSTOR effect, so R retains the AMD latent recorded environment
across an ES-clear syscall image (as it already retains absent selectors).
Handler-entry and committed417 imports restore/reset the full exported image.
Initial `xc_mc_flags` is TF_HASSEGS=1, matching native exec; the validity mask3
is not an initial machine state.


Packet U5 enables `Vm::set_precise_split_stores(true)` before any translated
execution. CONFIG bit1 (`XI_CFG_PRECISE_SPLIT_STORES`) comes from the getter,
not the requested flags. M3 REPORT20 repeats the getter before each REPORT13
so a tracer attached at the startup rendezvous can prove the policy too.
REPORT19/SITE and REPORT18/PATH carry owned `FaultMetadata::path()` scalars;
unknown paths emit no witness. No guest context layout changes.
`XI_START_M3_REGION` requires M3 witness mode and excludes interpreter/C1.
Only that test profile calls `test_support_force_region` before VM sharing and
uses region compilation for later single-block fallbacks. Production never
forces a region. The upstream audit and exact remaining coverage list are in
[the U5 note](../../docs/research/s32-u5-x86jit-audit.md).


Packet U6 reads `Vcpu::interruption_evidence()` only after `Exit::Interrupted`,
while the owning vCPU is still retained and before another `run()` can clear it.
M3 REPORT21 is scalar-only: a=deferred0/1, b=kind bits (lift1, compile2,
publish4, tier-up wait8, region build16), c=completed-section count (48-bit,
saturating upstream). It precedes the normal REPORT20/13 engine snapshot.
K validates its scalar envelope, registered thread and frozen witness gate;
like the other M3 reports it cannot admit/consume a signal, change dispatcher
phase, checkpoint or acknowledge a suspend. XI context/start layouts stay fixed.

`XI_START_M3_COMPILE_HOLD` (0x2000, M3 mask0x3c00) requires witness mode and
excludes C1/selftest through the existing validator. Only this explicit test
profile calls upstream `test_support_hold_compile(100ms)` before VM sharing.
It delays synchronous materialization (including interpreter fallback); it
neither fabricates a guard event nor proves any particular backend mutex or
executed tier. Ordinary and C1 profiles install no hold. Owned evidence can
count sections entered with a pending request and nested sections separately;
TierUpWait means submission/draining, not waiting for a background compiler.
The upstream audit, strict request binding and remaining acceptance gaps are in
[the U6 note](../../docs/research/s32-u6-x86jit-audit.md).


### Packet U7: owned execution boundaries (pin 5a04b74)

The retained signal-safe ExitRequest implementation was re-audited at
5a04b74d3c7e798b5c3d4bc00a28093eaf6fe5df; build.sh confirms that exact pin.
After Interrupted and before any subsequent run, R copies these private scalars:

| REPORT | a | b | c |
|---|---|---|---|
| 22 INTERRUPTED_SITE | evidence.rip() | optional exact site RIP or0 | width or0 |
| 23 INTERRUPTED_PATH | same stable descriptor as REPORT18 | compiled host PC or0 | region entry or0 |
| 24 INTERRUPTED_BOUNDARY | evidence.chain_link() | optional mapped source RIP or0 | 0 |
| 25 COMPILED_UNIT | compiled guest entry | published host start | host length |

22–24 precede the same run's REPORT21 and REPORT20/13. REPORT25 comes from the
M3 backend's publication observer, including forced regions and later fallbacks;
it establishes the intended unit but never execution. Function prologues may lack
a source location, so observers bind host PCs using the independently published
range. Unknown dispatcher paths supply no execution witness. K admits only gated
registered-thread scalars; these reports never enter the dispatcher or consume
signals/requests. No XI context, start layout or production execution policy changes.

The diagnostic SharedBackend now owns a shared optional backend slot. Shutdown
exclusively takes, joins and destroys its concrete JitBackend before VM cache and
memory teardown; retained metrics cannot keep compiler resources alive. Primary
profiles keep their direct backend. TestRegionBackend forwards shutdown too.
This adapts the new consuming Vm::shutdown contract; M3t-3 must still implement
process-wide stop/join/drain/rebuild around fork, exec and debugger lifetimes.


## Amendment: return-published idle service word (2026-11-09)

For op-xe1.26.20, K advertises output-only `XI_START_SERVICE_WORD=0x10000`
in xi_start. It is not a CONFIG knob and does not change XI_VERSION=5,
xi_ctx, xi_registration or their envelope validators. C1/M3 runtime profile
validation ignores this informational output bit just as it ignores RET_IRET.
A runtime receiving no capability bit uses the previous always-service path.

The registered 64-byte host slot now reserves an aligned uint32 service word
at `XI_SERVICE_WORD_OFFSET=52`. The remaining bytes 56–63 stay private/reserved;
K still never dereferences runtime handles. R initializes the word to one and
only loads it (Acquire), never clears it. K writes zero or one through owner-only
copyout on final syscall return, after completion publication and XI leave.
Copyout failure is terminal `XI_SERVICE_COPYOUT`. No remote user access, pinned
mapping, allocation or user-memory operation under PROC is introduced.
Callback `pending` is a separate atomic; consuming it cannot clear service.

Under PROC, K samples **all** live suspend requests, including already-ready
entry/held requests, queued signal admissions, and an unreleased lifecycle epoch
(including one already ACKed). Notification's pending request identity excludes
ready requests and therefore cannot substitute for this service predicate.
R may skip the completion gate and the execution/signal drain only when the
capability is present, the registration generation is bound, service is zero
and callback attention is absent. An unbound identity forces the initial drain
(including after fresh child registration), preserving the QUIESCE generation
query needed by fork/rebuild. A
nonzero word or callback hint takes the existing engine-free QUIESCE/CTL8/drain
path. CTL8 EINTR still services lifecycle then retries the intact completion;
no engine lease crosses those waits. Explicit lifecycle transaction service and
closed-inventory service remain unconditional. Startup and fresh child resources
start conservatively; child FINISH and PREPARE retain the same registration and
return-publication rules. Terminal exec still belongs to native exec ownership.
The runtime predicate is total: a closed inventory, missing slot or temporarily
absent resources forces service without dereferencing resources. This includes
an ACTIVE_CALL returning while disposal clears handles or rebuild binds them
outside the inventory lock, even for an already-bound registration.

**Accepted limitation (supervisor decision 2026-11-09):** the service word lives
in a runtime allocation that the guest can write. For example, a guest `read()`
targeting that allocation lets kernel copyout overwrite it; there is no band
exclusion for that write. A guest can forge zero (idle) after K publishes service
and thereby import a held632 completion before633. The ordering argument below
assumes the guest does not modify the service word. This is accepted in the same
class as the existing N2 guest-writes-runtime-memory gap: the guest can only
break its own suspension semantics, and security is not a project goal. The
later fix is a kernel-owned service page mapped read-only to the guest/runtime.
Hardening bead: `op-c1b.37`; no code hardening is included
for this limitation.

This is a **return snapshot**, not a remotely written request doorbell. Its
ordering proof depends on the existing kernel boundaries and ASYNC protocol:

1. Admission and XI leave serialize under PROC. Any request admitted while
   the original entry is active can become ready immediately. Leave clears
   in_syscall before the service snapshot; its held request is included even
   though notification's pending identity is zero. Publication of the completion
   precedes the service store. R loads service after the GUEST call returns,
   so it cannot mark CompletionReady or import that held completion until CTL8
   succeeds after 633. Retaining the frozen634 bytes is unchanged.
2. A request admitted after leave, including between the snapshot and its
   copyout or R's zero check, cannot borrow the completed entry: it is unready.
   K's existing MOD3/ASYNC attention is neither consumed nor suppressed by the
   snapshot. The callback sets independent pending and requests engine exit,
   including attention received while handles are unbound. Normal exit and
   cleanup then reach CTL8 before readiness. If a new GUEST entry wins that
   race, entry itself establishes exact readiness, and its eventual return
   snapshot forces the completion gate. A zero snapshot never authorizes the
   import of an entry that was frozen while active.
3. Late signal admissions retain native queue authority and ASYNC notification;
   a callback racing the zero check either forces a drain or leaves ExitRequest
   set so execution returns normally to that drain. A lifecycle racing the check
   cannot freeze/dispose before member ACK and drained leases/tokens. Existing
   notification, closed-inventory service and admission gates still force the
   slow path; a service snapshot never supplies an ACK or signal admission.

REPORT17 is emitted synchronously **only for a CTL8 actually taken**, with the
existing c=0 execution and c=1 completion meanings and retry transactions.
An omitted idle completion boundary does not create a checkpoint transaction or
execution evidence. Ordinary entry/leave pairs without that boundary already
satisfy the M3t-2 decoder; unmatched returns and fabricated/stale references still
fail. Conservatively, committed417 always keeps its completion CTL8/REPORT17,
even with a zero word, so the decoder's per-entry successful-completion rule
for its actual import stays unchanged. M3t-3 CompletionReady/Imported and held632
release ordering are unchanged; no observer acceptance predicate is relaxed.

The host dispatch double counts 100 idle translated calls: the old protocol
makes 805 crossings (five initial drain crossings plus eight per call); the fast
path makes 105 (five startup crossings, then one actual GUEST crossing per
call, zero service crossings).
This excludes optional witness/diagnostic REPORT traffic and terminal fixture
handling. It is a crossing count, not a live latency measurement. Kernel host
doubles cover ready-held service, leave/admission order and late ASYNC; Cargo
covers the intact held mailbox across lifecycle reconstruction, independent
callback/service lifetimes, profile flags, and retained committed417 gating.

## A1 amendment, 2026-11-09: arm64 prototype adapters

A1 supersedes the pre-M4 arm64 linking-stub statements above on this prototype
branch. Wire version 5, all layouts and the guest/host ownership split are
unchanged. `XI_HOST_*` chooses native mappings: the ARM image/initial-stack
hole and runtime allocation band lie wholly above the 47-bit guest identity
view. The native ARM map retains its 48-bit limit. Guest regions therefore
contain the complete low view; no ARM shared-page instruction becomes guest
signal code. An own x86 trampoline lives beside the guest stack.

The actual native static ARM sysvec is captured from the first native ELF
`process_exec` event after kernel initialization. Strict mode is always one;
writes of zero return EPERM, native-oracle manifest rows return ENOEXEC, and
all selected Sony images require translation. These replace the old read-only
stub description. Native FreeBSD execution remains native.

Host syscall transport is full-width x8 with x0–x7 arguments, SVC and x0/x1
results. Tagged guest dispatch retains its six-argument policy. Guest x86
signal frames, FSBASE, lazy-bind RIP and suspend snapshots come from XI only.
The native ARM host callback and token-bound HOST_SIGRETURN preserve native
TLS, the live mask and every field outside x86jit's declared recovery output.
SVE is refused instead of silently omitted. The private native mcontext
`mc_spare[0..1]` carries ESR/FAR, at offsets 816/824 from mcontext, independently
of the signal address. Those offsets are local K/R transport assertions, not
wire fields. `RawHostFault::FreeBsdAarch64` retains this evidence; explicit
translation/permission abort projections supply #PF bits, and unsupported or
missing abort evidence never supplies an invented guest error code.

The runtime now builds the real translated entry for FreeBSD arm64. This
implementation and host checks establish no HVF execution result. First-run
commands, refusals, audit status and the serial supervisor job are recorded in
[the A1 note](../../docs/research/s32-a1-arm64.md). The A1 and A2 jobs now select plain HVF with software FullTso at pin 34ceea8.
The [integration note](../../docs/research/s32-a2-arm64-groups.md#integration-and-pin-34ceea8)
records the reviewed upstream history, fixture coverage and remaining child-step
ordering limit. Host validation does not establish a live HVF result.

### Production background tier-up start option

`XI_START_TIER_BG` (0x20000) starts blocks in the interpreter and submits hot
blocks for background compilation after `N = 1 << k` executions. Bits 18–21
encode k (0–15); a nonzero field without the enable bit is invalid. Select it
with `debug.sce_xlate.start_flags`; S24 exposes `--xlate-start-flags` (decimal
or hex), writes `XLATE_START_FLAGS` in s24.conf and records the selection in
setup.txt on arm64. Direct guest invocations may supply that variable via the
environment. The default remains zero. For example, 0x120000 selects N=16.

This production policy is mutually exclusive with every C1 and M3 witness
flag and SELFTEST: those experiments own backend and compilation policy.
PUBLISH_FP remains compatible. Region tier-up stays off (the production JIT
backend has no region caps). Cold initialization blocks therefore remain
interpreted. This targets the ShellUI mapping pressure observed with eager
foreground compilation; guest performance and mapping counts still need
measurement by the supervisor. No guest execution was used for this change.
