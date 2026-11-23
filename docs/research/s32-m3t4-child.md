# S32 M3t-4: allocation-free shared-VM child

Status: implemented spike prototype, 2026-11-09. The owner reports integration
A1 under Mac HVF at 12/13 PASS, including all threaded fixtures; the shared-child
fixture failed. The follow-up below has host validation only, with no new
kernel/image build, HVF run, live FreeBSD, or original-program acceptance claim.
This work starts at `35b34c8b` on `spike/s32-m3t4` and integrates the clean x86jit
pin `f620f57eb8d0f3fecbcacb498b94292aece00905` (xj-ir6.23). The merged arm64
branch now uses [34ceea8](s32-a2-arm64-groups.md#integration-and-pin-34ceea8);
the refusal table below reflects that integration.

The owner selected decision-15's restricted interpreter. The earlier private
M3t-4 proposal's sections 1–6 supply the ownership and kernel-entry constraints;
its AOT capsule and dispatch machinery are replaced by `ChildView`, `ChildArena`
and `child::step`. No AOT image or fallback engine runs in this child.

## Implemented route

`run.rs` intercepts guest251 with `RFPROC|RFMEM` before the copying lifecycle or
ordinary guest forwarding. The runtime accepts `0x30`, `0x34`, and `0x1030`.
Invalid extra/shared flags complete with guest EINVAL before creation. Guest66
is deliberately deferred: it still reaches the existing ENOSYS gate. A correct
vfork extension must suspend only the calling thread; it must release the
runtime registry lock before entering a native RFPPWAIT wait.

The parent preserves its engine, vCPUs, compiler workers, thread transports and
libthr state. It obtains the caller's complete fieldwise `CpuSnapshot` and makes
an independent plain `CpuState`, taking FS/GS and the other fields directly
from the calling CPU at the rfork syscall exit, and retaining MXCSR, x87 payload and latent
pointer/selector metadata, vectors, AVX upper halves and execution configuration.
The child gets RAX0, RDX1, CF clear and the established XI syscall RCX/R11
convention. Guest RSP retains the original guest continuation; only guest code
can switch the guest stack.

Preparation allocates the following parent-owned resources:

- A metadata-only VM over actual guest mappings, and its owned child view.
- A child arena with a 1,024-page write-log capacity; upstream preinitializes its
  decoder tables and fixed IR/temporary budgets in `ChildArena::new`.
- The full child CPU, aligned XI context and notification slot, registration and
  start output, all in a stable boxed packet.
- A 1 MiB host execution stack and a separate 64 KiB host upcall stack, each with
  inaccessible 4 KiB guards.
- A 64-byte minimal TLS area whose first word points to this child's slot.

A `Record` owns the packet, stacks, metadata VM and a retained parent VM. The
child receives a raw packet pointer, never an owning Box, Arc, Vcpu or Vm.
Its view has only owned metadata and a lifetime marker. The explicit lifetime
extension is paired with stable heap placement and parent-only destruction:
the view/arena/CPU packet is dropped before the metadata VM and stacks, after
native detachment. Child execution never touches the retained parent VM.

## Sparse mapping snapshot and coherence

Calling `parent_vm.child_view()` directly is unsuitable here. At this pin,
`Memory::child_view` visits every page of every engine region when taking fetch
verdicts. XI represents its sparse 47-bit identity window as broad RAM regions.
Enumerating that window would be impractical.

The following describes the initial implementation; the
[M8a follow-up](#m8a-admission-and-creation-cost-follow-up-2026-11-09)
below replaces its page bound, W+X refusal and eager executable-page tagging.

CTL16 reports actual guest VM map intervals and protections without reading
guest bytes. The parent builds a separate sparse metadata VM, installs the usual
kernel fetch-verdict query, marks **all** executable pages as immutable code,
then calls `Vm::child_view(Long64)`. Objects other than anonymous/swap or regular
vnode backing are conservatively tagged as trap regions, including device,
managed-device, scatter/gather and physical mappings; guest transfers refuse
before touching those mappings. This also protects executable pages the
parent has not compiled yet. There is a conservative admission bound of 65,536
ordinary RAM guest pages (256 MiB), and writable-executable mappings are refused with
EOPNOTSUPP before creation. These are prototype restrictions, not Sony rules.

A parent registry mutex serializes guest mapping syscalls with view preparation
and refuses guest mapping mutations with EBUSY while any child is attached.
Child mapping mutations fail by name. The exclusion includes direct mappings,
shared-memory attach/detach, batch mappings, dynlib publication and relocation.
It does not stop ordinary guest execution or ordinary syscalls in parent peers.
The separate creation mutex excludes copying-fork disposal while preparing a
shared child. Copying fork gets EBUSY while a shared child remains attached;
peer checkpoints can still service the lifecycle during copying quiescence.

This is a trusted-runtime prototype contract. It does not implement a general
kernel lease preventing a debugger or another privileged actor from changing
mappings. Mutable executable aliases are outside the admitted contract. It
also does not synchronize arbitrary pre-existing shared mappings with unrelated
native processes. Those cases require a stronger mapping lease before widening
admission.

## XI and kernel handoff

The fixed v5 start/context/registration layouts and version remain unchanged.
Three additive control numbers are mirrored and checked by the C/Rust ABI probe:

| Control | Arguments and result |
|---|---|
| 14, CHILD_CREATE | version, `xi_child *`, size; native real PID or precreation errno |
| 15, CHILD_POLL | real PID; 1 only for zombie, missing/reaped PID, or a different VM |
| 16, CHILD_MAP | interval cursor, three-u64 output; next start/end/protection, zeros at end |

The 72-byte `xi_child` carries size/version, flags, host entry/argument, host stack
base/size, TLS, registration and start-output addresses. CREATE copies it once,
checks host placement/entry and the original published guest251/flags using
`sce_xi_snapshot` (not the active-guest-call-only peek interface), and installs a
calling-thread-bound, kernel-stack-owned pending request. Other creation and
lifecycle admission cannot consume that request. An older kernel refuses these
controls; it cannot silently substitute a copying fork.

The existing Sony `sce_fork` calls native `fork1` with RFMEM and the original FD
flags. Its process-fork hook retains `sce_aspace`, creates independent Sony
process/thread metadata, and selects the shared-child handoff rather than the
copying bootstrap. The hook runs after native `cpu_fork`, before runnable
publication. On both amd64 and arm64 it uses `cpu_set_upcall` for the dedicated
host entry/stack/argument and `cpu_set_user_tls(..., THR_C_RUNTIME)` for the
minimal runtime TLS. It inherits the caller registration's signal policy,
reserves fresh XI signal resources, publishes the real
child TID and start block, and makes the new registration ready before userret.
It never installs the parent's engine or inherited registration.

Registration retains the existing host-resource mapping/overlap checks. A
failure after native creation is logged as `XI_CHILD_BOOTSTRAP` and kills the
**actual** child. The parent retains its real PID and can wait for its status;
there is no fabricated fork errno or inherited-host-stack return. General
host execution-stack/TLS mapping leases and hostile-descriptor hardening are
not supplied by this spike.

Public FreeBSD source references used to check helper contracts, without
accessing the local base checkout: [amd64 machine helpers](https://cgit.freebsd.org/src/tree/sys/amd64/amd64/vm_machdep.c?id=0e5b1384df10e9b9700047cb79c347874212d2a9)
and [process lookup declarations](https://cgit.freebsd.org/src/tree/sys/sys/proc.h).
The base-source pin's full header/build integration remains a supervisor check.

## Child execution and diagnostics

The child keeps raw packet/context pointers across syscalls; no mutable packet
or XI context reference spans an implicit kernel access. The child loop
publishes its own CPU and uses the raw XI CHECKPOINT boundary
before stepping. It calls only `child::step(&view, &mut cpu, &mut arena)` for guest
execution. Continue repeats; only the exact AMD64 SYSCALL encoding is forwarded
(INT80 and other gates fail by name). A syscall uses the allocation-free six-register
raw tagged guest boundary. Guest165 returns modeled FSBASE into `cpu.fs_base`,
never into host TLS. Ordinary completions import GPRs, RIP, flags and bases;
they preserve latent x87 and AVX state without a canonical FXSAVE round trip.

Guest59 arms the existing kernel terminal-exec lifecycle through raw controls;
it does not call Process/libthr or take user locks. Successful exec never
returns to the loop. Failed exec keeps the original VM, view and arena and
continues after importing its failure. Guest1 exits through the kernel. Nested
process creation, guest thread creation/exit, guest417, mapping mutations,
restart/context-replacement completions and pending caught-signal service are
outside this slice and terminate by name. CHECKPOINT uses the native suspension
gate. Only outstanding service in the child's own return-published service word
is conservatively terminal; an asynchronous hint alone is not a request.

Fault is a named `guest-fault` failure, rather than an incomplete guest signal
projection. Refused never enters the ordinary engine. CTL REPORT58 logs
`XI_CHILD_FAILURE`, a stable reason name/code, guest RIP and detail, without using
a guest FD (RFCFDG may have cleared them). Exit status is 70.

| Code | Reason |
|---|---|
| 1 / 2 / 3 | x87 / FX or extended state / gather |
| 4 | helper: CPUID, clock/random/XGETBV helpers |
| 5 / 6 / 7 / 8 | MMIO / code store / arena full / unsupported instruction |
| 10 / 11 | atomic alignment or cache-line/page crossing / host atomic unavailable (pin 34ceea8) |
| 0x100 / 0x101 | guest fault / signal or suspension service |
| 0x102 / 0x103 / 0x104 | unsupported child syscall / child protocol / host recovery |

The child has a distinct C/assembly host trampoline. Its callback obtains the
slot directly from the explicit TLS word, without compiler TLS lookup or a
libthr TCB, then calls `child::classify(pc, regs, raw)` only for a verified
synchronous access fault. It preserves transfer scratch and restores the
modified PC through native CTL5. It bypasses the parent FaultHandle, codemap,
ExitRequest and runtime witness machinery. Unrecoverable host events report
`host-recovery` with the child's current guest RIP before terminating.

The arm64 build disables outlined atomics in C and Rust so the restricted
transport does not enter CPU-dispatch atomic helpers. Release retains panic
abort. This is not a claim that every possible compiler/panic path has received
a production code-generation audit.

## Detachment and parent cleanup

There is no child-written done flag. CTL15 uses `pfind_any`, includes zombies,
and examines the kernel process state and actual VM identity under PROC_LOCK.
A failed exec remains attached. An absent/reaped PID, zombie or VM replacement
cannot continue executing from the old packet. PID reuse can conservatively
retain a packet if the new process shares the same VM; it cannot authorize early
reuse of a live packet.

At parent checkpoints and before relevant resource operations, the registry polls
and calls `parent_vm.invalidate_written_pages(&arena)` after native detachment,
then drops the packet and host resources in the parent. The usual x86jit
invalidation protocol handles concurrent parent translation. Parent exec/exit
has no surviving old engine to reconcile; the child's native shared VM keeps
its mappings alive until its own exec/exit. Cleanup is deferred until a parent
boundary if the parent is executing without returning to its dispatcher.

## Authored fixture and validation

`tests/orbis/images/xlate_rfork_mem.c` uses RFPROC|RFMEM|RFCFDG. An assembly rfork
wrapper switches the **guest** child stack before any C store. The child checks
RDX1, getpid, cleared FDs, SET/GET FSBASE and an FS-relative load, waits for parent
progress, performs REP STOSQ/MOVSQ, tries an absent executable, then exits37.
The parent checks the real PID/status, shared buffers and its unchanged FSBASE.
The heartbeat makes a parent freeze or RFPPWAIT substitution fail. This fixture
is in A1 DEFAULT with its own C staging and exact success-output check; REPORT58
makes A1 fail even if an incorrect success marker is present.

Validation commands and results are recorded below. Host kernel adapter tests
use doubles for native primitives; C transport object tests use synthetic native
context headers and check undefined symbols. They do not validate the pinned
native context layouts or a real kernel's user-return behavior.

- `runtime/orbis-xlate/build.sh --link-only --x86jit ~/src/unemu-org/x86jit-pins/f620f57`:
  clean exact pin linked inside this worktree.
- `RUSTC_WRAPPER= X86JIT_DIR=~/src/unemu-org/x86jit-pins/f620f57 cargo test --offline --locked --workspace`
  in `runtime/orbis-xlate`: 206 tests pass (171 runtime, 32 C1 tools, two ABI
  units and the C/Rust layout/constant probe).
- New Rust tests check real REP writes, syscall publication, TLS/vector/latent
  x87 preservation, stable refusal diagnostics and zero allocator events in the
  covered child operations. The dispatch test prohibits ordinary/copying routes
  and proves execution resumes in the same parent engine.
- Both FreeBSD Rust targets pass `cargo check --offline --locked -p orbis-xlate`.
- Host kernel tests execute creation validation, fresh registration/entry/TLS,
  failed-exec attachment, zombie/exec/exit detachment and postcreation failure
  for both host configurations under ASan/UBSan. Host-only neighboring XI gate,
  lifecycle, exec and A1 result tests pass: 17 host tests total.
- The fixture passes freestanding C syntax checking. The C transport and both
  assembly trampolines compile to objects for amd64 and arm64; their C undefined
  symbols contain only the Rust host-event callback (no libc/dynamic TLS or
  outlined atomic helpers).
- `git diff --check` passes. No kernel/image build, VM, commit, push, Dolt sync,
  base-source/obj/other-worktree write, architecture/ADR edit or x86jit edit ran.

`bd prime` and issue lookup cannot open storage in this sandbox:
`embeddeddolt: open db: failed to load database "op": openat LOCK: operation not permitted`.
The project/global Beads skill files are absent. Beads tracking was not mutated
or closed. The initial cargo invocation also hit a sandbox-denied sccache;
validation explicitly clears `RUSTC_WRAPPER`.

## Integration A1 follow-up: service ownership and process control

The owner reports `xlate_rfork_mem` exiting 3 after the real child completed a
host return and reported `XI_CHILD_FAILURE` reason `0x101`, detail zero. The
parent then attempted guest37 and received an unknown-syscall diagnostic. Exit 3
is the fixture's timeout cleanup path, before its final wait/status checks.
This follow-up starts at `30272b8d` on `spike/s32-arm64`, with x86jit pin
`34ceea86343accfe98edd210e90019acc5bc5ea5` unchanged.

Inspection finds distinct child storage already present: `Packet::slot` is
freshly initialized, its registration points at that slot, and the explicit TLS
word points at the same child slot. Kernel reservation allocates fresh zeroed
signal and native-transport records. It inherits signal policy, not the parent
queue, token, pending hint, suspension state or lifecycle gate. Service return
publishes through the current thread's registered slot with an owner check.
There is no demonstrated alias of the ordinary parent slot in this runtime.

There is a concrete stale-hint path. The old child loop terminated immediately
on `take_pending()`, before asking K whether any request remained. The fixture
intentionally attempts a failing exec. Its own terminal-exec BEGIN installs a
lifecycle epoch and can deliver ASYNC to the coordinator. Failed exec publishes
the guest error and releases that gate, but the runtime pending hint survives.
Thus an already completed child lifecycle can trigger `0x101` on the next loop.
The reported host-return/failure pair is consistent with this path; host checks
do not identify which notification caused the owner's particular live failure.

The child now consumes attention, publishes its CPU, enters CHECKPOINT, and
tests only its own kernel-published service word after return. It still refuses
an outstanding child caught-signal/lifecycle request by name. CHECKPOINT services
native suspension; a completed suspension or failed-exec hint does not itself
terminate the child. The slot starts at service=1, so failure to obtain a first
idle snapshot remains closed. A late admission can set pending after a zero
snapshot; every instruction still has its next CHECKPOINT, with no idle shortcut
or engine execution introduced into the child.

RFMEM resource admission also now checks the child's reserved context, slot,
guarded upcall stack and start output against **every** parent registration,
including parent peers. The ordinary validator only compares registrations in
one process; that does not cover this shared address space. An overlap fails
with EBUSY before publishing the child TID or making its registration ready.
As with other post-creation failures, K logs `XI_CHILD_BOOTSTRAP`, kills the real
child and preserves the actual PID. Resources remain parent-managed for lifetime
purposes, with exclusive child use until native detachment; shared VM does not
authorize sharing the parent's service word. This is admission validation, not
a general lease against later hostile re-registration or descriptor mutation.

The existing Orbis contract classifies guest36 `sync` and guest37 `kill` as plain
FreeBSD calls. They now generate NOPROTO entries for `sys_sync` and `sys_kill`.
Kill keeps native PID, process-group, signal-zero, permission and jail checks;
there is no XI signal injection or special cleanup-only bypass. Native sync
delegates to `kern_sync`, including its global mount traversal. This explicitly
requested native behavior replaces the earlier withheld-sync policy. Guest55
is an adapter with a named `reboot` diagnostic and unconditional EPERM, for all
option words. It has no path to `sys_reboot`, `kern_reboot` or host shutdown.
The contract and all generated syscall/prototype/trace files agree.

Follow-up host validation (temporary directory and Cargo target directory both
inside this worktree, removed after testing):

- Cargo: `RUSTC_WRAPPER= X86JIT_DIR=~/src/unemu-org/x86jit-pins/34ceea8
  cargo test --offline --locked --workspace --manifest-path
  runtime/orbis-xlate/Cargo.toml`: 212 pass (177 runtime, 32 C1 tools, two ABI
  units and one C/Rust ABI probe). The new slot test separates parent service,
  stale child hints, startup service and real child-directed service.
- Python: XI host suites, A1, XI suspension, start-syscall adapters and the new
  process-control suite pass. Shared-child tests use the production overlap and
  service-return functions, exercise both host configurations, reject caller
  and peer slot aliases, and prove parent activity does not publish into the
  child's service word. Native boundaries are controlled doubles under
  ASan/UBSan; no host signal, sync or reboot is performed.
- Both amd64 and arm64 native-header syntax checks pass for `orbis_misc.c`,
  including the reboot handler; A1 also checks the XI adapters on both hosts.
- `tools/contracts/test_contracts.py`: 133 pass; `tools/contracts/contracts.py
  check` and `git diff --check` pass. `contracts.py gen` and
  `tools/build/sysent.sh` regenerated source tables only.

Beads remains unavailable: `bd ready` and `bd create` fail opening the shared
Dolt database lock outside the writable worktree. No issue was created or
closed, and no commit, push, remote sync, x86jit edit, base-source/obj write,
other-worktree write, architecture/ADR edit, kernel/image build or VM run was
performed. Public FreeBSD sources were read only.

## Boot-probe guest fault: inheritance audit and numeric evidence (2026-11-09)

This follow-up starts at `5512cef5` on `spike/s32-arm64`, with x86jit
`4995c39` unchanged. The owner reports that the authored shared-child fixture
passes and original mini-syscore reaches `child::step`, then stops with
`XI_CHILD_FAILURE reason=guest-fault code=256` at a guest RIP inside mini-syscore (private evidence).
The native observation proceeds through guest165, 551, 553, 552, getpid,
sysctl and ultimately execve. These are owner-supplied observations; no private
binary, memory dump, instruction bytes, disassembly or retail kernel was read.
The old line contains insufficient evidence to classify this fault or attribute
it to TLS. No further original-binary addresses are recorded here.

### Calling-thread state and current mappings

At the time of this audit, `create_inner` obtained `CpuSnapshot::save` through
`process.access(slot)` for the **calling thread**, before completing the parent's
rfork. The later source follow-up below captures it directly in dispatch at the
syscall exit. The snapshot's exhaustive fieldwise save/restore already includes
FS/GS bases, all GPRs,
post-SYSCALL RIP, flags, MXCSR, x87 control and latent state, vector registers
and execution configuration. It does not seed from the process startup block,
a main-thread image, or host TLS. The separate minimal native child TLS remains
host-only. Guest sysarch165 completion subsequently imports modeled FSBASE.

The new `fork_cpu` helper makes the return-image adjustment directly testable:
RAX=0, RDX=1, RCX=R10 and R11=the syscall-entry XI flags; RIP remains the engine's
post-SYSCALL RIP. Other GPRs, including RSP, and both guest bases are retained.
The only behavioral correction found in that audit was to set IF explicitly in
CpuState's flags when clearing CF. Previously IF was supplied to R11 and XI publication,
but the child's own flags were set from the unnormalized snapshot. All other
supported system flags remain inherited. This is a consistency fix, not evidence
that it caused the reported fault.

For comparison, M3t-3 `Process::rebuild` restores the same `CpuSnapshot` into
a fresh vCPU; `xi_lc_complete` starts with the saved syscall-entry XI context
and `sce_signal_xi_complete` supplies child RAX=0/RDX=1/CF=0. The dispatcher
imports that completion after reconstruction, preserving the fieldwise FP
continuation. Shared-child creation now has a host test against that publication
and completion convention, including nondefault MXCSR/x87 control, flags,
every GPR, RIP, RSP, FS/GS, vectors and latent x87 pointers/registers.

There is no cached-parent-map copy to refresh. `snapshot` queries
`XI_CTL_CHILD_MAP` afresh for each rfork, under the records lock also used by
forwarded guest mapping mutations. K walks the current native VM map under its
read lock. `xs_w_lo/hi` are the VM address-space bounds supplied by setregs,
not the bounds of mappings that existed at startup. New thread stacks and TLS
within that window are therefore included even when absent from an earlier
parent snapshot. Mapping construction remains unchanged apart from injectable
query/fetch boundaries for host tests. Existing admission limits still apply:
host hole/band, guards and submaps are excluded; device objects are traps;
W+X RAM and excessive mapped RAM are refused. Guest mapping mutations remain
excluded until native child detachment. This is not a new mapping lease.

One host test builds an earlier view without TLS/stack and a fresh view with
those mappings, backed by authored host RAM. The earlier view faults on the
FS-relative load; the fresh view executes authored FS and GS loads and a PUSH
through the inherited bases/RSP, without allocation. The K adapter test also
inserts new TLS/stack entries after a completed map traversal and verifies a
new traversal sees both, on both host configurations.

### REPORT58 guest-fault record

For reason 256, REPORT58's detail argument now points to a fixed 456-byte
`xi_child_fault` / `XiChildFault`, diagnostic version 2 (the probe-06 follow-up
appends syscall history to the earlier 440-byte version 1 record). The child constructs it
on its dedicated host stack without allocation, locks, metadata boxing or guest
memory reads. K copies the record synchronously, validates size/version and
knowledge masks, and emits one private `XI_CHILD_FAILURE` klog line. The line
contains numeric evidence only: no memory contents, instruction encoding,
guest FD writes or descriptor pointer. Normal failure names and REPORT58's
SDT event remain present, independent of test-witness flags and rate limiting.
Malformed/unreadable descriptors still log `guest-fault`, the saved RIP and
numeric `fault_report_error`; legacy zero-detail reports retain their old form.
Fixed v5 start/context/registration layouts are unchanged. Runtime and kernel
must both contain this additive diagnostic extension to decode the record.

Alongside saved `guest_rip`, the line includes every ChildFault evidence group:
path/host/entry/site, origin/cause/class, vector, error-code kind/value/mask,
instruction RIP/length, address/precision/space, operand base/size, guest and
transfer access/size/unit, optional page-fault projection, optional raw host
fault, register/RAM progress and optional REP restart state. `fs_base`, `gs_base`
and `rsp` come from the child CpuState **after the faulting step**, so they
also reflect earlier child sysarch completions or partial REP progress.

K checks the known linear fault address against the current shared native VM
map under a read lock. `parent_mapping=1` means a containing mapping exists,
0 means no mapping, and 2 means the evidence cannot be queried (unknown or
inapplicable address, or non-linear space). `map_lo`, `map_hi`, `map_prot` and
`map_flags` describe that entry. Guard/no-access entries still count as mapped;
protection is reported separately. With the existing runtime mapping exclusion,
this checks the parent's shared map rather than the interpreter's broad identity
range. It does not read the fault address or test access by dereferencing it.

Numeric decoding (all values decimal except the existing saved-RIP field):

| Fields | Encoding |
|---|---|
| `syscall_count`, `last_syscall` | Version 2: number of child guest syscalls forwarded before the fault (saturating u64), and the last guest syscall number. Count zero means none; last is then zero. Runtime control calls are excluded. |
| `known`, `not_applicable` | Disjoint bitsets: bits 0..7 = vector, instruction length, address, operand base, operand size, access, transfer access, transfer size. Neither bit set means unknown; known zero is distinct. |
| `access`, `transfer_access` | 1 read, 2 write, 3 read/write, 4 fetch; consult the knowledge bits. |
| `path` | Existing M3 path encoding: 0 unknown, 1 interpreter, 2 compiled block, 3 region, 4 helper with family in bits 8..15 and caller in bits 16..23, 5 lifter fetch. `path_host/entry` and `site_rip/width` retain the corresponding numeric evidence. |
| `origin` | 0 unknown, 1 guest exception, 2 guest map, 3 trap fetch, 4 host access, 5 software interrupt. |
| `cause` | 0 unknown, 1 divide, 2 invalid opcode, 3 instruction length, 4 noncanonical, 5 alignment, 6 invalid MXCSR, 7 IRET NT, 8 IRET selector, 9 pending x87, 10 breakpoint, 11 debug trap. |
| `class` | 0 unknown, 1 fault, 2 trap. |
| `error_kind`, `projection_kind` | 0 unknown, 1 no pushed code, 2 bits with separate value and known mask. A map-derived projection never becomes an architectural #PF code. |
| `precision`, `space` | Precision: 1 exact byte, 2 transfer address. Space: 1 linear, 2 real-mode physical. Zero when address is unavailable. |
| `transfer_unit` | 1 bytes, 2 fetch byte. |
| `projection`, `raw`, `rep` | Presence flags; zero means the corresponding optional group is absent. |
| `raw_platform` | 1 Linux x86-64, 2 FreeBSD x86-64, 3 macOS x86-64, 4 Linux AArch64, 5 FreeBSD AArch64, 6 macOS AArch64; 0 unknown. |
| `raw_known` | Bits 0..6 = trap number, error code, fault address, ESR, signal, signal code, signal address. Signed signal fields are sign-extended u64 bit patterns. |
| `registers`, `ram` | Registers: 0 unknown, 1 instruction entry, 2 completed instruction, 3 REP restart. RAM effects: 0 unknown, 1 none, 2 possibly partial. |
| `rep_*` | Source, destination, remaining count, address width, element size, DF, flags and operation: 1 MOVS, 2 STOS, 3 LODS, 4 CMPS, 5 SCAS. No invented completed-iteration count. |

A real guest exception can be legitimate control flow. If the next private
capture establishes SIGSEGV with a caught guest handler, delivery of that frame,
handler execution, sigreturn and continuation in the restricted child remain
**out of scope for M3t-4**. Do not turn that evidence into a mapping repair,
instruction skip, forced success or ordinary-engine fallback. The existing
terminal fault behavior/exit70 is retained. The current owner-supplied line
does not establish a guest signal number, handler disposition or fault address;
classifying this particular original fault still requires a new authorized
private probe with the extended diagnostics. No VM run is part of this change.

Host validation used `TMPDIR=$PWD/.tmp-m3t4` and
`CARGO_TARGET_DIR=$PWD/.tmp-m3t4/target` inside this worktree,
`RUSTC_WRAPPER=` and
`X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/4995c39`:

- `cargo test --offline --locked --workspace --manifest-path
  runtime/orbis-xlate/Cargo.toml`: **216 pass** (181 runtime, 32 C1 tools,
  two ABI units, one C/Rust ABI probe). The four added runtime tests cover
  actual fork seeding, late mappings with FS/GS loads and stack access,
  read/write/fetch evidence, and REP restart evidence. Covered child operations
  and numeric evidence conversion have zero allocator events. The ABI probe
  compares the new record's size, every field offset and diagnostic version.
- Python host selection: **93 pass, three skipped** (96 selected). Suites:
  `test_xi_child_report`, `test_xi_shared`, `test_xi_m3_report`,
  `test_xi_decode`, `test_xi_fetch`, `test_xi_skeleton`, `test_xi_exec`,
  `test_xi_lifecycle`, `test_xi_trap`, `test_xi_threads`, `test_s32_a1`,
  `test_s32_boot_probe`, `test_arm64_groups`. Eight methods accessing base
  FreeBSD source or generated obj headers were excluded before execution;
  the three skips are opt-in private A2 capture replays. No `XiSignal` class
  setup was run, since it reads the base checkout. New report and existing
  shared-child native doubles run under ASan/UBSan on both host configurations.
- Report tests exercise the production `xi_report` route, all three access
  kinds, mapped/unmapped/guard addresses, unknown-address handling, copied
  payload scalars, malformed/unreadable descriptors, legacy detail zero,
  unconditional logging and preserved REPORT58 SDT events. The final log
  formatting puts address/access, bases, RSP and mapping status first; its
  targeted Python suite passes again after that formatting change.
- `git diff --check` and formatting checks pass. Scratch TMPDIR/Cargo target
  contents were removed after validation. No commit, push, remote sync,
  kernel/image build, VM run, x86jit edit, base-source/obj/other-worktree access,
  architecture/ADR edit or original-binary inspection was performed.

Beads remains unavailable: `bd prime`/search fail to open the external shared
Dolt database (`openat LOCK: operation not permitted`); `bd doctor` reports
that its normal check is unsupported in embedded mode. Neither project nor
global Beads skill exists. No issue status or tracking storage was changed.

## Caller TLS source audit and probe-05 follow-up (2026-11-09)

**Correction to the earlier follow-up:** commit `24fb0a5f` did not fix the
owner's live case. Probe `int-boot-probe-05` still reports
a guest RIP inside mini-syscore, address/operand base 16, read access, instruction length 9,
and child `fs_base=0`, `gs_base=0`; the parent reports status 17920 (exit 70).
The owner supplied this evidence from the private `.klog`/`.terminal` capture.
This task did not open those artifacts or inspect an original binary or kernel.
The earlier claim that a stale TLS seed had been identified was not established:
`create_inner` already read the live caller through `process.access(slot)`, and
`CpuSnapshot::save` already copied both bases. The old regression deliberately
passed a stale seed that production did not use. Passing that test did not
identify the live failure's cause.

The authoritative translated state on **both amd64 and arm64** is the calling
vCPU's `CpuState.fs_base`/`gs_base` at its guest syscall exit. Native amd64
FS/GS/PCB TLS and arm64 TPIDR belong to the host runtime. They cannot supply a
translated guest's current bases. The per-thread XI entry is a transport copy
of this CPU, not a separate SET-only TLS store.

The production source paths, checked against repository code, are:

| Source | Kernel/runtime path and first GET |
|---|---|
| Exec | `sce_xi_setregs` replaces the whole `xi_start` with an initializer that omits `xs_fsbase`, therefore **zero**. `imgact_sce` has no PT_TLS-to-initial-FS convention. Runtime startup imports `xs_fsbase`; the first publication and guest165 GET therefore return zero. There is no supported nonzero exec-TLS authored fixture to add. A synthetic nonzero start block is also tested to keep the runtime import contract covered; it is not loader acceptance. |
| `thr_new` | `sce_xi_thr_adopt` puts `param->tls_base` into the new thread's `xs_fsbase`. `start_thread` imports it into the new calling CPU, replacing the creator's FS while retaining inherited GS. This does not require guest165 SET. Publication exports those fields and the first GET returns `tls_base`. `xi_tlsbase`/`xi_has_tlsbase` in the thread record are the separate signal-entry reset policy for `THR_C_RUNTIME`, not the current-base authority for GET/fork. |
| Guest165 SET | `sce_xi_sysarch_fsbase` edits the active caller's staged entry. K publishes the full completion, which the runtime imports into that CPU. Later publication/GET/fork see the new base, including zero. GET alone does not initialize or repair a base. GS remains unchanged. |

`publication::publish_cpu` already unconditionally exported **both** current
bases at every guest syscall in `24fb0a5f`. `sce_thread_xi_enter` copies the
whole published entry; `sce_xi_sysarch_fsbase` GET reads its FS field whether
or not SET was ever called. The proposed missing non-SET publication is thus
not reproduced by this source audit or the new tests. No kernel GET fallback
to `xi_tlsbase`, process startup state, a peer, or native TLS was added: such a
fallback would incorrectly resurrect an old base after SET-to-zero or a
context restore.

Shared-child dispatch now captures the complete fieldwise `CpuSnapshot`
**inside the same engine scope as the actual guest251 syscall exit**, before
releasing the calling CPU. It passes that owned snapshot through
`ThreadForwarder::shared_fork` to `create_inner` and `fork_cpu`. The child no
longer rereads the process slot during preparation or overwrites its snapshot
bases from the XI mailbox. All CPU fields, including FS/GS, come from that one
exit. XI publication still carries the same values for CREATE validation and
GET. The return-image adjustments remain RAX=0, RDX=1, CF clear, IF set,
RCX=R10 and R11=syscall-entry flags; native child TLS stays host-only.

Copying fork already saves the calling CPU when its `Access::with` engine
scope ends, retains that continuation across disposal and restores it in
`Process::rebuild`. K's lifecycle completion is based on the saved syscall XI
entry; importing it retains the same bases. The new regression runs the real
copying transaction on parent and child sides, for fork and non-RFMEM rfork,
and checks bases both before and after completion import. No copying-path TLS
substitution was needed.

The exec register import was extracted unchanged into `run::start_process` so
host tests exercise the actual production startup function. The authored
`xlate_rfork_mem` now checks initial main-thread GET=0, retains its SET-based
case, then creates a thread with a distinct `thr_new.tls_base`. That thread
loads `%fs:0x10` before its first syscall, verifies GET without SET, creates
and reaps its own `rfork(0x1030)` child, and checks parent preservation. On both
rfork child branches the assembly wrapper reads `%fs:0x10` before changing the
guest stack, calling C, or executing a child syscall. The child's independent
SET/GET test and the original overlap/failed-exec/resource checks remain.
The main thread verifies that the worker did not change its own TLS. The
success marker is emitted only after both cases pass.

Host validation uses
`X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/4995c39`, `RUSTC_WRAPPER=`,
`TMPDIR=$PWD/.tmp-s32-tls-sources` and
`CARGO_TARGET_DIR=$PWD/.tmp-s32-tls-sources/target`:

- Cargo workspace: **219 pass** (184 runtime, 32 C1 tools, two ABI units,
  one C/Rust ABI probe). Interpreter and JIT dispatch cover exec zero,
  synthetic nonzero exec start, `thr_new`, SET and SET-to-zero, with zero and
  nonzero GS. They check first GET, actual syscall-exit snapshot/publication,
  and immediate authored FS/GS loads through shared and copying child images.
  The separate copying regression covers actual generation disposal/rebuild
  and fresh child transport ownership. The successive-SET regression remains.
- Kernel adapters execute production `sce_xi_setregs`, `sce_xi_thr_adopt`,
  thread entry/staging/leave, and guest165 functions under ASan/UBSan on both
  host configurations. They start from exec and real adoption outputs,
  check GET before SET for plain and `THR_C_RUNTIME` threads, then successive
  SET and clear, with independent native TLS sentinels. Rust tests cover the
  runtime start/publication seam; these host adapters are not live kernel runs.
- Negative controls removing either `start_thread`'s initial FS import or
  publication's FS export fail the new source regression. Both changes were
  restored before the final full Cargo run.
- Python host selection: **103 pass, three skipped** (106 selected), using
  `test_xi_child_report`, `test_xi_shared`, `test_xi_m3_report`, `test_xi_decode`,
  `test_xi_fetch`, `test_xi_skeleton`, `test_xi_exec`, `test_xi_lifecycle`,
  `test_xi_trap`, `test_xi_threads`, `test_s32_a1`, `test_s32_boot_probe`, and
  `test_arm64_groups`. Five header/legacy-thread methods were excluded before
  execution; the three skips are opt-in private capture replays. Some existing
  A1 syntax/admission tests read public FreeBSD sources; no base source was
  edited and no obj directory was used. The authored fixture passes syntax
  checking; it was not built or run here.
- `git diff --check` passes. Scratch TMPDIR/Cargo target contents and the
  temporary dependency link were removed after validation. No commit, push,
  remote sync, kernel/image build, VM, x86jit edit, base-source/obj edit,
  other-worktree operation, architecture/ADR edit or original-binary inspection
  was performed.

These tests establish the source and inheritance contract, **not a confirmed
fix for probe-05**. The fault record samples bases after the faulting child
step; it does not establish their values at rfork creation or whether earlier
child instructions/syscalls changed them. The previous statement that the
record proved a zero seed before the first child syscall was too strong.
Live acceptance remains with the supervisor, including the extended authored
fixture and evidence of the caller/seed/child bases at creation if the original
failure persists. There is no fallback base, instruction skip, or forced success.

Beads remains unavailable: `bd prime`, search and the attempted task creation
cannot open the shared Dolt database (`openat LOCK: operation not permitted`).
No issue was closed and tracking storage was not edited directly.

## Child syscall completion audit after probe-06 (2026-11-09)

The owner reports that `int-boot-probe-06` on `2c5c5311` still fails in the
original mini-syscore child at the previously reported guest RIP,
address 16, read access, FS=GS=0. The capture traces only the parent PID. This
is **not evidence that the fault precedes the child's first guest syscall**.
No private artifact, original binary or retail kernel was opened in this task.
Work started at `bd21deab` in `spike/s32-a2-m3tfix`.

**The proposed fresh-registration-zero/completion-clobber mechanism is refuted
by the code at this HEAD and the host boundary tests.** The source already
publishes inherited bases before CREATE and before each child syscall. This
change makes those existing operations directly testable; it does not claim
a newly discovered TLS repair or a fix for the original failure.

The complete path on amd64 and arm64 is:

1. `create_inner` restores the syscall-exit `CpuSnapshot` with `fork_cpu`.
   Its child XI context is initialized and `publication::publish_cpu` exports
   **both** bases before registering `xr_ctx` or issuing CREATE. The new
   `child_context` helper extracts that existing initialization unchanged.
2. `xi_child_create` validates the caller's published rfork image.
   `sce_xi_shared_fork` reserves and binds a distinct child context and service
   slot. `xi_signal_reserve` zeroes its newly allocated **kernel signal record**,
   reads the user context's size and retains its address; it never clears the
   published user context or its bases. Copying the process's `xi.start` can
   retain an old `xs_fsbase`, but `child_entry` does not import that startup
   block: it runs the already seeded CPU. Adding an `xs_fsbase` fallback would
   therefore be ineffective here and could resurrect stale TLS after a clear.
3. Each loop publishes the current child CPU before CHECKPOINT. After a real
   `ChildStep::Syscall`, it publishes again with the XI syscall convention and
   forwards the guest tag through `sys::syscall6`. amd64 uses RAX plus SYSCALL;
   arm64 uses X8 plus SVC. Their register wrappers do not supply guest TLS.
4. `sce_xi_fetch_syscall_args` resolves the child's own context, snapshots the
   whole publication, and calls `sce_thread_xi_enter`. GET165 reads that staged
   `xc_fsbase`; SET165 replaces it, including zero, and retains `xc_gsbase`.
   No native PCB/TLS register or startup-block fallback supplies either base.
5. `sce_xi_set_syscall_retval` takes the staged entry with `sce_thread_xi_leave`,
   applies `sce_signal_xi_complete`, and publishes the whole completion into
   the child's own mailbox. Ordinary success and errno handling edit result
   registers/flags, retaining FS/GS. Service notification targets the child's
   independent slot. The new `syscall_with` helper extracts the existing child
   publication/forward/import path, retaining full FS/GS completion import.
   Ignoring imported FS would break child SET, especially SET-to-zero.

`xlate_rfork_mem` now checks the following sequence on **both** the main-thread
SET source and the distinct `thr_new.tls_base` source: assembly reads
`%fs:0x10` before any child syscall, then the child calls getpid, GET165
(which must return the inherited base), and sigprocmask, then reads
`%fs:0x10` again. It subsequently performs SET165, GET165 and another
`%fs:0x10` read through a distinct three-word child TLS area. Parent TLS,
shared-memory overlap, descriptor clearing and failed exec checks remain.

Fault REPORT58 now carries diagnostic version 2, 456 bytes, appending
`syscall_count` and `last_syscall` at offsets 440 and 448. The restricted loop
owns stack-only counters; each forwarded guest call contributes once, including
errno returns. CHECKPOINT, CREATE, mapping queries, exec lifecycle controls
and REPORT do not contribute. The fault log prints both fields near its start,
before address/bases, independent of parent tracing. A count of zero establishes
that no child guest syscall was forwarded; a positive count names the last
forwarded syscall. These are guest-fault diagnostics, not an extension to
legacy scalar refusal/host-recovery lines. The fixed XI v5 layouts are unchanged;
kernel and runtime must use the matching version 2 diagnostic record. Malformed
records, including version 1/size 440, retain the named failure/error report.

Validation used `X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/4995c39`,
`RUSTC_WRAPPER=`, `TMPDIR=$PWD/.tmp-s32-child-syscalls`, and a Cargo target
under that same scratch directory:

- Cargo workspace: **220 pass** (185 runtime, 32 C1 tools, two ABI units,
  one C/Rust ABI probe). The new regression executes actual restricted-child
  FS/GS loads and SYSCALL steps, then the production initialization and
  forwarding/import helpers with a synchronous kernel double. It covers both
  caller bases, zero/nonzero GS, inherited GET, getpid, sigprocmask, errno,
  SET/GET, clear/GET and restoration, unchanged parent/FP state, and fault
  history after each completion. The loop/publication/import remain allocation
  free. Existing fault tests also assert count=last=0 before any syscall.
- ASan/UBSan kernel adapters on **both host configurations** execute production
  snapshot/validation, thread staging, GET/SET, completion and copyout functions
  with independently bound child/parent mailboxes and native TLS sentinels.
  First-call GET works without SET; subsequent GET, ordinary/errno calls and
  SET-to-zero preserve the expected bases. Existing registration/CREATE and
  service-word ownership tests remain enabled. These are boundary doubles,
  not execution of a live kernel or a native child creation.
- The authored child C body runs with portable syscall/FS/string-operation
  doubles for both caller TLS areas. Injected TLS loss after getpid, after
  sigprocmask or after the child's SET/GET is rejected at the expected check;
  wrong pre-syscall TLS is rejected too. The original fixture also passes its
  x86-64 freestanding syntax check; no guest image was built.
- Negative controls omitting initial child-context publication or FS completion
  import each fail the new Rust regression. Both changes were restored.
- Python host selection: **105 pass, three skipped** (108 selected), using the
  same 13 modules listed in the previous audit. Five FreeBSD header/legacy
  thread methods were excluded before execution; the three skips are opt-in
  private capture replays. No base-source/obj/other-worktree write occurred.
- Formatting and `git diff --check` pass. Scratch TMPDIR/Cargo target contents
  and the temporary dependency link were removed after validation. No commit,
  push, sync, kernel/image build, VM, x86jit edit, architecture/ADR change,
  original-binary inspection or retail-kernel access was performed.

Beads remains unavailable: `bd prime` and `bd search 'S32' --limit 15` cannot
open the shared external Dolt database (`openat LOCK: operation not permitted`).
No issue was closed and no tracking storage was edited directly.

The original probe failure remains unexplained. The next supervisor probe can
use the new fault history to distinguish a pre-syscall failure from a failure
after one or more child completions. Host tests do not certify original-service
boot acceptance.

## Remaining acceptance and upstream asks

The supervisor still needs an A1 HVF rerun with these changes, including
REPORT58 absence, actual parent/child overlap,
repeated children, successful native/translated exec, signals and resource
reclamation. The fixture's exit and failed-exec legs do not prove successful
exec replacement. No timing comparison with the owner's discovery measurement
was made. Vfork, general guest signal delivery/restart and mutable mappings need
separate extensions; no substitute semantics are enabled.

Pin 34ceea8 now supplies xj-ir6.24 LOCK RMW/CMPXCHG support; see the
[integration note](s32-a2-arm64-groups.md#integration-and-pin-34ceea8).
Host integration tests exercise successful atomics, alignment refusal and
write-log rollback. Upstream covers widths, real host faults and shared counters;
local live parent contention/coherence acceptance still needs measurement.
Ordinary child-access ordering remains upstream xj-ir6.25. There is no local
atomic emulation.

A separate upstream ask is a sparse child-view constructor or map/fetch
snapshot input. The M8a follow-up below specifies its API, semantics and tests.
No upstream source was modified.

Proposed architecture amendment for supervisor review: shared-VM translated
children enter on dedicated host resources with a fresh XI registration and an
allocation-free restricted interpreter; the live parent engine remains owned by
the parent; unsupported child execution is terminal by name; ordinary copying
fork retains its existing disposal/reconstruction route. This paragraph is a
proposal in the research note, not an architecture or ADR edit.

## M8a admission and creation-cost follow-up (2026-11-09)

Issues: `op-xe1.26.11` (M8a), `op-xe1.26.26`. Baseline: arm64 integration
`1384826d`, branch `spike/s32-a2-m3tfix`; x86jit pin `4995c39`.

### Evidence and cause

Source: the owner's private `s32/m8a-mini-03/runs/mini-r1/final.txt`, under
`/Volumes/Dane/orbkit-dev/private`, specifically the `procstat -v` sections.
Only aggregate counts are recorded here; no original addresses or bytes.

| Map population | SysCore | mini-syscore |
| --- | ---: | ---: |
| All procstat intervals, including native runtime and guards | 149 | 149 |
| All virtual 4-KiB pages, including native runtime and guards | 82,771 | 4,262,756 |
| Guest intervals admitted by CTL16's range/guard filter | 95 | 6 |
| Guest ordinary RAM pages (swap/vnode or no object) | 16,496 | 716 |
| Guest trap pages (physical object) | 4 | 0 |
| Guest W+X intervals | 26 | 0 |
| Guest W+X pages | 12,352 | 0 |

The calculation parses START/END as integers and sums `(END - START) / 4096`,
not resident pages. Apply the arm64 guest-window bounds, omit guards and native
runtime mappings, and classify backing as CTL16 does: swap/vnode/no-object is
ordinary RAM; physical backing is a trap. Of SysCore's RAM, 16,492 pages have
swap backing and four have no object. Its other permissions comprise 2,796 RW,
1,000 RX, 88 R and 256 write-only pages, plus four no-access/no-object pages.

In address order, the first W+X interval is the 68th CTL16-admitted interval.
After counting that interval, ordinary RAM totals 4,140 pages. Thus the old
`snapshot_with` returns EOPNOTSUPP (45) on **W+X**, well before its 65,536-page
bound. The aggregate procstat total would incorrectly suggest the page bound:
it includes guards and the native runtime. mini-syscore's very large native
reservations likewise do not enter the guest snapshot. This is source/map
evidence for the runtime admission failure, not a new live reproduction.

### Implemented on the existing pin

The fixed RAM-page limit and blanket W+X admission refusal are removed. CTL16
still supplies fresh, sparse map intervals under the existing mapping-syscall
exclusion; backing remains shared and no guest bytes are copied. The child
still owns a separate CPU, arena, slot and host resources, and native POLL
still authorizes parent-only reclamation and written-page invalidation.

The map's execute permissions now supply the fetch snapshot. A sorted interval
lookup replaces `sys::fetch_verdict` in the metadata VM's fetch callback. There
is no CTL7 query per page: an R-interval map needs R+1 CTL16 queries, including
the end marker. Mapped NX pages get `DenyProtection`; holes get
`DenyNotPresent` through the pinned child-view table; traps still refuse
before transfer. Instruction fetch that straddles an executable/NX boundary
remains a fetch protection fault at the same instruction RIP. Ordinary data
protection remains enforced by the actual host VM, as before.

Code tags protect translations; they are not permission to fetch. The child
interpreter decodes guest bytes on every step and does not compile or cache
instructions. Merely having execute permission does not require a code tag.
In particular, marking every W+X page as code would forbid valid stack/data
stores and only move the failure from CREATE to the first such instruction.

`FetchPages::child_code_pages` copies the parent's visited fetch pages under
its existing lock, including queries in flight. This is a conservative
superset of pages used by parent translations. Production parent execution
always installs this tracker before execution. Child preparation tags only
visited pages that fall in currently writable executable RAM. A store into
such an inherited code page is refused as `CodeStore` (reason 6), without CPU
or memory changes. Untouched W+X data remains writable and is logged in the
child arena. No parent tracker/lock/atomic is consulted by child execution.
After native detach the parent reconciles the write log, including code
translated since the snapshot, per the pin's existing child API contract.
This retains that snapshot/reconciliation contract; it does not add live
coherence with later parent compilation or permission for child code stores.
Writable aliases not declared to the engine remain outside this prototype's
coherence guarantee.

RX code needs no child code-store tag because its host mapping is read-only
and cannot become writable while a child is attached. Omitting those tags also
avoids an important pin cost: `Memory::child_view` scans code bitmap words
between the lowest and highest tag, including holes. In this supplied map,
tagging all executable intervals spans almost the whole guest window and
requires scanning nearly 4 GiB of bitmap. Restricting tags to previously
fetched writable code avoids the distant RX signal-code page. Distant W+X
code tags can still incur the pin's extent scan; see the API request below.

Every returned preparation failure now emits unconditional REPORT58 before
completing the original guest syscall with its errno. The kernel names these
stages independently of witness flags/rate limiting; `b` is the caller's RIP,
`c` is errno, never a guest-fault descriptor pointer:

| Reason | Kernel name |
| --- | --- |
| 0x110 | prepare-flags |
| 0x111 | prepare-map-query |
| 0x112 | prepare-map-layout |
| 0x113 | prepare-metadata |
| 0x114 | prepare-stack |
| 0x115 | prepare-upcall |
| 0x116 | prepare-create |
| 0x117 | prepare-poll |

This includes a failed native CREATE, which previously returned errno without
a child-failure report. Existing execution refusals and guest-fault descriptor
reporting are unchanged. No ABI structure or XI version changes.

### Remaining scaling limit and exact upstream request

**Creation proportional to touched pages is not implemented by this pin.**
`Memory::child_view` still inserts every mapped non-trap page into a BTreeSet,
then builds a per-page fetch-verdict vector. The callback above is cheap but
does not remove that expansion. `ChildView` is opaque: there is no public
constructor, range-fetch input, code-range input or setter. Calling the parent
VM's ordinary `child_view` is worse because its broad identity RAM regions
cover the full guest window. Dropping fetch policy would allow NX execution;
dropping inherited code tags would lose code-store refusal. Neither is a
correct workaround. No x86jit edit or new pin is included here.

Request an additive parent-side constructor with this public API (names are
part of the request):

```rust
pub struct ChildRegion {
    pub start: u64,
    pub end: u64,                    // exclusive, 4-KiB aligned
    pub kind: RegionKind,
    pub fetch: FetchVerdict,          // constant over this interval
}
pub struct ChildViewConfig<'a> {
    pub mode: CpuMode,
    pub regions: &'a [ChildRegion],   // sorted, disjoint, inside backing
    pub code_pages: &'a [u64],        // sorted unique 4-KiB guest byte addresses
}
impl Vm {
    pub unsafe fn child_view_from_regions(
        &self,
        config: ChildViewConfig<'_>,
    ) -> Result<ChildView<'_>, ChildViewError>;
}
```

Required semantics:

- Copy only region intervals and supplied code-page addresses. Validate
  alignment, ordering, overlap and backing bounds, returning named
  `ChildViewError` variants (`Alignment`, `RegionOrder`, `Overlap`, `Bounds`,
  `CodePageOrder`, `CodePageUnmapped`). Do not expand intervals into pages,
  scan a min/max bitmap extent, invoke a fetch callback or inspect guest bytes.
  Construction work/storage is O(R + T), where T is inherited code pages,
  independent of mapped byte size and distance between intervals/tags.
- Copy the parent's identity backing description, host-fault-recovery setting,
  CPU features/CPUID, x87 model and memory consistency. Retain only the VM
  lifetime marker and owned metadata; no parent metadata/callback access from
  the child. The unsafe caller guarantees routing/protection stability and
  backing lifetime until native detach and reconciliation. XI already supplies
  this exclusion. The config slices may be dropped after construction.
- `child::step` performs interval-based fetch lookup as each instruction byte
  is requested. Holes deny as not-present; NX intervals deny as protection;
  traps refuse as MMIO. Do not preflight all 15 bytes and reject an otherwise
  complete instruction because an unused following page is NX. Preserve
  existing fetch fault address/RIP/projection and raw host-fault handling.
- Preserve code-store refusal for supplied pages and the current snapshot
  semantics for tags published later by the parent. Stores to untagged W+X
  data succeed and enter the existing bounded arena log. Continue to support
  parent `invalidate_written_pages` after native detach. Stepping must remain
  allocation-free, lock-free and independent of parent engine state.

Required upstream test: use sparse backing larger than 65,536 pages with W+X
code and data, an NX interval, a hole, a trap and distant RX/code-tag intervals.
Compare supported stepping/fault evidence with ordinary child views: shared
data store succeeds, inherited-code store refuses without effects, NX straddle
faults without retirement, holes and traps retain their distinct outcomes.
Poison parent metadata after snapshot and run under the allocation/lock guard.
Instrument construction so increasing untouched RAM from 256 MiB to 1 TiB or
moving a tag far away changes neither copied entry count nor fetch-callback
count (zero). Include host timing with fixed R/T and increasing virtual size.

With that API, XI can pass CTL16 intervals and the existing fetched-page
snapshot directly into the parent VM constructor, remove the temporary VM
and its large virtual bitmaps, and retain the existing packet lifetime/registry.
That is the remaining work for genuinely sparse creation.

### Host validation and timings

All test outputs and build artifacts use a uniquely named `.tmp-child-*`
directory inside this worktree; `TMPDIR` and `CARGO_TARGET_DIR` point there.
It is removed after validation. Commands use `RUSTC_WRAPPER=` and
`X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/4995c39`. No kernel/runtime-image
build, VM run, upstream edit, commit or push is part of this change.

The timing experiment is `shared_child::tests::creation_cost_scaling`, ignored
in the default suite and run explicitly with `--ignored --nocapture`. It
measures metadata VM + child view + arena + CPU preparation, seven samples per
size, median, unoptimized host test profile. Two map intervals and one
inherited code page stay fixed; all RAM is W+X and untouched except code.
Kernel CTL16/CREATE calls, host stacks, full process dispatch and teardown are
excluded. The 16,496-page row matches SysCore's RAM size, not its full interval
layout or inherited tag population. These are not HVF end-to-end timings.

| Mapped 4-KiB pages | Median preparation, microseconds |
| ---: | ---: |
| 716 | 323 |
| 16,496 | 8,729 |
| 65,538 | 38,805 |
| 262,144 | 171,379 |

This reaches milliseconds for the SysCore-sized host case, but demonstrates
continued scaling with untouched RAM. It does **not** establish the requested
touch-proportional complexity or native-rfork parity; the API request above
is needed for that acceptance criterion.

Final host results:

- `cargo test --offline --locked --workspace --manifest-path
  runtime/orbis-xlate/Cargo.toml`: **227 passed**, one ignored timing experiment
  (192 runtime, 32 C1 tools, two ABI units, one C/Rust ABI probe). The explicit
  timing run above also passes. Existing compiler warnings remain; none are
  new errors.
- New cases cover a real sparse parent larger than the former page cap,
  inherited code tags, shared writes to untagged W+X data, code-store refusal
  without effects, zero allocator events during covered stepping, NX straddles,
  holes/traps, a distant RX page in a full guest-window view, and stage/errno
  reporting before ordinary guest completion. Fetch-tracker tests verify that
  only visited pages are copied and the owned copy survives invalidation.
- **29 Python host tests passed**: `test_xi_child_report`, `test_xi_shared`,
  `test_xi_decode`, `test_xi_fetch`, `test_xi_skeleton`, `test_xi_exec`,
  `test_xi_lifecycle`, `test_xi_trap`, `test_xi_threads`, excluding the five
  methods `test_fork_kernel_headers`, `test_kernel_headers`,
  `test_prepare_adopt_cancel_and_exit`, `test_freebsd_header_syntax`, and
  `test_kernel_headers_with_actual_warning_flags`. The selected run uses only
  repository C adapters with host doubles. REPORT tests exercise all eight
  new stage names through production `xi_report`, including SDT and no rate
  limiting, under ASan/UBSan on both host configurations.
- An initial broader Python run passed 33 tests and failed
  `test_xi_threads.XiThreads.test_prepare_adopt_cancel_and_exit`: its extracted
  source includes `compat/sce/sce_xi_child_report.c`, but the test compiler
  command supplies no include path for that file. This harness defect exists
  in the baseline and was not changed here. The final selection also avoids
  methods that consume the external FreeBSD checkout or generated headers.
- `git diff --check` and targeted `rustfmt --check` for changed formatted Rust
  files pass. The workspace-wide formatting check reports existing formatting
  differences in unrelated files; they were left untouched.
- Beads claim/update is unavailable in this sandbox: `bd show` / `bd update
  op-xe1.26.26 --claim` fail opening the shared Dolt database with
  `openat LOCK: operation not permitted`; the workspace gate also points
  outside this worktree. No issue was closed and no sync was attempted.

## Pin audit: 4995c39 to 56dc9c2 (2026-11-10)

Reviewed upstream `git log` and `git diff 4995c39..56dc9c2`, with the
read-only `56dc9c2` checkout as the source for unchanged contracts. Runtime
base: arm64 integration `01b9c739`, branch `spike/s32-a2-m3tfix`. The new
full pin is `56dc9c2e62d1dacf6ca2f816aa7ccd661db53d9e`; its CONFIG witness
is the first 64 bits, `0x56dc9c2e62d1dacf`.

### Runtime contract review

| Dependency | Evidence and result |
| --- | --- |
| X1 signal-safe exit | `x86jit-core/src/vm.rs`: `ExitRequest` and `request_exit()` are unchanged. The method performs only `word.fetch_or(EXIT_REQUESTED, Ordering::Release)` through its retained `Arc<AtomicU64>`; the native 64-bit atomic compile guard remains. It neither allocates, locks, changes reference counts nor calls libc. Handles are still created/retained before signal delivery and cleared/dropped outside the handler. The new worker, cache and Real16 paths do not enter this method. Child faults still use `child::classify`. The X1 audit holds, so `build.sh` advances its literal confirmation to the full new pin; `signals.rs` still requires exact equality with `X86JIT_COMMIT`. |
| Shutdown and lifecycle adapter | `Vm::shutdown`, `SourceIds`, `set_next_source_id` and `new_vcpu_with_source_id` are unchanged. Shutdown stops submissions, cancels queued requests, joins the worker and clears completions before backend/cache/memory disposal; live vCPUs and resource-owning compiler handles still produce errors. `x86jit-cranelift/src/lib.rs::stop_worker` is unchanged. The worker now completes an active batch rather than one unit; each request keeps a completion guard, and `wait_idle` is notified after completions are published. No adapter API change is needed: retain the existing `Pinned4995c39` name and implementation, with an updated audit comment. |
| Source IDs, vCPU creation and `CpuSource` | Explicit IDs remain unique, automatic allocation never wraps, and reserving the next cursor rejects rewinds/exhaustion. `make_vcpu` still installs the VM's source/table/features and the requested source ID; the adapter restores CPUID overrides afterward. Its only constructor change is a private `ss_shadow: false` field. `state.rs`, the `CpuSource` trait (`read_tsc`, `read_random`), `TscSample` and source-sharing rules are unchanged. No saved-state layout or source mapping change is required. |
| Child API and restricted execution | `Vm::child_view`, `ChildView`, `ChildArena::new`, `child::step`, written-page reconciliation and transfer/classify code retain their APIs. `child.rs` initializes the new IR mode and refuses the new interpreter-only `SetSsShadow` op before effects. `lift_child` records the requested mode. `walk_child` uses stack-local `Cell`/shadow bookkeeping, still specializes `CHILD=true`, `STEPPED=false`, passes no trace/exit handle, and never constructs normal-path `RunningMemory`. Existing owned metadata, fixed arena budgets, code-store refusal, allocation-free stepping and parent reconciliation remain applicable. This pin does not implement the sparse child-view constructor requested above; ordinary view construction still scans mapped pages/code tags. |
| `MemConsistency::FullTso` | The interpreter ordering fix xj-0w3.6 (`287061e`), child LOCK atomics xj-ir6.24 (`34ceea8`), and ordinary child fences xj-ir6.25 (`4995c39`) are already ancestors of the old pin and remain present. `Vm::child_view` still copies consistency; `child::step` still selects ORDER=2 for FullTso on arm64. Interpreter/replay and JIT helper barriers remain tier-aware. The shared interpreter refactor carries the existing ORDER through `RunningMemory` and helper access wrappers, including x87/XSAVE stores; no ordering module or child transfer implementation changed. `c1_embed::consistency()` stays FullTso with plain HVF. This is no new claim of hardware EnTSO or complete locked-op ordering in the normal engine; the upstream documented LL/SC ordering limit remains. |
| Tier-up configuration and backend forwarding | `set_tier_up_after(Option<u32>)`, `set_tier_up_background(bool)` and `set_tier_up_region_after(Option<u32>)` retain their signatures and policy. The C1/runtime shared backends still forward requests, fetch permits and completions unchanged. Background selection in `c1_embed::configure` is sufficient to reach batching; eager/inline foreground execution still finalizes immediately. `TierUpRequest`/`TierUpFinished` retain their public fields, but `epoch` now denotes a source-publication generation, not the dispatch epoch. Runtime witness submissions use these only for unpublished internal products; the dispatcher owns ordinary cache publication. |
| Publication generation and SMC (xj-2qi, `96a49a9`) | The cache adds a page-to-unit index and byte-range invalidation. Every invalidation advances `publication_generation`, even without victims; first publication, eager regions and synchronous/background upgrades check it under the span lock. Dispatch epochs still govern vCPU predictors separately, advancing for victims, child logs or pending-fetch invalidation. Runtime code does not use `cache.epoch()` to publish units, so no embedder migration is needed. Child written logs still reconcile at page granularity. `54fad17` also ends interpreted blocks after a completed store modifies a later instruction, including through normal helper stores/aliases; compiled same-block SMC remains the upstream xj-5l1 limitation. |
| Fetch policy | The callback/verdict API, page approval and denial projection are unchanged. With a policy installed, `handle_smc` deliberately expands notifications to whole pages despite the new byte-precise cache, preserving execute revocation for disjoint code on the same page. Permit/generation checks reject stale in-flight source. Upstream adds `fetch_policy_revocation_evicts_disjoint_same_page_code`; runtime `FetchPages` continues to track in-flight queries/approvals and invalidate them on mapping changes. No callback or child fetch-policy change is needed. |

### New upstream behavior and compile adjustment

`f6f2720` retires completed self-branches even when RIP does not change.
Decision-16 and its Real16 changes add instruction-exact `run_steps`, IRQ
readiness/stops, and separate STI/SS inhibition. `a66bf3f` bounds Real16
instruction fetch at CS:FFFF, wraps sequential IP, and records decode mode
in every `IrBlock`. The Orbis runtime remains Long64 and does not call the
new Real16 entry points. Its one hand-constructed block,
`xlate/src/m3_compile.rs::Driver::submit`, now explicitly sets
`mode: CpuMode::Long64`; lifted blocks obtain mode upstream. The lifecycle
adapter needs no signature, shutdown-order or state-restoration adjustment.

`56dc9c2` (xj-2jb.1) defines up to 64 background units before finalizing each
used MXCSR module. It stops at queue exhaustion or foreground demand and
never waits to fill a batch. Saved per-unit metadata is registered at final
executable addresses before observer events/completions; foreground compiles
retain priority and immediate finalization. Resource failures retain the
existing sticky exhaustion/interpreter fallback, and shutdown cancels queued
work while finishing/joining the active batch. Runtime compiler rendezvous
and lifecycle host tests exercise these paths at the new pin.

Decision-17 (`5735b53`) is an accepted future Cranelift upgrade and owned
memory-provider/reclamation design. This pin still uses Cranelift 0.115.1,
so the runtime lockfile is unchanged. Batching may share pages for queued
small units; it neither bounds mappings/RSS nor reclaims retired code or
codemap records, and foreground units retain per-finalization page waste.
No runtime workload memory measurement or new memory bound is asserted.
The upstream synthetic measurements are not an OpenProspero result.

Pin consumers updated together: `X86JIT_COMMIT`, the runtime build default
and X1 confirmation, both S32 shell build/run defaults, A1's CONFIG check
and authored Python traces, A2's protected pin path, and the current M3t-1
pin/run instructions. Earlier dated measurements above retain their original
pin values. The ignored local `runtime/orbis-xlate/x86jit` symlink now points
to the clean read-only `56dc9c2` checkout, verified with `build.sh --link-only`.

### Host validation

All tests use `X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/56dc9c2` and
`TMPDIR=$PWD/.tmp-pin-56dc9c2.quPTZ4Rj`. Cargo also uses
`CARGO_TARGET_DIR=$TMPDIR/target`, `RUSTC_WRAPPER=` and `CARGO_BUILD_JOBS=4`;
Python uses `PYTHONDONTWRITEBYTECODE=1` and `PYTHONPATH=tests/orbis`.

- `cargo test --offline --locked --workspace --manifest-path
  runtime/orbis-xlate/Cargo.toml`: **227 passed, one ignored**, no failures
  (191 runtime, 32 C1 tools, three ABI units and one C/Rust ABI probe).
  The ignored case is the existing child-creation timing experiment. Existing
  upstream memory-symbol and runtime unused-item warnings remain.
- Python: **280 passed, three skipped**, no implementation test failures,
  across `test_s32_a1` (11 passed), `test_arm64_groups` (37 passed, three
  skipped) and `test_xlate_trace` (232 passed). The skips are the existing
  opt-in `A2_XLATE_REPLAY`, `A2_XLATE_02_REPLAY` and `A2_XLATE_03_REPLAY`
  private-capture tests. Only three A1 methods are excluded because they read
  the prohibited external FreeBSD checkout:
  `test_native_mmap_hint_fallback_depends_on_host_map_ceiling`,
  `test_arm64_admits_native_compat_protection_faults` and
  `test_kernel_adapters_on_both_architectures`.
  The authored static fixture link/lint and freestanding reaper checks run
  separately as Python host tests; no fixture is executed as target code.
  One supplemental invocation initially named a nonexistent `Environment`
  class; correcting the selector to `Construction` passed the reaper check.
- An explicit pin check confirms that `X86JIT_COMMIT` and the X1 literal
  agree, A1 accepts the new CONFIG pin, and A1 rejects the old `4995c39`
  CONFIG with `CONFIG pin/span mismatch`.
- `sh -n` for all three changed shell scripts, targeted `rustfmt --check`
  for the two changed Rust files, and `git diff --check` pass.
- Beads remains unavailable: `bd prime` reports storage unavailable and
  `bd ready` fails with `openat LOCK: operation not permitted`; its workspace
  gate also points outside this worktree. No claim/update, close or sync was
  possible. No commit, push, VM, kernel/runtime-image build, upstream edit,
  architecture/ADR edit or retail-kernel inspection was performed.

The unique temporary directory (including Cargo outputs and host-test logs)
was removed after validation. The read-only pin checkout remains clean.


## Pin audit: 56dc9c2 to bfc6930 (2026-11-10)

Reviewed the complete upstream `git diff 56dc9c2..bfc6930` from the read-only
pin checkout. Full pin: `bfc6930fc14aa49309044dd8decc82ad6476dcde`;
CONFIG prefix: `0xbfc6930fc14aa493`. This supersedes the active pin above.

X1 holds: `ExitRequest` and `request_exit()` are unchanged, retaining only
`fetch_or(EXIT_REQUESTED, Ordering::Release)` on the retained lock-free word.
There is no allocation, lock, refcount operation or libc call in that method.
The native atomic guard, signal recovery lookup, child metadata construction,
restricted child execution/transfer/classification and shutdown are unchanged.
Code-map accounting adds relaxed counters only to registration/allocation,
never lookup. Normal vCPU creation registers accounting storage; normal
interpreter scratch/refill growth updates it. The interpreter's scratch-buffer
refactor preserves zeroing and does not change the separate restricted child
walker. None of these additions enters the handler or restricted child path.
The build's per-pin X1 confirmation can therefore advance to the full hash.

`Vm::memory_stats()` and its backend/cache/memory accessors allocate nothing.
They read counters, prune expired weak vCPU registry entries in place and
briefly lock that registry and the background queue; no compiler lock is taken.
Fields are independent snapshots, not a transaction or a sum of RSS. The
reserved-code value models page-rounded cranelift-jit 0.115.1 allocations;
IR/vCPU estimates omit documented overhead, fault metadata is process-wide,
and externally backed guest RAM commitment is unknown. Runtime backend wrappers
must forward the new default trait method to avoid reporting zero backend use.

For translator memory reports, kind 20 is already M3_POLICY; ranges through 57
and CHILD_FAILURE=58 are occupied. The next free kind is XI_REPORT_MEM=59.
Its stable field IDs and precision are documented in `sce_xi.h`. This is a
normal translated-process report, with periodic syscall-path snapshots and a
final snapshot before STATS; restricted shared-VM children remain unchanged.

Review correction: every MEM field carries `c=(lifetime_token << 32) | sequence`,
with a nonzero 32-bit lifetime token and a 32-bit sequence starting at 1. Token
selection mixes native monotonic time, PID and an atomic process-wide nonce,
without allocation or a lock. Translator startup initializes the state; a
copying-fork child resets token, sequence and next-due time after libthr repair
and before translated dispatch resumes. Sequence exhaustion stops reporting
rather than wrapping. The parser groups by PID/token/sequence without CONFIG
or timestamp boundaries. The last token observed per PID in trace order selects
its latest lifetime, whose highest complete sequence is shown (null if none).
Observed field maxima include partial samples, separately per lifetime and PID.


## Pin audit: bfc6930 to bf4c8f6 (2026-11-10)

Reviewed the upstream diff in the read-only pin checkout, focusing on X1 and
restricted child reachability. Full pin: `bf4c8f61bb7918bc7ea9c7ed6651ba92579b5f76`;
CONFIG prefix: `0xbf4c8f61bb7918bc`. This supersedes the active pin above.

X1 holds. `ExitRequest::request_exit()` and its native 64-bit atomic guard are
unchanged: only `fetch_or(EXIT_REQUESTED, Ordering::Release)` on a retained
word, with no allocation, lock, reference-count operation or libc call.

The febb22f code-map change requires a new reader-lifetime argument, rather
than relying on the previous never-free policy. The host handler reaches
`jit_abi::fault::classify_with_raw_fault` -> `lookup_recovery`; fatal-site
classification also uses `contains`/`lookup_trap`/`lookup_recovery`. These readers
increment an `AtomicUsize` counter, load the immutable AVL root, copy the dense-table
transfer and `Copy` frame recipe, then decrement the counter via `ReadGuard`.
All counter/root operations are SeqCst. Readers only borrow Arc payloads:
no Arc clone/drop, OnceLock initialization, mutex, allocation, free or reclamation
is reachable. Nested readers are independently counted. Writers retain both
roots across publication and only release retired roots after observing zero
readers following publication. In the sequentially consistent order, a reader
that can see an old root has entered before that observation; a later reader
sees the new root. Interrupting a writer, including during retirement, therefore
requires no writer progress. Atomic RMWs are lock-free on the supported amd64
and arm64 hosts, but can retry when lowered to LL/SC; this is no longer the old
no-retry lookup. The existing arm64 no-outline-atomics build setting remains.
The guard finishes inside lookup before the handler redirects the saved PC.
Nonlocal jumps abandoning a lookup guard are unsupported upstream.

`lookup_fault_info` now returns an owned descriptor whose clone may allocate;
its callers are cold dispatch/replay paths after handler return, never signal
classification. `memory_stats()` now takes the code-map writer lock and may
reclaim obsolete roots/prune shared pools. Sampling remains on the ordinary
syscall/exit path, outside signals and restricted children. Invalidation does
not unregister executable ranges; explicit removal requires execution quiescence.

Restricted child view construction, step, transfer/fixup and `child::classify`
are unchanged in this range; they retain private snapshots/arena storage and
do not consult the parent code map. The changed cache pending-source tracking
is ordinary parent dispatch/invalidation work. The Cranelift 0.135.8 migration
adapts compiler APIs, trap flags and the allocation model, without adding calls
to signal or restricted child execution. The per-pin X1 confirmation may advance.

XI_REPORT_MEM retains IDs 1..19 and appends 20..29 for cache lifetime activity:
invalidation calls/victims, accepted background submissions, duplicate skips,
completions, publications, total rejections, invalidated-source rejections,
compile-failure rejections and superseded completions. These are independently
sampled counters, so concurrent samples need not satisfy the rejection sum.
Code-map bytes can now decrease after cold reclamation; reserved code follows
the 0.135.8 SystemMemoryProvider model. No workload speed or memory claim is made.


## Pin audit: bf4c8f6 to 73ed5d6 (2026-11-10)

Read-only source audit of the six commits in `bf4c8f6..73ed5d6`, with X1,
restricted child execution, provider publication and both fork forms traced
through their consumers. Full pin: `73ed5d6ef4fc68f91cdad10b1e7c1c370363d030`;
CONFIG prefix: `0x73ed5d6ef4fc68f9`. This supersedes the previous active pin.
No retail kernel or Sony binary material was consulted.

**X1 holds.** `ExitRequest::request_exit()` and its native 64-bit atomic guard
are unchanged: the retained word gets `fetch_or(EXIT_REQUESTED, Release)`;
no allocation, mutex, reference-count operation or libc call. The signal
reader path in `x86jit-core/src/codemap.rs` changes: `code_map()` first loads
an `AtomicPtr<ProcessCodeMap>` with Acquire, then uses the same SeqCst reader
counter / immutable AVL root / copied recovery recipe protocol audited above.
Published process-map containers are retained permanently. The empty initial
map is statically initialized. Readers never call `ProcessIdentity::current`,
`Once::call_once`, `getpid`, `pthread_atfork`, the writer mutex or reclamation.
`lookup_recovery`, `contains` and `lookup_trap` remain usable when a handler
interrupts a writer. The earlier lock-free atomic and normal guard-return
conditions still apply. Cold `lookup_fault_info` may allocate, after recovery
has returned from the handler. Code-map writes and memory/time snapshots are
ordinary runtime work only.

**FreeBSD provider, not the macOS arena.** `x86jit-cranelift/src/code_memory.rs`
allocates dense regions of at least 128 MiB separately per provider. It opens
`SHM_ANON` with `O_RDWR|O_CLOEXEC`, sizes the object with `ftruncate`, and maps
separate `MAP_SHARED` RW and RX views of code (read-only data gets RW/R views;
writable data gets one RW view). It closes the descriptor after mapping.
FreeBSD does not reserve the macOS process-wide 1 TiB MAP_JIT window:
`code_process_reservation_bytes` is zero. Region tails are bump allocated,
retained and not recycled on invalidation or normal backend drop in phase 2.
Overaligned mappings first own a PROT_NONE reservation and replace only that
owned span with MAP_FIXED; partial failures unmap their unpublished views.

There is no FreeBSD `pthread_jit_write_protect_np` or per-finalization
mprotect switch: W^X is per view, with simultaneous non-executable RW and
non-writable RX aliases. `with_write_access` simply invokes the writer closure.
On aarch64, publication cleans the written RW alias with CTR_EL0-sized
`dc cvau` lines and `dsb ish`, then the pinned
`wasmtime-internal-jit-icache-coherence` 48.0.8 helper invalidates RX instruction
lines with `ic ivau`, `dsb ish`, `isb`. Its FreeBSD `pipeline_flush_mt` is a
no-op; visibility on other executing threads instead comes from the new
`jit_abi::code_publication_barrier` Release generation plus fence, followed by
Acquire observation and receiver `isb` in `synchronize_instruction_stream`
at compiled entry/chain boundaries. This is instruction visibility, not a
reclamation grace period. These operations occur during compilation/entry,
never in the host signal classifier or restricted child. No new signal/fault
path allocation, provider check, lock or cache maintenance is introduced.

**Copying fork.** Every FreeBSD provider view is marked with
`minherit(address, length, 2)` (`INHERIT_NONE`); failed marking rejects and
unmaps the view. A copied vmspace therefore lacks those old code/data views.
Upstream `ProcessIdentity` combines PID with a generation incremented by an
atomic-only pthread-atfork child callback, rejecting inherited providers and
replacing inherited code-map writer state on first new registration. The
signal reader can temporarily see retained old metadata; it cannot execute
unmapped code on our path. OpenProspero's
`lifecycle/transaction.rs::copying_fork` closes/quiesces, consumes/shuts down
the engine and joins workers **before** `libthr_fork_once`, then creates a fresh
engine in both parent and repaired child before reopening dispatch. Old
compiled pointers and code-map writer locks never supply a new continuation.
The copying-child reporting lifetime is reset after libthr repair.

**Shared-VM rfork.** The FreeBSD `vm_forkproc` RFMEM branch in the read-only
`freebsd-src/sys/vm/vm_glue.c` directly retains `p1->p_vmspace`; it does not copy
the VM map and therefore does not apply inheritance removal. The parent's
RW/RX code views remain mapped in that one shared address space. Our
`XI_CTL_CHILD_CREATE` (`sce_xi_shared.c`) enters the child directly through its
prepared stack/TLS; it does not invoke libc fork or pthread-atfork callbacks.
Consequently the shared generation word is not incremented by this child.
`shared_child.rs::create_inner` retains the parent VM and constructs private
ChildView metadata, CPU, arena, slot and stacks in the parent before CREATE.
`child_entry` runs only `child::step` and raw XI controls; it never enters the
parent backend, creates a provider, checks ProcessIdentity, registers a code
map, enables time accounting, samples MEM/TIME, or drops parent engine owners.
Host child recovery uses `child::classify` against its private metadata.
The child cannot switch the shared CODE_MAP pointer to an empty child-owned
map or change the parent's provider identity. Parent teardown/copying fork is
excluded while shared-child records are live. The dense provider is compatible
with this existing restricted protocol; `with_system_memory_provider()` is
not required. Allowing general VM/JIT operations or libc fork callbacks inside
an RFMEM child would invalidate this argument and needs a separate audit.

The child source diff adds rejection of `IrOp::PortString` as Helper, keeps
its port-string execution unreachable, and copies the new pending INS state
when copying CPUs. Normal INS/OUTS now return port I/O; the translator already
stops on that exit. Local fieldwise CpuSnapshot now explicitly preserves the
new pointer-free `PortStringIn` record, with internal schema 2 / 43 saved
fields (XI_VERSION and external context layouts are unchanged). Its exhaustive
destructuring still fails compilation on another upstream state addition.
String diagnostic operation values append INS=6 and OUTS=7; restricted INS/OUTS
remain refusals. The old lift-report fixture uses CLI instead of now-supported
INS. Per-pin X1 confirmation advances on this evidence.

**Diagnostics.** MEM IDs 1..59 retain their values; 60..69 remain reserved.
IDs 70..78 report the nine new backend provider fields, 79..83 report cache
compile-failure/interpreter-only counters, and 84..87 report observer failure
totals for descriptor limit, code space, other backend, and unclassified.
Observer totals include foreground/background failures, even before cache
publication/rejection; they are not the same population as cache failure
sub-reasons. The callback only increments a fixed atomic counter, with no
allocation, logging, engine access or `wait_idle`; only API observer installation
allocates. Process lifetime reset clears these totals after worker quiescence.

TIME kind 60 emits 32 scalar fields with the MEM cadence and identical
`c=(lifetime_token<<32)|sequence`, before STATS on normal process exit. Dispatch
and exit counts remain always on; start flag `XI_START_TIME_ACCOUNTING=0x400000`
opts into detailed elapsed host timing, default off. Backend wrappers forward
both timing hooks. Timings include descheduling, outside time excludes the
outstanding interval, running totals may lag, helper/fetch samples overlap
other categories, and standalone/restricted child steps are excluded. Python
writes parallel `memory-xlate.json` and `time-xlate.json` with independent
lifetime, partial-sample, conflict and trace-loss handling. Neither summary
claims RSS, CPU time, or a workload performance improvement.

## Pin audit: 73ed5d6 to 00400e9 (2026-11-11)

Read-only audit of `73ed5d6..00400e9` in the supplied detached checkout.
Full pin: `00400e94546d6daa41606f029f235c7f0a29a020`;
CONFIG prefix: `0x00400e94546d6daa`. This supersedes the active pin above.
No retail kernel or Sony binary material was consulted.

**X1 holds.** `ExitRequest::request_exit()` and its native 64-bit atomic guard
retain the same `fetch_or(EXIT_REQUESTED, Release)` on the retained word,
without allocation, lock, reference-count operation or libc call. Upstream
00400e9 changes the REP exit test to wait for guest progress, not this method.
The signal code-map reader still performs the Acquire process-map pointer load
and SeqCst reader-counter/immutable-root protocol described above. New
shared-child admission checks occur on cold writer/owner APIs, not
`lookup_recovery`, `contains` or `lookup_trap`. Provider probing, time sampling
and the new SMC coverage bitmap remain outside the host signal classifier.
`child::classify` still uses the child's private metadata. The restricted
walker now explicitly refuses legacy IR; it does not enter legacy helpers.

**Shared-VM entry changes.** `sce_xi_shared.c` still passes `xch_entry` directly
to `cpu_set_upcall` on the prepared private stack/TLS. The only runtime entry
supplied to CREATE is `shared_child.rs::child_entry`. Its first action is now
`x86jit_core::mark_shared_address_space_child()`, before reading the packet,
publishing context or stepping. The marker obtains the PID and uses relaxed
AtomicU32 compare/exchange on a fixed 1024-slot table: no allocation, inherited
mutex, atfork registration or production TLS access. It does call the native
PID accessor, outside a signal handler. This does not change X1's separate
no-libc guarantee for `request_exit()`. Full table returns immediately through
raw CHILD_FAILURE (protocol, RIP 0, detail 4) and native exit 70, without engine
use or inherited destructors. Marks never clear; PID reuse conservatively
refuses JIT. The normal path remains restricted `child::step` plus raw XI.

The marker does not change the parent's process identity or CODE_MAP pointer.
New/inherited backends in a marked PID refuse allocation, compilation and
registration before process-owned compiler/map locks; infallible construction
is inert and compilation reports OtherBackendError. No backend is constructed
by our child. Parent-prepared ChildView/arena/CPU/slot owners and parent-side
cleanup remain unchanged. Copying fork still quiesces and rebuilds both engines
around libthr fork; it does not use this shared-address-space marker.

**Automatic code storage replaces e349390b.** At first module build, c4c87e6
probes aliases, then anonymous W^X on FreeBSD/Linux, then system storage. Both
MXCSR modules share the decision; a successful startup choice is retained and
later failures never switch providers. Under XI, `shm_open(SHM_ANON)` is refused
by XI_REFUSE_NATIVE_FD with EPERM. Anonymous W^X then probes RW commitment and
permanent RX sealing before selection. It reserves dense 128 MiB regions,
requires no descriptor and excludes its mappings from copying fork. Publication
batches discard sealed page tails; this is not the alias provider's tail packing.
Existing cache maintenance and receiver instruction synchronization remain.
Thus all runtime backend constructions now use automatic selection, preserving
the initial refusal as a diagnostic. Explicit no-fd selection is unnecessary
and would suppress that evidence. A failure of the anonymous probe can still
select system storage and must be investigated in the next VM run.

This pin has no public selected-provider accessor. MEM field 88 is derived
from the pinned automatic policy and region counters: 0 unselected/unknown,
1 Unix aliases, 2 anonymous W^X, 3 system, 4 macOS MAP_JIT. On FreeBSD/Linux,
fallback=0 plus regions means aliases, fallback=1 plus regions means anonymous,
and fallback=2 means system; on macOS fallback=0 plus regions means MAP_JIT,
and fallback=1 means system. Other/in-progress combinations report unknown.
All production backends must retain automatic selection for this derivation;
explicit provider selection would require updating it. These independently
sampled counters can transiently lag startup selection.

MEM 89 reports fallback count, 90/91 first failure operation/errno, and 92/93
last failure operation/errno. Operations retain upstream CodeMemoryFailureOp
numeric IDs (1 object create); errno is sign-extended i32, zero if unavailable.
First/last pairs come from independent snapshots and need not be transactional.
Existing IDs 1..87 are unchanged. C/Rust ABI probes cover the additions.
TIME IDs 33..35 are fetch-hit calls/samples/sample_ns; 36 is exact misses;
37/38 all-resolve approval/lift ns; 39..41 miss approval/lift/other ns. Detailed
timing remains opt-in. Hit calls and misses count resolves, excluding private
fast-cache hits/chains. Hit duration remains sampled 1-in-64; new approval,
lift and miss durations are timed on every applicable enabled operation, never
extrapolated. Approval counts only outermost FetchPages callbacks, including
unwind/denial; policy locks/waits belong to other time. Miss other also includes
bookkeeping, publication and retries, excluding foreground compile time.
These are cumulative elapsed totals, including descheduling, not averages.
MEM/TIME retain their shared lifetime/sequence and normal-process-only cadence.

**Other API changes.** Decision-18 adds pointer-free `CpuState::legacy`, now
saved/restored fieldwise (internal schema 3, 44 fields), with nondefault state
covered by the lifecycle round-trip test. External XI layouts/version do not
change. The hand-built Long64 IrBlock supplies `legacy_context: None`.
Application/Long64 remains the execution profile; reset_execution_state and
legacy entry APIs are unused. Pure stores no longer read guest memory and
cross-page stores probe before commit upstream (d017eff); no adapter API change.
SMC bitmap coverage retains the existing invalidation adapter contract.
Upstream Cargo.lock is unchanged across these pins; the runtime lockfile also
resolves unchanged and is validated with --locked. Runtime/tool scripts select
Rust 1.98.1 explicitly. Host and cross validation details are in the task handoff.

## Pin audit: 00400e9 to 979ba53 (2026-11-11)

Read-only integration audit of `00400e9..979ba53` in the supplied detached
checkout. Full pin: `979ba5381ed94098968f4a00befe0184ac644046`;
CONFIG prefix: `0x979ba5381ed94098`. This supersedes the active pin above.
No retail kernel or Sony binary material was consulted. This pin uses the
existing default Rust toolchain; there is no toolchain file or cargo version
selector. The stable sysroot may supply the installed FreeBSD standard library
when the default sysroot lacks it.

**Re-pin to the public commit (2026-11-23).** x86jit was published on GitHub with a rewritten
history, so 979ba53 is not fetchable there. The pin is now
`49de8067b1bac56fd2aa581a5a8bb762a58049de`, whose tree
(`bd5fd0a43f9d1e1771af53ae391b5f3ec464f622`) is identical to 979ba53's. This audit therefore
applies to it unchanged. Only the CONFIG prefix changes, to `0x49de8067b1bac56f`.

**X1 holds.** Rechecked upstream `vm.rs::ExitRequest::request_exit`, the
`codemap.rs` signal readers, `jit_abi/fault.rs` classifier, child transfer
classifier and the new child store/marker call paths. `request_exit` remains
one retained-word `fetch_or(EXIT_REQUESTED, Release)`, guarded by native 64-bit
atomic support. It allocates nothing, takes no lock, changes no reference count
and calls no libc. Clone/drop stay outside the handler. Code-map readers still
load the retained process map with Acquire, enter/leave through SeqCst reader
counts and walk immutable roots; recovery copies a recipe without cloning an
Arc. New PID/generation admission checks and atfork initialization are confined
to cold writer/owner paths, absent from `lookup_recovery`, `lookup_trap`,
`contains` and fault classification. The new copying-fork child callback only
increments the fork-generation atomic. ChildView construction initializes
atfork tracking in the ordinary parent before native CREATE.

Child signals still call `child::classify`, which matches immutable linked
transfer text and updates only the arena recovery record and saved registers.
The transfer classifier is unchanged by this pin. It never journals or drains
SMC from the handler. After a transfer returns from recovery, ordinary child
stepping journals only the committed prefix, including a failed crossing store.
The decision-19 child bridge uses preallocated atomic bitmap `fetch_or`, a
SeqCst fence per committed store transfer, and relaxed live-tag loads. An
applicable notification uses only a Release dirty flag, another SeqCst fence,
nonblocking `OnceLock::get` and atomic updates on already published nodes. No
mutex, allocation, weak-owner upgrade, Arc clone/drop, callback or libc call
occurs in that child path. Arm64 builds retain `-outline-atomics` and
`-mno-outline-atomics` so atomic instructions do not enter lazy dispatch helpers.
Construction, journal registration/draining, source barriers, alias maintenance
and ChildView destruction can lock/allocate and remain ordinary parent work.
The child never calls the parent's ordinary `Memory::note_write` notifier.

**Supervisor decision: preserve sparse child-view semantics.** The child view
continues to come from `snapshot_with`'s separate, sparse metadata Vm, with the
same native mapping/fetch snapshot and seeded CodeStore refusal tags. Its
live-tag bitmap, journals and dispatch bridge belong to that metadata Vm.
They do not notify the running parent. The running parent still learns child
writes only after native detach through `reconcile` and
`parent_vm.invalidate_written_pages(&packet.arena)`. Thus child stores into
pages the running parent translates while the child is live can leave stale
parent translations executable until detach, as before 979ba53. This pin makes
no live parent coherence claim. Upstream support for a sparse view bound to
the running parent's bridge is tracked in **op-xe1.26.33**; using the running
parent's broad identity mappings for ChildView would lose sparsity and is not
an acceptable substitute. The earlier handoff's proposed before-detach live
parent visibility test belongs to that follow-up, not acceptance of this pin.

Decision-19's otherwise unused metadata machinery is harmless here. Each
metadata Vm owns one view. `ChildWrites::new` allocates, in the parent, one
atomic bit per snapshotted RAM page (rounded to 64-bit words separately per
region), excluding holes/traps; repeated stores only set those fixed bits.
There is no growing per-store queue. No vCPU is ever created on the metadata
Vm, so `dispatch_words` and the append-only ChildDispatch node list are empty
for its entire lifetime. There is no registration churn or accumulating node
history. Snapshot mappings/tags/aliases stay fixed while the child runs, so
normal data stores do not reach notification's second fence or a node walk.
The added per-store journal operations, bounded region search and single
SeqCst fence are acceptable for this restricted interpreter path; this is a
bounded overhead acceptance, not a guest performance claim. There is no public
committed-store counter in this pin; `written_pages` counts distinct pages,
not transfers. A separate authored host probe counts one successful store per
step without adding instrumentation to the child (results in the task handoff).
On detach Record first drops Packet (and its ChildView); `release_child_view`
removes its weak journal registration and decrements alias live_children.
The view then frees its journal Arc and owned snapshots. Only afterwards are
the metadata Vm and mappings dropped. Metadata has no alias registrations or
retired dispatch nodes to retain. No bridge owner cycle or view-drop leak is
introduced, including on CREATE failure. Its locks/destructors never run in
the child or a signal handler.

**Marker retirement, op-xe1.26.32.** Upstream 979ba53 keys markers by PID plus
copying-fork generation, with versioned atomic slots. Child entry still marks
before accessing Packet or executing any engine work; no allocation, TLS,
atfork registration or inherited mutex is used in production marking. The
native PID accessor runs outside signal handling. Parent `reconcile` retires
only when XI_CTL_CHILD_POLL succeeds with exactly 1, after removing the record
and final arena invalidation, before dropping Packet/view/arena/metadata/stacks.
Retired increments MEM 97; NotFound increments MEM 98 and cleanup proceeds.
A child killed before marking can legitimately produce NotFound. No retirement
occurs on CREATE failure, a child completion flag, POLL error, value 0 (including
failed exec), or any unexpected value.

Proof: `sce_xi_shared.c::xi_child_poll` checks the process under pfind_any's
process lock and returns 1 only for an absent PID, zombie, or different actual
p_vmspace. Such a child can no longer mark or use the old shared view. RECORDS
serializes every reconciliation and removes the owner once. CREATE reconciles
old records under the same registry and creation exclusion before creating a
new shared child, so an old owner cannot retire a newly created child's marker.
The test seam substitutes only native poll, retire operation and mapping owners
in the actual reconciliation function. It verifies pending/error/unexpected
polls retain ownership without touching the arena or retiring; detach performs
real final dirty-page invalidation and cache eviction before one retirement
call and owner drop;
subsequent service does nothing. Both outcomes update separate local counters
and safely release owners. Production retirement stays outside all signal and
restricted-child entry paths even though upstream labels the API signal safe.

**Source publication and reports.** 32c1c67 replaces the first-code-tag race
with temporary source ownership, barrier and validation before publication.
FreeBSD uses native membarrier syscall 584, PRIVATE_EXPEDITED and its registration
command; XI native decoding permits this call. Process mode is fixed at memory
construction. Unsupported/failed probing selects Degraded before execution;
a later flush failure refuses publication rather than changing modes under
running writers. The process barrier does not include a separate RFMEM child,
which is why its store fences remain necessary. 1fa20da propagates committed
prefixes of failed crossing writes into SMC notification. 086b6fa serializes
watch/unwatch and scan-list changes under the existing registration mutex;
child stepping does not call that registration path.

XI_REPORT_MEM appends 94 SOURCE_BARRIER_MODE (explicit match: 0 Process,
1 Degraded), 95 SOURCE_BARRIER_FAILURES, 96 SOURCE_BARRIER_LAST_ERRNO
(None=0, otherwise sign-extended i32), 97 SHARED_CHILD_RETIREMENTS and
98 SHARED_CHILD_RETIRE_NOT_FOUND. Existing MEM 1..93 and TIME 1..41 are unchanged.
The source-barrier values describe the running Vm, not the metadata Vm;
retirement counters are process lifetime totals reset with MEM on startup or
copying-fork repair. Python decodes the signed errno and prints mode, failures,
errno and both retirement totals. Expected under XI: Process=0, failures=0,
errno=0. Host macOS uses Degraded and ENOTSUP; host success does not establish
FreeBSD runtime mode. MEM/TIME share their existing cadence and identity.

**Other commits/API changes.** a93b157's descriptor-table/control-register
operations are selected only for legacy real execution; fef95c4's Real16 FPU
selection/EM gate is inactive for Application Long64. CpuState nevertheless
adds `fpu_model` and `fpu_emulation`, so the exhaustive fieldwise lifecycle
snapshot now saves/restores both (internal schema 4, 46 fields), with a
nondefault round-trip test. XI ABI layouts/version stay unchanged. 84db1b8
updates Intel oracle provenance only; 03dc077 changes the upstream Unicorn
comparison guard only. Neither adds an embedder runtime path. No upstream
source edits or environment/test-hooks features are enabled by the runtime.
The runtime lockfile remains unchanged and locked builds verify resolution.
## Resolution of the mini-syscore child failure (2026-11-10)

The FS-base theory above was wrong. Boot probes 07-15 on `spike/s32-arm64`
narrowed it down with REPORT58 history fields and a descendant syscall trace,
compared with the native amd64 discovery trace of the same child:

- The original child clears its own FS base on purpose (its first call is
  sysarch SET_FSBASE with 0, natively too) and touches TLS only on its error
  path.
- The first rfork child (the SceSysAvControl spawn) ran exactly the native
  sequence, pulled the parent's socketpair ends with rdup, and then failed
  execve of `/SceSysAvControl.elf` with ENOEXEC: arm64 refuses Sony images that
  no exec_manifest row names, because there is no native x86 to fall back to.
  SysCore then took its error path and spawned a second child with fd -1, whose
  rdup failed and whose errno path read TLS with FS 0.
- Fix: `debug.sce_xlate.exec_translate_all` (default 0, set by the boot probe
  and S24 on arm64) translates every Sony image without a manifest row
  (`dce086a6`). With it, mini-syscore, SceSysAvControl and SceSysCore run.

Larger parents then hit the child VM snapshot limits (W+X mappings, page cap),
fixed in `0b8c1e6a`: the child reuses the parent's fetch tags and derives fetch
permission from the mapping table. SysCore spawns Audiod, GnmCompositor,
fs_cleaner and ShellCore through this path on arm64.
