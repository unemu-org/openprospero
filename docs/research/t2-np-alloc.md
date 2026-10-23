# T2 — NP global allocator: early client-start unwind, not a measured budget shortage

2026-10-23; op-mol.42; PS4 11.00; worktree `t2/np-alloc`, base
`6cb8a342237622c8204b6641d6ede68a190224c7`. Read
[r42](t2-diag-r42.md) first. **READ** means our source, pinned orbdata or
Sony userspace; **MEASURED** means an existing capture/fixture;
**INFERRED** combines those sources; **OPEN** needs further evidence.
Firmware behavior below is described in our own words.

**Disposition: STOP before a kernel/policy fix.** The supervisor-authorized
focused VM follow-up below confirms creation and destruction of the heap,
including the live mspace handle and state transition [N9]. The original
explicit caller requests mode 1, whereas libkernel's dependency-init loop
passes zero size/null arguments [N10]. No wrong memory syscall answer or
measured budget correction is established. A generic startup/lifecycle
contract must be established before choosing the repair; N2–N8 retain the
initial research and its evidence limits.

The subsequent **retail-title run 3** control is summarized in N33 and
[startup N29–N32](t2-dynlib-startup.md). Its heap survives while the
same-binary VM title has already cleaned it up. The retail title starts
with a live ShellCore/SceNpMgrIpc server, so it cannot establish ShellCore's
own boot-time availability or first mode. Its narrower 659 visibility is
a separate measured defect: original startup consumes 592, not 659. The
generic visibility predicate is still unmeasured; no kernel/policy fix is
made from that control alone.

## Evidence scope and identities

R40/R41/R42 mean `~/src/orbkit-dev/obj/s24/runs/r40-vnet/`,
`r41-regmgr/`, `r42-ipmi3/`. Trace references are physical line numbers
and millisecond timestamps. H/C/M/L/K mean `SceShellCore.elf`,
`libSceNpCommon.sprx`, `libSceNpManager.sprx`, `libSceLibcInternal.sprx`,
`libkernel_sys.sprx`. Firmware addresses are image-relative ELF VAs.

**[N1, READ]** Only userspace files under
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/system/` were inspected. SHA-256:

| Image | SHA-256 |
|---|---|
| H | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` (r42 identity) |
| C | `e287986bcbd019553f913215d8ffb1f5bc05b2113e5c6326ac688745a4b509f3` |
| M | `b2eff127986028f9eb284f046ac0183dff5d8f6e5cdb6ef8316bd850cbd79cb7` |
| L | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |
| K | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

Orbdata was accessed with `git show` at `contracts/orbdata.lock`'s
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`. Navigation anchors are
`external/ps4libdoc/known-names.json#names`: `jGF+MaB4b-M`
(`sceNpArchInit`), `UskWpVWxSvg` (`sceNpArchTerm`), `P4YpPziLBd4`
(`sceNpGlobalHeapGetAllocatorExPtr`), and the corresponding symbol rows in
`external/ps4libdoc/system/common/lib/libSceNpCommon.sprx.json#libraries`.
Import provenance is in
`measured/ps4/images/libSceNpCommon.sprx/kernel.json#kernel.imports` and
the corresponding M/L datasets. These establish identities, not runtime
allocation results. The owner's supplied CXML/NP result table names
`0x80550005` **RESULT_ERROR_CANT_ALLOC**; C's actual failure-word setup
and propagation independently establish its meaning on this path.

## Allocator creation, backing and null conditions

**[N2, READ]** The global allocator is a libc mspace over a **512 KiB
process-owned flexible mapping**, not a fixed static byte arena or dmem:

| Location | Behavior |
|---|---|
| C+0x5e10, +0x5e7b/+0x5e80 | The cold `sceNpArchInit` path requests `0x80000` bytes from C+0x66b0. It does not compute this from a budget/memory-size query. |
| C+0x66b0…+0x671e | Rounds to 16 KiB (already aligned), records the size, maps named flexible memory with CPU RW and flags zero, then initializes a heap from the returned base and full mapped length. The name is `SceNpGlobalHeap`. |
| C+0x60d0…+0x60f5 | `sceNpHeapInit` passes name, base, length and option zero to `sceLibcMspaceCreate`. It stores a nonnull handle; a null create returns `0x8055800a`. Mapping/create errors propagate to architecture-init's caller. |
| K+0x18e30 → +0x17eb0, +0x17f36…+0x17f96 | The named-flexible wrapper calls anonymous mmap, then mname (588). With a zero initial base and the relocated C caller, the mmap hint is `0x880000000`, length `0x80000`, prot 3, flags `0x1000`, fd −1, offset zero. The returned base can differ from the hint. No budget, dmem or virtual-query operation occurs in this wrapper. |
| L+0x2f390 → +0x30290, +0x3049a onward | Creates allocator metadata inside the supplied range and initializes its free space and mutex. This is not a second 512 KiB allocation. Option zero does not enable the growth option tested at L+0x3060f and +0x2c80e; this mspace uses its supplied arena. |
| C+0x67e0…+0x6829; +0x6640 → +0x6310 | The extended allocator carries callback/context pointers and failure word `0x80550005`. Its context selects the global mspace handle at C+0x480c8. A zero handle returns null immediately; a live handle delegates to `sceLibcMspaceMalloc`. |
| H+0x831a28/+0x831a30; C+0x170b0…+0x170e2 | The cache requests a 0x30-byte object; NP adds a 0x10-byte header, giving a **0x40-byte mspace request**. The null branch returns the allocator's failure word. Only success reaches the cache mutex and title-data lookup. |

A live mspace can return null without a failing syscall: insufficient
contiguous free space in its fixed arena (L+0x2c653…+0x2c82f), an invalid
allocator integrity marker (L+0x2b344…+0x2b35c → +0x2cc6e), or an
unrepresentable request. The observed request is small; its arithmetic
does not overflow. Neither free-space statistics nor the integrity marker
were captured. The NP callback also returns null without entering libc
when the global handle is zero. No conclusion of physical-memory shortage
follows from this result alone.

## The earlier failure that can remove the heap

**[N3, MEASURED]** R42 records this sequence on ShellCore's main thread
100154, PID 1381:

| trace.txt line / ms | Event |
|---|---|
| 1890 / 8704 | `SceNpGlobalHeap` named object created successfully. |
| 1891–1896 / 8704–8706 | `SceNpMgrPRX` and the manager IPC client's synchronization objects appear. |
| 1897–1902 / 8706–8707 | Client 9 is created for **SceNpMgrIpc**; connect **0x400** returns **ESRCH/3**, transport −1, result32 −1. |
| 1914–1918 / 8709 | Disconnect **0x310** returns **ENOTCONN/57**, then client destruction **op 3** succeeds. |
| 3600–3605 / 9166–9167 | Only now is the original **SceNpMgrIpc server** created, returning KID 38. |
| 3641 / 9173 | The later VSH manager-start path creates `SceNpManagerVshPrx`. |
| terminal.txt:104–105 | Title-cache initialization returns `0x80550005`; PsnCore fails. |

There is only one `SceNpGlobalHeap` creation record. A named object alone
does not prove that the associated heap remains live.

**[N4, READ + N3, high-confidence inference]** The earlier connect is not
an unrelated errno adjacent to the later allocation. Its userspace unwind
can be followed all the way to this allocator:

1. M+0x27060 is the module-start body. It accepts an optional mode word;
   **mode 1 skips its ordinary client-start path**. Otherwise +0x270a1
   invokes M+0x1b4d0. That path checks `sceNpArchInit` at +0x1b5a8 and
   creates a separate 64 KiB `SceNpMgrPRX` heap before entering IPC setup.
2. M+0xd610 creates a separate 32 KiB IPC heap and client synchronization;
   +0xd6d1 calls +0xd420. That helper creates **SceNpMgrIpc**, invokes the
   default connect at +0xd4f1, and checks its transport and server results.
   A negative result takes +0xd54b → +0xd579: disconnect, destroy, free,
   then return the original failure. This matches N3's client-9 sequence.
3. M+0xd6d8 → +0xd7b6 unwinds IPC and returns the failure to
   +0x1b5e9/+0x1b78e. The resulting cleanup reaches
   **M+0x1b9f2 → `sceNpArchTerm`**. C+0x5eb0 decrements its state word;
   an old value at most one reaches +0x6760. That destroys and clears the
   mspace handle (C+0x6100), unmaps its flexible backing, and clears the
   stored mapping base.
4. A subtle state transition matters: C+0x480ac starts in zero-filled
   BSS. The **cold successful** initializer path +0x5e7b…+0x5e89 returns
   without increasing that word; its nonzero fast path +0x5e2b…+0x5e39
   increases it and returns success without checking the heap. Thus the
   sequence **cold init → term → init** predicts state **0 → −1 → 0**,
   with the last init returning success while the mspace handle stays zero.
   These are READ-derived predicted values, not VM snapshots or a claim
   that retail normally executes this sequence.
5. H+0x68b8fa checks `sceNpArchInit`, then much later obtains the allocator
   at +0x68bec5. **`sceNpManagerPrxStartVsh` (M+0x1c2e0)** does not call
   `sceNpArchInit`; it uses the supplied VSH state/allocator. Its success
   therefore cannot repair a missing C global heap. C's zero-handle
   callback explains the later null without exhaustion or a new mmap.

The two images importing architecture init/term among the 60 recorded
ShellCore module-map paths are H and M (READ relocation census). Dynamic
lookup, indirect calls and corruption cannot be excluded by that census.
R42 does not record the init/term calls, state word, handle, or malloc
return. At the initial research handoff, N4 was a specific, testable
inference. The early arguments and why startup proceeds after its failed
ordinary client path were OPEN; N10/N11 below resolve those questions.

## r40/r41 comparison and syscall visibility

**[N5, MEASURED + READ]** Longer elapsed lifetime did not exercise the
later title-cache allocation:

| Capture | Same early heap/client path | Later barrier |
|---|---|---|
| R40 | Heap creation :8176 / 95170; client-9 connect ESRCH :8186–8188 / 95177–95178; disconnect ENOTCONN and destruction :8200–8204 / 95182–95183. | `sceNpWebApi2ServiceInit` fails (`terminal.txt:224–225`), before manager-VSH start and title cache. No SceNpMgrIpc server-create record. |
| R41 | Heap :1858 / 8596; connect ESRCH :1868–1870 / 8600; disconnect/destruction :1882–1886 / 8601–8602. Server publication :3560 / 9084. | Manager-VSH start fails at its simple synchronous request (`terminal.txt:102–105`), before title cache. |
| R42 | N3. Server publication follows the failed initial client by about 459 ms. | The real simple synchronous replies pass, exposing the previously unreached cache allocation. |

Whole-ShellCore mmap/munmap/mname counts are **374/22/431** (R40
:17399/:17317/:17400), **273/14/268** (R41 :5452/:5360/:5451), and
**314/43/308** (R42 :5851/:5806/:5850). These counts do not identify which
range was unmapped or its size. All three failure traces have **no
ShellCore mmap failure record**. The captured `iso/guest.sh` reports errno
returns and selected calls, not successful mmap/mname/munmap arguments or
return addresses. Exact successful mapping bases, sizes and unmap times
therefore cannot honestly be extracted from these captures. N2's 512 KiB
request is READ, with successful initial creation strongly supported by
the mandatory checks and subsequent `SceNpMgrPRX` creation, not a printed
`mmap = address` measurement.

No ShellCore budget-table (570), virtual-query (572/674), mlock-availability
lookup, or madvise call is recorded/counted in these captures. The three
`orbis_budget_get_ptype` calls per image are process classification (610),
not table/available-memory answers. R40's later budget-getid at
:15624–15625 / 107433 is beyond its failed PsnCore prefix. The dmem opens
in R42 :2050–2052 / 8747 occur **after** N3's failed initial NP client;
`vm.ps4dev.trcmem_total` ENOENT at :2047–2049 belongs to that later path.
Neither it nor the later #616/#627 failures explains the earlier unwind.

## Kernel and measurement cross-check

**[N6, READ + existing MEASURED fixtures]** The memory/budget implementation
was compared with R42's image commit `14e7255`: `sce_vm.c`, `sce_budget.c`
and `runtime/policies/budgets.toml` are byte-identical to this worktree.

| Surface | Current answer and implication |
|---|---|
| 477 / `sce_vm.c:75–123, 303–437` | Sony `0x1000` becomes native anonymous/private memory; chosen placement has at least 16 KiB alignment. Length `0x80000`, CPU RW, fd −1 and offset zero pass validation and delegate to `kern_mmap`. No flexible-budget enforcement rejects this request. The adapter has no NP-specific allocation path. |
| 588 / `sce_vm.c` | Range naming records metadata; no allocation-limit answer is returned. N3 establishes successful later allocator setup, not every 588 result. |
| `sce_budget.c:251–283`, `runtime/policies/budgets.toml` | Reporting-only tables. Budget 0's measured kind-1 limit is `0x1a800000` (424 MiB), kind-3 `0x30000000` (768 MiB). Every row is checked against `tests/experiments/t2_budget.expected`. Resource meanings remain partly unestablished; neither number sets C's 512 KiB arena. |
| Flexible-size sysctls | `vm.budgets.mlock_total/mlock_avail` have no personality implementation in `sce_sysctl.c`; ordinary native fallback applies. No failure or consumer of them is present on N2's path. Supplying those nodes is separate work, not an evidenced cache-allocation fix. |
| Other size/query paths | `hw.pagesize` returns 16384; dmem sizes come from the device policy. `vm.ps4dev.trcmem_*` explicitly returns ENOENT; 572/674 remain unimplemented. N2 does not use them. |
| IPMI 0x400 / `sce_ipmi.c:729–770` | A default zero-timeout discovery of an absent server returns ESRCH. This agrees with the public absent-endpoint result measured in the IPMI work. N3 has no server to accept the request. It does **not** justify changing ESRCH into success or waiting indefinitely. |

Chapter [05](../architecture/05-memory.md)'s old **448 MiB** flexible
budget assumption is not the current reporting-table measurement.
`tests/experiments/s02_budget.expected` reports configured **768 MiB**,
available **754 MiB**, and unchanged availability while mapping through
1024 MiB in that probe's context. The newer T2 system-budget fixture has
the different table values above. Neither fixture measures the live NP
mspace or proves a universal per-process flexible cap. Do not reconcile
these by inventing a new budget value. Chapter
[06](../architecture/06-processes-threads.md)'s named-object/umtx facilities
do not own C's userland heap-state word or synthesize a libc mspace.

**[N7, conclusion and limits]** The evidence identifies a likely **missing
allocator lifetime prerequisite**, rather than a wrong measured memory
answer: after early NP-client failure, a later success return need not mean
a live global heap. The exact kernel-visible startup answer responsible
for selecting that early client mode has **not** been identified. Existing
source delegates module initialization to libkernel's userspace loader
(`sce_dynlib_sys.c:8–13`); 608/649 expose init procedures. It would be
premature to change those fields, process flags, or startup ordering
without following their consumers. The absent-server ESRCH itself matches
the current measured discovery contract.

## Decision, next evidence and acceptance

**[N8, initial proposed work]** Confirm N4 in a focused VM before selecting
a repair (subsequently authorized and undertaken in N9 onward).
No console measurement is needed for this
first discrimination. Record only bounded scalar state and allocator
statistics, and retain module-map identities for address normalization:

1. At C+0x5e10 entry/return and +0x5eb0 entry/return, record caller, TID,
   C+0x480ac, global size +0x480b0, base +0x480c0, handle +0x480c8 and
   return value. At M+0x27060 record the argument size, optional mode word
   and return; at M+0x1b9f2 record the call stack.
2. Record **successful and failed** ShellCore 477/73/588/75, 570/610,
   572/674 and memory sysctls, with all arguments, full-width addresses,
   separate errno/results and caller stack. Associate the `SceNpGlobalHeap`
   mname with its mapping/unmapping. Keep the early client-9 publication,
   connect and cleanup records.
3. At C+0x6310 for the cache's 0x40 request, capture the handle and result.
   If zero, verify the callback never enters libc. If nonzero, inspect
   bounded mspace statistics/free space and its integrity marker; obtain
   statistics outside the allocator lock without reentrant malloc calls.
   Check mapping lifetime and actual import/provider identity as well.

Options following that evidence:

| Option | Decision needed |
|---|---|
| **Recommended: repair generic module-start mode/ordering if N4 is confirmed.** Follow the original libkernel/Sysmodule/ShellCore initialization arguments and state. M's READ mode-1 branch demonstrates that an alternate startup exists; it does not establish that mode 1 should be forced for ShellCore. | New or corrected loader lifecycle behavior needs a defined contract and tests. No per-binary skip, patched Sony state, or hardcoded allocator replacement. |
| Restore an earlier genuine NP server if its publication is required by the original boot sequence. | Establish the responsible original producer and order. Returning a fake connect success, or waiting on this main thread for a server it publishes later, is not a repair. |
| Investigate mspace exhaustion/corruption if the live-handle observation contradicts N4. | Obtain allocation/free history and statistics first. A larger budget cannot resize a fixed userspace arena. Any new limit needs measurement. |

Acceptance for a subsequent fix: an original live NP global mspace reaches
the cache's 0x40 allocation; `SceNpTitleDatCache` initializes, PsnCore
advances, and the partial-init mutex assertion is rechecked. Preserve the
measured absent-endpoint error, resource isolation, and real server replies.

**Architecture amendment:** none is applied or justified yet. If a generic
loader lifecycle repair is selected, proposed text for review is:

> The kernel supplies module metadata and preserves the evidenced startup
> state needed by libkernel; userspace retains responsibility for module
> initialization and termination. A failed module start must not be made
> successful by fabricating a heap or service response. The selected
> initialization-mode/order contract and its evidence must accompany the
> implementation and guest regression test.

This is a proposed constraint, not a claim to have established the missing
state field or the correct retail startup order. No architecture or ADR
file was edited.

## Focused VM follow-up (supervisor-authorized)

**[N9, MEASURED VM]** Follow-up captures are under
`/private/tmp/op-np-alloc/vm*/`, outside the repository. They booted the
existing `obj/s24/image/openprospero.qcow2` (source stamp **14e7255**,
the r42 image) in QEMU snapshot mode, eight CPUs, 4 GiB, original SysCore
and original AV with a three-second lead, isolated Sony VNET. No kernel or
firmware image was rebuilt or changed. The temporary ISO adds tracing and
debugger control only; all guest writes are discarded at shutdown.

The usable reduced trace in **vm2**, ShellCore PID **1405**, confirms the
previously inferred backing and lifetime. References below are physical
lines in `vm2/trace.txt`; timestamps are that trace's milliseconds:

| Lines / ms | Measured state or operation |
|---|---|
| 75–81 / 11714 | Anonymous mmap requests `0x80000`, prot 3, flags `0x1000`, fd −1, offset zero and succeeds. The following successful mname identifies **SceNpGlobalHeap** at **0x8805f4000**, length **0x80000**. |
| 82–89 / 11715 | The next mapping's state snapshot has word **0**, backing **0x8805f4000**, live mspace handle **0x8805f4020**. A separate 64 KiB mapping is named SceNpMgrPRX. |
| 90–96 / 11715 | A separate 32 KiB SceNpMgrIpcClient mapping is created successfully. |
| 97–104 / 11717–11721 | Client 9 creation succeeds; connect 0x400 fails ESRCH/3; disconnect 0x310 fails ENOTCONN/57; destruction succeeds. |
| 105–109 / 11722–11723 | The 32 KiB and 64 KiB supporting heaps are unmapped successfully. Global state remains word 0, with the live global mspace still present. |
| 110–115 / 11723–11724 | Unmap of **0x8805f4000 / 0x80000** succeeds. At entry the state word is already **0xffffffff**, backing is still present and the mspace handle is **zero**; the next snapshot has backing and handle both zero. |
| 367–371 | The later explicit Sysmodule load of libSceNpManager is reached. This is after destruction, not evidence of another mspace creation. |
| 1768–1774 / 12094 | Later snapshots have word **0**, backing zero and handle zero. There is no second SceNpGlobalHeap mname. |

The `VM ... OUT` formatter in this trace used the provider's declared
32-bit `arg0`, so its mmap address print is truncated/sign-extended. **Do
not use that column as a full-width returned VA.** The subsequent mname
arguments and direct 64-bit backing/handle snapshots establish the full
addresses above. Errors and success are separately recorded. No allocation
statistics are needed to establish this destruction; the fixed arena is
absent afterward.

**[N10, READ: the original explicit caller]** ShellCore does supply a
deliberate mode argument:

- H+0x609e3f…+0x609e59 sets argument size **4**, points to a word **1**,
  and calls `sceSysmoduleLoadModuleInternalWithArg` for **0x8000000d**.
  This is not one of H's direct `sceKernelLoadStartModule` calls.
- libSceSysmodule's row for that internal ID is at +0x10d90 (table
  +0x107d0, row 23), naming **libSceNpManager**. The dependency list
  loads Net/Rtc/NetCtl/Ssl2/Http/NpCommon first; +0x1180…+0x118c forwards
  the caller's arguments to the final manager load. +0x1630…+0x1697
  preserves nonzero argument size and pointer into
  `sceKernelLoadStartModuleForSysmodule`.
- K+0x2b01b…+0x2b023, the startup dependency-init loop, explicitly supplies
  **zero size and null pointer**. K+0x2c7c1…+0x2c7d5, the later load's
  already-known-object branch, only raises the userspace reference count
  and returns; it does not call the module initializer with the later
  argument. K+0x2cc83…+0x2cc89 is the separate branch that actually forwards
  saved arguments to an initializer for a newly tracked object. The
  startup loop does not check its initializer's result: +0x2b025…+0x2b031
  marks the object initialized after returning. This explains both continued
  startup after the early failure and suppression of the later start.
- M+0x27060…+0x270a1 reads the optional mode word, initializes its global
  mutex and skips ordinary NP-client startup when the mode equals **1**.
  With null arguments, its initially zero-filled mode word remains **0**.

The additional inspected userspace image is libSceSysmodule.sprx, SHA-256
`43c456e00b59b2bd1303023cbcb463f50c0647854b4837468f8fc6c290b55c23`.
Its identities use the same pinned orbdata symbol catalog and measured
import dataset as N1. These READ facts establish what the explicit caller
wants; they do not establish which modules retail 599/592 make visible to
the startup loop or the lifetime state that should accompany them.

**[N11, MEASURED VM + READ normalization]** The successful debugger
attachment in **vm5**, ShellCore PID **1474**, records the actual call
arguments and state. References are physical lines in `vm5/npdebug.txt`.
K/C/M bases match N1/R42; H's runtime load bias is **0x400000**. Debugger
backtraces at function entry/return can omit the immediate frame because
the anonymous Sony text has no registered debugger unwind information;
the ancestor PCs below are observed, not a claim of complete unwinding.

| Debug lines | Observation |
|---|---|
| 51–69 | M+0x27060 is entered with **rdi = 0, rsi = 0**. The optional argument is absent; mode 0 follows from M's zero-filled mode word and its READ control flow. An ancestor return is K+0x2a9ec. |
| 74–115 | C architecture init enters with state word zero and no handle; it returns **rax = 0**, state still zero, size **0x80000**, backing **0x8805f4000**, handle **0x8805f4020**. Observed ancestor returns include **M+0x270a6**, **K+0x2b025**, **K+0x2a9ec**. K+0x2b025 is the return from the zero-argument dependency-init call in N10. This identifies the early caller as libkernel's startup loop, rather than the later H/Sysmodule request. |
| 120–162 | Architecture termination enters with word zero and the live handle. Heap destruction enters with word **0xffffffff**; the observed return **M+0x1b9f7** identifies the client-start failure cleanup derived in N4. |
| 167–186 | Destruction returns with word **0xffffffff**, backing **zero**, handle **zero**. |
| 191–208 | On thread **SceShellCoreModu**, H+0x609e59 has **rdi = 0x8000000d**, **rsi = 4**, **rdx = 0x7fffffbf3f98**; that pointer contains **1**. The global heap is already absent and the word remains −1. Thus the original explicit mode-1 request is also observed, not just READ. There is no second M+0x27060 hit in this capture. |
| 213–252 | On **SceShellCoreMain**, later C architecture init enters with word −1 and no backing/handle. It returns **rax = 0**, word **0**, with backing/handle still zero. H ancestor PCs +0x6088aa and +0x62419f place this within its initializer loop. |

This directly confirms N4's **init → failed client start → term → later
successful init without a heap** sequence. It also distinguishes caller
arguments from a kernel-generated value: **libkernel itself supplies the
initial zero/null arguments**, and H itself supplies the later mode 1.
The 594 syscall carries path/flags/handle-output/zero, not those userspace
initializer arguments. Injecting a mode through 594 would invent an ABI.

The vm5 debugger stops substantially perturb scheduling. Its 60-second
guest wait/90-second debugger bound ended before the cache breakpoint;
it establishes the startup/lifetime facts above, not the cache malloc
return or a boot-timing improvement. The separately bounded cache probes
are reported below; a malloc result must not be extrapolated from this
debugger log.

**[N12, OPEN: exact cache allocation capture]** The focused runs did not
complete the requested before/after capture of the cache's 0x40-byte
callback request. vm7/vm8 placed both cache call-site and conditional C
allocator breakpoints; vm8 reached its 300-second observation bound without
a cache hit. vm9's script removed the conditional allocator probes and
requested only H+0x831a30/+0x831a35, but attachment failed with a debugger
handshake timeout before installing them. Its 300-second observation
therefore contributes no allocation evidence. These attempts do not show
that the cache succeeded or that a live mspace rejected the request.
Debugger attachment and stops change scheduling substantially.
No allocator function was called by the debugger to manufacture a result.

N9/N11 directly establish the missing heap after the later successful
architecture init. N2's READ null-handle callback and r42's recorded cache
error connect that state to the predicted null allocation, but **the
cache's handle/result pair and absence of entry into libc were not jointly
measured in a focused run**. Keep this distinction in any acceptance claim.
There is no measured mspace-exhaustion counterexample and no justification
for changing a budget. The full cache/PsnCore acceptance remains pending.

**[N13, decision: STOP before implementation]** The focused work establishes
the original explicit **mode 1** request and the destructive **mode 0**
startup path. It does **not** establish a replacement kernel value or a
complete generic activation/order contract. In particular, the zero/null
arguments are instructions in original libkernel, not values supplied by
our syscall adapter. Original libkernel then marks the object initialized
without checking the failed initializer. This is why the later argument is
not delivered; changing a kernel argc/argp field cannot repair that path.

The unresolved choice is **why the module is eligible for ordinary startup
initialization before that explicit request**, or whether an earlier
genuine NP endpoint should have made ordinary initialization succeed.
The kernel's current broad dependency mapping/list and prototype 608
state are candidates, not measured proof of the correct alternative.
The READ caller establishes mode 1 for its explicit load, not a rule to
force that word into every dependency initializer. Likewise, changing the
measured missing-endpoint ESRCH would conceal the failure without supplying
its genuine server.

| Option | Recommendation and evidence still needed |
|---|---|
| Establish generic relocation-dependency versus explicit-start activation/list semantics, then repair the kernel state/list that original libkernel consumes. | **Recommended next investigation.** Follow 599, startup 592, 608 flags/state and later 594/649 through the original consumers. Define which mapped objects belong in the startup initialization list and how a later explicit load becomes a first start, including references, unwind and unload. Use our own modules for guest regressions. No per-NP filename exception or invented startup argument. |
| Establish a genuine earlier SceNpMgrIpc producer/discovery namespace if ordinary mode-0 initialization is actually required. | Keep open until startup visibility is understood. Identify the original producer and routing evidence; a fake successful connection or main-thread wait for its own later server is insufficient. |
| Patch the Sony state/refcount, inject mode 1, enlarge a budget, or suppress the null/allocation error. | Not an evidenced generic kernel fix. No such change was made. |

No production source, policy, ABI contract, guest regression test,
architecture or ADR was changed. A contract/guest-test change would assert
the unestablished activation model; it belongs with the subsequent generic
fix once that model is supported. The conditional architecture-amendment
constraint in N8 remains proposed text only. The supervisor's full S24
integration placeholder below remains unfilled.

The subsequent supervisor-authorized N13 investigation is recorded in
[T2 — startup dynlib eligibility](t2-dynlib-startup.md), evidence N14–N19.
It establishes libkernel's consumer conditions but finds no measured
generic retail selector. It stops before implementation and provides a
read-only collector with an explicit startup-phase access requirement.

## Focused follow-up validation and handoff

The contract check was rerun successfully: **365 syscalls, 34 structs**,
with pinned orbdata/orbsdk/FreeBSD inputs. Contract host tests passed
**112/112**; Orbis host tests passed **503 tests, 4 skipped** (existing
ResourceWarnings). Commands are the same as in the initial validation
below, with `PYTHONDONTWRITEBYTECODE=1`. Logs are
`/private/tmp/op-np-alloc/{contracts,contract-tests,host-tests}-followup.log`.
These checks validate the unchanged implementation and contracts; they
are not a regression test of a repaired activation contract.

The focused guests used `tools/qemu/run.sh`/`smoke.Console` with a private
read-only ISO derived from r42's S24 guest script. The trace stopped only
ShellCore at NpManager mapping; guest LLDB then installed scalar probes
and resumed it. No guest function calls or allocator-statistics routines
were executed by the debugger. N9 and N11 identify the usable captures.
Other attempts are diagnostic failures, not passes: vm1 had unusable
tracing/attachment; vm2's debugger command used an unsupported option;
vm3/vm4 had DTrace compilation failures; vm6's late debugger attachment
failed. vm7/vm8 installed conditional allocator breakpoints but did not
reach the cache probes before their observation bounds. In particular,
their lack of a cache hit is not evidence of a successful allocation.
vm9's reduced call-site-only attempt failed its debugger handshake and
ended at its 300-second observation bound; N12 records this evidence limit.
Its reporting did not reach the final guest-exit marker: the harness's
600-second deadline expired and its `Console.quit()` terminated QEMU.
This is a failed diagnostic attempt, not a completed S24 acceptance run.
All worker VMs have stopped; the snapshot writes were discarded.

Final `git diff --check`: PASS. `git status --short` shows only this note.

Only this note is modified in the follow-up; no production fix or fixed
guest acceptance is claimed. The supervisor should establish the generic
activation/list model in N13, implement and guest-test that contract, then
run the full S24 integration and fill its reserved section. The op-mol.42
issue update remains with the supervisor because `bd` is prohibited in
this worker's sandbox. Changes remain uncommitted.

## Initial research validation and handoff

Only this research note was added. No bd command, git-index write, commit,
push or sync was attempted, as instructed. No retail kernel or private
`~/src/orbkit-dev/logs` was read; no console was contacted. Userspace
inspection outputs remain outside the repository in `/private/tmp`.
No Sony bytes, disassembly or decompiled code were added to the repository.

- `python3 tools/contracts/contracts.py check`: PASS (365 syscalls,
  34 structs, pinned orbdata/orbsdk/FreeBSD).
- `PYTHONPATH=tools/contracts python3 -m unittest discover -s tools/contracts -p 'test_*.py'`:
  PASS, 112 tests.
- `PYTHONPATH=tools/contracts:tests/orbis python3 -m unittest discover -s tests/orbis -p 'test_*.py'`:
  PASS, 503 tests, 4 skipped. Existing ResourceWarnings were emitted.
  These are host checks, including guest-image compilation where covered;
  they do not execute a guest or validate the N4 runtime prediction.
- `git diff --check`, `git diff --no-index --check /dev/null docs/research/t2-np-alloc.md`,
  and separate final-newline/whitespace/local-reference checks: PASS.

At the initial research handoff no VM had been started. The follow-up
captures are reported separately above; no fixed guest acceptance is
claimed. The initial task stopped at the Step-1 lifecycle decision; the
standard build workflow also writes shared FreeBSD/obj paths outside this
worker's allowed scope. This worker subsequently ran the authorized
snapshot VMs above. Supervisor owns the activation/lifecycle decision,
selection of an evidenced generic repair, its guest tests and the full
integration gate. Bead op-mol.42 needs supervisor status/update; bd was
explicitly unavailable to this worker.

## N33 — Retail-title control, 659 separation and revised repair ranking

**MEASURED, owner-attested same binary:** TMPS10055 retail run 3 succeeded;
the matching VM is `/private/tmp/op-np-alloc/title/vm-sup3`, eboot SHA-256
`c7a892eadcf7f85182b94a32f9873cfc76ab2aa0ffc1ba3c7170eda18cc2322a`.
Only the permitted value-free retail summary was read from this run, along
with that VM directory. Full custody, the comparison and original consumer
READ are in [startup N29–N32](t2-dynlib-startup.md). The summary contains no
retail binary hash or raw architecture/mode/IPC values; same-binary provenance
is supplied by the owner, while the VM archive/manifest match was checked.

| Three-phase result (2 first main action, 4 before load, 3 after) | Retail | VM |
|---|---|---|
| 592 NpCommon/NpManager | Present, validated state readable. | Same. |
| Common backing/mspace | Both present; lifecycle category `other`. | Both absent; failed-cleanup category. |
| 659 NP visibility | Both absent throughout. | Both present throughout. |
| Argument-free Sysmodule load | Success, no observed NP transition. | Same return/transition despite a dead heap. |

**READ + INFERRED:** N4/N10 explain how the ordinary mode-0 client creates
its own heap and destroys it after an SceNpMgrIpc connection failure. The
owner states that retail ShellCore is already running and hosts the genuine
server when the title starts. Surviving per-title heap storage is consistent
with that client connecting to an available service. This is not a shared
heap borrowed from ShellCore, a measured allocation test, a raw state-word
value, or a captured transport success. `other` must not be interpreted as
zero. A blanket claim that ordinary mode-0 startup is inherently wrong is
unsupported by this control.

The control is confounded for T2 boot: ShellCore starts before it can host
the service for later titles. It does not show whether a genuine producer
precedes *ShellCore's own* first client start, whether its route/namespace
is correct, or whether its retail first-start eligibility/arguments differ.
The VM N3/N9/N11 sequence (early client ESRCH, real heap destruction, later
genuine server and later explicit mode-1 request) remains the causal evidence
for op-mol.42. No new budget or flexible-memory correction follows. Later
Sysmodule success cannot distinguish the two heap lifetimes by itself.

**READ, decisive list separation:** title libkernel's public
`sceKernelGetModuleList2` calls 659; `sceKernelGetModuleList` selects 659 for
compiled SDK >= 0x05000000 and 592 for older SDKs. Its internal module-list
API always calls 592. Both title and system libkernel's startup cache/init
path use that **internal 592** API. The two NP targets being hidden from
the retail application-facing 659 list therefore says neither that they
were excluded from startup 592 nor that they were uninitialized. Altering
659 alone would leave this early init selection unchanged.

Our kernel aliases both list APIs to every non-retired mapped object. That
is a measured 659 compatibility defect for the system-preloaded NP targets.
The allowed summary establishes no positive membership class for executable,
SDK stubs or fresh ordinary loads. Original userspace supplies a promising
provenance distinction: ForSysmodule loads add 0x10000 to raw 594 flags,
while ordinary public loads require zero flags. It does not prove which
flag/origin, first-load/reuse rule or dependency lifetime defines the hidden
class. The current kernel ignores those flags and has no measured preload
visibility class. Filtering paths/NP filenames or asserting a class with
tests would invent behavior. **STOP before that generic kernel fix.**

Revised ranking (superseding the earlier investigation ordering, not its
historical evidence):

1. **Recommended next discriminator:** identify genuine SceNpMgrIpc producer
   availability/order/namespace at ShellCore's first NP start. Obtain only
   caller/start-size/nullness/mode, startup 592/608 NP record, common
   state/backing/handle, and producer publication/PID order. An already live
   external producer favors routing/discovery; a later same-process producer
   requires comparing genuine retail eligibility/first mode. No fabricated
   IPC success or wait for later work on the same main thread.
2. **Startup eligibility/lifecycle repair:** retain as a candidate if the
   genuine ShellCore observation differs. Compare the first cache record
   and first start with the later explicit mode-1 request. The ordinary title
   cannot substitute for the original system process, and 659 is not a
   replacement startup selector.
3. **659 visibility repair:** separately worthwhile once load-class and
   lifetime are measured, with generic provenance and own-module regressions.
   The smallest independent calibration is full bounded 592/659 membership
   plus fresh inert own modules explicitly loaded through ordinary and, if
   permitted, ForSysmodule paths. Equal visibility refutes 0x10000 as a
   sufficient selector; different visibility supports a provenance rule.
   Include a fresh ordinary system-library case if needed to rule out a path
   filter. Record rejected permissions; do not bypass them. See N32 for the
   reuse/dependency/unload boundary still needed before implementing it.

No new console access method is assumed; the first measurement requires an
approved way to observe genuine ShellCore that early. These are measurement
specifications, not executed probes. No kernel, policy, contract semantics,
guest expectations, architecture or ADR changed. The existing title/dynlib
host checks and contract checks were rerun; no new guest run is claimed.

## S24 re-run — supervisor to fill

Pending: image/commit, module-start arguments, init/term/state sequence,
backing map/unmap, cache allocation handle/result, cache-mutex creation,
PsnCore continuation, unwind assertion and downstream blockers.

## Who hosts SceNpMgrIpc on retail (passive census inconclusive)

See [the passive NP-host probe and STOP boundary](t2-np-host.md) for
op-mol.42's process census, inspected userspace ABI, unknown retail owner/
creation-time fields, conditional outcome table, exact supervisor commands,
and the historical unimplemented handshake variant declined by the owner.
The supervisor subsequently ran the passive probe: `layout_unrecognized`,
all endpoints unknown, `stop_no_passive_owner_query`. No usable owner or
creation order was obtained. The owner declined the intrusive connection.
This worker did not contact a console. Process start order alone does not
establish IPMI publication order or endpoint ownership.

## Loader/preload hypothesis follow-up

The [startup investigation, N33–N37](t2-dynlib-startup.md#n33--read-599-precedes-the-cache-dependency-init-and-sysmodule-preload)
now establishes the original userspace order: 599 → initial 592/608 cache →
zero/null dependency initializers → 596 → Sysmodule load/preload callback.
Ordinary-table preload applies process filters; with the current assumed
system flag it skips NP. A first explicit manager load could therefore
receive ShellCore's original mode-1 request **if** the initial mapping/cache
omitted it. Our focused firmware VM instead maps NP within 599, reproduces
the early failed client, later explicit request and genuine server, and
still fails the title-data cache allocation.

The retail crash excerpt's complete object order is consistent with the
Sysmodule preload tables. Its timestamp groups are diagnostic output after
the fatal signal, not measured load phases. The generic retail exec/599
selection predicate, actual ShellCore profile and handling of imports whose
providers arrive later remain unestablished. No speculative kernel policy,
contract semantics or guest expectation was added; N37 records the STOP.
