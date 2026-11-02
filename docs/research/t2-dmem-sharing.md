# T2 direct-memory sharing design — op-mol.75

2026-10-25. Userspace-derived contract, supervisor-supplied retail result and
CPU memory implementation for op-mol.75. The original design/experiment plan is
retained below; the kernel model reflects the measured map-time semantics.
No architecture/ADR edit, console connection or S24 run is part of this change.
The compositor needs this memory-sharing contract before its GPU execution
contract. [Chapter 05](../architecture/05-memory.md) and the
[M3 dmem design](m3-dmem-design.md) remain the backing/VM constraints.

## Evidence and terminology

**READ** means instructions, ELF imports/relocations, or existing target source/policy;
it does not mean the retail kernel accepted the operation. **ASSUMED** marks every
unmeasured kernel behavior, permission, error and lifetime rule. **MEASURED**
identifies the committed retail record in its stated context; **OPEN** means
that record does not settle the question. Earlier measurements retain their
M3 attribution.
The [r79 diagnosis](t2-compositor-80d40009.md) supplies the observed failure.
No Sony kernel image was used.

**READ sources:** decrypted 11.00 userspace at
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00`; names from
`orbdata/external/ps4libdoc/known-names.json`. Addresses are image-relative VAs,
except the explicitly absolute addresses in statically linked executables.
Identities (SHA-256):

| Image | SHA-256 |
|---|---|
| `system/sys/GnmCompositor.elf` | `add635e590dad392a2812fd65e555661dcafcced381968ec7110b11389b1e7ec` |
| `system/priv/lib/libSceComposite.sprx` | `4079ab837abf5f1ce8a4d1456e5d78441ddd9b78e7139989ef4652d33253f27d` |
| `system/common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

**READ:** the scalar called `m_budget` by GnmCompositor is obtained from
`sceKernelGetProcessType(client_pid)` at `+0x12c5`, stored at client-object
`+0xa8`, then allocator `+0x824` through `+0x110`. This is **610's process type**,
not evidence for **609's budget-object ID**. The transfer has no PID argument.
It cannot by itself identify which of several budgets of one type pays.
Keep four concepts separate: allocation owner, charge destination, mapping
permissions, and a process's budget membership. Neither a transfer nor a grant
establishes that the recipient owns or may release the allocation.

## Required userspace sequence

**READ:** `libSceComposite +0x30c0` implements
`sceCompositorInitWithProcessOrder(system_shared, video_shared, video_private, order)`.
It rejects order above 3 and each size above `0x20000000`, waits for boot flag 4,
creates local mutexes, then sends command 0 over the `GnmCompositor` Unix socket
(`+0x31e9`, transport `+0x3760`). The request carries order, system size and the
sum of video sizes; the reply has a status and a `0x10b8`-byte payload.
This is not an IPMI memory operation.

**READ:** GnmCompositor receives the client PID through the accepted socket's
peer query (`+0x4c5b..+0x4c76`), rather than trusting a PID in that request.
Its client initializer `+0x1280` creates system and video allocators, with client
PID at allocator `+0x820`, process type at `+0x824`, memory type at `+0x82c`.
`memory_util.cpp::allocate` (`+0x670`) rounds requested bytes up into 2 MiB chunks:

1. **READ:** allocate a chunk, choosing the MiniApp or ordinary allocation arm
   from process type/app-info. Ordinary allocation tries
   `[0x2000000000,0x2080000000)` at `+0x7c9`, then
   `[0,0x5000000000)` at `+0x835`. EAGAIN on the first arm is recoverable.
2. **READ:** transfer its charge selector at `+0x860`; failure is logged as
   `Transfer Budget failed m_budget=%d ret=%d` (`+0x2cf31`).
3. **READ:** `ProtectDirectMemory(chunk,2 MiB,0)` at `+0x878`; its failure text
   says `Protect Direct Memory Deny from All failed`. Then
   `ProtectDirectMemoryForPID(chunk,2 MiB,0x33,client_pid)` at `+0x89a`.
4. **READ:** record chunk tokens and map them into the **server's** arena through
   `sceKernelBatchMap`, `+0x8e4 -> +0x230 -> +0x370/+0x4bd`, requesting 0x33.
   Thus deny-default followed by a client grant must coexist with server access.
   The caller does not establish whether ownership or a privileged bypass permits it.
5. **READ:** successful command-0 reply includes arena bases, chunk counts and
   direct-token lists (`+0x513b..+0x5236`). The client initializes its arenas at
   `libSceComposite +0x4470`; `+0x4800/+0x48c0` constructs mappings at consecutive
   VAs using those tokens. `+0x45f3` submits groups of 16 entries; `+0x4734`
   submits the remainder. The client checks the batch return before using the arena.

**READ:** allocator cleanup `GnmCompositor +0xca0` releases recorded chunks via
`sceKernelReleaseDirectMemory` at `+0xcca`. This supports continued allocator
management after transfer; it does not prove exit/revocation behavior.
The handler converts failed client creation into `0x80d40009` at `+0x4d9a`.
The immediate r79 failure is transfer ioctl ENOTTY, before steps 3–5 succeed.

## Operation contracts read from the callers

All ioctl payloads below are little-endian LP64. Device calls use
**syscall 54** `(fd,command,payload)` on the initialized dmem descriptor.
`libkernel_sys` once-initialization selects the container with **586(-1)**,
opens `/dev/dmem0..2` with **5/O_RDWR**, and queries **0x4008800a**, an 8-byte
size output. **READ:** wrappers translate syscall errno into `0x80020000 | errno`
on these paths. A zero API return gates use of outputs. Direction/size encodings
do not establish retail validation rules; proposed validation follows later.

| Operation / READ caller and entry | Transport and input layout | READ precondition, output and use |
|---|---|---|
| Ordinary allocate, Gnm `+0x7c9/+0x835`; libkernel_sys `+0x18140` | `54/0xc0288001`, 40 B INOUT: `u64 search_start@0, search_end@8, length@16, alignment@24; u32 memory_type@32, pad@36` | Gnm uses positive 2 MiB chunks/alignment and allocator type. Success changes `start` into the direct token; wrapper stores it through sixth API argument. Token feeds transfer, protection, batch entries and release. No retail ownership semantics follow from the word “physical.” |
| MiniApp/main allocate, Gnm `+0x71b` and `+0x764/+0x78e` alternatives | MiniApp `54/0xc0288010`, same 40 B shape; main `54/0xc0288011`, first 16 B zero, length/alignment/type at 16/24/32. Sys wrappers `+0x182b0/+0x18200` | MiniApp API has six arguments; main has `(length,alignment,type,token_out)`. Successful output is the token. Private alternatives `TVB77yVa+RU` / `HruYl9uBnNo` are selected for app-info classes 6/7; their wider policy remains outside the minimum ordinary-client path. |
| Transfer, Gnm `+0x860`; NID `1v23w7Rnkic`, sys wrapper `+0x19280` | API `(u64 token,u64 length,u32 selector)`; `54/0xc018800d`, 24 B INOUT: token@0, length@8, selector@16, padding@20 | Gnm calls only after allocation; length 2 MiB; selector from 610, or literal 1 at `+0xc0e6`. Wrapper writes only defined fields, tests ioctl return and consumes no returned payload field. Zero lets protection proceed. Public export name and actual accounting effect are unestablished. |
| Default direct-range protection, Gnm `+0x878` | API `(token,length,prot)`; sys `+0x19440`; `54/0xc018800f`, 24 B INOUT: `u64 token@0,length@8; i32 pid@16=0; u32 prot@20` | Gnm requests 0 before a per-client grant; VideoOut requests 0x10. Wrapper consumes status only. PID zero is the ordinary wrapper encoding; caller text suggests a default/all-process policy, not proof it means the current PID. |
| Per-PID direct-range protection, Gnm `+0x89a/+0x5d0` | API **`(token,length,prot,pid)`**; sys `+0x194e0`; same ioctl/layout, PID@16 and prot@20 | Wrapper rejects PID **0** with 0x80020016 before ioctl. Gnm supplies a peer PID and 0x33; its optional dummy grant `+0x528a` uses 0x21. Return status only; grant precedes client mapping. Do not interchange API argument order with payload field order. |
| BatchMap, server `+0x370/+0x4bd`, client `+0x45f3/+0x4734` | API `(entries,count,done_out)`; sys `+0x18b90` calls **548 `(dmem_fd,0x10,entries,count,&failed_done)`**, via stub `+0x2300` | Input entries described below; client receives tokens from server and supplies its own VAs. API writes `*done_out=count` on success, or the syscall's progress word on failure, if non-null. Caller checks return; prior 16-entry batches may already have mapped. No observed all-batches atomicity. |
| BatchMap2, VrTracker | API `(entries,count,done_out,flags)`; sys `+0x18c40` calls **548 `(dmem_fd,flags,entries,count,&failed_done)`** | Same count-output convention. VrTracker uses flags 0x400000 at `+0xe9348`. This is a distinct mode, not evidence for accepting all flags in the compositor subset. |
| Release / unmap | `54/0x80108002`, 16 B IN `{u64 token,length}`; `73(va,length)` | Gnm releases its recorded chunks on cleanup; unmap removes a VA view. M3's existing release revokes aliases before reuse; closing a descriptor is not release. Foreign-release permission and cross-process revocation are not established by these callers. |
| Queries for an experiment | `54/0xc0208004`: 32 B INOUT `{u64 token,start,end;u32 type,pad}`; `54/0x80288012`: 40 B IN `{u32 container,flags,zero,pad;u64 token,info_ptr,info_size}`; **572 `(va,flags,info,size)`** | GetType outputs start/end/type. Ordinary `DirectMemoryQuery` supplies its selected container, flags, zero and a nested buffer; M3 records a 24 B candidate `{u64 start,end;i32 type,pad}`. 572 inspects a VA, not ownership/budget. Record raw outputs as well as interpreted fields; queries alone do not prove byte coherence or authority. |

**READ batch entry:** both compositor sides stride **32 bytes**:
`u64 target_va@0, direct_token@8, length@16; u8 prot@24; opaque[3]@25;
u32 operation@28`. They write length `0x200000`, prot 0x33 (client system
arena uses 3), and operation **0**, mapping direct backing. The three opaque
bytes are not all initialized by these helpers: a new handler must not invent
a zero-reserved-input requirement. VrTracker also writes operation **4** and
additional bytes at 25–27; their complete semantics are not established here.
**ASSUMED minimum:** admit only operation 0 and mask/validate its defined fields;
ignore bytes 25–27 in that operation, pending retail tests. Do not implement
operation 4 as direct mapping.

**READ distinction:** `0xc0408013`, `0xc0388014`, `0x80108017` at sys wrapper
`+0x19740/+0x19940/+0x19a10` belong to Map/Query/TypeProtect **TraceMemory**.
They are not the syscall-548 entry array. The compositor batch failure cannot
be fixed by answering ioctl 0x13. API-level alignment, permission checks and
retail partial-progress semantics of 548 still require measurement.

## Other firmware users: bounded static inventory

**READ method:** enumerated all **544 ELF userspace files**, including `.self`;
541 have Sony dynamic symbols. The other three are root-level
`SceSysAvControl.elf`, `mini-syscore.elf`, `safemode.elf`. Matched import NIDs,
PLT relocations and direct call/tail-call sites. Also searched executable
segments for the five sharing/trace ioctl identities above: matches occur only
in the three libkernel variants and the statically linked wrapper copies in
SysAvControl/mini-syscore. This bounds static evidence; imports do not prove
execution, and computed function pointers/dlsym or computed ioctl numbers may
have additional users. “Import only” below is intentional.

Paths below are firmware-relative; `common/` abbreviates `system/common/lib/`,
`priv/` abbreviates `system/priv/lib/`. Every table entry is **READ**.

| Module | Sharing API direct call sites / argument observations |
|---|---|
| `system/sys/GnmCompositor.elf` | Transfer `+0x860,+0xc0e6,+0xc1f3`; ForPID `+0x5d0,+0x89a,+0x528a`; ordinary protect `+0x878,+0xa46a,+0xc101,+0xc20e`; BatchMap `+0x370,+0x4bd,+0xc013`. Last two transfer paths are additional internal allocators; literal selector 1 at c0e6. |
| `priv/libSceComposite.sprx` | BatchMap `+0x45f3,+0x4734`, client chunks from server. |
| `common/libSceCompositeExt.sprx` | BatchMap `+0x3fc3,+0x4104`, same full-group/remainder construction. |
| `common/libSceVrTracker.sprx` | BatchMap `+0x9cea7,+0x9cfe1`; BatchMap2 `+0xe9348,+0x101e5a`; includes operation 4, so broader than compositor operation 0. |
| `common/libSceVdecCore.sprx` | ForPID `+0x75caf`, prot 0x33, token/length from request fields; not a proof of caller process identity. |
| `common/libSceVideoCoreServerInterface.sprx` | ForPID `+0x4bfa`, prot 0x33, length 32 MiB, nonzero PID checked. |
| `priv/libSceVencCore.sprx`, `priv/libSceVencCoreForNeo.sprx` | ForPID `+0x121f7`, respectively `+0x13ab7`, prot 0x33, stored token/length and target PID. |
| `common/libSceVideoOutSecondary.sprx` | Ordinary protect `+0x24c0`, prot 0x10. |
| `system/vsh/app/NPXS21003/eboot.bin` | Ordinary protect `+0x5d15`, 16 KiB, prot 0x11. |
| `system/vsh/app/NPXS21004/avbase.elf` | Ordinary protect `+0xd9e2`, prot 0; ForPID `+0xdb8c`, computed protection and PID. |
| `system/vsh/app/NPXS21007/BgmPlayerCore.self`, `BgmPlayerCore2.self` | Ordinary protect `+0x771c2`, respectively `+0x7ec82`, prot 0. |
| `system_ex/app/NPXS20113/BdmvPlayerCore.elf` | Ordinary protect `+0x1e72`, prot 0; ForPID `+0x201c`, computed protection/PID. |
| `system_ex/app/NPXS20113/BdvdPlayerCore.elf` | Ordinary protect `+0x1e22`, prot 0; ForPID import, no direct PLT call found. |
| `system_ex/app/NPXS20120/avbaseMiniApp.self` | Ordinary protect `+0xdc22`, prot 0; ForPID `+0xddcc`. |
| `system_ex/app/NPXS20120/avbaseminiappforneo.self` | Ordinary protect `+0x909c,+0x10902`; ForPID `+0x10aac`. |
| Root `SceSysAvControl.elf` | Embedded ordinary protect wrapper at absolute 0x43d900, called at **0x40e4e6**, prot 0x10. Embedded transfer/ForPID/trace wrappers exist, but no direct transfer/ForPID/BatchMap call found. |
| Root `mini-syscore.elf` | Embedded transfer/ForPID/trace wrappers; no direct call to these sharing wrappers found. Root safemode has none of these ioctl constants. |
| `common/libkernel.sprx`, `libkernel_sys.sprx`, `libkernel_web.sprx` | Export wrapper providers, not independent evidence of a sharing consumer. Transfer entries `+0x18710,+0x19280,+0x24770`; all encode 0xc018800d. |

**READ allocation/release-only inventory:** the appendix below lists every
dynamic importer of ordinary/main/MiniApp allocate or release as well, including
modules with no sharing API. These imports establish no foreign-memory authority.

## Kernel model after the retail result

This replaces the pre-experiment proposal, especially its persistent protection
ceilings and global revocation on release. **MEASURED** below means retail
11.00 in the supervisor's **GoldHEN payload context**, not an ordinary-title
measurement. **ASSUMED** means an explicit OpenProspero policy for an OPEN
retail question. The architecture and ADR files are unchanged.

### Ownership, tokens and backing

**READ / MEASURED:** allocation ownership, process budget membership and map
permission are separate. The allocating image manages the allocation; the child
can query its token before obtaining permission to map it. The token in the
owner's and child's direct queries/572 replies is identical. Neither transfer
nor grant changes that token. Closing an fd is not allocation release.

**ASSUMED implementation:** retain `sce_aspace` ownership, the existing capacity
and lowest-fit owner-local allocator, and one lazy ordinary FreeBSD `OBJT_PHYS`
object per pool/type, with its existing cache mode. A module-wide registry
resolves only pools in the caller's exact prison and selected unit. Tokens are
aligned synthetic coordinates selected by lowest free fit in the requested
bounds, distinct from backing object offsets and owner-local search coordinates.
Live and quarantined tokens are reserved across the jail/unit namespace;
released tokens and failed allocation deliveries may be reused. Each allocation
interval records its token base, and a reused allocation starts with no grants.
Splitting preserves token arithmetic. No host physical address,
new physical allocator, eager allocation, larger configured pool or `vm` hook
is introduced. `AVAILABLE` continues to return owner-local search coordinates.

**ASSUMED implementation:** GetType and DirectMemoryQuery flags zero return
live allocation interval/type, including to an ungranted same-jail client.
They grant no management or mapping authority. Query supports the READ 24-byte
nested result; other sizes/modes are refused. 572 verifies a live VM object
against the mapping's recorded object identity and translates its actual offset
back to the token. The metadata owns no object/foreign-aspace reference; the
live VM entry owns the object. This still works after allocation-owner exit.
Only the established direct flag bit is exported, not retail's unexplained
upper flag/name bytes. Anonymous/reservation 572 remains outside this subset.

**2026-11-02 amendment (op-gf6.7.1):** the description above is historical.
**MEASURED** `s02_dmem.expected` D3 resolves the bytes at/after offset 32 as
one flags byte (`0x12`) followed by the name at offset 33; the apparent upper
flag bytes in `t2_dmem_share.expected` line 89 are the name prefix "ano".
Line 96 pregrant measures reservation flags byte `0x01` with zero offset/prot/type;
reservation default names remain **ASSUMED** zero. 572 now serializes that layout
and answers reservations. **ASSUMED** Available now reports jail/unit token gaps
using Allocate's walker, superseding the owner-local Available statement above.
See the dated slice 2-3 evidence register in `m3-dmem-design.md` and its host/guest tests.

**2026-11-02 amendment (op-gf6.7.4):** tokens are now the backing object
offsets, recorded directly as each allocation's `[start,end)`. Allocate chooses
the lowest aligned free jail/unit token inside the requested bounds clipped to
the caller's capacity; Available uses those same token bounds and returns the
largest gap, with the lowest aligned start on ties. Both snapshot all registered
same-prison/unit intervals, including live, retired/quarantined and pooled
reservations, sort once, then walk once under the existing locks. Every own
reservation is also reserved jail-wide, so a free token always supplies a free
own backing offset. This removes the hidden private-coordinate restriction that
made a released peer gap impossible to allocate from its Available answer.
It also removes Available's repeated quadratic token searches: the 8,192-live,
fragmented-peer host case measured **0.248 ms** at `-O2` on the development laptop
(25 ms regression bound). The 640-step property test now also allocates each
advertised `[start,start+size)` and checks the returned token exactly.
`direct_delta`, the temporary mapping delta and token/offset conversion helpers
are removed; 572 reads the live object's offset directly, including after owner
exit. Main and MiniApp use the same allocator and delivery rollback; MiniApp's
bounded `0xc0288010` transport is now admitted explicitly. These placement and
capacity choices remain **ASSUMED** implementation policy; retail D3 has one
physical coordinate space, without establishing this synthetic capacity.

### Transfer and budgets

**MEASURED:** selector **2**, equal to the caller's 610 result (609 ID was **0**),
succeeds twice without changing any of the eleven recorded charge comparisons
or limits relative to the allocated snapshot. Management remains with the
parent, which later releases the range. This supports an own-class accounting
no-op, not a transfer to PID/budget-ID 2 and not proof of cross-class semantics.

**ASSUMED implementation:** validate owner, full contiguous live token coverage
and alignment. Accept only `selector == effective sp->ptype`, snapshot under
its lock, with no accounting, ownership, token or membership mutation. Refuse
**every other selector with EOPNOTSUPP**, including other valid classes 0..3;
there is no synthetic cross-class ledger or successful unknown transfer.
Budget objects retain their existing meaning (process membership/reporting),
owner-local capacity remains the allocator admission limit, and 570's stored
measurement tables are not reinterpreted as live allocation counters. A live
accounting implementation and cross-class charge movement remain OPEN.

### Grants, authorization and mapping

**MEASURED:** foreign mapping is denied before a grant; `{pid=child,prot=0x33}`
permits a shared CPU_RW/GPU_RW map of the owner's token. PID-zero/prot-zero
protection leaves the owner's existing view RW. Downgrade/revoke do not change
the child's existing mapping; 74 succeeds after downgrade; revoke denies a new
548 map. A grant is checked at **map time**, not a persistent VM maximum or a
remote `mprotect`. The payload did not test a fresh 0x33 map under a 0x11 grant.

**ASSUMED implementation:** each allocation interval has up to **64** explicit
`(pid, target-process-image-generation, max CPU/GPU prot)` grants. Partial protection
splits intervals and copies grant values. A full table gives EAGAIN before any
split/update. Zero removes that target grant. New foreign maps deny by default;
nonzero PID-zero defaults do not grant anonymous access to other processes.
An owner/shared-aspace member bypasses sharing grants, while device-registration
holds still enforce the existing direct-device protection rule. CPU/GPU masks
are checked together in **both 477 and 548**, under the registry lock, over the
whole token range. Bits outside 0x33 in protect/batch are refused. No grant is
converted into a VM maximum ceiling. Later 74/379 retain their existing native
VM checks and GPU metadata behavior, independently of grant changes.

**ASSUMED authorization, not established by elevated retail:** a Sony allocation
owner may protect its own ranges and grant its **own live direct child**.
Granting to any other visible Sony PID additionally requires a trusted executed
**system profile** (`!sp->title`), and the target must be in the **same prison**.
Current qualifying profiles in `runtime/policies/authinfo.toml` are ShellUI
`/system_ex/app/NPXS20001/eboot.bin`, SceSysCore, SceShellCore, fs_cleaner,
orbis_audiod, GnmCompositor, SceVdecProxy, SceVencProxy, `/SceSysAvControl.elf`
and `/mini-syscore.elf`. This deliberately replaces the earlier Gnm-only broker
proposal; it does not claim all those services use the API. The protected
exec-vnode profile mechanism, not path strings at ioctl time, supplies this
identity; fresh/lazy state defaults to the title profile until policy is applied.
UID 0, ptype 2, possession/inheritance of a dmem fd or loading
libkernel_sys confers no system-profile authority. Ownership is always checked;
a system profile cannot modify another image's allocation. Negative PIDs are
EINVAL; absent, exiting, native or cross-prison targets are ESRCH (ASSUMED).
Process visibility is checked before granting. Self PID uses the owner/default
path; there is no -1/all-process operation.

**READ / MEASURED / ASSUMED subset:** 548 accepts flags 0x10, operation 0 and
16 KiB aligned positive ranges; opaque bytes 25..27 are ignored as required by
the callers. Count is bounded to 0..1024 (ASSUMED), arithmetic is checked, and
each entry is snapshotted before use. It delegates to 477 with a held-file
**dmem-only** check before fixed replacement, so fd reuse cannot admit another
kind of device. Only the caller's VM is changed. Successful one-entry raw
548 returns the **VA**, as measured; the public wrapper reports status/count.
For multiple entries, completed prefix effects persist on later failure and
`done` reports the prefix; success returns the last VA (ASSUMED). An initially
invalid progress pointer fails before mutation; later copyout failure returns
EFAULT with any committed prefix intact (ASSUMED). Unsupported flags/counts,
operations and defined-bit violations fail explicitly; no operation-4,
BatchMap2/0x400000 or TraceMemory success is invented.

### Lifetime, fork and exec

**OPEN retail / ASSUMED safe retention:** release revokes the owner's aliases,
removes token/grant authority and keeps existing foreign VM references alive.
Last owning process exit/exec similarly removes registry authority;
foreign mappings retain their actual backing until they unmap/exec/exit.
The registry counts live owning images separately from aspace references.
GC/codec files can retain the old aspace, allocations and pool object references
after its last image detaches, but cannot retain query or new-map authority.
An RFMEM peer is a live owner and preserves its shared domain until it too
detaches. Device registration holds are released by their process detach paths.
Neither stored grants nor their targets retain an aspace, so there is no
reference cycle or ability to keep an exited process alive. Owner release does **not**
remove pages still accessible through a foreign mapping or give its slot to a
new allocation. Shared released intervals are quarantined. Lazy reap on release,
allocate and available-size query zeroes/frees one only when its per-type object
has **just the pool reference**. This is conservative: unrelated aliases of that
same type can delay capacity recovery. At final aspace release pool references
are dropped; surviving VM references alone retain those pages. No content is
copied. Reused coordinates confer no old grant authority. The measured sequence,
where the child unmaps first, can reclaim normally when no other alias remains.
Device registrations still cause EBUSY before release mutation.

**ASSUMED fork/exec policy:** preserve copying-fork EBUSY for live allocations
and pool reservations; also refuse it for imported direct mappings. Empty
independent children can be created before allocation, as in the experiment.
RFMEM shares one aspace/VM/owner domain; it cannot provide isolation between
members and does not destroy backing while another member remains. Explicit
grants bind both the named PID and the target process-image generation
(unique even for RFMEM members); an RFMEM peer
can of course access an already shared VM, but its PID receives no independent
new-map authority from another member's grant. Copying children inherit no
grant. Exec creates a new generation: an old grant cannot authorize the same
PID's new Sony image, a native image, or a reused PID. Grantee exec/exit drops
its own VM references and clears its grant-table entries at process-image
detach, independently of remaining process readers or device references,
not the owner's allocation. Sony budget membership may survive exec under existing rules; allocation/grant identity does not follow it.
Inherited fds select the calling image's domain; native callers remain refused.

### Synchronization

**ASSUMED implementation invariant:** caller aspace sx -> registry sx -> VM map
-> VM object, never a foreign aspace lock. Resolve/hold a target process state
under process-visibility/proctree rules **before** either memory lock. Keep that
temporary reference until after grant publication and both memory unlocks,
including interrupted-lock and validation failures. Under the registry lock,
verify that the held target is still a live image before publishing its immutable
generation; a target that detached after lookup yields ESRCH. Detach clears its
live flag and grants under that same lock, so either publication precedes cleanup
or the new publication is refused. A retained reader alone cannot keep an old
generation live. Registry
serialization protects allocation, grant and backing publication and owner
teardown. A foreign mmap takes an ordinary object reference and marks the slice
shared before dropping the registry lock, including when later insertion fails.
Concurrent release cannot free/reuse that pending map's backing. Copyout faults
never run under VM map/object locks; nested DirectMemoryQuery copies a zeroed
snapshot after both sx locks are dropped. Allocation delivery retains its
existing rollback transaction. Fault handlers/destructors acquire no memory
registry lock. No GPU completion, cache-flush execution or quiescence is implied.

## Retail questions and a confined experiment

**Historical experiment plan (ASSUMED when written); R1–R7 below are the completed baseline.** Touch only newly allocated memory of the
experiment's parent and its own children; never use a token, PID or mapping from
a service. GoldHEN/elevated-host results must be labelled separately from an
ordinary-title run. Do not impersonate GnmCompositor or alter a running service's
authinfo/budget. An ordinary caller's EPERM is a useful result, not a reason to
elevate it silently.

**READ questions left open:**

| Question requiring retail evidence | Observation to collect |
|---|---|
| Does selector mean process type, allocation class or budget ID? Are repeats reversible/idempotent? | Record 609 ID, 610 type, 650(ID), 570 own table before/after same-selector transfer of only the new range. When ID differs from type, success still does not prove selector semantics. Do not probe an unrelated ID as destination. |
| Which counters/limits move, and is allocation ownership retained? | Own queries/table and release result before/after transfer; repeat and partial transfer on a fresh range. Cross-class tests require an independently established way to create an experiment-owned destination budget and remain a separate experiment. |
| What does PID-zero protection mean? Are grants additive; does owner access bypass it? | Compare own VA queries/mapping attempts before deny, after deny, after child grant, after revoke; test only owned arenas. |
| Which credential/profile authorizes transfer and ForPID? Which negative PID values are meaningful? | Compare same experiment under its real title/elevated-host identities; test PID 0 wrapper refusal, own PID and live own-child PID. Do not test -1/all-process semantics or guessed privileged profiles. |
| Does a child map the same bytes without owning the token? Are grants checked on remap/mprotect? | Pre-grant map refusal or success, post-grant mapping, bidirectional sentinel coherence; query 572/GetType; 74 after a read-only downgrade. No GPU submission is needed. |
| Prefix progress, invalid later entries and count copyout faults? | Fresh two-entry batch over experiment-owned VAs/tokens; second entry misaligned within the owned allocation, record progress and query each VA. Copyout-fault variants are a later isolated subcase; never infer atomicity from a successful batch. |
| Release, death, fork/exec and token reuse semantics? | Separate fresh parent/child runs with grantee exit, owner release/death and child exec; query owned views after each handshake, then allocate fresh and inspect only the new allocation's zeroing. |

**ASSUMED concrete baseline:** use one 2 MiB type-3 allocation; start the child
before allocating, and exec a small experiment-owned child image if necessary
to ensure it has a fresh aspace. Use pipes for token/PID/phase messages. Try raw
`fork` syscall **2** and record its return; if that process profile refuses fork,
stop this subcase. Do not substitute RFMEM, which cannot establish sharing
between independent address spaces. The child-only fresh-image step is
`raw(59, child_fixture_path, child_argv, child_envp)`, with inherited experiment
pipes, before the parent allocates; record failure and stop if exec fails.
These are the exact intended memory calls
(pseudocode uses `raw` to record both RAX and carry, never libc errno alone):

```c
/* Child waits; all pointer buffers are experiment-owned. L = 0x200000. */
parent_id = raw(609); parent_type = raw(610, -1);
raw(650, parent_id);
raw(570, parent_id, entries11, &count11); /* count11 initially 11 */
container = raw(586, -1);
fd = raw(5, "/dev/dmem0", 2, 0);
raw(54, fd, 0x4008800a, &size);
a = { .start=0, .end=size, .len=L, .align=L, .type=3, .pad=0 };
raw(54, fd, 0xc0288001, &a);           /* stop on error; T = a.start */
P = raw(477, 0, L, 0x33, 1 | (21U<<24), fd, T); /* owner shared view */
/* Write two sentinels only after successful map; record 572 and GetType. */
tr = { .token=T, .len=L, .selector=parent_type, .pad=0 };
raw(54, fd, 0xc018800d, &tr);          /* same class; record full reply */
raw(54, fd, 0xc018800d, &tr);          /* repeat, not a guessed other class */
pr = { .token=T, .len=L, .pid=0, .prot=0 };
raw(54, fd, 0xc018800f, &pr);          /* deny-default subcase */
pr.pid = child_pid; pr.prot = 0x33;
raw(54, fd, 0xc018800f, &pr);          /* only our own live child */

/* Child opens its own dmem0; first reserve an arena it owns. */
cfd = raw(5, "/dev/dmem0", 2, 0);
V = raw(477, 0, L, 0, 0x1002, -1, 0); /* private anonymous reservation */
e = { .va=V, .token=T, .len=L, .prot=0x33,
      .opaque={0,0,0}, .operation=0 }; /* exactly 32 bytes */
done = 0xa5a5a5a5;
raw(548, cfd, 0x10, &e, 1, &done);    /* fixed target is our own arena */
raw(572, V, 0, vq_zeroed, 0x48);
raw(54, cfd, 0xc0208004, &gettype_T);
/* If mapping and query show CPU RW, child checks sentinels and writes ack;
 * parent checks ack only if its own 572 still shows CPU RW. */

/* Separate downgrade/revoke phase on this allocation, with handshakes. */
pr.prot = 0x11; raw(54, fd, 0xc018800f, &pr);
/* Child: query; raw(74,V,L,0x33); query; record promotion result. */
pr.prot = 0; raw(54, fd, 0xc018800f, &pr);
/* Child: query and retry raw(548,cfd,0x10,&e,1,&done); no blind dereference. */
raw(73, V, L);                       /* child removes only its own view */
/* After child acknowledgement: parent releases T and closes its own fd. */
rel = { .token=T, .len=L };
raw(54, fd, 0x80108002, &rel);
raw(6, fd);
```

**ASSUMED measurement discipline:** use the structs/layouts in the operation
table, not compiler-default guesses; preserve canaries and log returned payload
bytes, result/count, PID, identity and every query. Add a fresh child attempt
**before** the grant to the same baseline to establish the access change.
For `DirectMemoryQuery`, use exactly
`{container,flags=0,zero=0,pad=0,T,&info24,24}` with ioctl 0x80288012; record
all three output qwords. Repeat 570 with count reset to 11 at each checkpoint.
An unsupported query must not be interpreted as an empty allocation.

**ASSUMED failure handling:** never use an unreturned token, failed VA, or a
failed query's protection bits. Failures of deny/grant/transfer are logged;
the baseline can still test subsequent calls on the same owned range, clearly
labelled as a failed-precondition subcase. Arm any intentional CPU-fault probe
in a disposable own child; otherwise use queries and avoid dereference.
Timeouts terminate/reap only own children and release only still-owned ranges.
Lifetime variants use fresh allocations and a coordinator child; they do not
continue using a released token or read memory after owner death. Exec/fork
cases record refusal as an outcome and preserve no guessed inheritance rule.

## Retail result

**MEASURED, supervisor-run 2026-10-25:** retail **11.00**, **GoldHEN payload
context**. Full unedited record: [t2_dmem_share.expected](../../tests/experiments/t2_dmem_share.expected),
180 records; final record has `sequence_complete=1`, `cleanup_ok=1`,
`allocation_retained=0`, `allocation_unknown=0`, `reaped=1`, `cut=0`.
No console was contacted for this implementation. References R1..R7 below are
one-based lines in that committed record, not predictions of S24 behavior.

| Question | Interpretation and evidence |
|---|---|
| Selector and repetition? | **MEASURED R1, lines 2–4, 51–86:** ID 0, type 2; selector 2 succeeds twice, payload unchanged. **OPEN:** exact selector meaning beyond own type, other classes/IDs, partial transfers and reversibility. |
| Counters and ownership? | **MEASURED R2, lines 38–49, 57–68, 75–86, 159–175:** the eleven allocated/transfer1/transfer2 comparison tuples and limits agree. Parent retains usable token and successful release. Kind 1 allocation delta is 2 MiB and returns to baseline after release; kind 2 also returns. Fork/setup/process/fd counters make the whole-run snapshots differ. **OPEN:** resource-kind meanings, cross-class movement and live-accounting rules. |
| PID-zero/default semantics? | **MEASURED R3, lines 87–104:** pid 0/prot 0 succeeds; owner's view remains 0x33. Child's pregrant 548 is EACCES/13 with `done=0`; its reserved anonymous VA stays PROT_NONE. **OPEN:** nonzero default masks, explicit self-PID and interactions between defaults and multiple grants. Denial was tested after default-deny, not before it. |
| Authorization and target classes? | **MEASURED R4, lines 23–26, 100–101, 128–142:** this elevated owner can grant, downgrade and revoke its own independently forked child. **OPEN:** ordinary-title authority, foreign non-child PIDs, system-profile requirements, negative PIDs and cross-jail behavior. No guessed service PID was tested. |
| Foreign token, bytes, query and mprotect? | **MEASURED R5, lines 95–98, 118–127, 133–153:** child GetType/DirectMemoryQuery work before grant; granted 548 succeeds with `done=1`, returns VA 8590540800, and 572 reports the owner's token, type 3, prot 0x33. Downgrade to 0x11 leaves existing view 0x33; 74 back to 0x33 succeeds. Revoke leaves that view, while a new 548 is EACCES with `done=0`. **OPEN:** byte coherence, exact mask subset enforcement, a fresh map under downgrade, execute promotion and any GPU access. |
| Prefix progress/count copyout? | **MEASURED R6:** only one entry, success done 1 and access failure done 0. **OPEN:** multiple-entry prefix behavior, malformed later entries, count-zero/limit and copyout faults. No atomic-batch claim follows. |
| Release, death, fork/exec and reuse? | **MEASURED R7, lines 154–180:** child unmaps/closes, is reaped normally, then owner release succeeds. Afterwards owner 572 fails EACCES/13, GetType ENOENT/2, DirectMemoryQuery EACCES/13; final cleanup succeeds. Raw copying fork before allocation succeeded. **OPEN:** owner release/death while grantee still maps, grantee death without explicit unmap, fork with live ranges, exec/PID reuse, allocation/token reuse and zeroing. |

**MEASURED caveat R5:** the parent initialized its own sentinels (line 50), but
child phase 2 has `checked=0 matched=0 ack=0` and owner acknowledgement has
`checked=0` (lines 118,127). The payload's `success()` guard requires raw `rc==0`;
548 returned the positive VA. Therefore the retail record establishes mapping
and query semantics **without a sentinel/coherence measurement**. Its sequence
completion flag means protocol/calls completed. The original `.expected` and
experiment source are preserved, not retrospectively repaired or rerun. Retail
flags include unexplained upper bytes; only the already-established direct bit
is used by this model.

**READ / implementation verdict:** stable cross-process tokens, explicit
map-time grants, global queries and 548 are a CPU memory boot-contract fix.
They require no GPU-produced label or T5 execution. The result supersedes the
original proposal's grant-based persistent VM ceilings and global revocation
on owner release. Cross-class transfer remains refused rather than guessed.
A later S24 may encounter another boundary; this change makes no claim of
## S24 re-run (r81, r82, 2026-10-25)

r81/r82 (mini-syscore boot): `sceCompositorInitWithProcessOrder` succeeds; ShellUI no longer reports
0x80d40009. In r82 a single ShellUI instance initialises PSM (656 ms), storage, LoginMgr, voice
recognition and AppDb, and stays alive for the 300 s run; no process dumps core and no relaunch occurs.

## Approved payload implementation and exact record grammar

Owner approval: **2026-10-25**, experiment-owned memory and own children only;
the **supervisor** runs it through `ps4-abi run` in the GoldHEN payload context.
Source: [t2_dmem_share.c](../../tests/experiments/t2_dmem_share.c). No console
connection was made while implementing or validating it. No retail result or
`.expected` file was supplied in that implementation step; the supervisor
subsequently committed the retail record interpreted above.

**READ tooling:** `ps4-abi-console-run/abi-core/src/run.rs::build` compiles just
the runtime's three units and one experiment C file, links one PIC ELF with
`payload.ld`, and rejects relocations, writable allocated sections and a nonzero
entry offset. There is no second-image installation/child-exec facility in its
run plan. The payload therefore uses raw **fork(2)** and runs its child phase
inside that copied process, before the parent allocates direct memory. A fork
refusal is recorded and ends the experiment without an allocation. This cannot
distinguish fresh-exec behavior; the experiment does not silently use RFMEM.
The normal experiment-host CMake glob also discovers this file, whose only
external definition is `ps4abi_main`; there is no child fixture to deploy.

**READ implementation:** the parent alone calls `ps4abi_record`. The child
uses local stack data, raw syscalls and fixed pipe packets, then raw exit(1);
it never returns to the loader or invokes the inherited logging/libc runtime.
Two owned nonblocking pipes use legacy syscall 42's RAX/RDX fd pair, fcntl(92),
read(3), write(4) and poll(209). Packet transfers have a 3-second deadline,
128-attempt bound and a shared 45-second run deadline, read using
clock_gettime(232, CLOCK_MONOTONIC=4). Reaping is WNOHANG wait4(7), at most
200 attempts separated by nanosleep(240,10 ms); after attempt 20, SIGKILL(37)
may name only the unreaped PID returned by our fork. No wait(-1), service PID
lookup or process-group signal is used. The host-app run budget is 60 seconds.
These bounds cover userspace waits, not a kernel ioctl that never returns;
absence of the next record remains incomplete and needs supervisor recovery,
not an automatic rerun. The app watchdog is not a payload-loader watchdog.

**READ implementation safety:** parent SIGCHLD and SIGPIPE dispositions are
saved/restored using 416. SIGCHLD is temporarily default so our unreaped child
pins its PID; SIGPIPE is temporarily ignored so EOF cannot kill the payload
host. The child blocks asynchronous signals and defaults/unblocks synchronous
SIGILL/SIGBUS/SIGSEGV. No inherited descriptor is closed, other than our own
unused pipe ends. Parent release occurs only after our child is reaped. A
failed release or untrusted successful allocation reply is explicitly retained,
never retried with a guessed token. Canaries cover both sides of output buffers
**and compiler alignment padding** after four-byte counts.

**READ implementation sequence:** snapshot own 609/610/650 identity and own
570 table; fork; open child dmem0; select container 0 in parent (stop on another
container); allocate/map 2 MiB type 3; query and initialize two sentinels only
when 572 verifies CPU RW over the entire direct type-3 view. Transfer twice,
using the observed **610 type**, with queries and budget snapshots after each.
Then default-deny, child pre-grant map attempt/unmap, grant own child 0x33,
child map/query/sentinel acknowledgement, fresh parent query/ack check,
downgrade to 0x11 plus child's 74 promotion attempt, revoke to 0 plus child
548 retry, child unmap/close/exit, reap, parent release/query/unmap/close.
No sentinel access occurs during pre-grant, downgrade or revoke. Ordinary
refusals do not trigger elevation or abort later observations; canary,
transport or child failures stop dependent work and enter cleanup.

Every experiment record has prefix **`sce.dmem_share `** (the harness adds its
usual `<118>` priority). There are at most **191** experiment records: 190
bounded body records and one final `done`; the successful local model emits
180. Other harness stamp/run markers are outside this count. The exact body
grammar is below. `D` is signed decimal, `U` unsigned decimal, `H` unsigned
hexadecimal without a `0x` prefix; `S` is one of the fixed words enumerated
after the grammar. No arbitrary strings, mapping names or service values
are included.

```text
begin version 1 bytes 2097152 record_cap 191 clock_ok U
call stage S op S rc D cf D guards U
armed stage S op S
armed phase U
budget stage S rc D cf D guards U count D valid D
charge stage S index U kind H comparable D limit_same D direction D delta H
nonblock complete D
fork rc D cf D created D
channel phase U complete D
allocation token H length H
vq stage S rc D cf D guards U valid U start H end H offset H prot H type U flags H rw U
type stage S rc D cf D guards U start H end H type U
direct stage S rc D cf D guards U start H end H type U
sentinel stage S checked U matched U
transfer stage S selector D echo_same D
child phase U fatal U done U done_guard U checked U matched U ack U
before phase U prot H
reap rc D cf D guards D reaped D status H killed D
done sequence_complete U reaped U allocation_retained U allocation_unknown U cleanup_ok U cut U records U
```

**READ fixed stages:** `identity`, `setup`, `baseline`, `owner`, `allocated`,
`owner_initialized`, `transfer1`, `transfer2`, `deny`, `denied`, `pregrant`,
`grant`, `granted`, `owner_granted`, `owner_ack`, `downgrade`,
`owner_downgraded`, `revoke`, `owner_revoked`, `finish`, `cleanup`, `released`.
The same stage may have multiple records of different kinds.

**READ `call` operations and raw transport:**

| Operation word | Call |
|---|---|
| `budget_id`, `ptype`, `budget_type` | 609(), 610(-1), 650(own ID) |
| `kill_self_zero` | 20() followed by 37(own PID,0) preflight |
| `sigchld`, `sigpipe`, `restore_sigchld`, `restore_sigpipe`, `child_signal` | 416 save/set/restore; child_signal summarizes 340 plus child fault-disposition setup |
| `pipe_to`, `pipe_from` | 42 register-pair result normalized to rc 0 on success |
| `child_open`, `owner_open`, `owner_close`, `child_close` | 5(dmem0,O_RDWR), 6(owned fd) |
| `container`, `size` | 586(-1); 54/0x4008800a |
| `allocate`, `transfer`, `protect`, `protect_child`, `release` | 54/0xc0288001, 0xc018800d, 0xc018800f, 0xc018800f, 0x80108002 |
| `map`, `reserve` | owner 477(prot 0x33, SHARED\|ALIGNED(21), owned token); child 477(PROT_NONE,ANON\|PRIVATE) |
| `batch` | child 548(own dmem0 fd,0x10,&entry,1,&done), operation 0 |
| `before_vq`, `promote` | child 572 before downgrade/revoke, then 74(owned VA,L,0x33) only on downgrade |
| `child_unmap`, `owner_unmap`, `kill_child` | 73(owned VA,L); 37(own unreaped child,9) |

**READ interpretation:**

- `cf=1`: rc is the raw BSD errno; `cf=0`: actual syscall return, including
  own descriptors/IDs/addresses. `cf=-1,rc=-1` means unattempted. Successful
  fork/reap PIDs are normalized to rc 0; `created`/`reaped` disambiguate them.
  A canary failure makes all associated fields untrustworthy, even with cf 0.
- Phases: **0 READY, 1 PREGRANT, 2 GRANTED, 3 DOWNGRADE, 4 REVOKE, 5 FINISH**.
  A successful phase-0 channel record precedes child's setup/open records;
  later successful replies emit `child`, and failed exchanges emit
  `channel phase N complete 0`. `armed` precedes risky parent operations and
  each child command. The final `done` is absent after a killed/stuck parent.
- `vq` = 572 with a zeroed 72-byte payload; `type` = 54/0xc0208004;
  `direct` = 54/0x80288012 with the selected container, flags/zero/padding 0
  and a guarded 24-byte nested reply. Range fields are emitted only on
  success, intact guards and containment of the queried own VA/token;
  otherwise they are zero/redacted, not evidence of a zero kernel reply.
  `valid=1` requires full 2 MiB VA coverage; `rw=1` additionally requires CPU
  RW, memory type 3 and the direct flag. GPU execution is never exercised.
- Parent/child sentinels are fixed constants; only `checked`, `matched` and
  `ack` booleans are logged. Query name/tail bytes, sentinel contents and
  authinfo words are not logged. No service tokens or PIDs are queried.
- Budget stages: `baseline`, `allocated`, `transfer1`, `transfer2`, `granted`,
  `released`. Each successful valid 570 yields at most 11 `charge` records.
  `kind` includes the returned kind/flag word; absolute limits and used values
  are omitted. Comparison is by the baseline row and identical kind word.
  `direction` is -1/0/1 for decreasing/equal/increasing used bytes, **2** for
  incomparable; `delta` is unsigned magnitude, zero if incomparable.
  `limit_same=-1` means incomparable. The last budget stage is named
  `released` even after a failed release; check its preceding call result.
- `done`'s count includes itself; `cut=1` or `cleanup_ok=0` forces
  `sequence_complete=0`. Sequence completion means calls/handshakes completed,
  **not** that retail granted sharing or sentinels were accessible.
  `allocation_retained=1` means release was unsafe, failed, or was skipped
  because the child was not reaped. `allocation_unknown=1` means allocation
  appeared successful but its reply could not safely identify a release token.
  A failed post-release owner unmap can mean release already revoked that VA;
  inspect the release return and subsequent queries. No second release occurs.

**READ offline validation:** [host syscall doubles](../../tests/experiments/host/dmem_share_doubles.c)
use real local fork/pipes and a temporary-file backing, with explicit synthetic
permission answers. [Tests](../../tests/experiments/host/test_dmem_share.py)
exercise coherence, ordering, selector-vs-ID distinction, refusal paths,
PROT_NONE-backed invalid queries, padding/canary faults, EOF/fragmentation/EINTR,
child timeout/reaping and retained allocation reports. These are safety tests,
not PS4 oracles. The repository's `tests/orbis/build.py::build_payload` uses
the harness's flags/runtime/linker/checks without calling its console sender.

**MEASURED-HOST (2026-10-25):** all **89** experiment-host tests pass, including
the **11** dmem-sharing tests. ASan/UBSan host doubles complete without sanitizer
errors; the successful model emits **180** records, checks bidirectional
sentinels, and leaves no child or experiment pipe open. The payload builds with
**pinned LLVM 22.1.8** through `build_payload` and passes its entry/relocation/
writable-section checks. Only `ps4abi_main` is externally defined in the
experiment object. Contracts check, note links and `git diff --check` pass;
new untracked files were also checked with `git diff --no-index --check`.
Artifacts: `/private/tmp/t2-dmem-share/{all-host,model,contracts}.log` and the
build-only payload below that directory. Commands used locally:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/experiments/host
python3 tools/contracts/contracts.py check
git diff --check
```

No console sender, network operation, S24, bd, commit, architecture/ADR edit
or kernel-code change was performed. These checks do not measure retail ABI
acceptance, accounting, protection or process-creation permissions.

## Target implementation and validation

**READ implementation:** `sce_dmem.c` owns the jail-filtered token registry,
per-interval grants, same-class transfer/query ioctls and retained backing.
`sce_dmem_batch.c` implements the narrow 548 adapter through 477;
`sce_vm.c`/`sce_vm_query.c` carry checked backing/token metadata.
Process state creates/forgets unique grant identities; copying fork also
refuses imported direct views. Blockpool/codec use the central token exporter,
so they do not leak owner-local offsets after the namespace change.

**MEASURED-HOST/TARGET, not additional retail evidence:**
[sharing host checks](../../tests/orbis/test_dmem_share.py) execute production
477/548/572/dmem with separate aspace/VM contexts and ASan/UBSan. They cover
pregrant queries/denial, grant/downgrade/revoke, partial interval permissions,
74 independence, native/cross-prison/foreign-owner refusal, ordinary-child versus
system non-child authority, stale process identity within a shared aspace,
exec generation, owner exit with a surviving view, backing references,
invalid/unsupported batch inputs, prefix progress and count-copyout preflight.

The [two-process guest](../../tests/orbis/images/dmem_share.c) repeats the
2 MiB/type-3 sequence using raw syscalls, owned pipes, 3-second handshakes and
bounded own-child reaping. Its sentinel reads follow a successful live direct
query. It tests bidirectional CPU coherence locally, preserved existing mappings
across downgrade/revoke, denied remaps, copying-fork refusal with an imported
view, cross-class refusal, stale token rejection, the ASSUMED retained-backing
release policy, and real Sony exec losing its grant while keeping its PID.
These local coherence/lifetime results do not turn the OPEN retail questions
into retail facts.

Validation commands and results for this implementation are recorded below.
The VM uses a private scratch qcow2 overlay and rebuilt module/fixtures, with
network devices removed; the base image and shared build outputs are not changed.
No S24, console sender, bd, commit, protected-path edit or architecture/ADR edit.

| Check | Result |
|---|---|
| `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis` | **659 tests, OK; 8 skipped** (optional/environment-dependent cases). New sharing host driver runs with ASan/UBSan. |
| `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/experiments/host` | **89 tests, OK**; committed retail payload/record unchanged. |
| `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tools/contracts` | **117 tests, OK**. |
| `python3 tools/contracts/contracts.py check` | **PASS**, 365 syscalls / 39 structs; generated syscall table/layouts agree. |
| Target compile/link of the full Orbis module against the pinned FreeBSD headers | **PASS**, scratch outputs only. |
| Focused VM: `tests/orbis/run.py --no-build --no-image --only dmem_share --only dmem --only gc_boot --only mmap_bits --only mname` | **24/24 PASS, PARTIAL**; groups setup/memory/dmem/dmem_share/gc_boot/mname. 7/226 named contract records selected, full gate not evaluated; runner exit **5** denotes partial coverage. Clean poweroff. |
| Note local links; `git diff --check`; whitespace check for each new file with `git diff --no-index --check /dev/null FILE` | **PASS**. |

Artifacts are under `/private/tmp/op-dmem-share/`: `host.log`,
`experiments.log`, `contracts-tests.log`, `contracts-final.log`, `compile.log`,
`vm-final.log`, `results.log`, `console.log` and `coverage.json`. The scratch
module, fixtures and offline qcow2 overlay are also there. This is validation
of the chosen implementation, not a retail lifetime/authorization measurement
and not an S24 result. All changes remain uncommitted.

### Lifecycle regression follow-up (2026-10-25)

Two implementation races were found in review: dropping a target reader before
publication allowed a dead generation to consume a grant slot, and retained
GC/codec aspace references delayed withdrawal of an exited owner's tokens.
Publication now retains its reader through unlock and checks the target's live
flag under the registry lock. Process detach clears grants immediately and
withdraws each pool after its last live owner; final reference release still
reclaims its retained allocations and objects, even after registry withdrawal.

The [host lifecycle test](../../tests/orbis/test_dmem_lifecycle.py) executes the
production `sce_proc_exec`, `sce_proc_free`, `sce_proc_release` and dmem ioctl
paths with a hook between target lookup and publication. It alternates exec and
exit for 128 iterations, tests both serialization orders and interrupted-lock
cleanup, and distinguishes an RFMEM owner from a retained device reference.
It never calls pool/aspace destruction directly.

The [guest lifecycle cases](../../tests/orbis/images/dmem_lifecycle_test.h), run
by `dmem_share`, exercise 72 real exec generations and 72 exiting RFMEM children
concurrently with grants; the parent remains a live owner of the shared pool.
Separate forked owners allocate and grant to their own children, then exit or
exec while the children keep inherited `/dev/gc` descriptors. Handshakes and
waitpid/exec acknowledgements place new queries and both 477/548 attempts after
owner detach and before GC close. Those attempts must fail; the existing
mapping's 572 metadata and sentinel must survive both detach and GC close.
These are emulator policy regressions, not new retail lifetime measurements.

Validation of this follow-up used a scratch image and a full 55-object Orbis
module rebuild against the pinned headers, including CTF conversion/merge and
link. Shared build outputs and the base image were unchanged; no S24 was run.

| Check | Result |
|---|---|
| Host suite: `python3 -m unittest discover -s tests/orbis -p 'test_*.py'` | **666 tests, OK; 8 skipped**. Final lifecycle allocation-accounting and guest-build reruns also pass. |
| Dmem host group: `python3 -m unittest discover -s tests/orbis -p 'test_dmem*.py'` | **29 tests, OK**, including the deterministic real process lifecycle harness under ASan/UBSan. |
| Final focused VM: `--only dmem --only dmem_share --only scanin --only mempool --only mmap_bits --only gc_boot --only codec_boot` | **26/26 PASS, PARTIAL**, including both 72-generation exec/exit loops and sole inherited-GC-reference owner exit/exec cases. |
| Full Orbis VM, same kernel and preceding exec/owner-lifetime fixture | **274/274 PASS; 10 firmware/title checks skipped**, exit **5**; all **226 named** contract checks passed. The final focused run adds the explicit 72-child RFMEM exit stress. |
| `python3 tools/contracts/contracts.py check`; `git diff --check`; new-file whitespace | **PASS**. |

Follow-up artifacts are under `/private/tmp/comperr-life/`: `module-build.log`,
`contracts.log`, `full.log`, `focused-final.log`, `lifecycle-final-host.log`,
`dmem-final-host.log`, and the `run/` (full VM) and `focused/` result directories.
The full host-suite log is `/private/tmp/comperr-lifecycle-host-all.log`.

## Appendix: all allocation/release dynamic importers

**READ:** A = AllocateDirectMemory; M = AllocateMainDirectMemory;
I = AllocateDirectMemoryForMiniApp; R = ReleaseDirectMemory. Exact paths follow;
an import can be unused. The sharing-specific direct sites are in the earlier table.

| Module | Imports |
|---|---|
| `system/common/lib/LoginMgrUIProcess.self` | R |
| `system/common/lib/LoginMgrWebProcess.self` | R |
| `system/common/lib/SecureUIProcess.self` | R |
| `system/common/lib/SecureWebProcess.self` | R |
| `system/common/lib/UIProcess.self` | R |
| `system/common/lib/WebBrowserUIProcess.self` | R |
| `system/common/lib/libSceCamera.sprx` | A, R |
| `system/common/lib/libSceFont.sprx` | A, R |
| `system/common/lib/libSceFontGs.sprx` | R |
| `system/common/lib/libSceGnmDriver.sprx` | A |
| `system/common/lib/libSceGnmDriverForNeoMode.sprx` | A |
| `system/common/lib/libSceHttp.sprx` | R |
| `system/common/lib/libScePsm.sprx` | A, R |
| `system/common/lib/libSceSsl.sprx` | R |
| `system/common/lib/libSceVideoCoreServerInterface.sprx` | M, R |
| `system/common/lib/libSceVideoNativeExtEssential.sprx` | M, R |
| `system/common/lib/libSceVrTracker.sprx` | A, R |
| `system/priv/lib/libSceGnmDriver_sys.sprx` | A |
| `system/sys/GnmCompositor.elf` | A, I, R |
| `system/sys/SceVdecProxy.elf` | A, R |
| `system/sys/SceVencProxy.elf` | A, R |
| `system/vsh/app/NPXS20119/eboot.bin` | A, R |
| `system/vsh/app/NPXS21003/eboot.bin` | M, R |
| `system/vsh/app/NPXS21004/avbase.elf` | M, R |
| `system/vsh/app/NPXS21004/becore.elf` | M, R |
| `system/vsh/app/NPXS21006/eboot.bin` | R |
| `system/vsh/app/NPXS21007/BgmPlayerCore.self` | M, R |
| `system/vsh/app/NPXS21007/BgmPlayerCore2.self` | M, R |
| `system_ex/app/NPXS20113/BdmvPlayerCore.elf` | M, R |
| `system_ex/app/NPXS20113/BdvdPlayerCore.elf` | M, R |
| `system_ex/app/NPXS20113/bdj.elf` | A, R |
| `system_ex/app/NPXS20114/eboot.bin` | A, R |
| `system_ex/app/NPXS20118/eboot.bin` | A, R |
| `system_ex/app/NPXS20118/gaikai-player.sprx` | A, R |
| `system_ex/app/NPXS20120/avbaseMiniApp.self` | M, R |
| `system_ex/app/NPXS20120/avbaseminiappforneo.self` | M, R |
| `system_ex/app/NPXS21021/eboot.bin` | A, R |
| `system_ex/app/NPXS21021/gaikai-player.sprx` | A, R |
