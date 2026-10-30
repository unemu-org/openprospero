# S27 — user3: main-thread progress and the recurring AutoMounter trap

2026-10-30 · `s27/user`, base `473c5f63` · `op-hdt.10` follow-up.

**MEASURED (VM):** the sampled main thread is making progress, rather than
waiting continuously for an unanswered IPMI method. PID 2574 later dies
from the same AutoMounter worker stack-check trap as user2. **READ:** the
observer had a cross-CPU timestamp race and used stack actions whose
consumer looks up exited processes. Those observer defects are corrected;
there is no new kernel ABI evidence warranting a production patch.

Labels distinguish **MEASURED (VM/NATIVE/HOST)**, **READ**, and **OPEN**.
Userspace READ was private; no original code, bytes or disassembly is
included. No retail kernel was inspected, and no worker S24 or commit ran.

## Capture, clocks and process identity

**MEASURED (VM):** supervisor capture:
`/Volumes/Dane/orbkit-dev/private/s27-user-r3/runs/user3`, with the user2
module. Terminal 1192/1197 identifies the first ShellUI as PID `0xa0e`,
decimal **2574**. Its main TID is **100208**. The observer selects these
same IDs; it has not attached to a replacement UI. Native image I is
mapped at `0x400000`.

**MEASURED (VM):** `trace.txt:1` gives trace origin uptime **44124 ms**.
Observer BEGIN is uptime **819142 ms**, or trace time **775018 ms**.
The exported observer contains **49** main samples, from relative 178 to
59723 ms, with **40 distinct full stacks**. Fifteen have the NetCtl poll
chain below; the others include sysctl, event waits, ioctl, umtx, managed
UI code and runtime frames. This is not 25 seconds of one unchanged wait.
The printed syscall name was also racy and need not describe the sampled
stack. The last exported sample is trace time **834741 ms**; the fatal
trap is **46029 ms later**. Missing observer records after that sample do
not establish when its producer stopped.

**MEASURED (VM):** main TID 100208 has **3050** umtx entry/return records
in trace time 775018..834741 ms. The largest gap between these records,
including the window boundaries, is **159 ms**. Thus no one main-thread
syscall can be pending across the alleged multi-second block. These are
live, timestamped records, independently of the aggregate totals.

## The sampled IPMI operation and user stack

**READ:** `libSceIpmi` export `IPMI::impl::ClientImpl::pollEventFlag`
starts at `+0xe40`; the sampled return PC is `+0xe4c`. Its helper
`+0x5640..0x56bf` calls syscall 622 op **0x491**, with a 32-byte flag
argument structure. It is a **nonblocking flag poll**, not a synchronous
method invocation. There is no method ID/request sequence/server reply
to recover for this operation. Our `ipmi_flags()` explicitly returns
**EBUSY (16)** when the requested flags are absent; it does not enqueue
work or wait for the original server to answer.

**READ:** `libSceNetCtl +0x2430` is `sceNetCtlCheckCallback`. It calls
the helper at `+0x25a0` for flag indices 0 and 3, and individual masks
1 through 0x800, with mode **0x22**. The helper's return PC is `+0x25ef`.
An empty flag word makes a poll fail and the helper return; the outer
function continues its finite series of 24 polls. It is ordinary callback
checking. The original client configuration at `+0x1a61..0x1ac5` names
the endpoint **SceNetCtl**. This does not establish a numeric connection
identity in the sampled frame.

**MEASURED (VM) / READ:** module mappings and private MethodDef/AOT joins
give the first sampled stack below. Offsets are relative virtual addresses
in the named module, not file offsets. Return PCs identify the containing
caller; they do not prove how long that caller has been active.

| Runtime PC | Module + offset | READ identification |
| --- | --- | --- |
| `0x800002aec` | libkernel_sys + `0x2aec` | syscall 622 wrapper |
| `0x8005e0e4c` | libSceIpmi + `0xe4c` | ClientImpl::pollEventFlag |
| `0x808b0a5ef` | libSceNetCtl + `0x25ef` | callback flag-poll helper |
| `0x808b0a453` | libSceNetCtl + `0x2453` | sceNetCtlCheckCallback; other samples stop after later polls |
| `0x8109fd108` | platform.dll + `0xd9108` | AOT/native transition in the callback path; no named MethodDef assigned |
| `0x810959239` | platform.dll + `0x35239` | Settings.NetCtl.NetCtrlWrapper.NetCtlCheckCallback |
| `0x8037fceb0` | app.exe + `0x38ceb0` | Settings.Network.AppManTask.Update |
| `0x80e6b2540` | Sce.PlayStation.PUI.dll + `0x42e540` | FrameTaskManager.Update |
| `0x80e31a365` | same + `0x96365` | UISystem.Update |
| `0x80e68fe67` | same + `0x40be67` | Application.Update |
| `0x80e68fcdc` | same + `0x40bcdc` | Application.Run |
| `0x804024d97` | app.exe + `0xbb4d97` | AppMain.AppMain.Main |
| `0x802883bb4` | mscorlib.dll + `0x483bb4` | AOT/runtime wrapper; exact wrapper name OPEN |
| `0x800ac01b7` | libmonosgen-2.0 + `0xd81b7` | internal runtime frame; exact name OPEN |
| `0x800bbac27` | same + `0x1d2c27` | mono_runtime_invoke |
| `0x800bbe161` | same + `0x1d6161` | mono_runtime_exec_main |

**READ, identities:** original 11.00 userspace SHA-256:

| Module | SHA-256 |
| --- | --- |
| libSceNetCtl | `8b918e5049a5b54eb82c7a170b94dc64956021de0f8b582944b3a3c360756c3a` |
| platform.dll | `188628d0dacd52f670ccb30b4465e940382f9ae75a5187d7e131e87ff3b83b5f` |
| app.exe | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |
| Sce.PlayStation.PUI.dll | `d4f1efcac1fce63c1cf6e04e9d734a5b087cd7c8fd7b0f3c9a3d704a50d2c5f1` |
| mscorlib.dll | `e8c85f64b31f41d555e78ea1f71ea321d1f39ce9fbbc4e24c6b11b54667f3092` |
| libmonosgen-2.0 | `35bbd9e11a5cc4b6863353fa425f096fc5b1dd8d15dc49cadb757894d4afa22a` |

**READ:** libSceIpmi and libkernel_sys identities are pinned in
[user2](s27-user2.md#main-thread-and-the-first-concrete-fatal-boundary).
The managed join uses MethodDef ownership and the AOT method-address table;
nearest preceding methods across unnamed wrapper regions are deliberately
not treated as function identities.

**MEASURED (VM):** the complete main-thread totals have **596669 entries**
and **596670 returns**, the extra being execve's return before UI scope.
Every syscall has matching counts otherwise. In particular:

| Main syscall | Entries | Returns |
| --- | ---: | ---: |
| ipmimgr_call | 203471 | 203471 |
| evf_wait | 9142 | 9142 |
| evf_trywait | 174725 | 174725 |
| umtx_op | 19621 | 19621 |

**MEASURED (VM):** main IPMI errno buckets are 0:272, 16:184924,
35:18252, 78:23. In the sample window, PID 2574 has op-0x491 EBUSY
records for KIDs `0x85` and `0x19e`. **OPEN:** the generic failure lines
omit TID, and the budgeted IPMI raw records do not bind either numeric
KID or server-owner PID to this main-thread stack. Assigning a numeric
session from those lines would overstate the capture. The revised observer aggregates main op/KID/errno
and maximum duration, and records actual endpoint/method/sequence for
main-thread enqueues. There is no basis to fix an unanswered NetCtl method.

## How PID 2574 actually ends

**MEASURED (VM):** `trace.txt:3781232`, trace **880770 ms** (uptime
**924894 ms**), worker **TID 100863** takes signal **10 (SIGBUS)**,
code **3**, RIP/address `0x80000fa14`. The following stack contains
`0x97a2f5`, `0x80f9fdc3e`, `0x80f9f8419`, exactly the user2 AutoMounter
chain. Line 3781256 records signal 10 sent to itself. Line 3781968,
**880893 ms**, records process exit reason **2**. No SIGQUIT/SIGABRT
delivery to PID 2574 is recorded. Main-thread umtx returns continue to
**880758 ms**, 12 ms before the worker's fatal trap. That worker's two
IPMI entries both have errno-0 returns in the aggregate tail.

**READ:** public FreeBSD `sys/kern/kern_exit.c` maps a signaled exit with
no core flag to `CLD_KILLED`, value 2. Original libkernel_sys `+0xfa14`
is the deliberate trap in `__stack_chk_fail`; native I+`0x57a2f5`
is its caller in `AutoMounterWrapper::checkExternalHdd`. Thus the stack
check failed even though its diagnostic string is absent from terminal.
This is a worker-triggered fatal signal, not a main-thread watchdog abort.

**MEASURED (VM):** terminal 4479/4486 posts SelectUser twice. Session-loss
notifications for `0xa0e` begin at 4492; NOTE_EXIT is at 4506. The sole
startup watchdog warning pair is earlier, at 1707/1768. Counting those
warnings cannot establish a post-Ready cause of death.

**OPEN:** user3 still lacks the actual AutoMounter enqueue/delivery/reply/
copyout correlation. A healthy reference for that boundary is absent.
The original client advertises 64/4 bytes and requests 16 list entries;
the original server reports four times the requested size. Those READ
facts, and the existing regression preserving size/flags/two outputs,
remain as documented in [user2](s27-user2.md). The repeated canary trap
does not prove that our transport altered the size, selected the wrong
descriptor, or copied more than its contract. No kernel workaround or
method-specific truncation is justified by this run.

## Observer corrections and regression

**MEASURED (VM) / READ:** the old tick record at relative **43543 ms**
prints pending duration **862685 ms**, exactly BEGIN uptime plus elapsed
time. A syscall return cleared `main_start` between the predicate and its
actions, so the action subtracted zero. Its function/argument globals
could change in the same interval. This record cannot identify a wait.

**READ (implementation):** entries now publish a token last; the tick
captures timestamp/function/arguments and validates the token before
printing. Duration uses only the captured timestamp. Profile samples use
the executing thread's own entry state, avoiding cross-CPU mixing. Calls
not observed entering print `(unseen)`, including an observer armed during
a syscall. Main IPMI count/max-duration aggregates and bounded main
enqueue identity records distinguish polls from requests on the next run.

**READ:** public FreeBSD libdtrace `dt_consume.c:dt_print_ustack()` calls
`dt_proc_grab()` to symbolize each user stack, including buffered records
whose target has exited. The user3 observer ends with repeated
`sysctl(kern.proc): No such process` and systemic-unresponsiveness abort,
without END. **OPEN:** those diagnostics alone do not establish the full
cause of the consumer falling behind or its deadman abort.

**READ (implementation):** the observer now emits numeric PC and `ucaller`
scalars instead of `ustack()` actions. Public DTrace obtains `ucaller` in
the probe from a bounded kernel-side unwind; formatting the scalar requires
no target lookup. This removes the demonstrated dead-process lookup path.
`proc:::exit` prints the real exit reason and calls `exit(0)`; DTrace END
prints `S27-BOUNDARY-END`. No harness-appended substitute marker hides
an aborted consumer. A DTrace fault/drop/abort still fails the capture.
Harness and gate defaults are unchanged.

**MEASURED (NATIVE):** the new authored
[native regression](../../tests/experiments/s27_automounter_boundary_native.sh)
ran in a focused snapshot boot with user2 module SHA-256
`9b363b09ca3afc54d92e27b82c8b14f54b4404844311d6df77160df9abd15c06`.
No Sony program ran. All three cases compile against the actual CTF/probes
without -Z and exit with status zero, exactly one END, numeric samples,
and no lookup error, DTrace fault/drop or abort:

1. Actual observer, native CPU-active target terminated after enable;
   a five-second drain interval leaves samples to consume after exit.
2. The same main-thread clauses bound to native FreeBSD write syscalls,
   exercising rapid entry/return publication and profile sampling.
3. A controlled clear of the global timestamp after the tick predicate
   selects its actions. The captured duration remains bounded by elapsed
   observation time, instead of becoming guest uptime.

**MEASURED (NATIVE):** a private negative control restores the global
timestamp subtraction in that last case. The regression rejects its
**46821-ms** duration at relative **1777 ms**. The corrected case prints
**1745 ms** at relative **1745 ms**. This checks the original failure
mechanism, rather than merely requiring a particular source expression.

**MEASURED (HOST):** 36 harness/composition regressions (including the 13
observer cases) and 83 existing IPMI regressions pass; shell syntax,
DTrace pointer-type lint and diff whitespace checks pass.
**OPEN:** native tests establish observer lifecycle/race behavior, not
successful live login or an AutoMounter reply contract.

## Next supervisor capture

**READ, acceptance checks:** retain the same image/module/pad schedule,
with the corrected observer at uptime 800 for 300 seconds. Require worker
status zero/phase complete, `ui-exit reason`, exactly one boundary END,
and no DTrace fault/drop/abort. On AutoMounter method 0x30022, compare
requested size/flags at enqueue **and successful server delivery**, both
real reply descriptor lengths, count and client copy destination/extent.
Use main op/KID/max-duration and request endpoint/sequence records to
identify a real wait if one occurs. Then check SelectUser consumption,
actual UserService Login/device binding and responsive ShellUI.

**READ, exact command:** there is no new kernel module to build for this
change. Replay the user3 plan with the corrected observer source:

~~~sh
s27_pad_steps=$(python3 -c 'import json,sys; p=json.load(open(sys.argv[1])); assert all(s["scheduled_ms"]%1000==0 for s in p); print(",".join(str(s["scheduled_ms"]//1000)+":"+s["action"]+(":"+s["button"] if s.get("button") else "") for s in p))' /Volumes/Dane/orbkit-dev/private/s27-user-r3/runs/user3/pad-script-plan.json)

SMP=8 MEM=4G python3 tests/orbis/syscore_explore.py \
  --out /Volumes/Dane/orbkit-dev/private/s27-user-r4 run --label user4 \
  --image /Volumes/Dane/orbkit-dev/obj/s27home4/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s27home4/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /Volumes/Dane/orbkit-dev/obj/s27user2/orbis.ko --wait 1600 \
  --pad-module /Volumes/Dane/orbkit-dev/private/s27-user-r3/runs/user3/iso/s24_pad_test.ko \
  --pad-script "$s27_pad_steps" \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/private/s27-user-r3/runs/user3/iso/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /Volumes/Dane/orbkit-dev/private/s27-user-r4/frames \
  --opgpu-frame-interval-ms 3000 \
  --observer tests/experiments/s27_automounter_boundary.d \
  --observer-at 800 --observer-target eboot.bin --observer-duration 300
~~~
