# T2 — executable sandbox preparation (600) and application chroot (61)

2026-10-24; branch `t2/sandboxpath`; firmware 11.00. Owner authorization:
implement syscall 600 and the separate application confinement step using
FreeBSD mechanisms. No retail kernel was read and no console was contacted.

**READ** is repository or supplied Sony userspace inspection, described in
our own words. **MEASURED-S24** is the supplied OpenProspero capture, not a
retail result. **ASSUMED** is the compatibility policy implemented here.
**MEASURED-HOST/VM** describe our tests. **OPEN** is unestablished behaviour.

## Callers and ABI

**READ:** inputs are `docs/research/t2-app-spawn.md`, `t2-nmount.md`,
`m3-sandbox-path.md`, chapter 07, ADR-013/014 and the syscall contracts.
The local 11.00 images were also inspected with LLVM objdump, without
copying their code into this repository. SHA-256 fingerprints:

| Image | SHA-256 |
|---|---|
| `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| `system/common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

**READ, in our own words:** SysCore prepares two different names: the full
source executable and the directory that will become the child's root.
Its child callback at +0x17a30 clears umask, queries the source's sandbox
type, and passes the source name from callback-argument +8 to the import
at +0x91140 (+0x17a62). NID `ASVb7Y-pR4Y` resolves to libkernel_sys
+0x176f0, whose wrapper invokes raw stub +0x2820 (600), preserves an
ordinary successful integer result, and converts libc errno on failure.
The callback tests that status for failure. It supplies no output buffer
or capacity. The source string is input; the caller never reads a returned
pathname. Unused argument registers are not additional established arguments.

**READ ABI for this supported shape:**
`int sandbox_path(const char *source_executable)`; source in rdi, integer
status in rax with the normal carry/errno convention. This is a setter-like
preparation operation, not a sandbox-root getter. **OPEN:** its exact retail
kernel effects, other call shapes, NULL query semantics, error ordering and
lifetime. Static callers cannot establish those; no claim of measured retail
state-setting is made. Returning a root string or treating the input as the
root would contradict this caller.

**READ child continuation:** an optional 602 call takes a configured string
and two NULL arguments (+0x17a83); that setter-like shape is still unsupported.
Then +0x17a95 passes callback-argument +0x10 to chroot's import +0x90c10,
NID `AKknh8Cx-V8`, libkernel_sys +0xb80, syscall 61. The child separately
changes directory to `/` (+0x17aa5), opens console descriptors, duplicates
requested parent descriptors and applies process/budget setup. After spawn
synchronization it calls execve 59 at +0x17bd9 with `/app0/eboot.bin`, its
prepared argv and a NULL environment. Neither 600 nor 61 performs exec.

**MEASURED-S24:** r57-view `terminal.txt:167–180` names source
`/system_ex/app/NPXS20001/eboot.bin`, root `/mnt/sandbox/NPXS20001_000`,
and exec `/app0/eboot.bin`. Child 1079 fails 600 with ENOSYS at
`trace.txt:6374–6375`; the trace's zero arguments mean missing decoding.
There is no successful child chroot/exec measurement. The later sequence
above is **READ**, not an observed successful launch. The parent's HID focus
failure is independent (see `t2-app-spawn.md`).

## Implemented compatibility policy

**ASSUMED:** `sce_sandbox.c` implements 600 as bounded executable-name
preparation. Only a Sony system profile running as root in a jail may call
it. Titles are refused before any user-pointer access. `copyinstr` limits
input to MAXPATHLEN; the name must be absolute, with no empty, dot, dot-dot,
`jails`, whitespace/control or backslash components. Native jailed namei
resolves the source, including native symlink semantics. It must be a regular
readable/executable file beginning with ELF or SELF magic. This check is not
full ELF validation, SELF authentication or decryption; exec keeps its existing
format checks. Missing files, bad pointers, overlong names and invalid files
fail without publishing state. Success atomically records the complete name
in `sce_proc.sandbox_path` under its lock and returns zero. There is no copyout,
mount, chroot, chdir, credential change, random word or authinfo assignment.

**ASSUMED:** syscall 61 requires the same system/root/jail admission and
successful preparation in this process. It then calls FreeBSD `sys_chroot`
directly with the supplied root pointer. Native namei, VFS permissions, MAC,
directory checks and `pwd_chroot` supply the operation and its errors. This
does not borrow mount credentials, create/attach a jail, implement private
VFS lookup, or translate the executable into `/app0`. The caller chooses
the root independently; 600's source does not imply a root suffix or title
ID. Native relative-path/symlink, cwd and open-fd semantics apply. The prison
is always the outer boundary; a chroot is not another jail. The firmware's
separate chdir(`/`) remains necessary.

**READ/ASSUMED lifecycle:** preparation is process-local, never `sce_aspace`
state. Both copying forks and RFMEM forks copy the name under the existing
identity lock. A child's updates cannot alter its parent. Exec allocates
fresh preparation state and exit releases it with `sce_proc`; native process
root/cwd confinement survives exec independently. This follows ADR-013's
fresh/recomputed image state and adds no budget-like persistence exception.
The name is neither an immutable file identity nor authorization to exec a
replacement file. The normal loader and native VFS still decide exec access.

## Chapter 07, 585/602 and ADR-014 (before op-mol.56)

**READ:** chapter 07 chooses jail/nullfs isolation without a random word;
585 stays zero and selector-0 602 returns an empty word. **ASSUMED:** an
application's native chroot is an inner view of that same jail. It changes
neither answer and grants no extra privilege. No ADR/chapter reversal is
needed for this scoped mechanism, so those files are unchanged.

The layout still matters: 585=0 makes libkernel use `/system/common/lib`
*inside the application's root*. Empty-word consumers also need `/common`,
`/common_temp`, `/priv/home`, `/sqlite` and `/system_data` views there.
The measured r56 random-component views do not establish those empty-word
aliases. The supervisor/launcher layout must supply the chosen compatibility
views via existing nullfs mechanisms; 600 must not fabricate them or switch
585 to one. Our fixture supplies app0 and a system-library marker view,
proving the mechanism rather than a complete firmware environment.
**OPEN:** whether r57 supplies the optional 602 string; if reached, its
unsupported setter shape remains an explicit next boundary, not a success stub.

**READ ADR-014:** direct execution of our synthetic Sony ELF is a kernel
test only. It supplies no evidence of original title behaviour or successful
ShellUI startup. The firmware launcher remains the supported title path.

## Validation

The new `app_sandbox` group is selected by contract numbers 600 and 61.
`app_sandbox_guest.sh` refuses pre-existing firmware inputs, installs only
our own synthetic ELFs, creates the destination layout and uses 378 to
publish app0 and the system-library view. A Sony child performs 600, 61,
chdir and 59. The execed ELF verifies the confined paths and unchanged
585/602 policy; the parent verifies its own root and preparation are untouched.
Title callers, malformed/missing/nonimage sources, bad pointers, long paths
and native chroot lookup failures are exercised. Owned mounts are removed
after the child exits. Host tests execute the production handlers with VFS
boundaries replaced; the existing production fork/lifetime tests additionally
check preparation copy, child independence and clearing at exec.

**MEASURED-HOST:**

- `TMPDIR=/private/tmp python3 -m unittest discover -s tests/orbis -p 'test_*.py'`:
  **586 tests, OK, five existing skips**. Log:
  `/private/tmp/op-sandboxpath/host-tests-final.log`.
- The corresponding `tools/contracts` unittest discovery: **112 tests, OK**.
  Log: `/private/tmp/op-sandboxpath/contract-tests.log`.
- `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls,
  34 structs; generated syscall tables agree with contracts. `git diff --check`:
  **PASS**. All **43** Orbis module translation units compiled with the real
  kernel flags and linked successfully; no FreeBSD source/patch changes.
- An initial full host pass exposed missing MAXPATHLEN in shared test shims;
  adding the native constant to that shim fixed both consumers. The final
  full run above passes. Existing unclosed-file ResourceWarnings remain.

**MEASURED-VM:** focused `run.py --no-build --no-image --only app_sandbox
--only sandbox`: **11/11 runner checks, 27 guest assertion lines, zero
failures**, exit **5** (successful partial run, not a full merge gate).
`results.log` explicitly contains the successful 600, native chroot/chdir,
synthetic Sony exec, post-exec policy checks and successful parent wait.
The first run's executable-text refusal fixture lacked execute permission,
so native access correctly returned EACCES before format inspection; setting
its mode to 0755 exercised the intended ENOEXEC path on the passing rerun.
The VM shut down cleanly, with no panic. Logs are retained under
`/private/tmp/op-sandboxpath/{vm-run,results,console}.log`.

The private payload UFS and writable qcow2 overlay used the existing raw
image as a read-only backing file. Networking was disabled. Scratch payload
staging and disk images were deleted after shutdown; the backing image was
not written. No original firmware launch, S24 rerun, commit, push or `bd`
command was performed. Architecture, ADRs, tools/pins, build patches and
freebsd-src remain unchanged.

Final SHA-256:

| Artifact | SHA-256 |
|---|---|
| Orbis module | `9b71dca85dc34d5d753f114b938246647aabce9d4147a7629e961503e8a050ef` |
| Synthetic Sony probe | `b7b960a826358a10e24991f93dbe1f41fc9d630b9efc82760bef56d84fa31708` |

## Earlier 600/61 S24 handoff (superseded below)

No original-firmware S24 re-run was performed here. Record the run directory,
child 600's decoded input/result, any 602 arguments/result, chroot 61's
pathname/result, chdir, and exec 59's pathname/result. Inspect the actual
post-chroot system-library and empty-word views. Distinguish a new pid from
successful image activation and initialization. Record the independent parent
HID focus result and the first subsequent boundary.

## Earlier proposed chapter text (superseded by op-mol.56; not applied)

> Application launch uses an inner native chroot within the Sony jail.
> Syscall 600 accepts a source executable path, validates it and records
> process-local launch preparation; it returns status, not a sandbox root.
> Preparation is copied on fork and fresh at exec. A prepared Sony system
> jail-root process may call 61, which delegates to native FreeBSD chroot.
> The launcher supplies `/mnt/sandbox/<app>_<nnn>`, changes directory to `/`
> and execs `/app0/eboot.bin`. Nullfs app0 and the application's other views
> must exist beforehand. The jail remains the outer privilege and namespace
> boundary. 585 remains zero and 602's supported query returns an empty word;
> the inner root must therefore expose `/system/common/lib` and the chosen
> empty-word data views. No random word or kernel path translation is added.
> These preparation/admission effects are compatibility policy, not measured
> retail semantics; the optional 602 setter shape remains unsupported.


## 2026-10-24 — firmware randomized path (op-mol.56)

Owner decision: reproduce the launch namespace selected by the firmware under
ADR-014. This section supersedes the empty-word conclusions and unsupported
setter boundary above for firmware-launched processes. It leaves direct title
launches on the 2026-10-20 profile. No retail kernel or console was accessed.

### Evidence and ABI, in our own words

**MEASURED-S24, not retail:** supplied `obj/s24/runs/r58-shellui/trace.txt:6343`
records SysCore child 1080 failing 602 with EINVAL immediately after the
shared-VM spawn. Further attempts repeat this. `terminal.txt` reports
`processSpawn() error: 0x80020016`; its errno component is 22. LNC builds
`/mnt/sandbox/NPXS20001_000/<word>/...` views, including common libraries.
The syscall failure is a child preparation boundary, not proof of a
successful chroot, exec or ShellUI initialization.

**READ, SysCore 11.00:** callback +0x17a30 loads a full pointer from callback
argument +0x40 at +0x17a6f. When both that pointer and the root at +0x10 are
present, +0x17a83 calls the randomized-path wrapper with that pointer and
two NULL arguments. This follows optional 600 preparation and precedes 61,
chdir and 59. PLT +0x91150 resolves to libkernel_sys's wrapper +0x17720;
that wrapper forwards the registers to raw 602 at +0x2860, then translates
errno. The pointer names a word for the calling child; no target pid, word
length, buffer, or fourth argument is passed. A system parent can also set
its own word before forking; no cross-process setter ABI is established.

The old generated argument was `int selector`. Both the handler and systrace
therefore discarded the pointer's high half; systrace sign-extended its low
32 bits, producing the negative-looking `0xfffffffffd760d49`. The trace does
not establish a negative selector or the original full pointer value. The
correct declaration preserves a pointer-sized first register slot.

**READ, libkernel_sys 11.00:** public getter +0x1b350 passes NULL in rdi,
a static output buffer in rsi, and the address of an eight-byte local capacity
initialized to 255 in rdx (+0x1b36b–+0x1b386). On success it returns the
buffer for a nonzero resulting length, or an empty literal for zero; syscall
failure yields NULL. Ordinary libkernel and web have the same shape (see
`m3-sandbox-path.md`). Supported raw ABI:

```c
int randomized_path(const char *word, char *buf, size_t *capacity);
/* Set this process: (word, NULL, NULL).
 * Get this process: (NULL, buf, &capacity). */
```

**READ, ShellCore 11.00:** LNC's MountRoot setup at +0x314a60–+0x314bd4
chooses ten characters from a 62-character digit/lowercase/uppercase table
at +0xf0d070, appends NUL, and stores the string at MountRoot +0x50. The
+0x31f2c5 view walk uses that same component. This establishes the generated
shape `[A-Za-z0-9]{10}`, not every length a retail kernel might accept.
The pre-existing SysCore/libkernel_sys SHA-256 identities above still apply;
ShellCore is the local `system/vsh/SceShellCore.elf`, firmware 11.00, SHA-256
`5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`.

**READ / inferred answer for a launched app:** libkernel's 585 result is an
integer flag, not an output-pointer operation. Its nonzero branch obtains
602's word and constructs `/<word>/common/lib/libSceSysmodule.sprx`; zero
selects `/system/common/lib`. Sysmodule makes analogous common/private path
choices. With LNC's word views, the matching answer is **1**. This is the
owner-authorized compatibility answer, not a new retail measurement of 585.
`m3-sandbox-consumers.md` additionally shows word-based certificate, font,
SQLite, user-home and DiscMap paths that are independent of 585, and
ContentSearch's nonempty-word state distinction. Returning the firmware's
actual word keeps those namespace inputs consistent with its mounts.

### Implemented policy and lifecycle

**ASSUMED where retail details remain OPEN:** only a Sony system profile,
uid 0 in a jail, may set a word. This admits SysCore itself and its still-system
child before exec; an execed title can only query it. Admission precedes
string access. 600 preparation is not required for 602, since SysCore's source
preparation is optional. A setter does not mount, chroot, exec, assign
credentials, or select another process. The supported setter requires exactly
ten ASCII alphanumerics plus NUL; empty, short, long, slash, dot, punctuation,
whitespace and non-ASCII inputs return EINVAL. A bounded copy faults with
EFAULT; an unterminated eleven-byte input is mapped to EINVAL. Mixed setter
and getter arguments return EINVAL. Failed setters leave the old word intact.
These permissions and rejection errors are compatibility policy, not READ
retail kernel checks.

Getter output includes NUL, touches only `strlen(word)+1` bytes and needs that
much capacity. Insufficient capacity returns EINVAL without output. Capacity
is an eight-byte readable/writable object; it is preserved on success for
both profiles, maintaining the existing direct-title contract. Copy faults
come from native copyin/copyout; buffer copyout precedes capacity copyout, so
a late fault can leave buffer output. Exact retail count/writeback and fault
ordering remain OPEN: the 255-byte public caller cannot settle them. The old
malformed S05 GoldHEN experiment does not settle them either.

The word is locked **process identity** in `sce_proc`, never `sce_aspace`.
Both copying and RFMEM forks copy it independently under the identity lock.
Sony exec captures it before `exec_new_vmspace` runs the old sysvec hook and
restores it into fresh process state, like explicit budget membership. This
is the op-mol.56 launch-identity extension to ADR-013, justified by the READ
setter-before-exec sequence. Authinfo/title profile is still recomputed;
600's executable preparation is still cleared; address-space state and
handles still get their existing lifecycle. Failed exec before activation
leaves the running image's word intact. Native exec/exit drops Sony state;
a subsequent native-to-Sony activation gets no word. Fresh direct titles
therefore keep 585=0 and the successful empty-word getter. Processes with an
installed/inherited word return 585=1, including the pre-exec child.

Library lookup uses native namei within the existing chroot/jail/nullfs
views. Explicit 594 paths are unchanged. Kernel-selected runtime, bootstrap,
promoted and DATA-provider library roots now select `/<word>/common/lib`
(and private libraries analogously) when launch identity is present. The
policy's eager membership and system/title runtime selection do not change.
599/594 snapshot the process word before taking the address-space lock;
exec already holds the identity lock. This avoids an inverted lock order
and keeps one namespace through each dependency operation. No VFS pathname
translation or kernel-created alias is introduced.

### Validation for op-mol.56

Host tests execute production handlers, copying/RFMEM fork state, sanitized
exec ownership/transfer, runtime selection and bootstrap/promoted/DATA root
selection. Getter buffers and capacities have guards; title/system and
jail/uid admission, invalid words/pointers, failed replacement and short
capacities are exercised. The existing direct-profile raw guest remains.

The app-sandbox guest now mounts a private synthetic library tree only at
`/mnt/sandbox/NPXS20001_000/yqDfRmVrtg/common/lib`. It sets the word in the
system child, checks copy-fork independence and failed exec, chroots and
execs an own dynamic Sony-format ELF. An own minimal libkernel runtime runs
599 and enters the executable; the executable checks its resolved runtime
import, retained 585/602 state, title setter refusal and 594 load/unload
using the queried word. The parent checks that its empty state/root survived.
No original Sony title is directly executed; this is a kernel fixture under
ADR-014. The shell refuses existing fixture inputs/mounts and cleans only
its journaled views and owned files.

**MEASURED-HOST:** `TMPDIR=/private/tmp python3 -m unittest discover -s
tests/orbis -p 'test_*.py'`: **600 tests, OK, five existing skips**. The
additional native-to-Sony reset assertion passed in the sanitized exec
harness rerun (two tests). Contract-tool unittest discovery: **112 tests,
OK**. `python3 tools/contracts/contracts.py check`: **PASS**, 365 syscalls,
34 structs, including regenerated pointer ABI/trace metadata. `git diff
--check`: **PASS**. All 43 Orbis translation units compile with the real
kernel flags and link. Existing ResourceWarnings are unchanged.

**MEASURED-VM:** `run.py --no-build --no-image --only app_sandbox --only
sandbox`, scratch output `/private/tmp/op-randomized`: **11/11 runner checks,
37 guest assertion lines, zero failures**. Exit **5** denotes the successful
partial run, not a complete merge gate. The results explicitly show dynamic
runtime bootstrap/import binding, retained word/585=1 after chroot/exec,
title setter refusal, successful 594 load/unload, and successful parent wait.
The separate direct-title raw fixture passes with 585=0 and empty 602.
Shutdown completed without panic. Logs: `host-tests-final.log`,
`exec-tests-final.log`, `contract-tests.log`, `contracts-check.log`,
`module-build.log`, `vm-run.log`, `results.log`, and `console.log` under that
scratch directory.

A disposable qcow2 overlay used the existing raw disk as a read-only backing
file; networking was disabled. The scratch overlay, UFS payload, staging tree
and intermediate fixture images were deleted after shutdown. No original
firmware S24 launch, console measurement, commit, push, or `bd` command was
performed. Architecture, ADRs, tools/pins, build patches and freebsd-src were
not modified.

Final SHA-256: Orbis module
`da33c2f99756c27098203d634fb2d6cc26d2ba4edd030b542a9408e332a1d378`;
static launch probe
`2c1096cfd72c9f8fada3d28fa8ad4ddddcec66ce1253fe5b4e8c2889787e071f`;
dynamic application probe
`53edbc58b82f2b26a38d695c1c8eb03856a0df4b4e5b216d8a6d1247f0234f9e`.

### S24 re-run — supervisor to fill

Record the new run directory and artifact hashes. Decode all three full-width
602 registers in the child, capture the actual input string, and match it to
LNC's mounted word. Record setter result, 61 root/result, chdir and 59 path/
result. After image activation record 585, getter bytes/capacity, libkernel
variant, 599 bootstrap and explicit `/<word>/common/lib` loads. Confirm that
the parent retained its own word and namespace. Report the first subsequent
boundary and independent HID focus result. A new pid alone is not a
successful exec or initialized ShellUI. No S24 rerun is claimed here.

### Exact proposed amendment to chapter 07's 2026-10-20 decision (not applied)

Replace its "Title sandbox = this jail, without the random word" bullet with:

> **Title sandbox = this jail with the firmware launch namespace (owner amendment 2026-10-24, op-mol.56).** Isolation and the title's own file view (`/app0`, `/savedata0`, `/download0`, `/temp0`) come from the jail with nullfs. For an application launched through the firmware (ADR-014), LNC supplies the random word and mounts its views under `/mnt/sandbox/<app>_<nnn>/<word>/...`; the system child sets syscall 602 with `(word, NULL, NULL)` before native chroot and exec. The kernel stores that word as per-process launch identity, copies it independently on both copying and shared-memory forks, and preserves it across Sony exec while recomputing the image's authinfo/profile and clearing syscall 600 preparation. Native exec/exit discards it. Getter 602 `(NULL, buffer, size_t *capacity)` returns the installed word, and 585 `is_in_sandbox` returns 1 for these processes. Userspace and kernel-selected libraries use `/<word>/common/lib` and corresponding private views inside the application root. The word is a namespace component, not an authorization token; the kernel grants no privilege and creates no mounts through 602. Titles started without firmware launch identity retain the 2026-10-20 profile: 585=0, successful empty 602, libraries under `/system/common/lib`, and explicit empty-word resource/IPC views (`/common`, `/common_temp`, `/priv/home`, `/sqlite`, `/system_data`) and service recovery policy as required by `docs/research/m3-sandbox-consumers.md`. Firmware-launched applications instead use their nonempty-word resource and IPC paths consistently with LNC's mounted views. Supported setter validation, system/root/jail admission and getter count/error conventions are compatibility policy documented in `docs/research/t2-sandbox-path.md`; exact retail kernel edge semantics remain open.
