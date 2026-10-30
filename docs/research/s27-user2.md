# S27 — user2: AutoMounter canary failure before selection dispatch

2026-10-30 · `s27/user`, base `0f65a9eb` · `op-hdt.10` follow-up.

**MEASURED (VM):** the first ShellUI process dies in an AutoMounter worker,
before the post-Ready watchdog cycle. The exported trace does not establish
an indefinitely pending main-thread LoginMgr call. **READ / OPEN:** an
output-size discrepancy in the original AutoMounter client/server is a
concrete overwrite candidate; the particular reply/copy was outside the
observer's raw budget. No production semantic change follows without that
missing correlation. A bounded observer and its
[runbook](../../tests/experiments/s27_automounter_boundary.md) accompany
this note. No worker S24, retail run, commit or protected-file edit occurred.

Labels are **MEASURED (VM/HOST)**, **READ**, **ASSUMED**, and **OPEN**;
VM results are not retail ABI measurements. Original userspace was inspected
privately; no original code, bytes or disassembly are included here.

## Evidence scope and generation identity

**MEASURED (VM):** supervisor capture
`/Volumes/Dane/orbkit-dev/private/s27-user-r2/runs/user2`, module
`/Volumes/Dane/orbkit-dev/obj/s27user2/orbis.ko`. `trace.txt` has
6,851,732 lines; `kevents.txt`, `stacks.txt` and
`pad-ipmi-summary.json` are exported. The first UI PID is **2572**,
main TID **100280**, native image base **0x400000**. Terminal line 4210
records creation of synthetic User1, with creation's login flag zero.
AutoLogin has no candidate and ends (4), lines 4459–4466. This is creation,
not successful login.

**MEASURED (VM):** terminal 4478 reports a 1016-ms missing heartbeat
**before** LaunchNoDeviceScene at 4479. Native SelectUser posts occur at
4501 and 4508. Session-killed notifications for PID `0xa0c` (2572) begin
at 4513; NOTE_EXIT is at 4528. Terminal 5039's SIGQUIT/5066's abort warning
belong to the subsequent watchdog cycle. The earlier startup watchdog
messages at 1712/1767 must also not be mistaken for the Ready transition.
The trace has no signal-send of SIGQUIT/SIGABRT to PID 2572; its fatal
signal is the native SIGBUS below. Watchdog log messages alone are not
proof of delivery to a particular process generation.

**MEASURED (VM):** the aggregate tail is complete, with no recorded DTrace
drop/invalid-address error. It contains 132 `sysctl(kern.proc): No such
process` diagnostics, plus buffer/aggregation reductions to 2 MiB. These
symbolization failures do not supply missing stacks. The metadata summary
explicitly sets `absence_claims_supported=false`: raw syscall records
admitted 4,096 of 919,546 observations, request records 3,068 of 59,887,
and finish records 2,716 of 52,691. The endpoint allowlist renders
AutoMounter and many other services as `other`. Complete file export is
not complete per-call metadata; a shared method number is not an endpoint
identity. The final scheduled-thread stacks do not preserve this dead UI.

## Main thread and the first concrete fatal boundary

**MEASURED (VM):** uncapped per-thread aggregates for PID 2572/TID 100280
have no syscall entry surplus. All 589,739 entries have matching returns;
there is one extra execve return from before entry into the UI scope.
Selected counts, summing all errno buckets:

| Main-thread syscall | Entries | Returns |
| --- | ---: | ---: |
| `orbis_ipmimgr_call` | 200418 | 200418 |
| `orbis_evf_wait` | 9023 | 9023 |
| `orbis_umtx_op` | 19783 | 19783 |
| `orbis_evf_trywait` | 172457 | 172457 |

**MEASURED (VM):** detailed umtx entries/returns also match, with no open
main-thread umtx at exit. Main umtx operations continue through 880016 ms,
three milliseconds before the fatal worker trap. At 879520 ms, the
original GC's get-context observation of the main thread reports PC
`0x8000901d8` in libc, not an IPMI or event-wait syscall wrapper. Earlier
605513/665453-ms contexts show event wait on ID `0x367`, but those calls
returned and precede this transition; they cannot identify its blocker.
**OPEN:** aggregates cannot reconstruct a transient wait, a user-space
spin, managed event dispatch, or exact lock ownership during the missed
heartbeat. No healthy capture exists here against which to assert the
first differing instruction. A main-thread LoginMgr deadlock is unproven.

**MEASURED (VM):** `trace.txt:3772226`, 880019 ms, records a native fault
in **worker TID 100887**: signal 10, code 3, RIP `0x80000fa14`, followed
by user-stack return PCs `0x97a2f5`, `0x80f9fdc3e`, `0x80f9f8419`, then
managed/Mono frames. The process sends itself signal 10 and exits at
880023 ms. That worker's only IPMI syscall has a successful errno-0
return in the aggregate tail. Its output buffers/result were not retained
as raw records. The same fatal PC/caller chain recurs in PID 32125 at
1067944 ms, PID 36430 at 1198631 ms, and PID 40731 at 1326037 ms
(trace lines 4496845, 5026882, 5535127). Later compositor-init null faults
are a separate, later boundary.

**READ:** native UI image I and ShellCore C identities/relative-VA convention
are pinned in [s27-user.md](s27-user.md#read-sources-and-the-complete-loader-boundary).
The system `libkernel_sys.sprx` identity is
`34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5`.
Its `+0xfa10` is `__stack_chk_fail`; `+0xfa14` deliberately traps.
I+`0x57a2f5` is the return from the stack-check failure call in
`sce::AutoMounterWrapper::checkExternalHdd(uint32_t*)`, **not** an IPMI
wait return PC. Thus the concrete first fatal boundary after Start Now is
an original client's canary check.

**READ:** the complete relevant output path is:

1. I+`0x57a230..0x57a2ef` reserves local space, saves the canary at
   frame-pointer minus `0x20`, and passes the device-list destination at
   minus `0x40`, count destination at minus `0x44`, flags 4, to
   I+`0x575270`.
2. That adapter supplies **16** as the list-size argument to
   I+`0x579930`. The marshaller multiplies it by four, advertises **64
   bytes** for output 0 and four for output 1, and invokes method
   **`0x30022`**, one input/two outputs, on `SceAutoMounterIpc`.
3. C+`0xd41ae0` is the original getUsbDeviceList3 handler and requires a
   size argument of 16. C+`0xd42e60..0xd42eba` forwards it, then reports
   output 0's actual length as that argument times four (**64**), and
   output 1's length as four. The common dispatch route at
   C+`0xd4343c..0xd43482` sets the same lengths.
4. C+`0x1a2f10..0x1a3331` enumerates the original USB device list. An
   initialized empty list writes count zero and returns zero. This does
   **not** establish the live list contents or the retail no-device reply.
5. Our `ipmi_reply()` checks reported actual lengths against advertised
   capacities, and `ipmi_invoke()` copies exactly those actual lengths,
   followed by length/result writebacks. Copies occur outside the mutex.

**READ-derived hypothesis, OPEN live extent:** a 64-byte write starting at
frame-pointer minus `0x40` crosses the saved canary 32 bytes above it.
This explains the observed failure location, but the particular server
reply/actual length/copy destination is not in the capture. The successful
`other:0x30022` aggregate cannot supply it: unrelated services use that
method number. The original local buffer's full intended type is also
not established merely from its stack reservation.

**READ / decision:** the current transport honors the advertised capacity;
this evidence does not establish a generic kernel copy-size defect.
Retail IPMI fixtures already establish full supplied output copies and
negative method results with changed output data
([step 3](t2-ipmi-step3.md), [C7e](t2-ipmi-step7.md)). Silently truncating
to 16/32, suppressing output on negative method results, special-casing
AutoMounter, or fabricating a no-device reply would contradict or outrun
that evidence. No such patch was made. The first differing boundary from
a healthy retail path, and a justified production fix, remain **OPEN**.

## Remaining AvSetting output: registry writeback, not ENOTCONN

**MEASURED (VM):** terminal's 3406 AvSetting lines break down as follows;
DECI adds one normal `prx:541` callback. Neither file has the old
`prx:209/631` disconnect messages.

| Source line/category | Count | Interpretation |
| --- | ---: | --- |
| `registry:1218` | 3335 | Common table-setter failure label, including binary branches |
| `registry:1237/1246` | 1 each | Two HDMI-history binary setters |
| `mode:209` | 1 | Boot sysctl query, ENOENT |
| `update:271` | 65 | `cancel set_mod_a/set_mode_a_cc` diagnostic |
| `shm:54`, `registry:255`, `core:1547` | 1 each | Startup size, comparison and HDMI-event diagnostics |

**READ:** original SysAvControl V identity is pinned in
[s27-user1.md](s27-user1.md#avsetting-a-successful-connection-was-closed-by-our-transport).
The writer is **SceSysAvControl.elf, PID 1459**, V+`0x1a900..0x1abd5`.
It writes a 13-entry table, or 16 with its HDR flag, continues the loop
after failure, and uses one common `sceRegMgrSetInt() failed` label even
for the last three binary entries. Its table V+`0xc4650..0xc4750` names:

| Setter | IDs | Existing policy meaning |
| --- | --- | --- |
| Int, raw 532 op 1 | `0a030000`, `0a040000`, `0a060000`, `0a0a0000` | mode, depth, signal range, YUV range |
| Int, op 1 | `0a070000`, `0a100000`, `0a120000` | screen sizes, setting options |
| Int, op 1 | `0a140000`, `0a150000`, `0a160000` | HDCP version, HDR, HDR confirmed |
| Int, op 1 | `0b060000`, `0b080000`, `0b090000` | audio connector, format, options |
| Binary, op 5, four bytes | `0a180000`, `0a190000`, `0a1a0000` | HDR luminance fields |
| Binary, op 5, 128 bytes | `0a0f0000` | HDMI history, log line 1237 |
| Binary, op 5, 1024 bytes | `0a1c0000` | HDMI history on storage, log line 1246 |

**READ:** these are all existing typed policy rows, outside the mutable
overlay. `regmgr_prepare()` returns **`0x800d0219`, NOTSUPPORTED** before
copying their value buffers. The 532 wrapper returns that result word
with **native syscall return 0 / errno 0**. This status attribution is
derived from the original writer and current handler, not a captured
per-write result word: generic tracing emits failed native syscalls, not
these successful syscalls carrying a negative RegMgr status. The new
observer records those result words without recording setting contents.
The loop tolerates individual errors; this does not establish that AV
configuration persistence or every writer's caller is implemented.

**MEASURED (VM) / READ:** trace 226–228, 394 ms, identifies the one
`mode:209` failure: PID 1459 queries
`machdep.bootparams.is_main_on_standby`, name lookup returns **ENOENT (2)**,
shown by the wrapper as `0x80020002`. V+`0xb020..0xb099`, calling
V+`0x42490`, logs the error and takes its false default. This is not
ENOTCONN or an IPMI operation. No false success or broad AV write
allowlist was added to silence these messages.

## Other transition errors and next acceptance boundary

**MEASURED (VM):** terminal 4455–4457 also reports notification database
initialization failing to open `/dev/notification1` with ENOENT, followed
by a warning and continuing AutoLogin/NoDevice progress. It is a separate
unimplemented-device boundary; no causal link to the canary is recorded.
Controller battery failures continue around SelectUser. **READ:** their
existing absent-answer behavior and caller fallback are described in
[s27-setup.md](s27-setup.md#each-newly-reached-failure-transport-consumer-and-disposition).
No battery contents or controller-cache serials should be invented.
The earlier HDD_WRITE statistics and genuine-controller registry misses
retain their caller-tolerated classification from [user1](s27-user1.md#remaining-registry-errors).

**READ / OPEN:** the intended next sequence remains native PsmEvent post,
managed LoginMgr event dispatch/UserSelectScene, actual UserService Login
`0x30000`, logged-in user enumeration and Mbus binding, then responsive
ShellUI. A SelectUser producer log and successful creation are insufficient.
First resolve the observed worker death and retain a time-correlated main
sample; do not force a login registry bit or AutoLogin result.

**READ, original manual capture proposal (superseded below):** arm
[`s27_automounter_boundary.d`](../../tests/experiments/s27_automounter_boundary.d)
on the first PID/main TID at Ready, then dismiss Ready. Join exact
AutoMounter endpoint, client worker, sequence, advertised destination and
capacity, real server result/actual lengths, every output copy extent,
return, and fault stack. Also inspect long-pending main calls and sampled
user stacks. If the 64-byte crossing is confirmed, resolve why the healthy
path avoids it using the same original userspace/caller path or a safe
retail comparison before changing the transport contract. If it is absent,
follow the actual first corrupting write; do not preserve this hypothesis
as a fact. Check per-key RegMgr result aggregates separately from errno.

**MEASURED (HOST), initial handoff limitation (superseded below):** whitespace checks pass for all changed
files. Ordinary Darwin `dtrace -e` fails while loading
`/usr/lib/dtrace/darwin.d`; disabling its libraries then correctly rejects
the missing FreeBSD CTF types. A syntax-only compile with `-x nolibs -Z -e`
and private authored type/register stand-ins passes after adding an explicit
associative-array declaration. That check does not verify real CTF offsets,
register indices, probe availability or runtime behavior. Target
compile-preflight and observer execution remain **OPEN**. No new production
build/test result is claimed, since production code is unchanged.

## Follow-up: client size versus delivered request

**READ:** the caller's **4 is flags**, not list size. I+0x57a259
passes the destination at frame-pointer minus 0x40, the count pointer at
minus 0x44, and flags 4. I+0x575270 moves flags to the next argument,
then at I+0x57529d sets **list size 16 itself**, before IPMI. The
marshaller at I+0x579930 supplies one 16-byte input (u64 size at +0,
u32 flags at +8, unspecified padding at +12), with output capacities
64 and 4. The list destination lies 32 bytes below the saved canary;
a 64-byte write crosses it.

**READ:** original libSceIpmi parser L+0x25e0..0x2789 consumes unpadded
input lengths/bytes followed by output capacities. This request's wire
length is 52: size qword at +28, flags at +36, capacities at +44/+48.
Our invoke builds that framing; receive copies it unchanged. Control
size additionally reserves 68 output bytes, totaling 120. The original
parser preserves both output descriptors.

**READ:** both server routes retain the request's size qword across
C+0xd41ae0 and unconditionally set output 0 actual to that saved size
times four, and output 1 actual to four. They do not use resultNum.
The handler requires size 16. C+0x193740/0x1a2ef0 routes flags to the
USB-list filter and supplies an extra internal zero argument. An empty
initialized USB list writes count zero, but does not shrink the generated
reply. HDD/mount/list state can change execution, result or count; it
cannot change this dispatcher's length for delivered size 16.

**MEASURED (VM), comparison limit:** user2 trace lines 6834689/6841430
count one IPMI entry/errno-0 return for the faulting TID 100887.
Its detailed records (3771890..3772226) contain umtx operations and the
trap, without a retained request/input/copy record for that invocation.
The general observer never decoded this method's size/flags payload,
even before its raw budget exhausted. The other:0x30022 aggregates
combine services. **There is no measured delivered list size in user2
to compare against the READ size 16.** The fault register image is not
a saved request. A four-to-sixteen mutation or misplaced field is unproven.

**MEASURED (HOST):** the new production-handler regression
test_descriptor_list_size_flags_and_two_outputs_preserved uses authored
peers. It checks the full receive window, size 16/flags 4 unchanged,
input length 16, capacities 64/4, wire length 52 and control size 120.
Separate cases reply with first-output actual 0, 16 or 64 and an
independent four-byte second output, method result zero. Guards, untouched
tails and descriptor pointers/capacities remain intact. All 69 IPMI tests
pass. This is host transport evidence, not a retail service measurement.

**READ-derived expectation / OPEN:** expect delivered size 16, flags 4,
reply lengths 64/4 and a 64-byte copy, even with returned device count
zero, if these original paths execute. State alone does not explain a
shorter encoded reply. Why healthy retail avoids the canary failure remains
OPEN: it might avoid/reject this invocation or differ at an unmeasured
transport boundary. No generic transport defect is proven here; no kernel
patch, method-specific truncation or substitute response was introduced.

**READ (adapted observer):** capture now includes the typed size/flags at
enqueue and successful copyout of that wire to the original server,
followed by the real reply header, both descriptor capacities/actuals,
device-count scalar from successful server copyins, and client copy
extents. Device-list contents are never read.

## Unattended harness and next command

**READ (implementation):** the optional --observer, --observer-at,
--observer-target and --observer-duration flags stage the validated source
snapshot on the private ISO and record its hash in observer-plan.json.
Defaults introduce no additional script/process/output requirement.
The guest uses DTrace monotonic uptime, exact Sony-jail/name matching,
the oldest live match by elapsed seconds, and its initial TID from ps
without -H. Public FreeBSD bin/ps/ps.c uses KERN_PROC_PROC in this mode;
kern_proc.c fill_kinfo_proc fills FIRST_THREAD_IN_PROC. procstat_threads
instead sorts, so the lowest displayed TID can be a reused worker TID.

**READ:** real CTF/probe preflight uses the resolved IDs, which are checked
again before enabling. The worker never switches generations. Commands,
capture duration and output sizes are bounded; SIGINT is followed by KILL
after two seconds. At --wait expiry, incomplete workers are stopped/reaped.
The guest exports stdout/stderr before final snapshots and bulk logs;
the host saves observer.txt immediately upon its export-end marker,
before waiting for guest exit. Later bulk export failure preserves it.
Existing capture/gate defaults remain unchanged. See the updated runbook
for bounds, error behavior and record format.

**MEASURED (HOST):** 175 related tests pass: 69 IPMI tests plus harness,
trace composition, Pad script/native observer and guest-output checks.
New tests cover configuration, byte-preserving staging, timed activation,
exact jail/name/initial-TID selection, late/absent/replaced targets,
preflight/runtime failures, real shell output limits, interruption/reaping,
completed-worker PID reuse, and early export surviving later corrupt bulk trace. Existing Pad tests
retain their cleanup-order assertions with the added observer step.
Shell syntax and whitespace checks pass.

**MEASURED (VM, native-only preflight):** the final script compiles with
dtrace -e **without -Z** using actual user2 module CTF/probes. Module
SHA-256: 9b363b09ca3afc54d92e27b82c8b14f54b4404844311d6df77160df9abd15c06.
In a focused snapshot boot, the production worker resolves an authored
native obstarget process (PID 1059/TID 100122, matching ps), preflights,
runs this actual S27 script, receives the three-second SIGINT deadline,
and exports BEGIN/END/stderr with worker status zero. Only buffer-size
notices occur. No Sony program or S24 was launched. Transcript:
 /private/tmp/s27-observer-preflight/console3.log.
This supersedes the initial handoff's missing target preflight; live
AutoMounter correlation remains OPEN.

**READ, exact next supervisor command (not executed):** reuse user2's
image/module/GPU components and all **219** authored input steps. The
reconstructed plan was checked against the original parsed records.
Uptime 800 with duration 300 brackets user2's fault at about 924 seconds
on the DTrace clock; inspect actual BEGIN/input timestamps for drift.

~~~sh
s27_pad_steps=$(python3 -c 'import json,sys; p=json.load(open(sys.argv[1])); assert all(s["scheduled_ms"]%1000==0 for s in p); print(",".join(str(s["scheduled_ms"]//1000)+":"+s["action"]+(":"+s["button"] if s.get("button") else "") for s in p))' /Volumes/Dane/orbkit-dev/private/s27-user-r2/runs/user2/pad-script-plan.json)

SMP=8 MEM=4G python3 tests/orbis/syscore_explore.py \
  --out /Volumes/Dane/orbkit-dev/private/s27-user-r3 run --label user3 \
  --image /Volumes/Dane/orbkit-dev/obj/s27home4/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s27home4/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /Volumes/Dane/orbkit-dev/obj/s27user2/orbis.ko --wait 1600 \
  --pad-module /Volumes/Dane/orbkit-dev/private/s27-user-r2/runs/user2/iso/s24_pad_test.ko \
  --pad-script "$s27_pad_steps" \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/private/s27-user-r2/runs/user2/iso/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /Volumes/Dane/orbkit-dev/private/s27-user-r3/frames \
  --opgpu-frame-interval-ms 3000 \
  --observer tests/experiments/s27_automounter_boundary.d \
  --observer-at 800 --observer-target eboot.bin --observer-duration 300
~~~

**READ, next checks:** require worker status zero/phase complete, the
export-end marker, S27-BOUNDARY-END and no DTrace loss/fault. Join enqueue
and successful server delivery of size/flags with actual reply descriptors,
count, client copy extent and the first worker/main samples. If size 16,
flags or descriptor placement changes, fix the demonstrated generic
transport defect. If all agree, retain the healthy-path discrepancy
instead of hiding it with truncation. Then follow managed SelectUser
consumption, real UserService Login/device binding and responsive ShellUI.
