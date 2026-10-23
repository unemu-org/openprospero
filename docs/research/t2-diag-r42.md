# T2 — r42: simple IPMI sync passes; NP title-data cache allocation stops PsnCore

2026-10-23; PS4 11.00; diagnosis only. Read [r41](t2-diag-r41.md)
first. **MEASURED** means the supplied OpenProspero capture; **READ** means
our source, pinned orbdata or Sony **userspace**; **ASSUMED** identifies an
unestablished cause or proposed work. Conclusions combining measurements
and static control flow are explicitly identified as inferences.

R = `~/src/orbkit-dev/obj/s24/runs/r42-ipmi3/`; P = adjacent
`r41-regmgr/`. Trace citations are **physical line / millisecond timestamp**;
terminal/klog/core citations are physical lines. Terminal messages have no
individual timestamps. The supervisor identifies R's image as `tmp/integ9`
**14e7255**, main **5386a68** plus `t2/ipmi3`, `t2/evf-named` and `t2/mbus`;
the IPMI change is now main **962e8f9**, this worktree's base.
R/setup.txt:3–26 corroborates wait 60 and isolated VNET; R/pre.txt:1–3 and
results.log:61–62 corroborate the original AV prelaunch and three-second
lead. This is an integration comparison, not an isolated timing test.

Firmware references use `read:<image>@11.00#<ELF VA>`. H, C, M, I, V and B
below abbreviate SceShellCore, libSceNpCommon, libSceNpManager, libSceIpmi,
libSceAvSetting and libSceMbus. Offsets are image relative, as in r41.
Only decrypted **userspace** in `obj/ps4fw-11.00/11.00/` was inspected.
E10 references orbdata identities/contracts; this note adds no ABI table.

## The r41 IPMI barrier is passed

**[E1, MEASURED]** ShellCore is PID **1381**, main TID **100154**. Its
exec event is R/trace.txt:1236 / **5986** and exec-success is :1268 /
**6028**. It self-signals 10 at :4180 / **9799**, exits at :4335 /
**10196**, and klog.txt:75 confirms the core dump. Relative to the exec
event, abort moves **3.410 → 3.813 seconds** from r41; relative to
exec-success, **3.372 → 3.771 seconds**. Absolute abort times
**9303 → 9799 ms** include different startup/loader timing.
cores.txt:222,233 places main at **0x800979954**, libc **+0x35954** using
trace.txt:1348's mapping: the same deliberate abort site as r41, rather
than establishing a faulting mutex instruction.

**[E2, MEASURED + READ; high-confidence inference]** The original
SceNpService now receives and replies to the request rejected in r41:

| R trace line / ms | Evidence |
|---|---|
| 3614–3616 / 9168 | Server create names **SceNpService**, returning KID **39 / 0x27**. |
| 3707–3709 / 9186–9187 | Client create names the same endpoint, returning **42 / 0x2a**. |
| 3713–3723 / 9187–9190 | Dispatcher **100359** accepts session **43 / 0x2b**; connect returns transport/result32 zero and handshake zero. |
| 3745–3754 / 9197–9200 | NpIdMapper EVF is created; main invokes **0x320** on 0x2a; the dispatcher receives, gets peer PID, opens that EVF, and sends **0x232** on 0x2b. Both reply and invoke return transport/result32 zero. |
| 3760–3798 / 9201–9210 | Three further cookie-zero calls open the Basic, Presence and InGameMsg EVFs; another request has cookie **0x70000**. Each gets a real server reply. |
| 4074–4097 / 9750–9756 | During unwind, the same connection gets four more real replies, with cookies **0x70001**, then **1** three times. |

The r41 derivation of the first request is unchanged: M+0x1c4ce →
NpIdMapper initialization; C+0x4df7/+0x4e1c → C+0x3750/+0x378b →
I+0x8d0 uses the **simple synchronous mode-0** overload. Its original
server callback/reply is documented in [IPMI step 3](t2-ipmi-step3.md#the-r41-request-is-derivable).
Mode and nested method-result words are **not dumped in this capture**;
mode zero is READ-derived, not a newly measured retail ABI fact.

There is no `s_serviceClient` assertion or NpIdMapper/client-start failure
in R/terminal.txt. The later mandatory PsnCore initializer is reached
(E3), establishing that the checked manager-start path returned
nonnegative. This is stronger than interpreting result32 zero as a service
method result: transport, operation and method results remain distinct.

## NpTitleDatVsh: allocation failure before title-data I/O

**[E3, MEASURED]** R/terminal.txt:104–105 reports
`NpTitleDatVsh::Initialize() failed. ret = 0x80550005`, then failed PsnCore
initialization. No title-data filename is opened in R/trace.txt: searches
for `nptitle.dat`, `title.dat` and the appmeta title-data path have no hits.
The earlier `SceNpTitleMetadata` named object (:2011 / **8738**) is a
different object and does not prove this cache initialized.

**[E4, READ + E3; high-confidence inference]** The failing call is the
**NP-global-allocator-backed cache-object allocation**, not an identified
missing file, RegMgr key or IPMI method. The relevant userspace navigation
and error provenance are:

| Consumer location | READ behavior and implication |
|---|---|
| H+0x68bec5/+0x68becd | Obtains `sceNpGlobalHeapGetAllocatorExPtr`, passes it to **H+0x7522c0**, the initializer named by terminal.txt. H+0x68bed4 routes its negative result to the observed diagnostic at +0x68c0e3/+0x68c0f3. |
| H+0x7522e2 | Calls **H+0x8319e0**, the title-data cache initializer. A negative return leaves immediately; only success reaches the subsequent title lookup. |
| H+0x831a28/+0x831a30; failure +0x831aa5/+0x831ab0 | Allocates a **0x30-byte cache object** using `sce::np::Object::operator new(..., SceNpAllocatorEx&)`. A null result clears the cache singleton and returns the allocator's configured failure word. |
| C+0x170b0/+0x170d0 | That object allocator adds its own **0x10-byte allocation header**, so the backing request is **0x40 bytes**, then calls the supplied allocator. It propagates null. These are consumer allocation sizes, not new kernel layouts. |
| C+0x67e0/+0x681f | The selected global allocator explicitly installs **0x80550005** as its allocation-failure result. C+0x6640 → +0x6310 uses the global NP heap; a null heap handle returns null, otherwise it calls `sceLibcMspaceMalloc`. |
| H+0x831a55/+0x831a77 | Only after allocating the object does it construct/init the mutex named **SceNpTitleDatCache**. That name never appears in R, supporting failure before this stage. Mutex initialization instead propagates the pthread wrapper's result (C+0x72b0…+0x733b); it does not manufacture the NP allocator's error word. |
| H+0x7522eb…+0x752327 | After cache initialization succeeds, makes a lookup using the built-in test title ID at H+0xfcde00, then returns success **without propagating that lookup's result**. A missing file encountered by this best-effort lookup would not explain the observed initializer result. |

Thus **0x80550005 means NP allocation failure / out of memory on this
path**. This meaning is READ from the actual allocator/error propagation,
also corroborated by H+0x77252e/+0x77259d's null-allocation branch. It is
not a decoded ENOENT, nor evidence of a file-read error. No authoritative
symbolic error-name table for this value was found at the orbdata pin;
this report does not invent an official constant name.

**Which trace call fails immediately before the message?** There is
**no attributable failing syscall in the supplied trace**. The allocation
and its return are userspace operations and are not instrumented here.
Nearby failures include worker **0x252/ENOSYS** (:3933–3935 / **9245**)
and earlier #616 ENOSYS (:3920 / **9241**); neither establishes this
allocation's cause. The main-thread teardown wait at :3936 / **9247**
subsequently returns zero at :4050 / **9740**. Terminal ordering is
measured, but the exact print/allocation timestamp is not available.
Assigning the last interleaved errno to the title-data initializer would
misdiagnose it.

**READ, later file paths rather than reached requirements:** the title-data
file helpers contain `/system_data/priv/appmeta/%s/nptitle.dat`
(H+0x832789, string +0xfdbf83), `%s/app0/sce_sys/nptitle.dat`
(+0x832833/+0x8328de, string +0xfdbfb8), and an alternate-location helper
using the leaf `nptitle.dat` (+0x8327d0). These are conditional lookup
paths, not an r42 file-access census or a requirement to seed every title.
No direct registry read, IPMI transaction, `/system` title-file open or
new syscall occurs in the failing cache-allocation prefix itself.

**What retail must supply; what remains unknown:** READ of
`sceNpArchInit` (C+0x5e20, +0x5e7b/+0x5e80) requests a **512-KiB global
NP heap**; C+0x66b0/+0x66f9 maps its flexible memory, and +0x671e creates
its libc mspace. H+0x68b8fa checks this earlier initialization before the
later title-data call. The required facility is an initialized, live,
usable NP allocator at that later call. R does create a named
`SceNpGlobalHeap` (:1890 / **8704**), but a name is not an allocator-state
snapshot. **ASSUMED alternatives still open:** exhaustion/fragmentation,
an uninitialized or prematurely destroyed heap, bad allocator state, or
incorrect module binding/lifetime. No measured request/return, heap
statistics or handle contents distinguish them. A specific missing retail
file, greater retail heap size, host-memory shortage or kernel mmap failure
has **not** been established. Do not enlarge a budget or seed a file as a
diagnosis-driven fix yet.

## The mutex assertion belongs to the failure unwind

**[E5, MEASURED + READ; high-confidence classification, exact object OPEN]**
R/terminal.txt:143 asserts **Unlock / mutex.cpp:132 / IsInit()** after the
PsnCore failure. This assertion checks the NP C++ wrapper's userspace
initialization state **before** its pthread unlock call:

- C+0x1d000 implements `Mutex::IsInit`; construction clears that state,
  successful Init sets it (C+0x1d010/+0x1d036), and Destroy clears it
  (C+0x1d050/+0x1d068).
- C+0x1d1e0/+0x1d1e6 checks it; the false branch prints source line
  **132** and panics at +0x1d21e. Only the initialized branch calls
  `sceNpMutexUnlock` at +0x1d22a. An unlock-return assertion is a different
  diagnostic at source line **143** (+0x1d266).
- H+0x68c296 explicitly calls PsnCore cleanup **H+0x68c2c0** after
  printing the failed initializer and `Failed to init PsnCore`.
  The title-cache success bit is set only at H+0x68beda, so its normal
  finalizer at +0x68c6de is gated off when allocation fails. Do not claim
  that the absent cache's own mutex is necessarily the asserted object.
- The trace actually follows NP shutdown: :4074–4097 / **9750–9756**
  gets termination-method replies; :4118–4179 / **9788–9799** wakes/stops
  NP dispatchers, destroys UDS/Trophy/Service/Mgr servers (0x29/28/27/26)
  and destroys session 0x2b. The relevant umtx wait/wake returns shown in
  that span are zero, followed immediately by the self-abort.

The supported diagnosis is **a userspace partial-initialization/teardown
lifetime consequence**, involving a never-initialized or already-destroyed
mutex. This is not evidence that our kernel rejected the final mutex
unlock: the observed assertion precedes that call. The textual core has
registers/thread RIPs but no assertion-caller backtrace or object contents,
so an exact caller/object and the reason its state is false remain OPEN.
Earlier corruption or a lifetime interaction cannot be excluded solely
from this capture. Fix/observe the allocation path first; investigate a
separate umtx defect only with evidence beyond this precondition failure.
Do not suppress the assertion or force mutex initialization in the kernel.

## tryGetMsg and AvSetting: queues, not the newly supported sync mode

**[E6, MEASURED + READ]** Two diagnostics are interleaved in the terminal:
the literal **`tryGetMsg() failed` is in libSceMbus**, B+0x4f84
(string B+0x6670), not libSceAvSetting. Its worker B+0x4f56…+0x4f8d
tries **client queue 1**, prints the negative result and continues polling.
R has **42** such messages, matching **42** op-0x252 entries on the Mbus
client **0x10**, TID **100272**. Creation/acceptance is
R/trace.txt:2264–2290 / **8804–8807**. A concrete failure is
:3087–3089 / **9052–9053**, errno **78 / ENOSYS**, result32 −1.

AvSetting independently calls client try-receive **on queue 0** at
V+0x5f67…+0x5f85 (also +0x59e1…+0x59fc's drain path), producing the
`[AvSetting prx:209]` log at V+0x600f/+0x6019. Its client is **0x12**,
TID **100286**; :3091–3096 / **9053** and :3937–3939 /
**9254–9255** show the same op-0x252 ENOSYS. R has **eight** such entries.
The original AV server PID **1364**, TID **100204**, published earlier and
accepted session **0x13** (:2301–2326 / **8808–8810**); the connect
handshake is **1**, not zero. The separate earlier AvSetting operation
0x320 on that client still returns **ENOTCONN/57** (:3084–3086 /
**9052**), explaining why “all ShellCore 0x320 calls succeed” is too broad.
The handshake/readiness/session behavior needs AV/IPMI follow-up; there is
no claim of a successful original AV setting request in this run.

I's client virtual tryGetMsg slot routes to **I+0x4c00 / op 0x252**;
the existing orbdata/export and layout references are in E10 and
[the IPMI plan, operation inventory](t2-ipmi-plan.md#1-transport-and-operation-inventory).
This operation has **no mode-0/mode-1 invoke selector**. “Nonblocking
queue receive” describes its operation; reporting async mode 0 or mode 1
would conflate it with invoke framing. The image-pinned
`14e7255:kernel/sys/compat/sce/sce_ipmi.c` dispatch rejects 0x252 before
any queue behavior, returning ENOSYS. The negative printed `msgSize` is
not a delivered payload length: B prints the output slot after failure,
without an established successful writeback.

Routing within [IPMI plan §5](t2-ipmi-plan.md#5-proposed-steps-2-8):

| Step / op-gf6.16 | r42 relevance |
|---|---|
| **6 — message queues** | Direct owner of **0x252**, both Mbus polling and AvSetting event drains; implement the bounded producer/consumer path and justified empty/full results, not synthetic messages. This reached subset can precede async, as the plan permits. |
| **4 — connection flags** | Independently reached **0x493** still fails (:2847–2849 / **8847**). AvSetting's conditional wait/poll family belongs here; R has no 0x490/491 entries. A transport flag is not an ordinary named EVF. |
| **5 — async round trip** | AvSetting's conditional 0x241/242/243 family remains required by READ, but none is entered in R. The measured tryGetMsg failure does not establish an async-submit failure. |
| **7 — lifecycle** | The longer real NP shutdown supplies useful teardown evidence (E5), not full cancellation/death/restart acceptance. |
| **8 — concurrency/original acceptance** | Keep original-service, multiple-session and peer-metadata gates. Passing this NP sync prefix does not establish full original AV compatibility. |

## Progress, persistent blockers and regression limits

**[E7, MEASURED]** Counts below use explicit IPMI entry/return records,
excluding duplicate generic failures and final aggregation lines.

| Whole-run measure | r41 → r42 | Evidence / interpretation |
|---|---|---|
| Published servers | **16 → 16**, identical name set | P:123…3626; R:136…3670. The four NP names already existed in r41. **No new server** is measured. |
| Client creations / accepted sessions | **17 → 17 / 10 → 10** | P/R op-2 creation and op-4 return census. Session KIDs are identical: 4,17,19,21,23,26,32,34,36,43. **No new session** is measured. |
| Connect returns | Both **10 success, 6 ESRCH, 1 teardown EINTR** | Transport success does not make AV's nonzero handshake zero. |
| 0x320 returns / successful 0x232 replies | **9 → 20** successful pairs | R's first successful invoke is :2855 / **8850**; last :4097 / **9756**. All 20 have transport/result32 zero. |
| 0x320 failures | **ENOTCONN + ENOSYS → ENOTCONN only** | The sole remaining failure is the AvSetting client in E6. The removed ENOSYS is r41's NP simple call. |
| Work on SceNpService session 43 | **0 → 9 actual replies** | E2: five startup and four unwind requests. Two additional later Lnc cookie-0x30013 replies are at R:3836–3843 / **9223–9224** and :3866–3876 / **9229–9230**. Together these account for the eleven added successful pairs. |
| Queue failures / printed Mbus polls | **23 → 50 / 19 → 42** | Mbus 19→42; AvSetting 4→8. All still errno 78. More iterations with a longer NP path are not a regression in queue support. |
| ShellCore #616 / #627 nosys entries | **13 → 18 / 2 → 2** | #638/639 remain unreached in both. More #616 consumers are exposed; no new syscall implementation regression is demonstrated. |
| ShellCore RegMgr calls / errno-2 failures | Both **3883 / 38** | P:5458,5571; R:5858,5970. Domain errors can accompany syscall success; this is not a registry-success census. |

The longer checked NP prefix reaches Trophy/WebAPI/HTTP/PAPC objects
(R:3802–3932 / **9211–9243**) after the formerly failing manager start.
The NP environment and initial WebApi2Push2 prefix from r41 remain passed
by mandatory control flow (r41 E2 and H+0x68b936 onward). Their survival
through cleanup or network connectivity is not measured. ShellCoreMain
timing changes **57 → 35 ms**, UserService stays **168 ms**
(P/R terminal.txt:29,54); these timings do not isolate causation.

**[E8, MEASURED]** The fatal state remains a failure to complete PsnCore,
then the familiar UMD/AV wait. R:4342 / **10201** records SysCore's fd-3
sendto failing **ENOTSOCK/38** after ShellCore exit. R/final.txt:196
identifies that fd as the console character device. terminal.txt:145–151
waits for **event 5 / phase 0 / PID 0x565**; deci.txt:59 again says
`Ignore UMD event 0x5`. This does not prove delivery/completion of the
failed send. Final main/watchdog wait on umutexes
(final.txt:16,42), as in r41; survivors remain **5 AV / 27 SysCore /
23 audio / 2 compositor threads** (:5–8). The compositor's shared boot
EVF mask **0xa** remains unfulfilled (trace.txt:5489 / **68512**, teardown
EINTR), and SYS_DAEMONS times out (:4712 / **46033**).

No ShellCore app0 mount attempt, Shell UI exec, later UserService/AppContent/
SaveData/PlayGo server publication, or Vdec/Venc proxy exec is reached.
Those are inherited downstream blockers, not demonstrated repairs or
regressions. SysCore's separate `/data` mount still fails
(terminal.txt:8; trace.txt:936 / **5911**, #378 ENOSYS).
fs_cleaner starts, fails #395 getfsstat at :4791–4792 / **46301**, exits,
and is later reported missing (terminal.txt:153–155,168). The causal
relationship between that enumeration failure and daemon policy remains
OPEN. Repeated AV writes/device errors and UserService PRM_REGID errors
persist (pre.txt:4–30; terminal.txt:35–52). r42 supplies no new successful
RegMgr writes or scalar service results; r41 E6's consumer analysis still
applies.

## Ranked work and bead routing

**[E9, ASSUMED implementation order]** IDs are supervisor-supplied routing
references, not a live issue-status audit. No bd command was run, and no
beads were created/updated. The newly exposed primary failure needs its
own bounded investigation; none of the listed transport/registry/device
issues establishes ownership of an NP-global-mspace allocation failure.

| Rank / bead | Next work and acceptance |
|---|---|
| **1 — proposed new NP allocator bead** | Explain the null cache allocation in E4: observe global-heap init/refcount, live mspace, allocator/provider identity, requested size/return and bounded heap statistics before this call. Trace earlier failure/destroy if present. Acceptance: original cache/mutex initialization passes and PsnCore advances; inspect the actual assertion object/backtrace if unwind still occurs. No file seed, heap enlargement or success stub without evidence. |
| **2 — op-gf6.16, IPMI steps 4–8** | Start with reached step-6 queue receive/real producer flow for Mbus and AvSetting, and step-4 flags. Complete step-5 async and step-7/8 lifecycle/concurrency/metadata with their evidence gates. Preserve real simple-mode replies; E2 closes the r41 rejection, not the whole bead. |
| **3 — op-mol.40, RegMgr writes/service reads** | Carry forward r41 E6: coherent per-jail user namespaces, ResetVal/typed writes/readback, AV state/history writes, actual op-3 caller/key attribution, and evidence-backed scalar service answers. Immutable reads passing does not establish mutable state or a valid user inventory. |
| **4 — op-mol.27 / op-mol.32, AV bootstrap/follow-up** | Restore the inherited UMD socket/completion path and explain the ignored event; resolve AV readiness/handshake versus subsequent ENOTCONN, coordinated with IPMI. Continue HDMI/display/device work. Require real event-5 completion/released UmdManager and original AV device progress. |
| **5 — op-5xv.8 / op-gf6.20, app0 nmount** | Retain r40's downstream mount problem despite no r42 reach. Decode/supply confined mount semantics and cleanup; acceptance is original NPXS20001 exec. Distinguish SysCore's still-failing `/data` mount. |
| **6 — op-mol.25, mbus** | Supply actual device/event producers and integrate step-6 transport. `/dev/mbus` still fails (terminal.txt:11), while AV has `/dev/mbus_av` open (final.txt:148). An IPMI server/name or zero registry mbus mode does not establish working mbus events. |
| **7 — op-mol.37, readiness** | Find actual producers for compositor mask 0xa and SYS_DAEMONS/later stages, after the UMD hold. No r42 CPUSET/VSH_READY completion is established. Do not seed completion bits. |
| **8 — op-mol.35 / op-mol.36** | Continue the established #616 name-query and #627 accounting work; new consumers increase demand, but neither errno is identified as the title allocation failure. |
| **9 — op-mol.38** | Retain #638/639 classification from r40; absence in r41/r42 is caused by the shorter reached boot path and proves no compatibility. |
| **10 — op-mol.41, proposed routing of cleaner follow-up** | Route the repeated getfsstat/daemon-lifecycle symptom here using the supplied ID, subject to supervisor verification of its scope (not available through a local export). Avoid duplicating r41's proposed cleaner bead. Require real enumeration and understood daemon lifecycle; do not manufacture a resident cleaner. |

**Proposed new bead — “T2: NP global allocator fails before title-data
cache initialization”** — establish why the original 0x40-byte backing
allocation returns null, repair the evidenced allocator/lifetime prerequisite,
and verify PsnCore continuation and the partial-init mutex unwind.

No additional “missing NP server,” title-file-seeding or generic mutex
emulation bead is justified by this capture. Existing network and original
codec/proxy follow-ups from r41 remain relevant after this prefix survives.

## Source references, evidence limits and disposition

**[E10, READ]** Orbdata was read using `git show` in
`~/src/orbkit-dev/orbdata` at [contracts/orbdata.lock](../../contracts/orbdata.lock)'s
**f35563c2bf5ff4bf8baf0e474a01c445674bab7f**. Facts about the Sony ABI
remain there and in the existing referenced contracts, not retyped here:

- `external/ps4libdoc/known-names.json#names` selectors
  `P4YpPziLBd4`, `orRb69nSo64`, `a2qdVU8RWb4`, `jGF+MaB4b-M`,
  `kwW5qddf+Lo` and `OJjm-QOIHlI` identify the allocator/initialization
  functions used in E4. The corresponding symbol rows/import provenance are
  in `external/ps4libdoc/system/common/lib/libSceNpCommon.sprx.json#libraries`
  and `measured/ps4/images/libSceNpCommon.sprx/kernel.json#kernel.imports`.
  Export identities are navigation evidence, not runtime return values.
- Mutex identities use known-name selectors `Yc+qj4TIEY0`,
  `RgGW4f0ox1g`, `eYgHIWx0Hco`, `cmo1RIYva9o` and the same C image
  dataset. The state-test/error-path interpretation is READ from userspace
  at the VAs in E5, not a newly asserted umtx ABI contract.
- IPMI transport uses
  `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x2010]`,
  `measured/ps4/libkernel/core.json#functions.Hk7iHmGxB18`, and
  `measured/ps4/images/libSceIpmi.sprx/kernel.json#kernel`.
  Client tryGetMsg is known-name selector **k9ixmB0yrP4**;
  **XMR5p-AA5AQ** is the distinct session wrapper. Existing layout/mode
  references remain [IPMI plan §1](t2-ipmi-plan.md#1-transport-and-operation-inventory),
  [step 3](t2-ipmi-step3.md), [types.toml](../../contracts/orbis/types.toml)
  and [sce_ipmi.h](../../kernel/sys/compat/sce/sce_ipmi.h).
- B/V measured import provenance is in
  `measured/ps4/images/libSceMbus.sprx/kernel.json#kernel` and the
  corresponding libSceAvSetting dataset; their symbol catalogs are under
  `external/ps4libdoc/system/common/lib/`. RegMgr, nmount and remaining
  syscall references remain those in r41 E10/r40 E10. No new layout is
  inferred from nosys's zero arguments.

Inspected userspace SHA-256: H is the IPMI plan's
`5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`;
C is `e287986bcbd019553f913215d8ffb1f5bc05b2113e5c6326ac688745a4b509f3`;
B is `eaf76f448f5475f9babffc197da72b9b8ac0558c6bc6ed4014cd7bc58c1bb61b`.
I/V use the plan's identified files. Existing temporary userspace annotations
were reused and checked against these files; new inspection helpers stay in
`/private/tmp/op-diag42/`. No Sony binary, bytes, disassembly or decompiled
code was added to the repository.

**[E11, MEASURED limits / next evidence]** The capture records syscall
failures and selected paths/IPMI/umtx returns, not malloc results, complete
user stacks, all successful mappings, decoded invoke mode/method results,
or RegMgr domain results. R/results.log:59–60 records 2-MiB tracing buffers.
Useful supervisor-owned VM evidence is a bounded NP-global-allocator
init/allocate/destroy trace plus the assertion's object/caller stack;
separate IPMI result channels, queue/flag arguments and AV fd provenance
remain useful. This is a proposal for later observation, not a VM run or
permission to contact a console. No further IPMI console measurement is
requested.

Only this research note was written. No retail kernel was read, searched,
dumped or disassembled; no console was contacted, VM run, private
`~/src/orbkit-dev/logs` read, architecture/ADR edited, bd command, git-index
write, commit, push or sync attempted. Validation: r41/r42 capture census,
image-pinned source and userspace/orbdata cross-checks, and
`git diff --check` plus an explicit whitespace check of this new file.
