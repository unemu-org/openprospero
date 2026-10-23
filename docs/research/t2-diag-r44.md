# T2 — r44: PsnCore passes; BGFT exhausts named-object registrations

2026-10-23; PS4 11.00; diagnosis only, branch `t2/diag44`, base
`f1893d5`. Read [r43](t2-diag-r43.md) first; see also
[NPDRM](t2-npdrm.md), [named objects](m3-namedobj.md), and
[umtx](t2-umtx.md).
**MEASURED** means the supplied OpenProspero capture; **READ** means our
source, pinned orbdata, or Sony **userspace**; **INFERRED** connects those
sources; **OPEN** marks missing evidence. Proposed priorities and acceptance
conditions are **ASSUMED**, not retail contracts or audited tracker statuses.

**Result:** the strongest supported cause is our **1,024-live-named-object
limit**, followed by BGFT ignoring failed mutex initialization and locking
an untouched handle. The last failing registration names
**`EseRemoteDlTimerFile`**. The diagnostic's “already destroyed” wording
checks allocation metadata; it does not establish that another thread
previously destroyed a valid timer-file mutex. The PBTC database open error
recovers, and the BGFT configuration-file error is explicitly tolerated.
Neither is the supported abort trigger.

## E1 — Capture, address conventions and the missing backtrace

R = `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/s24/runs/r44-npdrm/`;
P = adjacent `r43-lazy/`. Trace references are **physical line / ms**;
other file references are physical lines. Terminal messages lack individual
timestamps and can interleave. The supervisor supplies image `tmp/integ11`
= main `a5ad5bc` plus `t2/npdrm` and `t2/evf-named`. The diagnosis checkout
is the subsequent main `f1893d5`, which merges the NPDRM work; it is not
claimed as the captured image's exact integration commit.

**MEASURED:** R/setup.txt:1–5 records eight CPUs, wait 60, no workarounds,
isolated VNET, and orbis.ko SHA-256
`a4d6861b0a22efb39d6ac9bd77f5ea9ceb4b42a9ba3b2266249ed388ede8c302`.
R/results.log:62 records `/SceSysAvControl.elf`, PID **1377**, lead **3**.
ShellCore is PID **1400**, main TID **100229**. Trace:1959 / 14097 records
its exec event and :1964 / **14190** exec-success; :5896 / **34110** records
signal 10 directed to itself. This is **19.920 seconds after exec-success**,
not a 34-second ShellCore lifetime. Exit is :6171 / **35464**. The comparable
r43 exec-success-to-signal interval is **5.214 seconds**.

H/K/L below mean SceShellCore/libkernel_sys/libSceLibcInternal. Addresses
H+… are image-relative ELF VAs. Their load biases are **0x400000**,
**0x800000000**, **0x800090000** (trace:1962–1966). Thus the core RIP
**0x8000c5954 = L+0x35954**, the `int 0x44` instruction inside **abort**
(L+0x35950), not a missing-provider trampoline. R/klog.txt:77 confirms
signal 10/core; cores.txt:233 identifies main and SIGBUS. The signal probe
alone would not prove a kill syscall: here the userspace abort diagnostic
and exact trap PC establish the intentional abort path.

**MEASURED limitation:** cores.txt:204–229 contains registers and :231–281
contains only the first 49 thread descriptions. There is **no captured
`bt` or stack-memory dump**, and no raw core file in the supplied run
directory. **READ:** R/iso/guest.sh:420 runs LLDB `register read`, `thread
list`, then `bt`, but pipes their combined output through **`head -80`**.
The growing thread list consumes the allowance before the backtrace.
Consequently E3 is a register-matched static reconstruction, not a recovered
frame-by-frame backtrace. The capture cannot directly establish every
caller or the earlier allocation history of the handle's stale word.

## E2 — The earlier NPDRM barrier passes; the new limit is measurable

**MEASURED:** trace:2746 / **30105** opens `/dev/npdrm` RDWR as fd **4**.
The old `0x800f0a13`, failed Rif initializer and PsnCore-failure messages
are absent. Terminal:147–152 reports PBTC's DB error, then **`PsnCore 613
msec`**, **`NetService 1 msec`**, then BGFT's configuration diagnostic.
There is no completed BGFT stage message before abort.

The original Rif server prefix is now reached: trace:5290–5303 /
**33876–33877** creates `SceLibNpRifMgrIpcHeap`, `SceLibNpRifMgrIpc`, and
`SceIpmi00_SceLibNpRifMgrIpc`; IPMI server-create returns KID **44 / 0x2c**.
Its dispatcher enters receive at :5309 / **33879**. Three more newly reached
server prefixes follow: **SceNpPartner001** (:5329–5332),
**SceNpPartnerSubs** (:5345–5347), and **SceNpGameIntent** (:5412–5414),
KIDs 45–47. These names derive from adjacent original named registrations;
server publication is not proof that all methods work or that a Rif client
round trip occurred.

**READ + INFERRED:** the normal-mode Rif query identified in r43 now passes
far enough to publish the checked later Rif server and complete PsnCore.
Our NPDRM implementation accepts exact **0xc0044e05** with a zero four-byte
operation result. The trace counts **19 ShellCore ioctls** (:7349), with one
recorded failure on another fd/command (:4095), but does **not** log every
successful ioctl's command or output bytes. A directly measured query-buffer
snapshot is therefore still absent. This is startup acceptance of the
minimal interface, not activation, license, entitlement or later NPDRM
operation acceptance.

**MEASURED new failure sequence:**

| R/trace.txt line / ms | Observation |
|---|---|
| 5839 / 34059 | `SceBgftEseTaskFactory` registers as ID **1023**. |
| 5840 / 34060 | `SceBgftTaskQueue`, object **0x880177c00**, registers as ID **1024**. |
| 5841–5846 / 34060 | Three following TaskQueue registrations fail **EMFILE/24**. |
| 5847–5864 / 34061–34063 | Download/upload wait and executor, Prohibit, LocusUpdateEvent and ExtUsbApi registrations also fail EMFILE, including type **0x102** conditions as well as **0x101** mutexes. |
| 5887 / 34085 | `SceBgftRifManager`, content **0x880169980**, succeeds using freed ID **915**. This is not the timer-file mutex. |
| 5888–5889 / 34085 | **`EseRemoteDlTimerFile`**, attempted content **0x8801745e0**, type **0x101**, fails **EMFILE**. |
| 5896 / 34110 | Main's abort trap produces signal **10**. |

There are exactly **13 failed registrations**, not 26: generic `fail` and
`path` rows describe the same calls. The final aggregates record **1,066
creates, 29 deletes**, and 13 create failures (:7432, :7364, :7530).
Thus **1,053 successful creates − 29 deletes = 1,024 live registrations**
at death, consistent with successful reuse of ID 915 and renewed exhaustion.
A high number of successful allocations alone would not establish a leak;
this arithmetic and the returned IDs establish exhaustion of the present
capacity, not that the original userspace leaks registrations.

**READ causal boundary:** `sce_namedobj.h:10` sets
**`SCE_NAMEDOBJ_MAX = 1024`**; `sce_namedobj.c:69–72` returns EMFILE exactly
when its per-process live count reaches it. The registration records only
an opaque userspace value; it neither allocates the actual pthread mutex
nor takes an fd reference. [Named-object research](m3-namedobj.md) explicitly
labels this limit and errno policy **ASSUMED**. This is **not** measured
file-descriptor exhaustion, an umtx queue limit, or the representable
16-bit ID ceiling (**0xffff**). The failure policy is already present before
NPDRM; successful NP startup exposes enough later consumers to reach it.

## E3 — Which mutex, which destruction, and why the diagnostic is misleading

**MEASURED:** terminal:158–164, with an interleaved polling line splitting
the address, reports:

| Diagnostic / core register | Value and meaning |
|---|---|
| Address / R15 | **0x8801699e0** — address of the caller's mutex **handle slot**. |
| cont. / R12 | **0x8001d6bb0** — the pointer read from that slot. |
| status / RBX | **0x8001d6b90** — the 64-bit value read at content minus eight. |
| R14 | **0x880000020**, matching the current-thread pointer retained by the lock routine. |
| RIP | **0x8000c5954**, L's abort trap (E1). |

The two pointer-looking diagnostic values lie in **L's writable data**
(cores.txt:10–12), whereas the handle slot lies in the private anonymous
heap (cores.txt:135). They do not identify libc as the owner of a valid
BGFT mutex. In particular, **status is not `m_owner`, an owner TID, an errno,
or umtx flags**.

**READ, checked against current userspace and pinned import identities:**

| Location | Control flow / lifetime implication |
|---|---|
| H+0x9efb11 → +0xa288a0 | BGFT initializes its RifManager first. That constructor puts its mutex at object+0x20 and names it `SceBgftRifManager`. |
| H+0x9efb1a → **+0xa26b70** | Next, initializes the remote-download timer-file singleton, global **H+0x15479b0** (runtime **0x19479b0**). |
| H+0xa26b85…+0xa26b9c | Allocates **0x20 bytes** using ordinary `operator new`; passes **object+0** to H+0xa060a0 with name **`EseRemoteDlTimerFile`**. The caller's handle word is not initialized first. |
| H+0xa060a0, especially +0xa060fe/+0xa06106 | Initializes default mutex attributes; calls **scePthreadMutexInit**; then calls **scePthreadMutexattrDestroy** without testing or preserving the mutex-init result. It does not repair or zero the destination on failure. |
| K+0x14610…+0x14694 | scePthreadMutexInit first builds a mutex into a **local temporary handle**. It registers that temporary's content with #557, type **0x101**. Only on success does **+0x14674** store it into the caller's handle slot. |
| **K+0x14679/+0x1467d → +0x31820** | On registration failure it destroys the **temporary**, then returns the converted error (here **0x80020018**). It leaves the caller's slot untouched. The destructor marks its local handle **2**, marks the temporary's owner word **0x40000000**, and frees its allocation. |
| H+0xa26baa…+0xa26bc9 | Continues constructing the singleton's list, publishes the singleton, and calls **+0xa26c50** without checking whether its mutex exists. |
| **H+0xa26c80 → +0xa06220 → +0xe1df90** | Immediately locks **object+0** through scePthreadMutexLock, before checking/opening `/user/bgft/timer/remotedl2.dat`. |
| K+0x147e4 → **+0x326b0** | Enters the Sony lock routine. It retains slot in R15, content in R12 and thread pointer in R14. |
| **K+0x3284f…+0x32865** | Loads **RBX = *(content−8)** and requires **`(RBX & 0xff7ffffffffffffe) == 0x62`**. The observed status **0x8001d6b90** fails this allocation-header test. |
| K+0x3286b…+0x328e6 → +0x118 → L+0x35950 | Prints exactly the observed Bug88187 messages, using R15/R12/RBX for Address/cont./status, then calls **abort**. This occurs **before** owner acquisition or a kernel umtx wait for this purported object. |

**INFERRED, high confidence:** the abort is the timer-file singleton's
**uninitialized handle at 0x8801699e0 (object+0)**, owned by the **BGFT
implementation compiled into H**, not a lock exported by libSceBgft.sprx.
The last named failure's identity, the immediate original next call, and
all three diagnostic registers plus R14 independently fit this route.
The reconstructed failing call is **H+0xa26c80 → H+0xa06220 →
scePthreadMutexLock → K+0x326b0/+0x3284f → abort**. This is stronger than
assigning causation to the nearest unrelated filesystem error, but remains
a reconstruction because the backtrace was truncated.

**Who destroyed it, and when:** the supported destruction is **libkernel's
failed-initialization rollback**, K+0x1467d → pthread_mutex_destroy,
on main immediately after the **34085 ms** failed named registration.
Its newly allocated **content 0x8801745e0** is destroyed/freed **before it
is ever published** into the timer object's handle slot. The observed
**0x8001d6bb0** is a different, invalid content pointer left in that untouched
slot. The data addresses and allocation-header failure are consistent with
stale allocator/list words. There is **no evidence of a successful earlier
initialization and later destruction of this published timer-file handle**.
Its precise previous allocation/free history is **OPEN**; do not invent a
second thread, a double-destroy call or its timestamp from this diagnostic.

A bounded follow-up should retain an untruncated main backtrace, read
**0x19479b0**, the predicted 0x20-byte singleton, the slot at **0x8801699e0**,
and the supposed content/header, and capture init arguments/return plus
rollback on the final #557. These distinguish this failed-init route from
an independently corrupted singleton without changing Sony userspace.

## E4 — umtx, private/shared state and fork attribution

**READ + INFERRED:** this explains a compatibility failure in **named-object
provisioning**, with a userspace failure-path consequence; it does not
establish a broken **umtx/pthread synchronization algorithm**.

- The allocation-header check and abort precede the selected lock's owner
  compare/exchange and slow umtx path. No umtx operation for handle
  **0x8801699e0**, bogus content **0x8001d6bb0**, or failed temporary
  **0x8801745e0** is logged before the abort. A pointer-valued allocation
  status must not be interpreted as a destroyed `m_owner` word.
- The constructor uses default attributes and no process-shared setter.
  K+0x313d2/+0x313d9 initializes owner/flags to zero on the ordinary branch;
  later advisory flag additions do not add `USYNC_PROCESS_SHARED`. This is
  a **READ-derived private mutex requirement**, not a captured flags-word
  snapshot. A failed initializer never publishes valid state for this slot.
- The surrounding captured work does use real synchronization. For example,
  main/worker op **17/23** at :5714–5724 / 34019–34021 and worker op23/main's
  peer at :5875–5877 / 34075 return zero. Operation 8 waits and 19/20
  semaphore operations also continue. Later EINTR and synthetic −1 returns
  during core-stop/exit are teardown observations, not preceding causes.
  Success on other objects is not universal validation of umtx emulation.
- `sce_umtx.c` preserves original user addresses, checks flags and forwards
  to native queues; 17 is mutex wait, 23 maps to native WAKE2, 8 is CV wait.
  It has no mechanism that would manufacture these libc data pointers or
  perform the named-registration rollback. Its Sony advisory-bit policy
  remains ASSUMED and separately testable.
- The captured **0x1030 = RFPROC|RFMEM|RFCFDG** spawns belong to **SysCore**
  (:1919, :1931, :1950), before ShellCore exec. ShellCore performs no recorded
  fork/rfork between its exec and abort. `sce_fork.c` shares address-space
  state for RFMEM but creates fresh handle tables; exec replaces image state.
  Inherited registrations under shared memory remain a general contract
  concern, not an evidenced cause of this post-exec capacity failure.

**OPEN:** the missing object-memory snapshot prevents independently checking
every owner/flags word and cannot exclude unrelated earlier memory damage.
Nevertheless an exactly reached implementation limit plus the original
unchecked-init path is a concrete explanation; changing umtx keys, forcing
shared flags, suppressing the diagnostic or auto-reinitializing dead mutexes
would not follow from this evidence.

## E5 — PBTC and BGFT storage requirements, and whether they feed the abort

**MEASURED + READ:** the relevant filesystem surfaces are distinct:

| Consumer | Evidence and requirement |
|---|---|
| **NpPbtcLogDb** | Trace:5580–5582 / **33985**: `/system_data/priv/pbtc/pbtc.db` open flags **0x100202** (RDWR/create/CLOEXEC) and readonly/CLOEXEC fallback **0x100000** both fail **ENOENT**. The emitted **0x809c020e**, “unable to open database file,” is a DB-domain open error, not raw errno 14 or an NPDRM/license result. Its low 0x0e and message are consistent with SQLite CANTOPEN; no authoritative Sony symbolic name is asserted. |
| **Original PBTC recovery** | :5605 / **33990** successfully creates `/system_data/priv/pbtc/`, mode **0770**; :5611 / **33991** opens the same DB as fd **16** with create flags. SQLite mutex `SceSqliteMxRecursive` is created (:5606), followed by statement objects. Journal opens succeed (:5670 / 34002; :5805 / 34050); journal unlink and parent opens also succeed (:5696–5698, :5873–5874). This is not a permanently unopenable database at the abort. |
| **DB schema and sidecars** | H+0x85a412 calls the DB utility with mode **6**. On failure +0x85a4ab…+0x85a4dd prints the observed error, then +0x85a513 calls the rebuild helper **+0x85a770**; nonnegative completion resumes initialization. The captured mkdir/reopen/journal sequence matches that recovery. Writable DB parent, journal lifecycle, ordinary SQLite file/locking operations and its temp directory are needed; no external sqlite daemon or preseeded retail DB is established. Final schema contents, row correctness, locking/durability and reboot persistence are **OPEN**. |
| **SQLite temporary storage** | R/files.txt:39–41 records `/system_data/nobackup/temp/sqlite` and its `system`/`other` subdirectories. The early “pthreadMutexInit: redundant call” messages (terminal:23–26) precede substantial functioning DB work; they are not the later Bug88187 diagnosis. |
| **BGFT throttle configuration** | :5697 / **34014**, :5706 / **34015**, :5711 / **34017**: `/system_data/priv/bgft/nobackup/conf/bgft.env` and `bgft.env.last-modified` are missing. H+0x9fa84b/+0x9fa85a → +0xa67010 → **+0xa66760** reads that environment file; it returns its open error, yielding terminal:152 **GetDisableThrottlingTitleIds ret=0x80020002**. This is encoded **ENOENT**. |
| **Configuration format/optional behavior** | H+0xa667c6/+0xa667e3 builds the conf directory plus `bgft.env`; +0xa65a50 parses Sony Json values. The later parser examines `disable_throttling` and `bg_titleid` (+0xa662c6…+0xa66333). The complete schema and appropriate contents require separate derivation. H+0x9fa861…+0x9fa888 explicitly logs a negative result then **continues** registering the worker and later initialization; no abort or mutex destruction is selected by this error branch. Do not fabricate title IDs or disable throttling merely to suppress it. |
| **Other BGFT files** | `/system_data/priv/bgft/nobackup/rtthistory.dat.tmp` create fails ENOENT (:5725–5726 / 34021), consistent with an unprovisioned parent. `/user/bgft` is created (:3091), then `/user/bgft/task` and `/user/bgft/trash` (:5867–5872); task enumeration opens successfully (:5886 / 34082). These need writable, coherent storage as later consumers advance. |
| **Remote-download timer file** | READ path **`/user/bgft/timer/remotedl2.dat`**, referenced at H+0xa26c99. The initializer **locks first at +0xa26c80**. There is no recorded attempt to open that path before death. Its absence cannot explain the preceding failed mutex registration or this abort. |

**INFERRED:** PBTC's first-open failure is an initialization/rebuild event
in this capture, with measured forward recovery; BGFT's ENOENT is a tolerated
configuration lookup. Their supported direct abort linkage is **none**.
Missing BGFT state may become the next storage barrier after registration
capacity is fixed, and PBTC durability still needs acceptance. An indirect
resource-usage effect of database work is possible, but there is no evidence
that avoiding the recovery/configuration paths would remove the requirement
for the original timer-file mutex or fix the named-object contract.

## E6 — r43 → r44 progress and regression limits

**MEASURED census:** IPMI totals count explicit operation entry/return rows
once across the whole run; generic `fail` and final aggregate rows are not
counted again. The module census includes ShellCore's executable/runtime
mappings recorded under the pre-exec process name.

| Measure | r43 → r44 | Interpretation |
|---|---|---|
| Fatal event / time after exec-success | NP push SIGSEGV, **5.214 s** → intentional mutex abort, **19.920 s** | A later initialization boundary and different mechanism; absolute trace timestamps are not lifetimes. |
| NP cache/Rif/PsnCore | Cache passes; Rif negative fd → cache passes, NPDRM fd **4**, original Rif server, **PsnCore completes** | op-mol.42 acceptance persists; op-mol.43 startup acceptance is now measured. r43's failed-init NP push cleanup is not exercised, so its robustness remains untested. |
| ShellCore module maps | **41 → 41**, same provider paths | No new provider is needed to explain this abort; zero `dynlib lazy-miss` messages in R/klog.txt, console.log and results.log. |
| IPMI server creates | **16 → 20** | Four added original NP/Rif endpoints (E2). |
| Client creates / accepted sessions | **15/12 → 15/12** | Same totals; connect returns remain **12 success, 3 ESRCH**. |
| Successful sync invoke/reply pairs | **20 → 25** | Five further original successful exchanges, not IPMI steps 4–8 acceptance. |
| AvSetting sync invoke failure | **1 → 1 ENOTCONN** | R:3841–3843 / **33162**, client **0xe**, TID **100285**. |
| IPMI 0x252 returns | **18 → 64**, all ENOSYS | R44 **54 Mbus + 10 AvSetting** polls. More exposed polling, not a newly implemented queue. |
| IPMI flags 0x491 / 0x493 | **84/1 → 84/1**, all ENOSYS | R:4149–4403 / **33332–33343**, and :3527–3529 / **31126**. |
| Async 0x241/242/243 | **Unreached → unreached** | Do not call flag/queue polls async-submit failures. |
| Named registrations | max ID **720**, no EMFILE → max **1024**, **13 EMFILE** | Newly exposed artificial capacity barrier, with failed-init consequence (E2/E3). |
| ShellCore #616 / #627 | **21/2 → 34/3**, all ENOSYS | More consumers; #638/639 remain unreached. |
| ShellCore RegMgr calls / errno-2 failures | **3883/38 → 3886/38** | Three further calls; no typed-write/readback acceptance established. R:7435,7543. |

The r44 named-object failure is **newly observed**, but this integrated
comparison does not demonstrate that NPDRM introduced a synchronization or
loader regression. Early mapping takes much longer in r44; the trace alone
does not isolate host load, cold caches, instrumentation or a code change as
its cause. Neither elapsed time nor increased polling is a controlled
performance regression measurement.

**Persistent terminal state:** R/final.txt:5–8 leaves AV **5 threads**,
SysCore **27**, audio **23**, compositor **2**. SysCore still fails its separate
`/data` → `/user/data` nmount (terminal:8). On ShellCore exit it fails fd-3
sendto with **ENOTSOCK/38** (trace:6178 / **35476**), then waits for AV
**event 0x5 / phase 0 / PID 0x578** (terminal:167–170). Deci's final line
says `Ignore UMD event 0x5`; successful completion is not proved. SYS_DAEMONS
times out (terminal:171); fs_cleaner fails getfsstat, exits (:173–174;
trace:6446 / **54729**) and is later reported missing (:189). Compositor
still waits for mask **0xa** until teardown (trace:7073 / **74114**).
UserService registry errors and `/dev/mbus` absence persist.

There is **no measured ShellCore app0 mount or NPXS20001 Shell UI exec**,
UserService/AppContent/SaveData/PlayGo server publication, or codec-proxy exec.
SysCore's earlier NPXS20001 file prefetches are not that executable launch.
The unreached later gates remain open.

## E7 — Ranked routing and proposed beads

**ASSUMED priorities; supervisor-supplied IDs, not tracker-status claims.**
No `bd` was run and no bead was created, updated or closed.

| Rank / bead | Work and concrete acceptance |
|---|---|
| **1 — op-mol.44, proposed routing: named-object capacity** | Remove the unsupported 1,024-live startup ceiling with a bounded allocation/ID policy appropriate to the original consumers. Keep unique live IDs within **1…0xffff**, correct type packing, deletion/reuse, process isolation and cleanup. Do not replace EMFILE with fake successful IDs or register nothing. Validate >1,024 simultaneously live objects, capacity/reuse/concurrency, then original timer mutex initialization and completed BGFT/later startup in a supervisor-run integration. The ID's existing scope was not queried; supervisor should reconcile it before assigning duplicate work. |
| **2 — op-gf6.16, IPMI 4–8** | Step **4** owns reached 0x491/493 connection flags and real predicates/consume behavior. Step **6** owns 0x252 with real Mbus/AvSetting queue producers. Step **5** async remains conditional/unreached; steps **7/8** retain cancel/death/restart/concurrent-session and original-service/metadata acceptance. Extra sync successes do not complete these steps. |
| **3 — op-mol.40, RegMgr writes** | Coherent inventory and per-user state, typed mutation/reset/readback, AV state/history and correct domain results. Persistent 38 errno-2 failures are not fixed by reaching PsnCore. No specific registry key is identified as the timer abort's cause. |
| **4 — op-mol.27 / op-mol.32, AV** | Real AvSetting handshake/readiness, queues/flags and device/display operations; resolve ENOTCONN and event-5 socket/completion. Require actual completion releasing UmdManager. |
| **5 — op-5xv.8 / op-gf6.20, app0** | Retain confined mount/cleanup work and original NPXS20001 execution acceptance. R44 has not reached this gate. Keep SysCore's separate `/data` nmount failure distinct. |
| **6 — op-mol.25, mbus** | `/dev/mbus` functionality and actual event production, coordinated with IPMI step 6; endpoint publication/polling is insufficient. |
| **7 — op-mol.37, readiness** | Identify genuine producers for compositor mask 0xa, SYS_DAEMONS and later readiness stages. No seeded completion flags. |
| **8 — op-mol.35 / op-mol.36** | #616 name-query / #627 accounting contracts, with newly reached consumers retained. Neither is tied to this abort by evidence. |
| **9 — op-mol.38** | Preserve #638/639 classification/implementation gates from the longer path; absence here establishes no compatibility. |
| **10 — op-mol.41** | Continue getfsstat/cleaner lifecycle routing from r43, subject to supervisor scope confirmation. Accept real enumeration and understood lifecycle/policy, not a fabricated resident cleaner. |

**Proposed new bead — “S24: preserve complete fatal-thread evidence.”**
Move `bt` before an unbounded thread listing or capture each command
separately; retain full main/all-thread backtraces, mappings and selected
object memory, ideally the raw original core as a private artifact. Acceptance:
a many-thread ShellCore capture actually contains the failing caller and
timer singleton/handle/header values. This closes the known `head -80`
blind spot; no new console observation is required for that tooling change.

**Proposed new bead — “T2: accept original PBTC/BGFT storage initialization.”**
Track original DB creation/rebuild/schema and journal/locking/persistence,
plus BGFT conf/history/task/timer parent provisioning and missing-state
behavior. Separate optional configuration from mandatory writable storage;
derive contents/schema before providing any fixture. Acceptance should
include restart/persistence and progression after op-mol.44, not merely
silencing these two diagnostics. This is lower priority than the demonstrated
capacity failure and does not authorize retail DB/account/license seeding.

The r43 proposed **NP push partial-init cleanup** investigation remains
conditional follow-up, not resolved by its absence on a successful PsnCore
path. A generic “destroyed mutex/umtx repair” bead is not justified by r44:
first remove the evidenced provisioning limit and retain enough dynamic
evidence to check the predicted caller.

## E8 — Clean-room provenance and validation

**READ:** import identities were resolved against orbdata at
[contracts/orbdata.lock](../../contracts/orbdata.lock)'s pin
**f35563c2bf5ff4bf8baf0e474a01c445674bab7f**, using
`external/ps4libdoc/known-names.json#names` and the original userspace ELF
relocations. In particular H+0xe1df90/+0xe1dfa0/+0xe1dfb0/+0xe1dfe0 identify
scePthreadMutexLock/Unlock/Init/Destroy; +0xe1e1a0/+0xe1e1c0 identify
mutexattr Init/Destroy. +0xe1d1d0 is operator new; +0xe1e630 is Sony Json
Value::getObject. These are READ identities, not function-entry probes.

Rechecked SHA-256 of decrypted **userspace only** under
`obj/ps4fw-11.00/11.00/system/`:

| Image | SHA-256 |
|---|---|
| H | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| K | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |
| L | `f7e625743963dcc5c028014aa70d0975530e6904277143f9e7409a3889b558d1` |

Current llvm-objdump output checks the critical BGFT, PBTC, mutex-init,
rollback, lock-header and abort paths. Existing r43 disassembly was used
for navigation; new private analysis output is under `/private/tmp/op-diag44/`.
No Sony binary, disassembly or bytes were added to the repository. Trace
counts, citation lines, load-bias normalization and `git diff --check` were
checked. Documentation only: no code changes or VM tests were needed.
No retail kernel, console command, VM run, `bd`, commit, push or Dolt sync
was used. No architecture document or ADR was edited; shared
`~/src/orbkit-dev/logs` was not used.
