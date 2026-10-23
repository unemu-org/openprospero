# T2 — r43: NP heap survives; RifManager stops on the absent NPDRM device

2026-10-23; PS4 11.00; diagnosis only, branch `t2/diag43`, base
`87208cd`. Read [r42](t2-diag-r42.md), [NP allocator](t2-np-alloc.md)
and [dynlib startup](t2-dynlib-startup.md) first.
**MEASURED** denotes the supplied OpenProspero capture; **READ** denotes
our source, pinned orbdata or Sony **userspace**; **INFERRED** combines
those sources; **OPEN** identifies an unestablished fact. Proposed work
is **ASSUMED**, not a measured retail contract or an issue-status audit.

R = `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/r43-lazy/`;
P = adjacent `r42-ipmi3/`. Trace citations are **physical line / ms**;
other capture citations are physical lines. Terminal output has no
per-message timestamps. The supervisor identifies the image as
`tmp/integ10` = main `87208cd` plus `t2/evf-named`; local git identifies
that merge as `8ac8eb3`. R/setup.txt:1–5 records eight CPUs, wait 60,
no workarounds, isolated VNET, and orbis.ko SHA-256
`b3d12bbad89e8a8c0c6a7357ad56a13188d0b6b33b4e460a3418f657bccd67a9`.
R/results.log:62 records original AV PID 1370 and its three-second lead.
This is an integration comparison, not a controlled loader-only test.

H/C/M/I mean SceShellCore, libSceNpCommon, libSceNpManager and libSceIpmi.
Addresses such as **H+0x6aa21a** are image-relative ELF VAs. H is loaded
at **0x400000** (R/trace.txt:1462 / 5552): the core's **0xaaa21a** is
therefore H+0x6aa21a, not H+0xaaa21a. All binary inspection was limited
to decrypted userspace under `obj/ps4fw-11.00/11.00/system/`.

## E1 — The op-mol.42 allocation barrier is passed

**MEASURED:** ShellCore PID **1379**, main TID **100224**, reaches the
previously absent cache mutex and then the later RifManager initializer:

| R/trace.txt line / ms | Observation |
|---|---|
| 1531 / 5673 | NpCommon maps as handle 6; klog.txt:32 identifies eager-by-DATA loading. |
| 2953–2956 / 10142–10228 | NpManager first maps as handle 29, its 594 load syscall returns zero, and `SceNpManagerPrx` appears. |
| 3772 / 10600 | The only `SceNpGlobalHeap` creation. There is **no** earlier `SceNpMgrPRX` ordinary-client heap or pre-server NpMgr client unwind. |
| 3936–3940 / 10627–10628 | Original `SceNpMgrIpc` server is created, KID 36 / 0x24. |
| 4036–4040 / 10645 | Manager client callback/request state appears **after** publication. |
| 4041–4065 / 10646–10648 | SceNpService client 40 / 0x28 connects to original session 41 / 0x29; transport and handshake result32 are zero. |
| 4295 / 10739 | **`SceNpTitleDatCache`** is created successfully. |
| 4402–4425 / 10755–10764 | RifManager global/storage/worker/async objects are reached. |

R/terminal.txt:110–112 reports `sceRifManagerInit`, then
`sceNpRifManagerServiceInit`, both **0x800f0a13**, then failed PsnCore.
There is no `NpTitleDatVsh::Initialize` failure, **0x80550005**, or
`Unlock / IsInit()` assertion in R.

**READ + INFERRED, high confidence:** the startup loop did not start
NpManager; ShellCore's original explicit **size-4/mode-1** load now gets
the first initializer call. The evidence is the late first mapping, the
mode-1 module-start prologue's `SceNpManagerPrx`, absence of the ordinary
client prefix, and the later sole global-heap creation. Original argument
forwarding is H+0x609e59 → Sysmodule's internal-ID 0x8000000d helper;
M+0x27060's mode-1 branch skips ordinary client start. See allocator
N10/N11 and startup N16/N34 for the complete consumer derivation. R does
not directly dump initializer arguments or entry/return events.

The stronger heap acceptance is functional: H+0x831a28/+0x831a30 must
obtain the original 0x30-byte cache object (0x40 including NP's header)
before +0x831a77 can initialize the observed mutex. Its allocator uses
C's global mspace; a zero mspace returns null. Reaching the later checked
Rif initializer also establishes title-cache initialization returned
nonnegative. Thus **the original NP global heap remains usable at the
formerly failing allocation**, resolving op-mol.42's r42 startup/lifetime
barrier. There is no measured heap enlargement or file-seeding fix.
This is not a scalar/refcount snapshot or proof the heap survives every
subsequent cleanup. PsnCore as a whole still fails; no bead was closed.

## E2 — RifManager's immediate failure is a cached negative NPDRM descriptor

**MEASURED:** R/trace.txt:2072–2073 / **9482** records
`open("/dev/npdrm", 0x2) = -1 errno 2`. It is the run's only ShellCore
open of that device, roughly **1.28 seconds before the crash**. This
failure already exists in P:2091 / 8764; r42 simply never reached its
later mandatory consumer. Nearby failures at the Rif prefix include
`kern.backup_restore_mode` ENOENT (:4342–4344 / 10746), two
`compat11.stat` ENOENTs (:4405–4406 / 10756), and #616 ENOSYS
(:4409–4410 / 10758). The displayed stat arguments are uninformative
zeros, not measured null pointers or filenames.

**READ + INFERRED, high confidence:** the error can be followed without
assigning causation to the last interleaved failing syscall:

| Userspace location | Behavior |
|---|---|
| H+0xd15750…+0xd15779 | Device setup opens `/dev/npdrm` RDWR and stores the return in H+0x13eee60, initially −1. |
| H+0x68bf25 → +0x6eaa00 → +0x6e0fc0 | PsnCore calls its Rif service initializer, which first calls `sceRifManagerInit(NULL)`. A negative result prints the first diagnostic at +0x6eaa27 and bypasses the later Rif IPC server initialization at +0x74e3b0. |
| H+0x6e1012/+0x6e11b1 | Queries backup/restore mode. Failure explicitly substitutes **mode 0** and continues; the observed sysctl ENOENT is not fatal here. |
| H+0x6e1118…+0x6e1129 | Modes other than 1/2 enter **H+0x7d9d50**, a mandatory device query. Mode 0 follows this route. |
| H+0x7d9d54 → +0xd15830, especially +0xd1584e/+0xd15876 | Reads the cached descriptor. If negative, returns **0x800f0a13 immediately**. Otherwise issues ioctl **0xc0044e05** with a zero-initialized four-byte in/out result word. An ioctl transport failure instead becomes **0x800f0a05**; transport success returns the word written by the device. |
| H+0x7d9d70…+0x7d9d95 | Error translation leaves 0x800f0a13 unchanged (its jump-table target is +0x7d9d74). The negative result propagates out of +0x6e0fc0, through the two observed diagnostics to PsnCore failure. |

**Meaning:** on this path, **0x800f0a13 means the NPDRM interface is
unavailable/not opened (negative cached fd)**. It is a userspace domain
error, not the encoded ENOENT value, not a demonstrated invalid license,
and not an IPMI transport result. The wrapper manufactures it **before
the ioctl syscall**. No authoritative symbolic constant for this value
was found in the pinned orbdata catalog; this note does not invent one.
H+0xd157a0 and other wrappers use the same negative-fd error branch.

The concrete failing syscall is the earlier device **open**, while the
immediately failing *userspace call* in the checked initializer is
H+0x7d9d50 → +0xd15830. The trace does not instrument that call or the
diagnostic timestamp directly. The measured open, READ cached-fd branch,
default-mode branch, and identical returned error together establish the
attribution with high confidence. There is no fresh failed NPDRM ioctl to
extract from the capture.

## E3 — Prerequisites, retail provision and remaining Rif boundaries

**READ unless marked otherwise:** this is a bounded inventory of the
reached initializer and later consumers, not a requirement to populate
every license path or implement every DRM operation at once.

| Surface | What the userspace prefix needs; r43 status |
|---|---|
| Heap, synchronization, network libraries | With the null options pointer, H+0x6e11c1 onward creates a separate **0xb19b00-byte Rif heap**, network pool, SSL, HTTP and HTTP2 contexts, then WebApi2/push handles at +0x6ea200. These are distinct from C's global NP heap. The later Rif objects and final device check establish the checked prefix passed. |
| Syscalls | Named objects/pthread mutexes, semaphores, event queues, timer/user events and threads are reached before the device query; H+0x7d6f20 and +0x7cbc80 initialize Rif workers. Backup/restore sysctl failure is tolerated as above. #616 remains unsupported but does not stop this prefix. Device access requires ordinary open/ioctl; no new dedicated Rif syscall is established. |
| License storage | H+0x70f2f0 examines **`/user/license`** and existing per-user home license directories; +0x70f4c0 explicitly treats **ENOENT as success/empty**, before directory open/fstat/getdents. This fits the two stat failures preceding later worker setup; their exact filenames are READ-derived, not printed by R. Absence of this directory is not the observed fatal result. |
| Conditional later files | Storage helpers also reference `/system_data/priv/license`, `/user/home/<user_id>/license`, `/license/nobackup` under a selected home, disc and preinstall license locations. Other consumers reference `act.dat` and `entitlement.db`. These are later/conditional lookup surfaces, not files demonstrated mandatory before the failed device query. Their contents, account binding and successful initialization behavior remain OPEN. |
| IPMI | WebApi2/push setup uses the already-running NP service; R:4375–4387 / 10752–10754 gets a real reply on client 0x28/session 0x29. This is an NP service exchange, not a successful Rif server round trip. `::LibNpRifMgrIpcServer::Init` at H+0x74e3b0 is **after** successful RifManagerInit and is not reached by this failing call. No missing external Rif server is established as the cause. |
| Registry/users | Storage obtains the initialized user inventory (H+0x70f322 → +0x5cded0), with per-user paths conditional on it. The existing `LoadUserRegistry` failures remain (terminal.txt:36–52). No reached registry key or write has been identified as producing 0x800f0a13; ShellCore's total RegMgr call/failure counts remain identical to r42 (E6). Registry recovery is separate, necessary follow-up, not a substitute for the device. |
| Device | **MEASURED retail fixture:** [t2_dev_list.expected](../../tests/experiments/t2_dev_list.expected):92 lists `/dev/npdrm`, mode **0x2180** (character device, 0600), uid/gid 0. The read-only probe's scope is its GoldHEN process view; it never opens this node. **READ consumer requirement:** ShellCore expects RDWR access and ioctl 0xc0044e05's separate transport/domain result. The fixture proves existence/type, not ioctl semantics or ShellCore's retail return word. |

Retail therefore supplies a real NPDRM device interface absent in this
OpenProspero run. A real descriptor plus the expected query semantics is
the next prerequisite. Exact normal-mode results, valid state transitions,
and the later activation/license/entitlement operations remain **OPEN**;
the directory fixture cannot establish them. An empty regular file,
unconditional ioctl success, synthetic license or forced backup mode
would not be an evidence-backed implementation. No retail kernel was
read, searched or disassembled.

## E4 — SIGSEGV is a null dereference in NP push shutdown

**MEASURED:** R/trace.txt:4440 / **10767** records signal 11 directed to
PID 1379; klog.txt:83 confirms its core dump. This event alone does **not**
prove a deliberate `kill`/abort: a synchronous fault is also reported by
the signal probe. cores.txt:202–234 selects **SceNpPushCtl**, TID
**100363**, RIP **0xaaa21a**, RBX **0**, RSI **0x7ffffd737ef8**,
RBP **0x7ffffd737ee0**, RSP **0x7ffffd737ed0**. Main is stopped at
libkernel_sys+0x371c, not at a libc panic/raise site.

**READ + INFERRED, high confidence:** H+0x6aa210 loads an object from
the pointer passed in RSI; **H+0x6aa21a dereferences object+0x10**.
The measured zero RBX therefore identifies a **null+0x10 data read**.
It is an ordinary userspace fault, not evidence of a lazy resolver miss
or a deliberate ShellCore self-abort.

The failure-unwind reconstruction has independent static and trace support:

1. After printing the observed PsnCore failure, H+0x68c296 enters cleanup
   +0x68c2c0. Its push-stop branch +0x68c637 calls **+0x6a9580 →
   +0x6a9ba0** on main. That sets the controller stop flag, aborts its
   event queue (+0x6af360 → NP `EventQueue::Abort(3)`), then joins the worker.
2. Worker +0x6ace00 observes the stop flag, sets state **9**, then
   +0x6ace4e enters **+0x6a9ec0**, whose assertion expects STOPPING.
3. +0x6a9f39 obtains the outstanding object. If absent, **+0x6a9f66
   stores a null pointer in a local and +0x6a9f6e passes its address to
   +0x6aa210**, the exact faulting helper. RSI equals the captured R12
   local-pointer register; the frame size at the fault also matches.
4. R:4433–4439 / **10767** shows main waking the worker's queue condition
   **0x880124524**, the worker leaving its wait and reacquiring its mutex,
   and main entering another wait immediately before the fault. The same
   condition was waiting at :4340 / 10746. This agrees with abort/join.

The supported classification is **a consequence of Rif/PsnCore failure
cleanup, with a null outstanding push object**, not a demonstrated
independent loader crash. This is a **READ-derived call-chain
reconstruction**, not a recovered full backtrace: the supplied core
transcript contains registers/thread PCs and mappings, but no `bt`, saved
return-address memory, queue/object contents or heap scalars. It cannot
prove the precise dynamic caller, why the outstanding object is absent,
or exclude a prior state/lifetime defect. In particular, it does not
establish a separate kernel umtx failure: the queue wake/reacquire shown
before the fault return zero. Repair/observe the Rif prerequisite first;
if shutdown is investigated independently, capture both thread stacks,
the stop flag/state and the outstanding-object slot. Do not patch Sony
userspace or fabricate a push event to hide the null path.

## E5 — Loader behavior and initialization order

**MEASURED:** ShellCore has **41** module-map records in R versus **60**
in P, including the executable and runtime. Every R module pathname was
already mapped in P: there is **no newly observed provider name**.
There are newly *late* mappings relative to the old startup closure:

| R first map line / ms | Providers and implication |
|---|---|
| 1476–1961 / 5557–7810 | LibcInternal, Sysmodule, Hmd and DATA-required providers, including NpCommon. Eager mapping does not itself establish NP architecture initialization. |
| 2232–2865 / 9523–9794 | RegMgr, FsInternalForVsh, Mbus, Dipsw, AvSetting, SysUtil, NetCtl, Rtc, Ssl2, Http and Http2 arrive through original load calls. |
| 2905–2976 / 9831–10334 | UserService, Random, LibreSsl, HttpCache, **NpManager**, NpWebApi, NpWebApi2, NpUtility. Manager precedes its later VSH/server initialization (E1). |
| 2983–3033 / 10388–10479 | Composite, PngDec, Pad, Remoteplay, VideoOut and HidControl. |
| 4156 / 10672 | NpTrophy is the last observed new mapping. |

Nineteen P-only providers remain unobserved in R: the six Abstract
providers (Dailymotion, Facebook, Local, Storage, Twitter, Youtube),
AppInstUtil, AudioIn, AudioOut, GnmDriver, ImageUtil,
MetadataReaderWriter, NpSns, Ssl, Usbd, VideoCoreServerInterface,
DiscMapForVsh, GnmDriver_sys and mdbg_syscore. This is compatible with
deferred unused imports, not evidence that each missing module regressed.
The implementation/policy rationale and original Sysmodule dependency
ordering are documented in startup N34/N46–N50.

There are **zero `dynlib lazy-miss` lines** in R/klog.txt, console.log,
or results.log. No second eager promotion is justified. In particular,
the present core PC is in mapped H code reading data; it is not a missing
PLT provider. The corrected first-start opportunity for NpManager is the
material loader effect: it removes the old ordinary-client init/unwind
before server publication. R's trace does not expose every initializer
or prove a total initializer order; static forwarding and observed object
creation must remain distinguished from direct initializer tracing.

## E6 — Progress, persistent blockers and regression limits

**MEASURED census:** IPMI totals below count explicit entry/return records
once, across the whole run; duplicate generic failures and aggregate
`failcount` lines are excluded. Process-count rows come from the trace's
final syscall aggregates.

| Measure | r42 → r43 | Interpretation |
|---|---|---|
| ShellCore exec event / exec-success | 5986/6028 → **5515/5553 ms** | Different startup timing. |
| Fatal signal / elapsed since exec-success | 9799, 3.771 s → **10767, 5.214 s** | Signal changes 10 → 11; the reached barrier and crash mechanism change. This is not a controlled performance regression. |
| Title-cache → Rif init | Null allocation → **cache mutex created, Rif device check reached** | Concrete forward progress; PsnCore still does not complete. |
| IPMI server creations | **16 → 16**, same named endpoint set | No successful Rif server publication is established. |
| Client creations / accepted sessions | **17/10 → 15/12** | Startup history changes; KIDs cannot be compared as stable identities. |
| Connect results | 10 success, 6 ESRCH, 1 EINTR → **12 success, 3 ESRCH** | No pending teardown-connect EINTR in R. |
| Successful sync invoke/reply pairs | **20 → 20** | Same total, different startup/unwind distribution. R's later NP push exchange succeeds; counts alone do not prove equivalent methods. |
| Remaining 0x320 failure | **1 ENOTCONN → 1 ENOTCONN** | Still the AvSetting path, client 0xe/TID 100280; R:3173–3175 / 10509. |
| 0x252 failures / Mbus messages / AvSetting poll messages | **50/42/8 → 18/15/3** | All recorded queue returns remain ENOSYS. Fewer polling iterations do not demonstrate a repair. |
| 0x491 poll entries | **0 → 84**, all ENOSYS | R:3467–3718 / **10584–10589**, main, client 0x22. Newly exposed connection-flag polling; not queue receive or async invoke. Adjacent NetCtl setup does not by itself prove the endpoint name. |
| 0x493 set-flags failure | **1 → 1**, ENOSYS | R:2819–2821 / 9660, SysCore. IPMI step 4 remains missing. |
| ShellCore #616 / #627 | **18/2 → 21/2** | More name-query consumers; neither establishes the Rif error cause. #638/639 remain unreached. |
| ShellCore RegMgr calls / errno-2 failures | **3883/38 → 3883/38** | R:6075,6180. Domain results are not all recorded; these are not mutable-registry acceptance results. |

**MEASURED terminal state:** SysCore survives with **27 threads**, AV
with **5**, audio with **23**, compositor with **2** (R/final.txt:5–8).
ShellCore exits at trace.txt:4633 / **11108**. SysCore fd-3 sendto fails
**ENOTSOCK/38** at :4641 / **11114**; final.txt:181 identifies fd 3 as
the console character device. terminal.txt:113–124 then waits for AV
**event 0x5 / phase 0 / PID 0x563**; deci.txt:45 says `Ignore UMD event
0x5`. Neither delivery nor completion is proved by that log. Main and
watchdog remain on umutexes, and compositor's EVF mask **0xa** is still
pending when teardown interrupts it (:5719 / 66814).

SYS_DAEMONS still times out (terminal.txt:120; trace.txt:5000 / 45558).
SysCore's separate `/data` nmount failure persists (terminal.txt:8).
fs_cleaner still fails #395/getfsstat (:5055 / 45716), exits, and is
reported missing (terminal.txt:122–123,141). AV device/write failures,
UserService registry failures and Mbus `/dev/mbus` failure persist.
There is no ShellCore app0 mount attempt, NPXS20001 Shell UI exec, later
UserService/AppContent/SaveData/PlayGo server publication, or codec-proxy
exec established in this run. Those downstream issues are untested,
not resolved. No new functional regression is demonstrated by this one
capture; shorter/longer timings and newly exposed ENOSYS paths require
careful attribution, not an assumption that the loader created them.

## E7 — Ranked work and bead routing

**ASSUMED priority; IDs supplied by the supervisor.** No `bd` command
was run; no issue was created, updated or closed. These are proposed
routes and acceptance conditions, not current tracker statuses.

| Rank / bead | Next work and acceptance |
|---|---|
| **1 — proposed new NPDRM/Rif initialization bead** | Establish the normal-mode contract of the already-identified `/dev/npdrm` open and 0xc0044e05 query through permitted userspace evidence and an owner-run external observation if needed. Implement only supported device/state semantics; verify original RifManagerInit and Rif IPC server initialization pass and PsnCore advances. Keep transport and device result separate; node existence alone is insufficient. |
| **2 — op-gf6.16, IPMI steps 4–8** | Step **4** now has 84 reached 0x491 failures plus 0x493; implement measured flag index/predicate/consume behavior. Step **6** still owns Mbus/AvSetting 0x252 with real queue producers. Step **5** async 0x241/242/243 remains conditional and unreached here; do not call 0x491/252 async-submit failures. Steps **7/8** retain cancellation, death/restart, concurrent sessions and original-service/metadata gates. E1's sync prefix does not finish this bead. |
| **3 — op-mol.40, RegMgr writes** | Restore coherent user inventory and per-user state; typed writes/reset/readback, AV state/history, and evidence-backed service results remain required. Investigate exact consumers and keys rather than converting all domain errors to success. No Rif-specific failing key is established by R. |
| **4 — op-mol.27 / op-mol.32, AV** | Resolve AV handshake/readiness versus subsequent ENOTCONN, plus the UMD event-5 socket/completion path and device/display operations. Acceptance includes real event-5 completion and release of UmdManager, coordinated with IPMI queues/flags. |
| **5 — op-5xv.8 / op-gf6.20, app0** | Preserve the downstream confined nmount and cleanup work; require original NPXS20001 exec. R does not reach that gate. SysCore's `/data` mount is a separate persistent failure. |
| **6 — op-mol.25, mbus** | Supply actual device/event production and integrate IPMI step 6. Published endpoints and polling alone do not make `/dev/mbus` or mbus events work. |
| **7 — op-mol.37, readiness** | Identify real producers for compositor mask 0xa and SYS_DAEMONS/later readiness stages; no seeded completion flags. |
| **8 — op-mol.35 / op-mol.36** | Continue #616 name-query and #627 accounting contracts. R has three more #616 calls, not evidence of a changed syscall contract or the cause of the fatal error. |
| **9 — op-mol.38** | Retain #638/639 classification and implementation gates from the longer r40 path. Absence in r43 proves no compatibility. |
| **10 — op-mol.41** | Retain the r42 routing of getfsstat/cleaner daemon lifecycle, subject to supervisor confirmation of this bead's scope. Require real enumeration and understood exit/policy behavior; do not manufacture a resident cleaner. |

**Proposed additional bead — “T2: explain NP push null-object shutdown
after partial PsnCore initialization.”** Record both main/worker stacks,
controller stop state, queue abort result and outstanding-object slot;
test whether the fault disappears once Rif initialization genuinely
succeeds. Reproduce a supported failure-unwind case before attributing
this to kernel synchronization or choosing a repair. E4 gives a strong
consequence diagnosis but not the missing object's complete history.
This can follow the primary Rif prerequisite; it is not a reason to
suppress SIGSEGV or modify Sony userspace.

**op-mol.42 disposition:** the r42 cache-allocation/lifetime acceptance
is passed in this capture (E1); its tracker disposition belongs to the
supervisor. No additional title-data-file seed, heap-budget increase,
missing-provider promotion or generic mutex-repair bead is justified.

## E8 — Provenance and validation

**READ:** orbdata was read with `git show` at
[contracts/orbdata.lock](../../contracts/orbdata.lock)'s pin
**f35563c2bf5ff4bf8baf0e474a01c445674bab7f**. Relevant navigation sources
are `external/ps4libdoc/known-names.json#names` and the userspace import
records `measured/ps4/images/libSceNpCommon.sprx/kernel.json` and
`measured/ps4/images/libSceNpManager.sprx/kernel.json` cited by allocator
N1. H's own import relocations were read directly from its identified
userspace ELF and matched to the pinned known-name catalog; no H measured
image dataset is claimed. Known-name selectors
**wuCroIGjt2g**, **PfccT7qURYE**, **QtLhuYZf9jg**, **eV9wAD2riIA**,
**zXaFo7euxsQ**, **slmKkuIoC28** identify open, ioctl,
sceKernelGetBackupRestoreMode, sceKernelStat,
sceNpWebApi2IntInitialize and NP EventQueue::Abort, respectively.
These are symbol/import identities, not runtime results. The file named
`kernel.json` here describes **userspace imports/stubs**, not a retail
kernel image. No new syscall/device layout contract is asserted from it.

Rechecked userspace SHA-256:

| Image | SHA-256 |
|---|---|
| H | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| C | `e287986bcbd019553f913215d8ffb1f5bc05b2113e5c6326ac688745a4b509f3` |
| M | `b2eff127986028f9eb284f046ac0183dff5d8f6e5cdb6ef8316bd850cbd79cb7` |

Critical H control flow was checked against the current userspace file
with llvm-objdump; existing userspace symbol annotations were used for
navigation and checked with pinned NID imports. Private helpers/output
are in `/private/tmp/op-diag43/`; no Sony binary, disassembly or bytes
were added to the repository. Trace census, line citations, address-bias
normalization and `git diff --check` were checked. This is a documentation
change; no VM, console command, `bd`, commit or remote sync was run.
No shared `~/src/orbkit-dev/logs`, architecture document or ADR was used
as an output destination.
