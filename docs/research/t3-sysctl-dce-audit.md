# T3: process sysctls, DCE admission and the firmware module listing

2026-11-01, op-hdt.58. Scope: the three records grouped in
`t3-experiment-audit.md`: `t2_syscore_threads`, `s01_dce_probe` and
`t2_shellcore_libs`. **MEASURED** below means the existing retail record,
not a new console or VM run. **READ** means source or userspace caller
inspection. **ASSUMED** marks implementation policy beyond those observations.
No VM or console commands were run for this audit. No retail kernel was read.

## t2_syscore_threads: process records and absent thread nodes

**MEASURED:** `tests/experiments/t2_syscore_threads.expected` reports a
self record with `ki_structsize = 1096`, the calling PID at `0x48`, and
the executable's command name at `0x1bf`. Its caller is the payload host
`SceSpZeroConf`, not a fresh title. The source first queries
`{1,14,1,self}`, then lists `{1,14,8,0}` using each record's size as the
stride. It discovers SysCore through that table. The subsequent queries
`{1,14,17,syscore}`, `{1,14,24,0}` and `{1,14,16,0}` all fail with
`ENOENT` (2). No thread state or wait message was measured.

**READ:** `sce_sysctl.c` previously delegated all these process queries.
Native stable/15 `sys/kern/kern_proc.c`, `sysctl_kern_proc`, registers
17 (`KERN_PROC_PID | KERN_PROC_INC_THREAD`) and 24
(`KERN_PROC_PROC | KERN_PROC_INC_THREAD`). Node 17 requires one PID and
returns thread records for a visible process. Node 24 accepts zero or
one trailing component, so the probe's trailing zero does not make it
fail. Node 16 is not registered; native `KERN_PROC_ALL` already includes
threads, and its flagged spelling is not another registered node.
Native `sys/sys/user.h` defines a 1088-byte `kinfo_proc`; its PID and
command offsets match the two offsets verified by the record.

**Decision:** the VM already returns `ENOENT` for node 16, but would
expose native thread data for 17/24 and 1088-byte process records for
1/8. The Orbis adapter now rejects numeric thread nodes 16/17/24 before
native dispatch. Reads of nodes 1/8 use `kernel_sysctl` for the native
snapshot and process visibility rules, then expand each record to 1096
bytes and set its size word. The list size query retains native room
for five additional processes, scaled to the Orbis stride. If a second
native query fails (including growth beyond that capacity), its error
is returned without copying a partial native table to the Sony caller.
No native sysctl registration changes.

**ASSUMED:** the retail record does not expose the rest of the 1096-byte
layout. Preserving the native 1088 bytes and appending eight zero bytes
is a compatibility representation, not evidence that Sony added eight
tail bytes. Offsets other than PID and command, the added bytes' meaning,
and Sony short-buffer behavior remain unmeasured. Other process-table
selectors are outside this record and this change. Native short-buffer
copy rules remain the adapter policy.

**Coverage:** `images/sysctl_sony.c` in the existing `sysctl` image group
asserts exact self size, PID and command offsets, 1096-byte list strides
containing self and another visible Sony process, and all three thread
node errors. The existing step runs it both as a title fixture and at
the listed SysCore path. `sysctl_sony_native.c` additionally checks that
native 17/24 still work with 1088-byte records. `fork_orbis.c`'s existing
stack-accounting query now allocates/expects 1096 bytes; its native-derived
stack-size offset remains an assumption, as before. Host tests exercise
the production adapter's expansion, size queries, short copies, canaries,
native query errors, growth failure and rejection before delegation.

**Reference only:** the payload host's PID, the SysCore PID, process names
and membership, and the `{1,14,33,syscore}` descriptor table depend on
that running GoldHEN system. They are not a VM process or fd fixture.
This record does not establish a Sony `kinfo_file` layout translation.

## DCE title port admission: new retail result

**MEASURED:** the payload probe opens a new `/dev/dce` descriptor
successfully, then `0xc0308203`, operation 0, zero handle and port index
0 fails with `EBUSY` (16), leaving the output handle zero. The shell
holds VideoOut in this environment. The record ends there: it contains
no successful port open, controlled holder, release or second-process
attempt after release. Its open descriptor number is incidental.

**READ:** the probe makes its own raw open and zeroes the request.
PS4 11.00 userspace `libSceVideoOut.sprx`, inspected locally outside the
repository, opens `/dev/dce` at `+28f0` (`+2906..293c`) and stores a
process-local library descriptor. The built-in provider open at
`+580`, specifically `+6b8..757`, constructs operation 0, passes the
selected index and a nested output-handle pointer through that descriptor,
then tests the ioctl result before operation 9. These callers supply
the wire contract, not the driver's ownership scope. This agrees with
`s01-gpu-videoout.md` and `t2-dce-vomode.md`; neither establishes a
system-wide ownership domain from a controlled pair of callers.

**READ:** the VM's `dce.c` keeps open/retiring state in `file->port[index]`;
`graphics.c` owns that state per open and restricts inherited-descriptor
access to the opening Sony address space. `dce_exec.c` additionally
restricts live-runtime operations to the opening process image. Neither
implements system-wide exclusivity for port 0.

**Earlier decision / OPEN:** a fresh descriptor returning busy rules out the
simple explanation that only that descriptor's prior open caused the
failure. It does not distinguish a system-wide holder from a process,
credential or port-type admission restriction on this payload host.
Treating the shell's presence as proof of system-wide exclusivity would
be **ASSUMED**. Leave the DCE implementation unchanged and do not label
the existing per-file policy as retail-equivalent. The missing evidence
is two ordinary Sony processes opening independent descriptors: A holds
port 0, B attempts it, A releases it, B retries. That must also identify
their process contexts and the shell's port. A VM two-process assertion
of `EBUSY` would currently encode an unestablished rule, so none is added.

**MEASURED, new title record:**
[`t3_dce_port_owner.expected`](../../tests/experiments/t3_dce_port_owner.expected),
with [source](../../tests/experiments/t3_dce_port_owner.c), records retail
11.008.001, TMPS10054's own process and two independent `/dev/dce`
descriptors. Subcommand 0 on the first descriptor, handle 0, port index
`a=0`, `b=d=0` and `c` pointing at the output slot succeeds: rc 0,
errno 0, raw 0, carry clear, both request/output guards intact. ShellUI
holds the display in the owner's test context. This establishes title
admission despite system composition; the older payload-host EBUSY must
not become a blanket title port-0 restriction.

**MEASURED handle:** the record prints **`output-handle 0xa5a5`**. The
committed source fills the guards with `0xa5` but explicitly initializes
`handle.out = 0` before the ioctl. Therefore `0xa5a5` is the reported
returned value, not an unchanged output sentinel. **OPEN:** the record
does not use that value in any later operation, so its identity, validity,
lifetime and relationship to the requested index remain undecidable.
Do not invent a meaning or copy it as a universal handle constant.

**READ, complete admission path:** `sce` process/image state and
`orbis/dev/gc/graphics.c` enforce Sony personality and the descriptor's
opening address space. `orbis/dev/dce/dce.c` tests only that descriptor's
`port[0].open/retiring`, writes its existing assumed index-plus-one
handle, and calls `dce_exec.c:orbis_dce_live_open`. The latter obtains a
GPU context and adds a per-image/per-port live entry; it does not reject
a title because another entry displays. Its `dce_policy` chooses scanout
on flips, after admission. `kernel/sys/dev/virtio/opgpu` transports GPU
context/messages and has no DCE port-open exclusion. The opgpu runtime's
`graphics/runtime/src/display.rs` tracks registrations by
`(context, port, buffer)` and scanout selection by `(context, port)`;
`scanout.rs` uses that selection for presentation, independently of the
kernel's port open. There is no system-wide port-0 admission lock to remove.

**Decision:** keep the existing admission and opaque VM handle policy;
assert only the measured rc for title port open. The live DCE host test
now calls the production ioctl to open title port 0 after system output
1 is live and system port 0 is also open. Both descriptors remain open
with their own image state. The gate's title steps run
`t3_dce_port_owner` and require rc/errno/carry, request shape, intact
guards and successful descriptor closes, accepting an arbitrary printed
output handle. Logs retain that field for later analysis. This guest
assertion can run with the title inputs; no guest or system composition
was run in this task.

**ASSUMED / still OPEN:** index-plus-one VM handles, arbitration and
descriptor-close cleanup remain implementation policy. The probe
explicitly aborts before the second port-open, held-port comparison,
release and retry. It does not establish those operations or a general
cross-process exclusivity rule. No claim is made that the older payload
host's EBUSY is explained by this title measurement.

## t2_shellcore_libs: compare the staged firmware snapshot

**MEASURED:** the six lstat paths in
`tests/experiments/t2_shellcore_libs.expected` return `ENOENT`: PlayGoDev
in priv/lib and common/lib, Perf, AppChecker, AbstractTwitch, and the
PlayGoDev PRX under vsh/sce_module. The last directory itself is absent.
The filtered common listing contains PlayGo and PlayGoDialog, with no
matching private-library name. The recorded directory entry counts are
25 (private) and 440 (common).

**READ:** `t2_shellcore_libs.c` counts all getdirentries records, including
`.` and `..`, and prints names containing PlayGo, Perf, AppChecker or
Twitch. `t2-shellcore-deps.md` ties the missing needs to ShellCore and
AbstractStorage. These are facts of the recorded firmware tree, not a
claim that every firmware version must omit those modules or that a
missing dependency should be fabricated.

**Decision:** the existing `hello601` title command now collects those
path, filtered-name and entry-count facts after swapping in the staged
`/system`. Its host oracle compares all lines with the original record,
ignoring directory enumeration order only. Counts include the two dot
entries. A contrary `vsh/sce_module` input is staged too, so staging
cannot manufacture its expected absence. The check neither opens nor
copies module contents into the repository. With absent `OP_PS4_FW`,
the title's existing input handling skips this check visibly and records
no pass. The record remains the single oracle for paths and counts.

**Coverage:** `test_title` executes the generated listing shell against
a synthetic host tree and checks the exact result, an unexpected module,
a changed filtered name at the same count, and an unexpected vsh directory.
It also checks malformed/missing/duplicate listing evidence, contrary
input staging, title-step integration and the absent-input skip.

## Host validation

All commands below run from this worktree; guest assertions were compiled
or planned, not executed in a VM. The DCE test additionally verifies title
port-0 ioctl admission while system ports are live; general retail
ownership/release rules remain unresolved.

| Exact command | Result |
|---|---|
| `python3 -m unittest discover -s tests/orbis -p test_sysctl_sony.py` | Previous sysctl audit: 27 passed, 0 failed; not rerun for the title-result change |
| `python3 -m unittest discover -s tests/orbis -p test_dce_exec.py` | 1 passed, 0 failed |
| `python3 -m unittest discover -s tests/orbis -p test_gc_boot.py` | 2 passed, 0 failed |
| `python3 -m unittest discover -s tests/orbis -p test_title.py` | 23 passed, 0 failed |
| `python3 tools/contracts/contracts.py check` | passed; 366 syscalls, 43 structs |
| `python3 tests/vhost/build_nodraw.py --out /private/tmp/t3-final-modules` | 2 modules passed, 0 failed; orbis/orbis.ko and opgpu/opgpu.ko compiled/linked |
| `git diff --check` | passed |

No `bd`, commit, VM or console commands. Architecture, ADRs, pins,
patches and the FreeBSD source tree were not modified.
