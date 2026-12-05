# ADR-011 — Hooks and patches outside our code

Status: accepted

## Decision

Changes to the FreeBSD tree outside `sys/compat` are allowed only as named hooks from this register. Each hook has a justification, a patch in `tools/build/patches/`, a test, and contains no OpenProspero names, so that it can be proposed upstream.

## Register

| Hook | File | Reason | Status |
|---|---|---|---|
| `SYSTRACE_ABI_HEADER` | `sys/cddl/dev/systrace/systrace.c` (+20 lines) | DTrace provider for ABI outside the tree; dependency on the native `systrace` (S17) | accepted; to be reported upstream |
| Host patch `mktables` | `lib/libsysdecode/mktables` | Build from macOS (S08); does not change the result | accepted; to be reported upstream |
| QEMU kick patch | `tools/qemu/patches/vhost-user-kick-pipe.patch` (QEMU hw/virtio/vhost-user.c, 3 lines) | vhost-user on macOS: notifier kick is a pipe, a write to the read end gives EBADF (S09); build on Mac only | accepted; patch ready to be reported upstream |
| QEMU shared guest-write tracker (op-1y2.25) | `tools/qemu/patches/linux/opgpu-write-tracker.patch`; QEMU common writer leases/transport, KVM slot logging, HVF arbiter; builder `tools/qemu/build-qemu-kvm.sh` | Complete physical write generations for reusable GPU inputs; one shared transport/ledger, no guest protocol or daemon | accepted 2026-12-05 (ADR-020 amendment); repo default off, enabled in the BC-250 environment |
| kqueue slot −12 (dependency without a patch) | sys/compat/sce/sce_event.c (kqueue_add_filteropts) | Sony filters −13/−14/−15/−20/−23 in the free EVFILT_SENDFILE slot, with the filter packed into the upper byte of the ident, unique thanks to validation (S03, op-5xv.6); works as long as stable/15 does not use the slot | accepted 2026-10-18; hook in kern_event.c only if Prospero needs more filters |
| Export `kern__umtx_op` and the existing `struct umtx_copyops` (op-mol.21) | `sys/kern/kern_umtx.c`, `sys/sys/umtx.h`; `tools/build/patches/umtx-copyops.patch` (+21/−14) | Orbis `_umtx_op` reuses the existing freebsd32 copy-operations dispatch; Sony selector, flag and clock policy stays in `sys/compat/sce/sce_umtx.c`; no operation body changes | accepted 2026-10-22; to be reported upstream |
| Upstream fix: `OSIOCAIFADDR_IN6` compat conversion (op-ddb.3) | `sys/netinet6/in6.c`; `tools/build/patches/in6-oaliasreq.patch` (+4/−2) | Verbatim FreeBSD main c109a681 (2026-10-05): the pre-10.x request is converted in a local `struct in6_aliasreq` instead of storing `ifra_vhid` past the 128-byte buffer `sys_ioctl` copied in (stack-protector panic when SceShellCore issues the command, S24 r36/r38); not a hook | accepted 2026-10-22 (owner); removed once the MFC reaches the pinned stable/15 |
| Optional sysentvec callbacks `sv_trapsignal` and `sv_sigpost` (S32 M3t, op-xe1.26.6.1) | `sys/sys/sysent.h`; `sys/kern/kern_sig.c` (beginning of `trapsignal`; right after each `postsig_done`) | A translated Sony process (ADR-018) must take a synchronous host trap from JIT code before FreeBSD applies signal policy, so the guest gets exact state even when the signal is masked or ignored; and the translator must learn of a guest signal only after the guest mask/reset bookkeeping has committed. NULL for every other ABI: behaviour unchanged. Design: private S32 M3t-1 slice and its packet-Q ledger | accepted by the owner 2026-11-06 for the S32 prototype; target code with review at M4 |
| Optional sysentvec callback `sv_sigadmit` (S32 M3t-3, op-xe1.26.6) | `sys/sys/sysent.h`; `sys/kern/kern_sig.c` (signal selection before the pending signal is dequeued) | A translated Sony process that is forking must defer caught guest signals while keeping them pending in the native queue, so masks, counters and order stay native; fatal, stop and debugger signals keep native progress. NULL for every other ABI: behaviour unchanged. Design: private S32 M3t-3 slice and its packet-Q ledger | accepted by the owner 2026-11-07 for the S32 prototype; target code with review at M4 |

| Upstream fix: empty CPU set in expedited `membarrier` (op-ddb.4) | `sys/kern/kern_membarrier.c`; `tools/build/patches/membarrier-empty-cpuset.patch` (+12/−2) | `do_membarrier_ipi` skips `smp_rendezvous_cpus` when the sampled CPU set is empty. On arm64 the set can be empty when the caller migrates during the unpinned walk, and the rendezvous then panics (S32 arm64 guest under x86jit source barriers, 2026-11-11); not a hook | accepted 2026-11-11 (owner); not reported upstream yet (embargo); removed once FreeBSD fixes it |
| Linux host build fix: `<sys/stat.h>` in mtree `specspec.c` (op-49p.12) | `contrib/mtree/specspec.c`; `tools/build/patches/mtree-specspec-stat.patch` (+1) | On glibc 2.44 (CachyOS on the BC-250) no other header includes `<sys/stat.h>` before `mtree.h`, so the bootstrap `nmtree` fails with "NODE has no member st_mtim"; the include does not change the result on any host; not a hook | accepted 2026-12-04 (owner); to be reported upstream |
| Linux host build fix: GNU `date` fallback in `newvers.sh` (op-49p.12) | `sys/conf/newvers.sh`, `stand/common/newvers.sh`; `tools/build/patches/newvers-gnu-date.patch` (+4/−2) | `build.sh` always exports `SOURCE_DATE_EPOCH`; BSD `date -ur` is tried first, GNU `date -u -d @N` second, so macOS and FreeBSD hosts see no change; not a hook | accepted 2026-12-04 (owner); to be reported upstream |

## Consequences

The 16 KiB page does not need a hook (S07). Candidate: memory types in `vm` (S02).

## Re-evaluation

With every new hook and with every rebase onto a subsequent 15.x release.

## Amendments

- 2026-10-18: FreeBSD patches are in `tools/build/patches/`, QEMU patches in `tools/qemu/patches/` (versions to be reported in `upstream/`). The `vhost-user-base-reconnect.patch` is optional (`QEMU_EXTRA`, op-5ry.34), is not part of the default build and is not a hook of this register.

- 2026-10-20 (owner decision): alongside the hook register we keep a checklist of internal FreeBSD interfaces used by the `orbis.ko` module (`sys/compat/orbis`, `sys/compat/sce`). These are not patches, but FreeBSD does not guarantee their stability between releases, so at every rebase we check them together with the hooks. A new use of an internal interface is added here in the same commit. State at `270fbb4`:

  | Area | Interfaces | Where |
  |---|---|---|
  | Personality and exec | `struct sysentvec` (fields `sv_table`, `sv_fetch_syscall_args`, `sv_copyout_auxargs`, `sv_fixlimit`, `sv_onexec_old`, `sv_onexit`, `sv_psstrings`, `sv_shared_page_base`, `sv_usrstack`, `sv_stackprot`, `sv_flags`, `sv_syscallnames`), `exec_register`/`exec_unregister`, `exec_new_vmspace`, `exec_map_stack`, `exec_onexec_old`, `exec_check_permissions`, `elf64_coredump`, `DECLARE_MODULE` | `orbis_sysvec.c`, `imgact_sce.c`, `sce_image.c`, `sce_dynlib_sys.c` |
  | Memory map | `kern_mmap`, `kern_munmap`, `kern_mprotect`, `kern_mmap_racct_check`, `vm_mmap_object`, `vm_mmap_to_errno`, `vm_map_find`, `vm_map_fixed`, `vm_map_insert`, `vm_map_delete`, `vm_map_remove`, `vm_map_protect`, `vm_map_lookup_entry`, `vm_map_entry_succ`, `vm_map_check_protection`, `vm_map_range_valid`, `vm_map_lock*` | `sce_vm.c`, `sce_dynlib.c`, `imgact_sce.c`, `orbis_sysvec.c` |
  | Limits and accounting | `kern_proc_setrlimit`, `racct_set`, `racct_set_force` | `orbis_sysvec.c`, `imgact_sce.c` |
  | Files | `namei`, `vn_open_vnode`, `vn_close`, `vn_lock`, `vn_rdwr` | `sce_dynlib_sys.c`, `imgact_sce.c`, `sce_image.c` |
  | Sysctl | `sys___sysctl`, `kernel_sysctl`, `sysctl_handle_int`, `sysctl_wire_old_buffer`; numbers `{0,1..6}` (name, next, name2oid, oidfmt, description) | `sce_sysctl.c`, `sce_dbg.c` |
  | Processes and threads | `pfind`, `p_cansee`, `sys_thr_kill`, `sys_thr_set_name`, `kern_clock_gettime` | `sce_sysctl.c`, `orbis_misc.c`, `sce_clock.c` |
  | Events | `kern_kevent`, `kqueue_add_filteropts`, `kqueue_del_filteropts`; free slot −12 (`EVFILT_SENDFILE`) from the register above | `sce_event.c` |
  | Tracing | `SDT_PROVIDER_*`, `SDT_PROBE*`; hook `SYSTRACE_ABI_HEADER` from the register | `orbis_sysvec.c`, adapters |
  | Configuration | options `COMPAT_FREEBSD10/11/12`, `KDTRACE_HOOKS`, `KDB`, `DDB` | `kernel/conf/OPENPROSPERO` |

  | Process identity (op-gf6.5) | `vn_vptocnp`, `rootvnode`, `VV_ROOT`, `mnt_vnodecovered`/`v_mountedhere`, `VN_IS_DOOMED`, `cr_prison->pr_root`, `tdsignal`, `pfind`, `p_cansee` | `sce_authinfo.c`, `sce_sysctl.c` |
  | Direct memory (op-gf6.7) | `vm_pager_allocate(OBJT_PHYS)`, `vm_object_*` (references, `vm_object_page_remove`), `make_dev`/`destroy_dev` z `d_mmap_single`, `kern_ioctl` | `sce_dmem.c`, `sce_vm.c` |
  | Sony IPMI (op-gf6.16, step 1; dependency without patches) | `osd_jail_register`/`osd_jail_deregister`, `osd_jail_get`, `osd_jail_set_reserved`, `osd_reserve`/`osd_free_reserved`, `PR_METHOD_ATTACH`, `prison0`, `pr_parent`/`pr_mtx`, `cv_wait_sig`, `cv_timedwait_sig_sbt` (`C_ABSOLUTE`), `sbinuptime`/`SBT_1US`, `refcount_*`; existing hooks `sce_proc_hold`/detach | `sce_ipmi.c`, `sce_dynlib.c`; policy and tests: `docs/research/m3-ipmi-step1.md` |
  | Sony processes only in a jail (op-gf6.24; no patch) | `jailed()`, `td_ucred->cr_prison`, `imgp->execpath`, `ppsratecheck`; sysctl flag `CTLFLAG_PRISON` (its write rule in `sysctl_root`) | `imgact_sce.c`, `sce_event.c`; reasons: `docs/research/m3-sony-jail.md` |
  | Orbis event flags (op-gf6.17; no FreeBSD patch, 2026-10-21) | Existing jail OSD/attach, mutex/CV, refcount and monotonic SBT interfaces as IPMI, plus `ustosbt`/`sbttous` for microsecond conversion; new use of `thread_lock`/`thread_unlock` and `td_priority` for an enqueue-time priority snapshot | `sce_evf.c`; provisional queue policy and lifetime in [m3-evf.md](../research/m3-evf.md) |
  | Orbis umtx (op-mol.21; hook from the register) | `kern__umtx_op`, `struct umtx_copyops` (moved to `sys/umtx.h`), `fueword32`, `UMTX_OP_*`, `struct umutex`/`ucond`/`urwlock`/`_usem` layouts | `sce_umtx.c` |
  | Orbis semaphores (op-gf6.18; no FreeBSD patch, 2026-10-21) | The same interfaces as event flags (jail OSD/attach, mutex/CV, refcount, `ustosbt`/`sbttous`, `thread_lock` + `td_priority`); no new KPI | `sce_sema.c`, `sce_dynlib.c` detach hook; provisional handle and queue policy in [t2-sema.md](../research/t2-sema.md) |

- 2026-10-22 (owner decision, op-mol.15): Orbis `_umtx_op` (454) gets an **accepted hook** in `sys/kern/kern_umtx.c`, to be added to the register when implemented.
  - **Why.** Sony's libkernel selects operations 2–23. Operations 22 and 23 conflict with native numbering, and Sony extension flags and priority ceilings need translation (READ, `docs/research/t2-umtx.md`). S24 r19 measured SysCore using operation 17 on contended mutexes.
  - **Hook.** One exported entry into the existing operation dispatch with a caller-supplied `struct umtx_copyops` (the mechanism `freebsd32__umtx_op` already uses), plus profile flags if Sony extensions need them. The patch has no OpenProspero names and can be proposed upstream.
  - **Adapter.** Sony numbering, flags and layouts are translated in `sys/compat/sce`.
  - **Rejected.** A separate FreeBSD-9-derived umtx engine in `sys/compat`. It would avoid the patch, but it doubles the synchronization machinery, and every upstream fix to `kern_umtx.c` would have to be ported by hand.

- **2026-11-06 (owner decision): two optional sysentvec callbacks for translated signals.** The
  sys/compat-only interception (shadow dispositions, surrogate handlers) cannot keep exact guest state
  for a host fault that arrives while the guest has the signal masked, because FreeBSD applies its
  policy inside `trapsignal` before any ABI code runs. `sv_trapsignal` lets an ABI consume a resolved
  synchronous trap at the start of `trapsignal`; `sv_sigpost` notifies the ABI after `postsig_done`.
  Both default to NULL; no other ABI changes behaviour. The patch lives in `tools/build/patches` with
  the other register entries and is reviewed like them.

- **2026-11-07 (owner decision): optional sysentvec callback `sv_sigadmit` for signal admission
  during process lifecycle transactions.** S32 M3t-3 (copying fork of a translated process) freezes
  caught guest signal delivery while the fork is in progress and keeps those signals pending
  natively (owner decision O4). `sendsig` and the 2026-11-06 hooks run only after the signal has been
  dequeued, so no existing boundary can leave it pending. `sv_sigadmit` is asked, under the native
  signal locks, before a caught signal is selected for delivery; it may defer it, and the scan
  continues so fatal, default-stop and debugger work still progresses. Queueing, counting, masks and
  actions stay native. NULL for every other ABI. The patch joins `sysentvec-signal-hooks.patch` and
  is reviewed like the other register entries.

- **2026-11-11 (owner decision, op-ddb.4): upstream fix for expedited `membarrier`.** x86jit
  `979ba53` registers `MEMBARRIER_CMD_PRIVATE_EXPEDITED` for its source-publication barriers. In 1 of
  8 S32 arm64 boots the guest panicked with "ncpus is 0 with non-zero map" in
  `kern_membarrier` → `smp_rendezvous_cpus` (MEASURED). arm64 uses the naive `pmap_active_cpus` in
  `sys/vm/vm_kern.c`, which walks each CPU's current thread without pinning the caller, so the set
  is empty when the caller migrates during the walk (READ; the migration is ASSUMED). FreeBSD main
  has the same code. The patch skips the rendezvous for an empty set and keeps both fences. A CPU
  that the walk missed already has this exposure today, and a context switch orders it. Any
  unprivileged process can reach the panic, so the bug stays under embargo until the owner reports it.

- **2026-12-04 (owner decision, op-49p.12): the BC-250 is a build host.** The owner moved builds,
  gates and VM runs to the BC-250 (CachyOS, x86_64 Linux) so the Mac only orchestrates. Two host
  build fixes join the register (`mtree-specspec-stat`, `newvers-gnu-date`); both apply on every
  host and change no build output. The QEMU pin becomes per host: macOS keeps the patched build at
  `QEMU_TAG` (vhost-user kick patch, Mac only), and a Linux KVM host checks its distribution QEMU
  against `QEMU_KVM_TAG` (11.1.4 on the BC-250, no patches). The guest CPU profile stays one string
  for both accelerators (`tools/qemu/amd64-cpu.txt`, op-49p.11), so the pin difference does not
  change what the guest sees.
- 2026-12-05 (op-1y2.25): the BC-250 build-host decision and per-host
QEMU pins remain. Stock `/usr/bin/qemu-system-x86_64` 11.1.4 remains the default
Linux binary. An explicitly selected isolated source build at `QEMU_KVM_TAG`
may additionally carry the guest-write-tracker patch. Its builder is
`tools/qemu/build-qemu-kvm.sh`: Linux x86_64, x86_64-softmmu only, KVM enabled,
TCG disabled, vhost-user and slirp enabled. It refuses dirty/wrong-tag source and
an existing output root, never edits the input checkout, and records release
commit, patch digest, configure identity, submodule commits, binary hash and
tool versions. Source/submodules are release-pinned; bit-identical binaries
across different toolchains/paths are not claimed. A pin update requires patch
rebase and qualification. The existing macOS builder/pin and the common guest
CPU profile remain unchanged. No tools/pins changes belong to this phase. Owner approval of this text: 2026-12-05.

## Sources

- OpenProspero — technical plan v3 (the maintainer's private planning document), section „Architectural decisions”.
- FreeBSD patches: [`tools/build/patches/`](../../tools/build/patches/); QEMU patches: [`tools/qemu/patches/`](../../tools/qemu/patches/).
- Chapters that refer to this ADR: [02 Kernel base](../architecture/02-kernel.md),
  [06 Processes, threads, signals, events](../architecture/06-processes-threads.md),
  [09 Graphics](../architecture/09-graphics.md), [10 Diagnostics and tracing](../architecture/10-diagnostics.md),
  [13 Environments, build and repository](../architecture/13-environments-build.md),
  [15 Risks and spikes](../architecture/15-risks.md).
- Spike S02 (`op-5ry.6`): [s02-direct-memory.md](../research/s02-direct-memory.md).
- Spike S03 (`op-5ry.7`): [s03-equeue.md](../research/s03-equeue.md); hardening `op-5xv.6`:
  [harden-personality.md](../research/harden-personality.md).
- Spike S07 (`op-5ry.11`): [s07-pages16k.md](../research/s07-pages16k.md).
- Spike S08 (`op-5ry.12`): [s08-build-boot-tcg.md](../research/s08-build-boot-tcg.md).
- Spike S09 (`op-5ry.13`): [s09-vhost-user-macos.md](../research/s09-vhost-user-macos.md).
- Spike S17 (`op-5ry.21`): [s17-systrace-orbis.md](../research/s17-systrace-orbis.md).
