# T2 cpuset barrier — op-mol.15

Initial research, 2026-10-22; the supervisor's console results and the later
implementation are recorded below. **The r20 ID 3 is the result of a current-process query, not a Sony
constant. SysCore deliberately aborts when modifying that set fails.** The
implementation should give Orbis processes mutable base sets below the jail
root and translate handles consistently. Relaxing FreeBSD's jail-root check
would change the wrong contract.

## Evidence and scope

**MEASURED VM** means the existing S24 r20 capture under
`$MAKEOBJDIRPREFIX/s24/runs/r20-metadbg`, with
`MAKEOBJDIRPREFIX=/Users/mikolajmikolajczyk/src/orbkit-dev/obj`.
**READ** means source or local ELF inspection; **PROPOSED** means a design
choice; **UNKNOWN** means the supplied evidence does not answer it.

Following [chapter 11](../architecture/11-contracts.md), orbdata facts are
referenced, not duplicated as an ABI dataset. The reference revision throughout
is `orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, from
[`contracts/orbdata.lock`](../../contracts/orbdata.lock). For this no-git task,
a read-only Python object/pack reader resolved that commit's tree, reconstructed
objects and verified their object hashes. The three files below match the
working copies byte for byte. No git command was invoked.

| Fact reference at that revision | Use here |
| --- | --- |
| `measured/ps4/libkernel/core.json#functions.{itioQwmJGys,BiHHifIvX88,DGY7qWLcHGA,Pdgml4rbxYk,0Ma-LQjv6So}` | Syscall identities, argument use, thin-wrapper evidence and availability in other images. See the existing contract entries rather than maintaining another arity/stub table here. |
| `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1790]`, `[address=0x17b0]`, `[address=0x17d0]` | The getid/getaffinity/setaffinity stub evidence already used by the contracts. |
| `measured/ps4/libkernel/core.json#functions.5KWrg7-ZqvE.stub_calls`, `#functions.Jb2uGFMr688.stub_calls` | pthread set/get affinity reach the respective cpuset syscalls. |
| `measured/ps4/libkernel/core.json#functions.{bt3CTBKmGyI,rcrVFJsQWRY}.flows`, `#functions.{5KWrg7-ZqvE,Jb2uGFMr688}.call_constants` | Sony pthread wrappers and their fixed buffer-size calls. |
| `external/ps4libdoc/known-names.json#names` | Names of import/export NIDs. Historical external import listings alone do not establish 11.00 control flow or successful retail returns. |

There is no `measured/ps4/images/SceSysCore.elf/` in this orbdata checkout.
`images/libSceSysCore.sprx` is a different image. The remaining static evidence
uses chapter 11's supplemental `read:<image>@11.00#<VA>` notation. Addresses
are module-relative VAs, never file offsets. Local images were read from
`obj/ps4fw-11.00/11.00/`, with the identities already recorded in
[S23 §1](s23-syscore-boot.md#1-evidence-and-limits-of-the-result).
The reader used ELF program headers, SCE symbols/relocations and Capstone 5.0.7.
The local libc image used for the abort attribution has SHA256
`f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1`.
No Sony bytes, instruction listings or translated Sony code are included here.

## What the five calls mean in the observed Sony code

The numeric level/which vocabulary below follows the FreeBSD source:
levels `1=ROOT`, `2=CPUSET` (named base), `3=WHICH` (target affinity);
whiches `1=TID`, `2=PID`, `3=CPUSET`. This interpretation agrees with the local
call sequences; the proposed console probe checks it without changing a set.
Use a signed 64-bit `id_t`, a 32-bit set ID output and the caller's sized mask.

| Caller and reference (READ unless marked) | Operation and arguments |
| --- | --- |
| SysCore main, `read:SceSysCore.elf@11.00#0xeea` | **486**: `(2, 2, -1, &saved_system_set)`. This obtains the current process's named base, not its thread-specific anonymous affinity. Failure logs and skips the set modification. |
| SysCore main, `#0xf67` | **488**: `(2, 3, saved_system_set, 16, &mask)`. Low mask is selected by dipswitches; the upper word is zero. **MEASURED r20:** the saved ID is 3, and this call returns EPERM. The trace records only the first four arguments; the pointed-to mask is established by the ELF and the preceding log. |
| SysCore spawn child, `#0x17bed`, `#0x17c29`, `#0x17c61` | After setting a budget, skips this branch for process type 2; otherwise queries resource kind 4 and, on success, calls **484** with a set-ID output pointer. It then calls **488** `(3, 2, getpid(), 16, &resource_mask)` with zero upper word. The set ID is dynamically returned, not a literal. Setaffinity failure logs and continues toward exec. This is a different failure policy from main. |
| SysCore change-set helper, `#0x2f570` | Serializes with a mutex; **486** `(2, 2, -1, &old_set)` at `#0x2f5bd`; **484** `(&new_set)` at `#0x2f5cc`; **485** `(2, target_pid, new_set)` at `#0x2f60b`; **488** `(2, 3, new_set, 16, &requested_mask)` at `#0x2f636`; **485** `(2, -1, old_set)` at `#0x2f64c`. It restores SysCore's own set after temporarily creating/entering the new one. Creation/query failure returns an error; failure to restore SysCore's set aborts. |
| libkernel pthread set/get wrappers; orbdata flow/stub references above; `read:libkernel_sys.sprx@11.00#0x41ff`, `#0x425e`, `#0x42df`, `#0x433e` | **488/487** use `(3, 1, tid_or_minus_one, caller_size, caller_mask)`. The current pthread uses -1; another pthread supplies its TID. Sony `scePthreadSetaffinity`/`scePthreadGetaffinity` use a 16-byte temporary mask; pthread `_np` interfaces accept a size. These paths return errors to their caller rather than unconditionally aborting. |
| libkernel thread-attribute snapshot, `read:libkernel_sys.sprx@11.00#0x4499` | **487** `(3, 1, target_tid, attribute_buffer_size, attribute_buffer)`. Thread-start affinity also reaches **488** `(3, 1, new_tid, size, mask)` at `#0x7ea8`. |
| libSceJitBridge, `read:libSceJitBridge.sprx@11.00#0xd5b`, `#0xd98` | If decimal `JITBRIDGE_CPU_AFFINITY` is in 1..8, **484** creates a set; **488** `(2, 3, returned_set, 16, &one_bit_mask)` selects CPU `value-1`. Creation failure skips this tuning. |
| Video compatibility module, `read:libSceOrbisCompatForVideoService.sprx@11.00#0x245d`, `#0x24b5` | Same environment variable/range and dynamic creation; **488** `(2, 3, returned_set, 16, &one_bit_mask)`. |

A census of the local 541 ELF images under `system` and `system_ex` found direct
imports of these five functions in SysCore and the two compatibility/JIT
modules above. It found no additional direct importers. This does not exclude
calls through pthread APIs, indirect lookups, generic syscall entry points,
unseen images or games outside this corpus. In particular, the r20 count of
one SysCore **487** does not identify its call-site arguments; constructor
affinity reads through libkernel are described in [S05 §3](s05-init-libkernel.md).

`sceKernelSetAffinityMask` and `sceKernelGetAffinityMask` are **not verified
exports** here: neither name occurs in the referenced known-name map, and
their computed NIDs are absent from all three local 11.00 libkernel export
tables. Do not silently invent implementations under these names. The verified
Sony affinity names here are `scePthreadSetaffinity`, `scePthreadGetaffinity`,
their attribute counterparts, the pthread `_np` APIs and the cpuset functions.
The ordinary and web libkernel tables do not export 484/485; the system variant
does. Addresses in the ordinary libkernel facts must not be applied blindly
to `libkernel_sys`.

### Who creates ID 3, and what ExpandCpuSetMode changes

**MEASURED VM + READ:** SysCore reaches the r20 failure before calling 484/485
on this execution path; their counts are absent. Its 486 result names an
inherited base. On our FreeBSD boot, root/default/kernel sets are made by
`cpuset_thread0`, and a jail gets another numbered root from
`cpuset_create_root`. The first dynamic number is 3. The prior native
`cpuset-base` experiment in [M3 jail §4](m3-sony-jail.md) independently
documents the dedicated jail root refusing even a same-mask update. Thus r20
is consistent with SysCore inheriting the jail root as its base; it does not
prove Sony reserves ID 3 for a system partition. Confirm the actual VM root
ID with the read-only queries below before implementation.

**READ:** Sony userspace demonstrably creates additional sets: the spawn
child and the change-set helper use 484; JIT/compat modules do too. **UNKNOWN:**
the origin and numerical identity of SysCore's *retail inherited* base.
Neither orbdata's user-library facts nor this VM trace establish whether
Sony's kernel creates that particular set during boot or an earlier launcher
creates it. A post-boot getter can reveal IDs and masks, but cannot by itself
prove the creator. That requires an earlier boot trace or a kernel-side
provenance analysis, not a guess based on a small ID.

**READ:** `read:SceSysCore.elf@11.00#0x16380` is the process monitor's
`setExpandCpuSetMode`. It stores a mode flag and updates the tracked
`m_expandCpuSetPids` through the helper at `#0x2f570`. Disabled selects CPUs
6–7 (`0xc0`); enabled adds CPU 5 (`0xe0`). `#0x15e60` applies the current
policy when adding a qualifying PID. The constructor path enables it at
`#0xf590`; application-state paths can disable or recompute it, including
`#0x1f644` and `#0x20fa3`. These are selected tracked processes, not proof
that every system process or every game gets that mask.

The later main-thread `System CPU cores` selection is separate:
`read:SceSysCore.elf@11.00#0xf01` selects `0xff` if dipswitch 0x40 is set;
otherwise it selects `0x80` if 0x41 is set, or `0xc0` if neither is set.
The r20 log selects `0xc0`. Consequently, seeing `ExpandCpuSetMode : enable`
does not imply the later main-thread setaffinity should request `0xe0`.

## Masks, readback and the fatal PC

| Mask/result | Evidence and limit |
| --- | --- |
| `0xc0` main-system request; `0x80` / `0xff` alternatives | READ selection above; `0xc0` is also MEASURED as a VM log, not a retail getter result. |
| `0xc0` disabled / `0xe0` enabled for tracked PIDs | READ process-monitor policy. Successful retail installation/readback is unmeasured here. |
| Per-spawn resource mask | READ load from budget resource kind 4; numerical resource value and its retail readback are UNKNOWN. |
| One selected CPU, 0..7 | READ JIT/compat environment-controlled policy. No runtime observation of that environment setting. |
| A game's available/effective mask and base ID | UNKNOWN in the supplied captures. `0x3f` is the eight-CPU complement of `0xc0`, not evidence of what a game reads. Neither six-core nor seven-core retail allocation follows from the current evidence. |

487 must distinguish the named base mask from effective PID/TID affinity;
the base can contain CPUs excluded by a thread's smaller mask. The wrappers
above read the latter. Do not synthesize the same constant for every query.
The r20 capture proves neither successful game startup nor a retail mask
returned to system services. No retail getter result has been added to an
`.expected` file.

**MEASURED VM:** `terminal.txt:14,30–31` records enable, then the system mask,
then errno 1. `trace.txt:794–795` records failed 488 followed immediately by
signal-send 10 to SysCore. Its summary (`:1054–1056`) counts one each of
486/487/488; fs_cleaner also makes one 487. `cores.txt:270,295–298` has the
main PC `0x8000c5954`, with saved return `0x401175`. The mapped libc base is
`0x800090000`.

**READ:** the export table identifies `abort` at
`read:libSceLibcInternal.sprx@11.00#0x35950`; the stopped PC is inside it at
`#0x35954`, the deliberate software-interrupt trap. SysCore's nonzero-result
branch at `read:SceSysCore.elf@11.00#0x115b` prints errno and calls that abort
export at `#0x1170`; its return address is exactly `#0x1175`. Thus **failure
is fatal by design on this branch**, for any failed setaffinity, not just
EPERM. The SIGBUS is the native handling of Sony's abort trap; it is not
evidence of a mask-pointer alignment fault. Successful 488 will remove this
specific abort cause; it does not establish that the next boot barrier passes.

## Current OpenProspero and stable/15 behavior

[`contracts/orbis/syscalls.toml`](../../contracts/orbis/syscalls.toml) marks
484/485 `freebsd, missing`; their generated slots are `nosys` and return
ENOSYS. 486–488 are `freebsd, partial` and dispatch directly to native
`sys_cpuset_getid`, `sys_cpuset_getaffinity`, `sys_cpuset_setaffinity`.
[`orbis_sysvec.c`](../../kernel/sys/compat/orbis/orbis_sysvec.c) clones the
native amd64 sysentvec and installs the generated Orbis table. There is no
ID translation, CPU-role policy or mask adaptation in this path.

Source references below are `sys/kern/kern_cpuset.c` in the local
`freebsd-src`, at the stable/15 pin recorded in `tools/pins`
(`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`), and `sys/kern/kern_jail.c`.

- `cpuset_thread0` creates native 0 (root/read-only), 1 (default) and 2
  (kernel); dynamic allocation starts at 3. These are FreeBSD numbers, not
  Sony role assignments. `cpuset_create_root` creates the dedicated jail root
  below its parent's set and marks it `CPU_SET_ROOT`.
- `cpuset_lookup` permits jailed callers to see only their jail's set and
  descendants. `cpuset_which(CPU_WHICH_CPUSET, -1)` references the current
  named base; a positive number is looked up with that jail boundary.
  An inaccessible/nonexistent set returns ESRCH. PID/TID resolution uses
  `p_cansched` and the usual process/jail visibility checks.
- `kern_cpuset_getid(2, PID, -1)` returns the named base; ROOT walks to the
  dedicated root. `kern_cpuset_getaffinity` implements the base/effective
  distinction above; PID at WHICH returns the union over its threads.
- At level CPUSET, 488 resolves the target and its base, then calls
  `cpuset_modify`. That requires `PRIV_SCHED_CPUSET`, **and independently
  refuses changing the caller's dedicated jail root with EPERM**, even if
  the caller is root and the new mask equals the old one. Root jail users
  may have this scheduling privilege (`prison_priv_check` permits it);
  that does not bypass the dedicated-root rule. `CPU_SET_RDONLY` is another
  EPERM source. The one syscall trace does not discriminate these branches.
- Nonempty masks must fit the permitted root and leave descendants nonempty:
  outside-root bits give EINVAL; empty input/empty descendants can give
  EDEADLK. IRQ affinity has its separate interrupt scheduling privilege;
  there is no reason to expose that through this compatibility work.
- The user affinity helpers honor the supplied byte count, copy masks in/out
  and check excess bits. Get returns ERANGE if a valid CPU cannot fit in the
  requested buffer; bad pointers give EFAULT. A 16-byte call is not itself
  the cause of r20's EPERM. Existing tests use 128-byte buffers and only
  narrow/restore the current thread's affinity; they never exercise mutating
  a named system base or creating/reparenting sets.

## Proposed personality design — no FreeBSD patch

Use per-prison Orbis state holding references to child sets and the guest
handle map, with lifetime/locking integrated with the existing Orbis jail
state. No host-global ID assumptions or privilege bypasses.

1. **Create a role hierarchy before the first Orbis constructor runs.**
   Prefer eager creation during jail startup: a mutable system base and a
   mutable game base, both children of the dedicated jail root. Attach each
   process to the appropriate base before exec; do not put all processes in
   the system set, or SysCore's update will constrain games too. Fork/exec
   preserves its assigned role until an explicit spawn/budget decision or
   485 changes it. Per-process sets created by SysCore remain separate
   children as native 484 semantics require. Sony's budget resource kind 4
   must ultimately agree with this policy; its numerical game value remains
   a console question.
2. **Guest IDs describe guest objects.** Keep a bidirectional map: jail
   envelope, system base, game base and dynamically created sets. Tentative
   aliases `1=envelope`, `2=game`, `3=system` would preserve the r20 system
   handle, but are **implementation choices pending the probe**, not retail
   facts. The important requirement is that self 486 returns the handle of
   the process's assigned child and that feeding it to 488 reaches that same
   child. Never equate literal guest 3 with native 3. ROOT reads resolve to
   the envelope; root writes remain EPERM. If the console contradicts these
   aliases, choose aliases from the measurement before freezing a contract.
3. **Respect the native API boundary.** `cpuset_create` and `cpuset_modify`
   are static in `kern_cpuset.c`; a module cannot call them as if exported.
   An eager native jail-start helper can create sets with native 484 and
   supply their IDs through a future, constrained per-jail Orbis configuration
   interface. Hold references before the helper exits. Use exported
   `cpuset_which`/`cpuset_setproc_update_set` and `kern_cpuset_*` where suitable;
   never edit `cs_mask` directly. Native 484 itself already creates a jail
   child and attaches its caller. A future Orbis 484 wrapper can preserve
   that user-pointer/copyout operation and register the resulting set under
   an opaque dynamic guest handle, avoiding a fabricated kernel pointer for
   the native syscall's copyout. Use a separately allocated guest handle range for dynamic
   objects; native IDs can be recycled and must not be assumed to avoid the
   reserved aliases. If wrapping native 484, reserve the guest handle first,
   identify/pin the created set from the caller's resulting membership, and
   rewrite the output with the guest handle before returning. The native
   call has already attached the process: a fault on this final copyout must
   return EFAULT and retain a coherent mapping for the attached set, not
   pretend creation never happened. Serialize mapping publication and
   membership changes, and test copyout/attachment failure paths explicitly.
   This avoids requiring a new FreeBSD creation API. A lazy design would
   still need a legitimate creation mechanism, one-time initialization and
   failure cleanup; lazy allocation alone does not solve the private API.
4. **Translate all five operations together.** 484 creates/attaches and
   returns a new registered handle; 485 translates its *setid* argument
   separately from its target PID; 486 reverse-translates outputs; 487/488
   translate IDs only for the CPUSET selector, keeping PID/TID namespaces
   intact. Resolve -1 according to the selector, not as a map key. For
   PID/TID level CPUSET, resolve the process's assigned base. ROOT must not
   become a back door to modifying the system child or native parent root.
   Keep native process scheduling checks and privileges on every mutation.
   A dynamic handle must refer to a registered jail-local set; unregistered
   native numbers and IDs unmapped in this prison return ESRCH, never fall
   through to global lookup. Equal role aliases in two prisons resolve only
   to each caller's own objects. Unsupported level/which combinations
   return EINVAL. Do not claim 484/485 implemented until their lifecycle is
   covered; they are real later call paths, not optional stubs.
5. **Make masks executable and getters truthful.** Let `U` be the online
   CPUs allowed by this jail and representable by the guest ABI. For a
   supported role update, intersect the requested mask with `U`; enforce it
   on the child and return that installed mask through subsequent getters.
   Preserve base versus effective thread/PID behavior and zero the rest of
   the caller's sized output. Do not report Sony's eight CPUs if scheduling
   cannot use them. For the first faithful run, use an eight-vCPU VM with
   CPUs 0..7 allowed: `0xc0` and `0xe0` then survive clipping unchanged.
   On a smaller VM, clipping `0xc0` can be empty. The initial research
   considered fallback placement, but the owner's 2026-10-22 decision below
   supersedes that alternative: reject fewer than eight CPUs before Sony
   startup. No fallback or logical-core remapping is implemented. An empty
   effective set keeps EDEADLK; broader CPU renumbering is a separate bead.
6. **Own the lifetime.** Hold mapped set references, inherit membership on
   fork and retain it on exec, drop anonymous thread masks normally, clean
   mapping entries without prematurely destroying a set still assigned to
   a process, and release all prison references on teardown. Recycled native
   IDs cannot resurrect stale guest handles. Limit dynamic sets and serialize
   racing creations and set changes. Native FreeBSD sysvec callers retain
   native behavior, including the dedicated-root EPERM test.

This design addresses the measured barrier without editing
`sys/kern/kern_cpuset.c`. It is a research proposal, not a readiness claim for
the new configuration interface, role classification or dynamic lifecycle.

## Validation for the implementation step

- Reproduce r20's exact sequence in an Orbis test: 486 `(2,2,-1)` followed
  by 488 `(2,3,returned,16,{0xc0,0})`; read through both that handle and the
  calling PID. Verify actual thread scheduling eligibility as well as output.
- Test 484 → getid → attach another PID with 485 → set/read the new base →
  restore the creator's original set, matching `#0x2f570`. Include fork,
  exec, exit, concurrent creation, reference cleanup and stale-handle reuse.
- Test `0xc0`/`0xe0` transitions on a tracked child, ensure unrelated game
  and native processes keep their masks, and distinguish base reads from
  narrowed thread reads and PID unions. A readback-only success stub fails
  this test because it does not affect scheduler eligibility.
- Cover eight-, fewer- and restricted/noncontiguous-CPU jails; explicit empty
  masks, clipped-empty role masks under the selected boot policy, upper words,
  16/128-byte buffers, short buffers, bad pointers and excess nonzero bits.
- Exercise unknown and cross-jail handles, invalid selectors, wrong privilege,
  noncurrent PID/TID access and ROOT writes. Preserve native jail-root EPERM
  and IRQ denials. Run the existing `start_syscalls` and `freebsd_state`
  checks after the targeted tests; regenerate syscall tables from contracts
  when their classifications change.
- Supervisor repeats S24 with full 486/487/488 arguments and mask capture:
  successful 488, coherent immediate readback, no return to libc abort from
  SysCore `#0x1170`, and continued boot. A later stop is a separate barrier.

## Proposed console experiment and remaining questions

[`tests/experiments/t2_cpusets.c`](../../tests/experiments/t2_cpusets.c)
follows `t2_dev_list.c`: only the framework entry is global, raw syscalls
capture carry/errno, and there are no pointer tables or writable globals.
It issues only getpid, 486 and 487, never 484/485/488. It queries IDs 1..5
with CPUSET at levels 1..3; its own explicit PID, PID=-1 and TID=-1 at
the same levels; and the returned current base even when outside 1..5.
The output includes both mask words, output sentinels and guards. Interpret
the output only after a zero return with clear carry; failed calls retain
sentinels. Some level/which combinations may legitimately return EINVAL.

The supervisor should first run it in the VM/native comparison and in the
11.00 system host, preserving firmware, process identity, elevation and raw
logs, then arrange the same *read-only* experiment in a game host if needed.
GoldHEN's elevated SceSpZeroConf host is not SysCore or an unmodified retail
game; it cannot answer all three contexts by itself. No console was contacted
for this research. There is deliberately no invented `.expected` result.

Questions to settle before freezing retail role IDs/masks:

1. Which of IDs 1..5 exist in each host? What do ROOT, base and effective
   queries return, including each host's actual base outside that range?
2. What do SysCore, an ordinary system service and a game read back before
   and after application launch? Are role sets shared, process-local or
   inherited from an earlier launcher? A post-boot observation alone does
   not identify a set's creator.
3. What is resource kind 4's returned CPU mask for the relevant budgets and
   process types? Which PIDs join `m_expandCpuSetPids`, and does their mask
   change from `0xc0` to `0xe0` when expansion is enabled?
4. Does the kernel reject any query by visibility/privilege rather than
   absence? Record errno instead of assigning a role from the number.
5. Which boot policy should T2 support on VMs without CPUs 5–7: require the
   faithful eight-vCPU configuration, or allow documented overlapping role
   sets? This is an OpenProspero policy choice, not a console fact.

The getter probe answers existence/masks for its host only. It cannot measure
setter permissions or mutation behavior without a separately authorized
experiment, and it does not discover game masks by changing global sets.

## Console measurement (supervisor, 2026-10-22)

The experiment is `tests/experiments/t2_cpusets.c` and its output is `t2_cpusets.expected`. It ran on a PS4 11.00 retail console through `ps4-abi run`, in GoldHEN's host process SceSpZeroConf (pid 198, an elevated system process). It is read-only.

- **MEASURED: the visible numbered sets are 0, 1, 2 and 5.**
  - 1 and 5 have mask `0xff`, all 8 cores. 2 has mask `0xc0`, cores 6 and 7.
  - Asked at level 1 (root), all of them answer root set 0 with `0xff`.
  - Ids 3 and 4 return ESRCH. They either do not exist or are not visible to this process at measurement time.
- **MEASURED: this system process lives in set 2, and its process and thread masks are `0xc0`.** The "base" getid gives 2, and level 3 (which) for the pid and the tid gives `0xc0`. This matches SysCore's log `System CPU cores: c0`: system processes run on cores 6–7.
- **MEASURED: getid at level 3 for a pid or tid returns EINVAL (22).** That is native FreeBSD behaviour.
- **Consequence:** id 3, which SysCore got from its own getid in our VM (r20), is our jail's numbering, not a Sony constant. This agrees with the READ finding above that id 3 is not hard-coded. On retail SysCore's set is likely 2 or a set created for it; that is not measured, because SysCore's pid was not probed.
  - **Design input:** the jail needs a cpuset that SysCore may change (setaffinity on its own set), with masks within the root mask. The retail system mask is `0xc0`, and the root set has all 8 cores.

## Implementation

op-mol.15, 2026-10-22. The supervisor additionally supplied the retail budget
kind 4 results from `t2/budgets`: system budgets return `0xc0`, and ptype 0
(game) budgets return `0x3f`. These are budget resource values; they do not
establish a hard-coded game cpuset ID or change the fact that SysCore obtains
its system set ID with 486. The earlier UNKNOWN entries above describe the
initial research's evidence, before these measurements arrived.

### Native child sets and identity mapping

[`sce_cpuset.c`](../../kernel/sys/compat/sce/sce_cpuset.c) and the
[`imgact_sce.c`](../../kernel/sys/compat/sce/imgact_sce.c) exec boundary use
the existing native `sys_cpuset` implementation to create and attach a named
child of the caller's jail root before Sony constructors run, when the caller
still belongs to that dedicated root. An existing named child is retained on
both native-to-Orbis and Orbis-to-Orbis exec, including an administrator's
`cpuset -s N` assignment and a set assigned explicitly by 485. Only membership
in the dedicated jail root requires detachment. An administrator can therefore
intentionally share a mutable child between native and Sony processes; that
explicit assignment is preserved rather than silently widened to the root's
full mask. Native fork already inherits cpuset references, so both copying and
shared-VM forks use the normal cpuset lifetime.
No cpuset state is stored in `sce_aspace` or recomputed from executable names.

The creation API is intentionally `cpuset(2)` semantics, not a direct call to
the private `cpuset_create` function or a write to `cs_mask`. Its output pointer
uses one `cpusetid_t` at the top of the **newly mapped exec stack**, before exec
copies out arguments. It never points into kernel memory or the old image's
address space, which matters for shared-VM spawn. Errors propagate through the
normal failed-exec path. No registry holds an otherwise unused child alive;
native process/thread references release it normally.

The implemented mapping is **identity on jail-visible native handles**, not
the tentative numbered alias table in the proposal. 486 returns the actual
assigned child ID, and 485/487/488 accept that same ID. The evidence does not
justify making literal 2 mean the same set in every jail, or interpreting
retail 0/1/5 as aliases for the jail root. Native lookup retains ESRCH for
unknown/inaccessible sets. This avoids a second allocator, stale-handle map,
global-set impersonation and prison-lifetime registry. It also permits
SysCore's observed creation/temporary attachment/restoration sequence without
rewriting output IDs after a successful native 484. The contracts remain
`partial`; reproducing all retail globally numbered sets is outside this
change.

SysCore's inherited child initially has the native jail envelope, subject to
any inherited thread restriction. Its later 488 installs the requested system
mask. Descendants can share that system base, while the observed spawn and
change-set paths use 484/485 to create separate bases and install their budget
or expansion masks. The adapter does not assign every new image an invented
system/game role or interfere with a pre-exec budget-affinity assignment.

### Mask adapter and isolation choice

484 and 485 are now live native calls. 486 and 487 retain native dispatch.
488 is an Orbis adapter which copies the caller's sized mask, keeps native
pointer/excess-byte validation, and resolves ordinary process/thread/set/jail
targets through the native getter before clipping. This preflight preserves
ESRCH for unknown IDs even if the requested mask would clip to empty. The
mask is then intersected with the dedicated jail-root mask and `all_cpus`,
and `kern_cpuset_setaffinity` performs the real mutation. Native privilege,
visibility, root/read-only, capability and descendant constraints remain in
force. Explicitly empty input, invalid selectors and interrupt operations
retain native error handling. No getter fabricates a retail mask: 487 reports
the native installed base or effective affinity with its usual distinction.

No privilege exception or new jail parameter is needed. FreeBSD already
allows jailed root `PRIV_SCHED_CPUSET` on a child; its independent prohibition
on changing the caller's dedicated jail root still applies. The existing
`cpuset-base` privilege probe now legitimately succeeds for the Orbis child,
while the new native jailed fixture verifies that the dedicated root remains
unmodifiable. IRQ affinity is still denied. This is an ABI placement/mask
adapter, not an alternative security boundary to the jail.

Against ADR-010, using the exec boundary and native cpuset ownership avoids
another daemon, an eager holding process, startup handshakes, new jail
configuration or supervisor-only launch conventions. No `jail.conf` hook,
additional runtime build, privilege grant or FreeBSD patch is necessary.
Native sysvec callers use the unchanged native syscalls and keep their sets.

Clipping that leaves a valid target with no CPU returns EDEADLK. There is no
fallback to an arbitrary CPU or fabricated successful write. **Owner decision,
2026-10-22: every VM running Sony code uses eight vCPUs, like PS4; logical-core
remapping is deferred to a separate bead.** `tools/qemu/run.sh` now defaults to
`SMP=8`, covering both the gate and S24. A deliberately smaller override can
still be used for native-only work, but the gate's first guest step checks
`hw.ncpu` and stops clearly below eight (or if the query fails). S24's guest
script checks it before configuration, workarounds or Sony startup; its host
driver records a nonzero script exit as failure. No CPU-count check is added
to the kernel. The guest fixture now submits literal `0xc0` and `0xe0` masks
with a 16-byte size and requires unchanged readback; clipping is a separate
check, without substituting another mask.

Administrative jail-mask changes retain native constraints. Once a live
system child has mask `0xc0`, an attempt from the host to shrink the jail root
to exclude both CPUs 6 and 7 would empty that descendant. Native
`cpuset_testupdate` rejects the administrator's change with EDEADLK before
installing the new root mask. The adapter neither weakens this protection nor
moves the workload to different logical cores. An eight-CPU guest with an
already restricted jail envelope likewise cannot satisfy the literal-mask
fixture; the administrator must provide the intended CPU envelope.

### Tests and validation

- The `cpusets` group in `tests/orbis/run.py` runs a native jailed parent
  (`cpusets_native`) which forks/execs the Orbis `cpusets` fixture. The Sony
  fixture queries its own base, changes it through the returned ID, reads
  both base and effective thread masks, tests expansion and clipping,
  verifies the native parent's mask, and restores its original base mask.
- The fixture checks bad pointers, explicit/clipped empty masks, unknown IDs
  (including a clipped-empty request), root-write denial and level-3 PID
  getid EINVAL. A copying child holds the original base while 484 attaches
  another set; 485 restores it while the child still pins that known base.
  The child moves to a temporary set, explicitly restores the pinned base
  through 485 and execs another Sony image to verify that assignment survives.
  There is no lookup of a released numeric ID: native allocation may reuse it
  concurrently, so ESRCH after release is not a race-free lifetime oracle.
  The native parent checks its original ID, mask and root-write EPERM again,
  then verifies a separate administrator-assigned child and its `0x3f` mask
  survive native-to-Sony exec.
- Host tests execute the production exec decision and 488 code with native
  calls doubled, including multiword masks, unavailable/offline CPUs,
  pointer/native errors, excess bytes and no privilege/result substitution.
  Native-driver tests also inject failed workers, changed parent masks and
  lost root-write denial. Worker failure remains fatal and never skips the
  independent parent isolation checks.
- All module translation units compile/link with the real kernel's warning
  and ABI flags. The new guest images and changed privilege probe compile
  with the regular freestanding guest toolchain. Contracts gen/check use
  pinned, hash-verified objects through a session-only reader; the FreeBSD
  Lua generator inputs are compared with their pinned objects. This runs the
  contract logic without invoking git, as requested.
- Guest runtime and S24 boot results are not claimed by host compilation.
  Supervisor commands after image preparation: `tools/check.sh orbis --only cpusets`,
  and the existing `freebsd` / `jail` groups (the default is now eight CPUs).
  A deliberate `SMP=4` run must fail at the initial `hw.ncpu` check before
  starting a Sony fixture. Host tests separately cover empty intersections.

The supervisor's `20261022-155546` gate exposed a fixture ABI error, rather
than evidence of an exec-hook mutation. The Sony worker passed its live
parent-mask comparisons, restored its own mask, and then called native
FreeBSD `pipe2` number 542. In the Orbis contract that number is `evf_wait`;
the call failed before the lifecycle fork and the named 484/485 checks. The
native driver's combined worker/isolation condition misleadingly printed
`FAIL native jailed cpuset changed` and short-circuited its parent readback.
The fixture now uses supported Sony syscall 42, capturing both pipe file
descriptors from RAX/RDX. The driver checks its original ID, mask and
root-write denial even after worker failure, reports that failure separately,
and still returns failure for either condition. The administrator-assigned
child check uses the same independent worker/readback structure. No kernel
or contract status changes are needed; the missing 484/485 coverage was a
consequence of the worker's premature exit.

Review-fix validation (2026-10-22): **412 Orbis host tests passed, with four
fixture-dependent skips**, including three new native-driver regression
tests. Both cpuset guest images compiled and linked with the regular
freestanding flags. A disposable eight-vCPU snapshot of the supervisor's
gate image, with only those two rebuilt executables installed, passed
**10/10 targeted harness checks** (`--only cpusets`, expected partial-pass
exit 5). The worker returned `cpusets-rc=0`; literal `0xc0`/`0xe0`, named-set
creation/restoration, both exec-inheritance checks and native ID/mask/root
denial all passed. Selected contract coverage for 484, 485 and 488 had no
unmet anchors. Pinned contracts gen/check and `git diff --check` passed.
The kernel and its isolation policy were unchanged.

Implementation validation: **384 Orbis host tests, OK (3 fixture-dependent
skips)**, including eight cpuset adapter tests; **98 contract unit tests, OK
(8 git-dependent skips under the no-git rule)**. Contracts gen/check passed
against the pinned inputs. All **29 kernel module translation units compiled
and linked with the real kernel warning/ABI flags**. `cpusets`,
`cpusets_native` and the changed `jail_priv` guest fixtures compiled/linked
with the guest flags. The explicitly requested `git diff --check` passed;
no other git command or bd command was run. No architecture chapter or ADR
was edited. Runtime verification is pending below.

Review follow-up (owner decision, 2026-10-22): **390 Orbis host tests, OK
(3 fixture-dependent skips)**, including eight adapter tests and six launcher,
gate and S24 CPU-policy tests. Contracts gen/check passed again against the
pinned objects. All **29 kernel translation units** compiled/linked with the
real warning/ABI flags after the exec-membership correction; both cpuset guest
fixtures compiled/linked and S24 shell syntax passed. The launcher edit is
limited to its SMP default and that default's comment, leaving acceleration
changes to the parallel worker. Guest runtime and S24 verification are recorded in the r26 section below; the new literal-mask and administrator-assignment checks are part of
the `cpusets` guest group.

### Proposed chapter text for 06-processes-threads.md

> VMs running Sony code default to eight vCPUs, like PS4; the gate and S24
> reject fewer than eight through a guest `hw.ncpu` check before Sony startup.
> Logical-core remapping is deferred. Orbis exec detaches from the dedicated
> jail root into a named child using native `cpuset(2)` semantics. Existing
> named children, including administrator and 485 assignments, are retained
> across exec; fork inherits membership through native cpuset references.
> Set IDs are opaque jail-visible native handles, so getid's output can be
> passed directly to setid and affinity calls. Orbis setaffinity intersects
> masks with the jail's available CPUs and performs a native cpuset update;
> getters return the installed masks. Unknown sets, empty intersections,
> protected roots and missing privileges keep errors. No success or CPU is
> synthesized, and the jail remains the privilege/isolation boundary. An
> administrator's root-mask change that would empty a live `0xc0` child
> fails with native EDEADLK.

## S24 re-run r26 (supervisor, 2026-10-22)

Image from `t2/cpuset` after the pipe-42 test fix, label `r26-cpuset`. The VM had 8 vCPUs and the gate passed 230/230 first. The raw outputs are in `$MAKEOBJDIRPREFIX/s24/runs/r26-cpuset`.

- **MEASURED: the cpuset barrier is gone.**
  - SysCore calls `cpuset_getid` and `orbis_cpuset_setaffinity` once each; neither fails.
  - SysCore no longer aborts. It stays alive until the harness kills it at the end, with 24 threads.
- **MEASURED: ShellCore reaches its main loop.** `terminal.txt` shows `[SceShellCore] ModuleLoader 0 msec`, `ShellCoreMain 31 msec` and `PafJob 0 msec`, plus SQLite initialisation. ShellCore stays alive, with 2 threads, sleeping in `scesem`.
- fs_cleaner still exits (op-mol.19).
- The next barriers are not analysed here. Named event flags (op-gf6.30), budgets (op-mol.13) and Sony thread priorities (op-mol.12) are already in progress on their own branches.
