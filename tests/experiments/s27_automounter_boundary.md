# S27 AutoMounter / first ShellUI boundary (VM only)

The S24 harness stages and schedules this read-only observer. It calls no
service and changes no registry/device/user state. It records numeric PCs,
copy extents, descriptor sizes, status words, and the READ-typed list-size,
flags and returned device-count scalars for AutoMounter method 0x30022.
No device-list entries, names, serials, user records or setting values are
read. Evidence: [s27-user2.md](../../docs/research/s27-user2.md) and the
[user3 follow-up](../../docs/research/s27-user3.md).

## Unattended capture

Add these options to the existing unattended S24 command:

~~~sh
--observer tests/experiments/s27_automounter_boundary.d \
--observer-at 800 --observer-target eboot.bin --observer-duration 300
~~~

The full next command is in
[s27-user2.md](../../docs/research/s27-user2.md#unattended-harness-and-next-command).
No worker S24 or retail execution is part of this change.

All options default off. The harness copies the exact source snapshot to
/mnt/observer.d on its private ISO, records its source/hash/schedule in
observer-plan.json, and supplies **host PID as $1, initial host TID as $2**.
The source must be self-contained, nonempty, without NULs, at most 256 KiB;
companion includes are not staged.

--observer-at is required: integer 0..86400, absolute **guest DTrace
monotonic uptime**, rather than seconds after Sony launch. The exact
process basename is also required. Duration defaults to 90, bounded to
1..600 seconds. At or after that uptime, the worker takes up to 30 bounded
process polls in the exact Sony jail. The oldest live exact-name match by
elapsed seconds wins, with PID as a deterministic tie break. Stopped
processes remain live; zombies are excluded.

FreeBSD ps without -H returns FIRST_THREAD_IN_PROC as its TID; sorting
procstat's thread table can instead choose a reused worker TID. The worker
preflights with the resolved IDs using dtrace -e without -Z, checks those
same IDs again, then enables. It never switches to a successor generation.

Each external command has a deadline. Capture gets SIGINT at its duration
and KILL after two more seconds. Each command output file has a 4 MiB
FreeBSD file-size limit. At the end of --wait, any unfinished worker is
stopped/reaped and marked incomplete. Thus --wait must cover activation,
lookup/preflight and the intended observation. Compile/enable errors,
missing targets, forced KILL, file-size failures, and DTrace drops/faults
fail the optional capture. Normal exit or timeout status 124 is expected.

The guest exports worker metadata, preflight stdout, capture stdout and
stderr **before final snapshots and bulk logs**. The section ends with
S24-OBSERVER-EXPORT-END. The host immediately saves runs/<label>/observer.txt
before waiting for guest exit; later log-export failure cannot remove it.
Existing capture flags and gate defaults are unchanged.

## Records and bounds

The script exits on the selected UI's process exit and drains to its own
END marker. It uses numeric PC/ucaller scalars instead of ustack actions:
FreeBSD libdtrace otherwise tries to symbolize buffered stacks by opening
the target, including after it has vanished. No marker is fabricated if
DTrace aborts. AutoMounter budgets
match the exact endpoint; other services' method 0x30022 cannot consume
them. Per CPU: 16 invocations, deliveries, server-reply admissions and
finish records. Per invocation: 16 copyouts. Main samples cap at 512,
long-pending records at 16, faults at eight. Main-thread enqueue records
have a separate 16-per-CPU budget. Entry/return, main IPMI count/maximum
duration, main endpoint/method and registry
aggregates are uncapped. A reached raw cap or DTrace loss makes the
affected comparison incomplete.

Numbers are decimal except 0x fields. PC/caller pairs are numeric and
require offline module mapping. Groups can interleave across CPUs:

~~~text
S27-BOUNDARY pid <pid> main <tid> uptime_ms <absolute-uptime>
<ms> enqueue tid <worker> call <timestamp-ns> seq <sequence> server_pid <pid> kid <hex> descriptors_valid <0|1> out0 <address> cap0 <bytes> out1 <address> cap1 <bytes>
enqueue-pc tid <worker> pc <address> caller <address>
<ms> main-request seq <sequence> server <name> server_pid <pid> kid <hex> kind <hex> method <hex>
<ms> wire tid <worker> call <timestamp-ns> bytes 52 inputs <n> outputs <n> input_bytes <n> requested_slots_lo <u32> requested_slots_hi <u32> flags <hex> cap0 <bytes> cap1 <bytes>
<ms> deliver seq <sequence> server_pid <pid> bytes <n> errno <copy-error> shape_valid <0|1> input_bytes <n> requested_slots_lo <u32> requested_slots_hi <u32> flags <hex> cap0 <bytes> cap1 <bytes>
<ms> server-header seq <sequence> result <signed-method-result> outputs <n> mode <n>
<ms> server-buffers seq <sequence> cap0 <bytes> actual0 <bytes> cap1 <bytes> actual1 <bytes>
<ms> server-count seq <sequence> devices <signed-count>
<ms> reply seq <sequence> errno <transport-error> method_result <signed-result> actual0 <bytes> actual1 <bytes>
<ms> copyout tid <worker> call <timestamp-ns> destination <address> bytes <count> errno <copy-error> is_status <0|1> status <signed-word-or-zero>
<ms> invoke-return tid <worker> call <timestamp-ns> errno <syscall-errno> copies <admitted-count>
<ms> main-pending function <syscall> a0 <hex> a1 <hex> a2 <hex> ms <duration>
<ms> main-sample pending <0|1> function <last-syscall-or-unseen> pc <address> caller <address>
<ms> ui-fault tid <tid> signal <number> code <number> rip <address> rsp <address> caller <address>
<ms> ui-exit reason <FreeBSD-CLD-code>
main-entry <syscall> count <count>
main-return <syscall> errno <number> count <count>
main-ipmi op <hex> kid <hex> errno <number> count <count>
main-ipmi-max-ns op <hex> kid <hex> errno <number> ns <nanoseconds>
main-requests server <name> kind <hex> method <hex> count <count>
invoke admitted <0|1> errno <number> count <count>
automounter-enqueued count <count>
registry op <hex> id <hex> errno <number> status_valid <0|1> status <hex> count <count>
S27-BOUNDARY-END
~~~

Join wire/enqueue/copy/return by worker and call timestamp; join
enqueue/delivery/server/finish by sequence. Successful delivery with
shape_valid=1 establishes the typed request seen by the original parser.
Server descriptors/count are inspected only after successful kernel
copyins. A nonzero transport error does not prove successful output.
Missing records do not establish particular values.

invoke admitted=0 also counts unrelated descriptor calls.
descriptors_valid=0 cannot prove a capacity. is_status=0 prints a zero
placeholder without reading that output's payload. With pending=0,
function is the last syscall, not a wait. Arming during a syscall can
yield an initial return without its entry; an unsampled entry prints
function `(unseen)`. Samples use thread-local state; pending ticks validate
a captured publication token and compute duration from that snapshot.
They remain point-in-time observations, not proof a call stayed blocked
until output was consumed. Completed IPMI duration excludes calls entered
before activation. Method 0 in main-request/main-requests is a placeholder
for kinds other than synchronous 0x8041, which have no method here.

## Comparison to make

READ expects **list size 16, flags 4**, one 16-byte input, capacities
**64/4**. Four is not the list size. Wire length is 52, with the size
qword at +28, flags at +36 and capacities at +44/+48. Compare enqueue and
successful server delivery, then real reply descriptors and device count.

The original server sizes output 0 as four times the requested list size,
independently of the number of devices returned. Empty USB state alone
does not turn size 16 into a zero-length reply. Correlate a 64-byte copy
with the destination (canary 32 bytes above it), return, and worker trap.
Do not truncate or fabricate a response from the hypothesis alone.

Inspect main-thread samples/pending calls independently. Acceptance still
requires managed SelectUser dispatch, actual UserService Login/device
binding and responsive ShellUI. AV aggregates distinguish native errno 0
from RegMgr NOTSUPPORTED 0x800d0219. Real target CTF/probe preflight runs
automatically in the harness and its failures are exported.

Validation: 175 related host tests pass. In a focused native-only FreeBSD
snapshot boot, this actual script compiles against user2 module CTF/probes
without -Z; the production worker resolves a native authored target,
preflights, reaches its real SIGINT timeout and exports BEGIN/END/stderr
with status zero. No Sony program or S24 ran. This validates admission and
lifecycle, not the still-pending live AutoMounter request/reply comparison.

The user3 revision additionally passed three native-only regressions with
the actual user2 module CTF/probes. The authored
[native regression](s27_automounter_boundary_native.sh) takes the observer
source and a private result directory:

~~~sh
sh /mnt/s27_automounter_boundary_native.sh /mnt/observer.d /tmp/s27-native
~~~

Run as root on a native-only snapshot with systrace_orbis, sdt and
dtraceall loaded. It runs a native yes process, terminates it after the
observer is enabled, and requires one END with no dead-process lookup,
fault, drop or abort while records drain after exit. Two variants exercise
rapid native syscall entry/return and a controlled timestamp clear after
the pending predicate selects its actions. Compile and capture are bounded;
no Sony process or S24 is needed. Results are private. The original
AutoMounter descriptor probes remain in each compiled variant.
