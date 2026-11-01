# S29.6 — PFS regular-file create mode

op-hdt.43, 2026-11-01. Implements the measured create rule in the existing
`sce_mount.c` registry on branch `t3/savedata`.

**MEASURED (prior retail and VM runs, not rerun here):**
[S28's create matrix and mode rule](s28-title-services.md#create-matrix-on-retail-2026-11-01-op-hdt43)
record retail 11.00 PFS creates failing with EINVAL / `pfs_create error=22`
when mode lacks `S_IROTH` (0004). Flags 0x601, 0x201, 0x602 and 0x202 do
not change the result. The mode-only table with flags 0x202 is:

| Mode | Result |
|---|---|
| 0400 | EINVAL |
| 0444 | success |
| 0600 | EINVAL |
| 0604 | success |
| 0606 | success |
| 0640 | EINVAL |
| 0644 | success |
| 0660 | EINVAL |
| 0664 | success |
| 0666 | success |
| 0700 | EINVAL |
| 0755 | success |
| 0777 | success |
| 0000 | EINVAL |

**MEASURED (prior runs):** Existing opens and unlink are unaffected by the
create rule. Retail access permissions still apply to existing files (the
retail title is not root). S24 matrix1 in the VM accepted every create;
ADR-016 decision 2 implements save mounts using native ffs, which lacks this
PFS rule. No Sony kernel source, binaries or disassembly were read for this
implementation.

**MEASURED (S24 modes1, prior run supplied by the owner):** Private
`/Volumes/Dane/orbkit-dev/private/s29-modes-r1` accepted every kit-title
create, including modes without S_IROTH, after the initial rule was added.
The gate's direct `/mnt/pfs` creates reproduced the retail table above.
[S28's LNC sequence](s28-savedata-create.md#ordered-server-and-creation-path)
exposes `/mnt/pfs/<save>` at `/mnt/sandbox/<title>_000/savedata0` through
nullfs; the title sees `/savedata0` in its sandbox. The discrepancy is a
missing check through the alias, not a different measured mode rule.

**MEASURED (S24 modes2, prior run supplied by the owner):** Private
`/Volumes/Dane/orbkit-dev/private/s29-modes-r2`, kernel `4eeae4fc`, reaches
ShellCore's creation of
`/mnt/sandbox/TMPS10070_000/savedata0/sce_sys/keystone` through the alias.
The trace records `open(...keystone, 0x602) = -1 errno 22`, with a mode
without S_IROTH, and the title's Mount2 CREATE returns `0x809f000f`.
On retail this ShellCore step succeeds and the save is created and mounted,
while the title's own creates without S_IROTH fail. The rule must therefore
exclude ShellCore.

**ASSUMED (retail discriminator and VM proxy):** Retail may distinguish these
callers by uid: titles are not root there. VM titles currently run as uid 0
(op-gf6.25), so the exec-assigned `sce_proc.title` class is the VM's proxy.
This is a compatibility choice, not a measured retail title-class predicate
or proof that uid is the retail discriminator. No path-specific keystone
exception or credential change is introduced.

**READ (mechanism selection):** Orbis `orbis_sysent.c` entries 5 and 499
dispatch directly to native `sys_open` / `sys_openat`; there is no existing
Orbis open adapter. A pathname precheck there would duplicate native lookup
and introduce a race between checking absence and creating the file. Copying
the native open implementation would add substantially more code.

**READ:** `kernel/conf/OPENPROSPERO` includes the pinned stable/15 GENERIC,
whose `sys/amd64/conf/GENERIC` enables `options MAC` (FreeBSD 03d26200a599).
`sys/security/mac/mac_policy.h` provides `mpo_vnode_check_create` and the
exported `mac_policy_modevent` entry implemented in
`sys/security/mac/mac_framework.c`. The policy uses a static `mac_policy_conf`
in the already compiled `sce_mount.c`, with `MPC_LOADTIME_FLAG_UNLOADOK`, no
label allocation and only the create callback. `MODULE_DEPEND(sce, ...)`
retains the dependency on `kernel_mac_support` version 6 as metadata. No new
source file, kernel option, syscall adapter, FreeBSD change or ADR-011 hook
is necessary.

**READ (registration correction):** `MAC_POLICY_SET` expands to a separate
`DECLARE_MODULE`. It would register independently of the personality's
admission checks, reproducing the `DECLARE_GEOM_CLASS` defect corrected in
`sce_lvd.c`: refusing a late personality load could leave another registered
module in the KLD and prevent its removal. It is therefore not used. Like
LVD's direct `g_modevent` registration, `sce_pfs_create_load` calls
`mac_policy_modevent(NULL, MOD_LOAD, &sce_pfs_conf)` from `sce_modevent`, only
after the existing boot-preload refusal, exec registration and device loads,
immediately after successful `sce_pfsctl_load`. A MAC registration failure
unloads pfsctl and unwinds LVD and every preceding registration through the
existing error path. The framework registers nothing on its failure paths.
After a refused or failed personality load, the existing `loaded` guard
makes the subsequent MOD_UNLOAD inert.

**READ:** On successful personality unload, after its existing busy and
exec-unregister checks, `sce_pfs_create_unload` calls the same framework entry
with MOD_UNLOAD before removing the earlier devices. Pinned MAC unregister
removes the policy and clears its runtime registered flag; with UNLOADOK and
no label slot it cannot refuse this removal. The helper checks the result
as LVD's unload helper does. There is no independent policy module event.

**READ:** Pinned `sys/kern/vfs_vnops.c:vn_open_cred` performs the MAC check
only after an absent-leaf lookup, with the parent locked, immediately before
`VOP_CREATE`. Both receive the same `vattr`. A failed check skips the create
and follows native vnode/write-reference cleanup. Existing-file O_CREAT
does not reach this check; existing O_EXCL returns EEXIST in the existing-leaf
branch. New O_EXCL still reaches the check. Native open/openat both use this
path. `sys/kern/vfs_syscalls.c:kern_openat` applies umask to `cmode` before
calling it. `kern_mkdirat` also invokes the MAC create hook but sets VDIR.

**ASSUMED (retail ordering):** Check the effective mode after umask, exactly
what VOP_CREATE receives. The retail data cannot distinguish requested mode
from effective mode. Thus requested 0666 with umask 0004 is rejected, while
umask 0022 leaves 0644 and is accepted. This is an explicit implementation
choice, not a newly measured retail fact.

**READ (implementation):** The callback returns EINVAL only for VREG,
missing S_IROTH, and a current process whose sysentvec is the non-null
`sce_exec_sysvec` (the Orbis vector) and whose `sce_proc.title` is true.
The sysvec condition follows the existing personality
test in `sce_lvd.c` / `sce_dmem.c`; jail membership or credentials alone do
not identify an Orbis process. The title flag comes from `sce_authinfo_exec`.
Under `sce_mount_mtx`, it matches the locked
parent's resolved lower mount pointer and fsid against a published record with
`pfs_options != 0`. No record pointer escapes the lock. Reservation and
cancellation cannot match an unpublished mount; the existing unmount event
removes the record. Reused pointer/different fsid and same fsid/different
pointer cannot select a save. The parent's locked vnode keeps its mount alive
during the callback. Registry locking already runs under vnode locks in the
unmount adapter.

**READ (caller-state lifetime and lock order):** After the sysvec check the
callback borrows `curthread->td_proc->p_emuldata` directly; absent state or
a false title flag bypasses this rule. `sce_proc_get` could lazily allocate,
which is unnecessary in this vnode-locked callback. Stock
`kern_exec.c:pre_execve` uses `thread_single(..., SINGLE_BOUNDARY)` before
image activation, so another thread cannot replace this caller's state or
run `sce_authinfo_exec` while its create callback is running. Allocation
initializes title before publication, and `sce_process_fork` copies it into
the child's state before publication. There is no runtime title setter;
budget changes can alter ptype but do not change title. The caller's live
thread pins its own process state through this read. Thus no identity sx
is needed for this own-thread, exec-stable field: taking `sp->lock` here
would reverse the identity-before-vnode order documented in `sce_dynlib.h`.
No borrowed pointer escapes the callback.

**READ (other candidates):** The existing mount registry supplies identity
and lifecycle, but its publication/unmount events cannot veto an individual
create. The per-mount flags in `sce_mount_vfs.h` provide no mode-sensitive
create rule. A filesystem replacement or an added VFS hook would be larger
and unnecessary given MAC. The policy therefore uses MAC plus the existing
registry, rather than adding a separate per-mount mechanism.

**READ (scope):** Native processes, system-class Orbis processes and mounts
without a matching PFS record retain native behavior. Nullfs views,
including LNC's savedata0 alias, have
`pfs_options == 0` themselves; the check now resolves their lower vnodes
before the registry lookup. Mount ownership prison does not restrict the
rule: an Orbis title reaching the save directly or through nullfs is
checked regardless of which prison mounted it. Directories (mkdir) are out
of scope and unchanged; all non-VREG types return success from this policy.
Existing-file permissions,
unlink and other MAC policies retain their native checks.

**READ (nullfs correction, op-hdt.43):** Previously `sce_pfs_check_create`
looked up `dvp->v_mount` directly, which identifies the nullfs mount for an
alias. It now follows `NULLVPTOLOWERVP(dvp)` from stock
`sys/fs/nullfs/null.h` while the current mount's `f_fstypename` is exactly
`nullfs`, repeating for stacked nullfs. The first non-nullfs mount supplies
the existing pointer/fsid/PFS-record lookup; no other filesystem is unwrapped.
That correction retained the mode, type, personality and registry conditions;
the modes2 correction above additionally requires the title class.

**READ (locking choice):** Stock `null_subr.c:null_nodeget` retains a
reference to the lower vnode and sets the alias's `v_vnlock` to the lower
vnode's lock. The create callback's locked parent therefore keeps its
`null_node` and lower vnode stable, recursively across stacked nullfs;
`null_vnops.c:null_reclaim` needs that lock to clear the node and release
the lower reference. Walking the actual directory's lower vnodes uses this
existing protection without unlocking, relocking, namei or extra references.
Using the mount's lower root instead would leave the callback's locked
directory chain and require separate lifetime/locking reasoning for that
root. No vnode operation or reference escapes the callback.

**MEASURED (host only):** `test_pfs_create.py` executes the production callback,
policy ops registration and production record reservation/publication/
cancellation/unpublication under ASan/UBSan. Ten cases cover the 14 modes
with all four open flag combinations, new/existing files, O_EXCL, effective
mode, personality/type/mount isolation, mount-record lifetime/identity and
explicit policy load failure/success/unload through a checked framework
double. `test_sce_preload.py` executes the production personality handler,
checks zero registration on late load, reverse policy/device teardown,
complete rollback on policy registration failure and inert unload after
failure. Its source check rejects `MAC_POLICY_SET` or `DECLARE_MODULE` in
`sce_mount.c` if either is reintroduced.
The harness models the native open absent/existing dispatch and counts
creates; it does not execute native VFS. Its flags use host symbolic values
because Darwin's numeric open flags differ. Native dispatch ordering above
is READ evidence, not a live guest measurement.
The three additional cases cover nullfs over PFS, nullfs over non-PFS and
double nullfs over PFS. PFS aliases run the complete host mode/flag matrix
and retain lower fsid/unpublication checks. Non-PFS aliases accept all 14
modes, and the walk stops at other filesystem types even with lower-looking
private data.
The process-class case checks every rejected mode with all four create flag
combinations, both directly and through nullfs: a title is refused, and a
system process with the same credentials and sysvec succeeds. Absent
`p_emuldata` also bypasses the policy.

**MEASURED (guest compilation only):** The existing Orbis `nmount.c` PFS
fixture runs both retail matrices after the first S29.5 PFS mount, directly
and through its LNC-shaped nullfs alias, with umask zero and the original
numeric flags. The alias is created by Orbis nmount through our adapter with
`fstype=nullfs`, `fspath=/mnt/sandbox/NPXS20001_000/savedata0` and
`target=/mnt/pfs/s29-nmount`, six iovecs and flags zero. Its full 14-mode
0x202 table and the flag matrix run before unmounting that alias. Every
EINVAL checks unlink == ENOENT, proving absence when run. Successful creates
are closed and unlinked.
It also checks existing opens with mode zero, new/existing O_EXCL and the
ASSUMED post-umask behavior. The persistence fixture and read-only probe use
0604 so that their purpose remains testable under the new rule.

**READ (guest probe class correction):** `nmount_guest.sh` invokes the PFS
mount owner as `/system/vsh/SceShellCore.elf`, a listed system profile; the
old in-process matrix would therefore stop testing title enforcement after
the modes2 fix. The mount owner now forks and execs `/root/orbis/nmount`
with arguments `pfs-create <path>` for each direct/alias matrix. This is the existing
unlisted title-probe image path used elsewhere in that script. The exec
policy resolves it to the default title class; fork alone would copy the
system class. Before the 14-mode table the child checks that syscall 607
with an invalid path returns EPERM, the explicit `sp->title` branch before
copyinstr; a system caller would get EFAULT. The owner checks the child's
wait status before unmounting, and also verifies its own alias create with
flags 0x602 and mode 0600 succeeds and unlinks. No policy or guest-runner
configuration change is needed. These are compiled assertions, not a new
guest measurement.

The existing PFS runner includes this test and cannot emit its completion
marker after a failure. Guest execution remains **unmeasured**: no VM or console commands
were run. No Beads commands or commits were made.

**MEASURED validation (worktree root, final runs):**

| Exact command | Result |
|---|---|
| `python3 tests/orbis/test_pfs_create.py` | PASS: 10 tests, 0 failures. |
| `python3 tests/orbis/test_nmount.py` | PASS: 8 tests, 0 failures; includes guest image compilation and real kernel header compilation. |
| `python3 tests/orbis/test_jail_mounts.py` | PASS: 13 tests, 0 failures. |
| `python3 tests/orbis/test_lvd.py` | PASS: 19 tests, 0 failures. |
| `python3 -m unittest discover -s tests/orbis -p test_sce_preload.py -v` | PASS: 1 test, 0 failures. |
| `python3 tools/contracts/contracts.py check` | PASS: 366 syscalls, 43 structs. |
| `python3 tests/vhost/build_nodraw.py --out /private/tmp/s29-pfsnull-modules` | PASS: 2 modules (`orbis.ko`, `opgpu.ko`), 0 failures. |
| `git diff --check` | PASS: 0 whitespace errors. |

51 host tests pass, zero failures. Existing guest-builder ResourceWarnings
are nonfatal. Guest execution of the alias matrix remains unmeasured.

## VM against retail (2026-11-01)

**MEASURED:** S24 modes3 (private `/Volumes/Dane/orbkit-dev/private/s29-modes-r3`, kernel at
`e3053223`, the same title as the second retail matrix) gives the retail rows line for line:
both Mount2 results, all fourteen create results, the probe's `0x80020016`, the `0444` fallback
round trip and the unmount. The only differing rows are the four opens of the existing `0444`
file for writing (`0x1`, `0x2`, `0x401`, `0x402`): `EACCES` on retail, a descriptor in the VM,
because VM titles run as uid 0 (op-gf6.25).
