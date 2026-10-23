# T2 — r41: RegMgr passes the NP environment barrier; IPMI simple sync aborts NP startup

2026-10-23; PS4 11.00; diagnosis only. Read [r40](t2-diag-r40.md)
first. **MEASURED** means the supplied OpenProspero capture, **READ** means
our source, pinned orbdata or Sony **userspace**, and **ASSUMED** marks an
unestablished behavior or proposal. Inferences explicitly combine those
categories; they are not additional measurements of retail behavior.

R = `~/src/orbkit-dev/obj/s24/runs/r41-regmgr/`; P = the adjacent
`r40-vnet/`. Trace references give **physical line / millisecond timestamp**.
Terminal/klog references give physical lines; those files have no equivalent
per-message timestamp. The supervisor identifies R's image as `tmp/integ8`
**3ba8102**, main **52903d6** plus RegMgr, named EVF and mbus branches.
R/setup.txt:3–26 corroborates wait 60, `vnet=new`, and the two isolated
loopbacks; R/pre.txt:1–3 and results.log:61–62 corroborate the original AV
prelaunch. This is an integration comparison, not an isolated timing test.

The implementation/policy and **“Kernel step 1”** note were read using
`git show 3ba8102:<path>` and `git show t2/regmgr-kernel:docs/research/t2-regmgr.md`.
In particular, the running handler is **sce_regmgr.c at 3ba8102**, not this
diagnosis branch's older sce_start.c implementation. Values below refer to
the image-pinned policy, rather than assuming a moving branch is identical.

Firmware notation is `read:<image>@11.00#<ELF VA>`. H, C, M, I, G and A
abbreviate SceShellCore, libSceNpCommon, libSceNpManager, libSceIpmi,
libSceRegMgr and SceSysAvControl. H/C/M/I/G offsets are image relative;
A references below are **linked VAs including 0x400000**. Only decrypted
userspace under `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/` was inspected.
ABI facts remain in orbdata; E10 supplies navigation references rather than
another ABI table or copied firmware implementation.

## RegMgr acceptance and the changed boot path

**[E1, MEASURED]** ShellCore is **PID 1381**, main **TID 100131**.
R/trace.txt:1220 / **5893** records its proc-exec event; :3762 / **9303**
records its self-signal 10. Thus it aborts at **9.303 s on the trace clock**,
but **3.410 s after exec**, versus P:6151/:16023 / 56560/107599,
**51.039 s after exec**. Comparing 9.3 directly with 51 mixes clocks.
Terminal timing lines independently change ShellCoreMain **4026 → 57 ms**
(P:33, R:29) and UserService **2761 → 168 ms** (P:64, R:54).
The capture does not isolate how much is policy/control flow, reduced
failure logging, scheduling, or host/tracing overhead.

R/terminal.txt:102–105 names **NpIdMapper IPC client initialization →
sceNpManagerPrxStartVsh → PsnCore failure**, all with `0x8002004e`.
:118 asserts `s_serviceClient` in **GetIpmiClient**, source line 317.
R/klog.txt:68 confirms signal 10/core dump; cores.txt:222,233 identifies
main's RIP **0x800979954**, libc **+0x35954** using trace.txt:1334's
mapping. This is the known deliberate abort site, with a new assertion.
The textual core does not supply the full assertion caller backtrace.

**[E2, MEASURED + READ; inference: high confidence]** The real NP-environment
dependency now passes. This is downstream control-flow evidence, not a
printed op-0x1b payload/result:

- P/trace.txt:8230/95205, :14314/106619, :14555/106843 and
  :14716/106939 contain ShellCore's four **op 0x1b ENOENT** records.
  R has **none**. The image-pinned handler aliases the reviewed NP token
  to the policy's numeric NP environment string; it does not implement a
  universal NonSys success. The image policy's NP environment is `np`.
- The required environment read is C+0x26700, particularly
  +0x26755/+0x267c6, through G+0x1640. The service path
  H+0x68b936 → +0x746450 → +0x81e410 requires it, as established in
  r40 E4. R/terminal.txt lacks P:224's `sceNpWebApi2ServiceInit` error.
- More decisively, H+0x68b936 checks Web API service init, then
  H+0x68ba36 checks global Push2 initialization, **before**
  H+0x68bb0c calls `sceNpManagerPrxStartVsh`. Its observed failure at that
  latter call establishes that both earlier required calls returned
  nonnegative. They are **reached and pass**, not skipped because NP
  startup failed earlier. PsnCore subsequently unwinds; this is not proof
  that its resources survive cleanup or that Push2 has online connectivity.
- R/trace.txt:3540–3555 / **9079–9083** creates Push control/dispatcher
  objects; :3598–3605 / **9090–9091** creates **two WebApi2Push2/Push2Ctx
  groups**, absent in P. An earlier pair at R:1912–1920 / 8612–8614 is
  library startup activity; neither pair alone measures returned context
  IDs. The checked initializer sequence supplies the stronger conclusion.

**Acceptance limit:** no successful op-0x1b record, output string, cache
contents, or individual Push2 context return is dumped. “The real lookup
succeeds” is the inference from that implementation and mandatory path.
The next supervisor trace can record bounded op/key/status and initializer
returns to make it direct. No further VM run was made here.

**[E3, MEASURED + READ]** Do not count every disappeared registry failure
as a supplied value. P/trace.txt:17405,17549 counts **3876 calls / 3876
ENOENTs** for ShellCore; R:5458,5571 counts **3883 / 38**. SysCore changes
from **9 calls / 9 ENOENTs** (P:17264,17519) to **9 / zero syscall errors**
(R:5344 and failure census). The new result-word channel can return errors
with syscall success. R/terminal.txt:35–51 still logs sixteen
`LoadUserRegistry` errors and `LoadUserInfoFromRegistry`, now **0x800d0203**.

The following distinguishes policy answers from measured return values.
R does not log successful RegMgr op/key/value records. “Expected” means
READ of `3ba8102:runtime/policies/regmgr.toml` and its handler, corroborated
where stated by downstream behavior. Key names/fallbacks refer to
[RegMgr research, Boot keys](t2-regmgr.md#boot-keys-and-caller-fallbacks)
and E10; this is not a claim of newly measured factory values.

| Caller and reached read(s) | P trace line / ms, ENOENT | R interpretation and control-flow consequence |
|---|---|---|
| SysCore: op 2 startup keys `0x7802c000`, `0x78020500`, `0x78020b00` | 4611–4613 / 47548–47549 | Expected current zero for all three; the ordinary module-debug/preload/version-check predicates remain disabled. No demonstrated new boot mode. These are numeric reads, not the separate startup tokens. |
| SysCore: op 2 `0x7802a200` (mbus mode), `0x0b030000` (headphone output) | 5755–5756 / 55567 | Expected zero; replaces the old initially-zero cached fallback. Success removes error branches, not evidence that a new mbus producer exists. |
| SysCore: op 2 `0x05070000` (UTC offset) | 6095 / 56505 | Expected zero; same effective offset as the old preset-zero/ignored-error path. |
| SysCore: op 2 `0x7802c801`, op 4 `0x7802c802` (ShellCore boot-disable/pathname) | 6139,6141 / 56557 | Expected zero/empty. Same normal ShellCore launch as the old failed/empty-read fallbacks; original ShellCore exec is measured in E1. |
| SysCore: op 2 `0x02410000` (testbutton mode) | 6213 / 56852 | Expected zero; success now permits the setting-application call skipped on error at SysCore+0x327f0/+0x32804. No successful hardware application return is captured. |
| ShellCore: op 2 `0x02020000` (language) | 8542 / 96717; later repeats at 15538,15855 | Expected policy language `0x12`; resource lookup no longer needs its error/initial-getter fallback (H+0xdf53ce/+0xdf540c). This differs from that path's old fallback 1. Exact r41 lookup arguments are not printed. |
| ShellCore: UserService initial loaders, ops 7/8/9 | 9254–13107 / 100901–103250: **3672** failures, **216 distinct op/key pairs**, each repeated 17 times | These template user-field IDs are absent from the immutable policy. The handler changes their error channel to PRM_REGID; it does **not** supply all user defaults. This explains why the reduced errno count does not prove UserService coverage. H+0x5ef290 onward and the current loader H+0x5e61b0 onward still propagate selected-field errors. |
| ShellCore: op 2 current user slots `0x07800100 + (u<<16)`, u=0…15 | 9476–9491 / 100995–100999 | Also absent from the immutable table; expected PRM_REGID instead of ENOENT. No measured valid user is created. The same reset/write repair loop remains (E6). |
| ShellCore: op 2 `0x07020000`, `0x07050000`, `0x07060000` (max-used user classes), `0x07410000` (new-user group) | 9492–9494,9499 / 100999–101001 | Expected all-ones maxima and zero group. The group read now takes the successful path H+0x5f4103; R:2872/8939 reaches **an additional ResetVal on 0x07410000**, absent in P. That reset still fails. Maxima writes still fail in both runs. |
| ShellCore: op 2 `0x03800100/0300/0400/0500/0600/0900`, logger op 2/4 `0x7380…` | First parental set 9469–9474 / 100992–100993, repeated with initial-user loading; logger 13194–13207 / 103679–103682 | Known policy reads now return reviewed values/empty strings instead of failing. The capture cannot attribute the timing improvement or a particular downstream decision to each field. No proof that all logging/user initialization succeeds. |
| ShellCore: op 2 `0x02110000` (data transfer) | 13185 / 103661 | Expected zero, but R/terminal.txt:55–57 still reports DataTransferPre **0x80020002**. That remaining diagnostic is not attributed to a specific dependency here; registry success does not establish initializer completion. |
| ShellCore: op 2 `0x14790000` (Net emulation), op 4 `0x19800000` (numeric NP environment) | 14181/106451; 14258/106587 and 14368/106651 | Expected zero emulation, same effective fallback as before; numeric environment now uses policy `np` instead of H+0x60952b's local `sp-int` error fallback. Keep this read distinct from E2's required NonSys lookup. |
| ShellCore: Net op 2 `0x142d0100`, `0x14190600`, `0x14190700`; op 4 `0x02050000`, `0x142d0200` | 14201/106504,14224/106575,14267/106595; 14182/106452,14268/106596 | Expected AP flag 0, network flag 1, config type 0 and policy nickname/SSID. H+0x2d31ed's successful nickname read can now reach the AP configuration/key path that previously returned on error; see the bounded op-3 attribution in E6. Net still completes (R/terminal.txt:92), as in r40. |
| ShellCore: PfAuthClient | P/terminal.txt:211 reports failure 0x80020002 | R:96 completes its timing line and omits that failure; consistent with expanded reads, but neither capture identifies a particular successful key/return as the cause. Do not assign an invented key. |

Later P reads, including boot/app-launch `0x7802b400` and AutoMount
`0x78408400`, have no matched R suffix: R aborts **inside** PsnCore cleanup.
Their absence is **not** evidence that they have been repaired. The three
Sysmodule NonSys startup tokens remain explicitly unmapped in the new
handler; changing their channel to a registry error does not enable their
opt-in flags. See the startup-token references in the RegMgr note.

## The new abort: an existing server, an accepted connection, an unsupported call mode

**[E4, MEASURED]** This is not a server-discovery timeout or a faster-boot
ordering race. The trace separates publication, acceptance and invocation:

| R trace line / ms | Event |
|---|---|
| 3560–3561 / 9084 | ShellCore publishes **SceNpMgrIpc**, KID 38. |
| 3571–3572 / 9086 | ShellCore publishes **SceNpService**, KID **39 (0x27)**. |
| 3592–3593 / 9089; 3626–3627 / 9095 | It also publishes SceNpTrophyIpc and SceNpUdsIpc, KIDs 40 and 41. These are actual op-0 servers, not just named objects. |
| 3663–3665 / 9102 | Main creates the **SceNpService client**, KID **42 (0x2a)**. |
| 3669–3678 / 9103–9104 | Client connects; server dispatcher **100353** receives, creates session **43**, replies through 0x212, and main gets **transport 0/result32 0/handshake 0**. |
| 3679 / 9104 | Server KID 0x27 resumes receive. |
| 3701–3704 / 9111–9112 | NpIdMapper EVF creation succeeds; main's **0x320**, KID **0x2a**, size 48, cookie 0 returns **-1 / errno 78 / result32 -1**. No request is delivered to the waiting server for this call. |
| 3705–3712 / 9115–9116 | Client disconnect cleanup gets EAGAIN then ENOTCONN; client destruction succeeds. These follow the fatal initialization error. |

**[E5, READ + MEASURED; inference: high confidence]** Retail userspace hosts
this endpoint **in ShellCore's PsnCore service implementation**. M+0x24f56
selects the SceNpService name for the library client; H+0x71dd6a selects
the same name for the server, H+0x71ddb7 initializes it, and the following
registration/start path runs from the checked PsnCore prefix. R confirms
the original executable actually publishes it. No other service executable
needs to be invented or started earlier for the measured request.

M+0x1c3b7 initializes the shared service client; M+0x1c4ce enters
NpIdMapper initialization at M+0x7600 → +0x7c80 → +0x25140.
That selects **service 11** on the shared client, not another server name.
C+0x4d70/+0x4e1c issues its initialization request through C+0x3750;
the method is **0**, with the service selector as its input. The simple
IPMI wrapper I+0x8d0, especially +0x95d/+0x965, selects **mode 0**;
I+0x46c0 constructs the syscall request. See E10 for the existing export
and transport-fact references; these call sites describe consumer flow,
not a proposed replacement service protocol.

Our `3ba8102:kernel/sys/compat/sce/sce_ipmi.c`, **ipmi_invoke**, explicitly
returns **ENOSYS when mode != 1**, before enqueuing a request. That is its
only ENOSYS path for an otherwise dispatched op 0x320. Combined with E4
and the wrapper path, **simple synchronous mode 0 rejection is the new
direct blocker**. The trace does not dump the mode field itself; its value
is READ/inferred, not MEASURED. Existing mode-1 descriptor calls and the
successful connection do not exercise it. The library maps errno 78 to
**0x8002004e**; this is a transport ENOSYS, not “missing NP server,” not
RegMgr ENOENT/NOTSUPPORTED, and not a method-result word.

The error propagates at M+0x762a/+0x7672 and M+0x1c4d3/+0x1c7ab.
Its unwind reaches **sceNpServiceClientTerm**, M+0x25090, which destroys
and clears the shared client pointer. M+0x250e0/+0x250ee asserts on that
null pointer when a subsequent consumer obtains it. R's diagnostic
sequence corroborates failure/unwind/assertion; the exact later consumer
responsible for that final access remains unmeasured without a backtrace.
No RegMgr operation intervenes as the source of this 0x320 errno.

Required next behavior under **op-gf6.16** is a real simple-mode synchronous
request **and matching reply**, with bounded input/output packing, actual
lengths, method/transport error separation and lifecycle handling. Inspect
the original server's simple-mode receive/reply path too: accepting mode 0
only at invoke can merely move ENOSYS to reply. Acceptance is the original
SceNpService handler completing this request and NpIdMapper/PsnCore
continuing. Do not force this call into descriptor mode, return synthetic
success, or add a startup sleep. The existing IPMI plan's no-further-console-
measurements decision remains in force; this finding needs source/static
work and a later supervisor-owned VM trace, not a new console request.

## Remaining RegMgr operations: callers, errors and bounded next measurements

**[E6, MEASURED + READ]** Operation names are the semantic index in
[RegMgr research](t2-regmgr.md#syscall-contract-and-operation-coverage),
anchored in E10's orbdata catalog and corroborated by userspace wrappers.
The numbers below are hexadecimal. Scalar operations have **id 0**, not
a registry key; their scalar return must not be replaced with status zero.
Klog messages are once-per-op diagnostics, not a caller/occurrence census.

| Op / library name | Measured callers and keys | What happens on our error; READ consumer anchors |
|---|---|---|
| **1 — SetInt** | ShellCore: R:2869–2871/8938, max-used IDs `0x07020000/050000/060000`; :2873–2888/8939–8940, sixteen `0x07800700+(u<<16)` user fields; :3095/8980, `0x02be0100`. AV: R:94–109/371–372 and repeats, video `0x0a030000/040000/060000/0a0000/070000/100000/120000/140000/150000/160000`, audio `0x0b060000/080000/090000`. All ENOENT. | H+0x5f22cf/+0x5f22e0/+0x5f22f1 ignores max-used setter returns while repairing its local user inventory; the generic field writer H+0x5eb2cd can return an error for a specifically selected field, while bulk loading can continue. AV's typed setter A+0x41aad0 logs/returns the negative result; its outer updater continues, producing repeated failed writes (R/pre.txt:17–30). Neither caller's entire boot is stopped at these errors. The SMR startup setter also precedes later successful Net/NP progress; its full persistent effect is not captured. |
| **3 — SetStr** | R/klog.txt:60 records **NOTSUPPORTED**, a registry-domain result with syscall success. **Caller PID, key, input, PC and count are not in that record**; no op-3 failure line appears in R/trace.txt. | A specific ShellCore candidate newly enabled by successful Net reads is H+0x2d31ed → +0x2d3279 → +0x2d333b: an empty game-AP key can trigger generation and SetStr of `0x142e0100`, followed by a fresh GetStr at +0x2d334f. The setter result is ignored; the subsequent read controls the path. H+0x2d3042/+0x2d3112 are other game-AP key setter sites. **ASSUMED attribution**, not a decoded r41 key: do not claim the once-only logger proves this caller. H+0x5f9a09 is an NP-environment setter candidate elsewhere, but its preceding reset path is not measured here. The actual SceNpService connection and mode rejection disprove op 3 as the direct new failure. |
| **5 — SetBin** | ShellCore R:3092/8980, `0x02820900` (standby timestamp). AV R:1720–1721/6739, `0x0a0f0000` (HDMI history), `0x0a1c0000` (stored HDMI history); `0x0a180000/190000/1a0000` HDR luminance fields recur from :1717–1719/6738–6739. ENOENT. | AV typed setter A+0x41aac3 and history paths +0x41ab34/+0x41ab7e log/return errors; the updater survives and retries. ShellCore proceeds past the timestamp write into Net/NP. Its write does not update this immutable store, so a later read cannot observe that timestamp. No measured persistence/notification semantics. |
| **b — ResetVal** | ShellCore R:2853–2868/8937–8938 resets sixteen user groups `0x07800000+(u<<16)`; :2872/8939 resets **0x07410000**. All ENOENT. No SysCore call in either capture. | H+0x5f2248 ignores each reset result and keeps scanning slots, then writes maxima. H+0x5f413a exposes the new-user-group reset; the boot caller continues despite its failure. UserService's 168-ms timing line is not proof that resets succeeded or that a user exists. |
| **12 — SrvGetRegion** | AV R:57/360, id 0, ENOENT. No measured ShellCore/SysCore occurrence in R. | A+0x40b116 treats nonpositive/error as the false/default region flag; no fatal error propagation. In other conditional ShellCore paths, e.g. H+0x5ddd48, a scalar equality controls a region adjustment; their existence is not proof of execution here. |
| **16 — SrvGetMachineType** | AV R:119/375 and audiod three times (R:1593/6397, :1598/6399, :1637/6407), id 0, ENOENT. | AV A+0x40f700/+0x40f719 combines machine-type and QAF equality tests; errors make that special predicate false. Audiod+0x16bd4 returns its non-type-2 result on error; +0x16c5e skips the type-2-only registry path. Audio survives with 23 threads, not proof of correct hardware routing. |
| **17 — SrvGetQAFforReg** | AV R:120/375, id 0, ENOENT. | A+0x40f707 participates in the same equality predicate, so error disables it. A different conditional +0x40b16a path can query QAF after a particular real-machine answer; the failed real-machine query does not reach that branch here. |
| **24 — SrvGetRealMachineType** | AV R:58/360, id 0, ENOENT. | A+0x40b142/+0x40b166 does not select the recognized-machine flags, and skips the zero-machine QAF query. This is a fallback classification, not a measured retail machine type. |

**Priority within op-mol.26 (ASSUMED work order, not retail semantics):**

1. **Per-jail user-key coverage, ResetVal and SetInt together.** The sixteen
   user-slot reads still fail, resets and writes still fail, and r41 exposes
   another group reset. Define template/current user namespaces and scoped
   resets from established metadata/userspace evidence before changing the
   policy. Acceptance must show actual read-after-write/reset state and a
   coherent user inventory, not just removal of errno logs.
2. **AV SetInt/SetBin and bounded runtime state**, coordinated with AV work.
   Match the actual typed values and preserve later reads; separate HDMI
   history persistence from active AV settings. ShellCore standby/SMR writes
   belong to this state work too. Repeated AV failures establish demand,
   not the correct persistence or event contract.
3. **Resolve the actual op-3 caller/key, then SetStr where reached.** The
   empty/excluded AP secret policy needs explicit treatment; do not seed a
   real console secret or report a generated key as stored while discarding
   it. Key/caller attribution needs observation before claiming this is a
   mandatory boot dependency. No observed need to enable NP-env mutation
   as a workaround for E5.
4. **Region/machine/QAF/real-machine scalar queries** with evidence-backed
   profile answers. They change consumer predicates but currently take
   nonfatal fallback paths. Do not invent retail machine scalars from UID,
   host hardware, or the error fallback.

**Read-only measurement proposals, not requests to contact a console:**
an allowlisted original-wrapper probe for the four scalar queries can
record syscall carry/rax, library scalar/error, guards where relevant,
firmware and the already-authorized identity. Compare their callers'
branches against those measured scalars. Never sweep unknown ops.
For writes/resets, a read-only probe **cannot** establish mutation semantics
by calling setters. Use passive observation of already-occurring original
boot operations, if an existing tracing facility is available: PID/TID/PC,
op/key/reset selector, bounded type/length, both result channels, and
before/after current/initial snapshots. Redact AP/user secrets. Only
owner-initiated normal settings/boot activity can supply such changes;
do not inject reset, initialization, recovery or persistence commands.
Atomicity, permission failures, event publication and flush ordering remain
**ASSUMED/OPEN** until separately supported. On the VM, logging all reached
RegMgr op/key/status records would first settle r41's invisible op-3 caller.

## UMD/AV wait and what r41 no longer reaches

**[E7, MEASURED]** The **post-ShellCore-death UMD/AV failure is the same
class as r40**, not a new registry-caused wait. R/trace.txt:3936 / **9657**
records ShellCore exit; :3945 / **9661** has SysCore's **fd 3 sendto →
ENOTSOCK (38)**. R/final.txt:197 still identifies fd 3 as the console
character device. R/terminal.txt:120–126 reports failed AV notification
and waits for **event 5 / phase 0 / PID 0x565**; :131 onward identifies
`onProcessKilled` holding UmdManager. R/deci.txt:59 says `Ignore UMD event
0x5`, as P/deci.txt:73 did. That message does not prove this failed fd-3
send was delivered or that completion was acknowledged. Unlike P's
teardown, R does not show the additional fd-0/18 EPIPE failures.

The **final SysCore main wait differs**: R/final.txt:16 has main TID
**100194 on an umutex**, with watchdog 100263 also on a mutex (:42).
R/trace.txt:4313 / **45934** times out SYS_DAEMONS (boot EVF handle 0x16,
mask 0x4000), then launches fs_cleaner (:4319/45936); the main mutex waits
follow at :4326/45939 onward. In P, SYS_DAEMONS had already timed out
**before ShellCore AppMgr completion**, and main ended waiting for CPUSET
(r40 E8). In R, ShellCore dies well **before** the SYS_DAEMONS timeout and
the subsequent main path encounters the held UMD lock. Do not report a
measured CPUSET/VSH_READY wait or success for R. Same final survivor
counts: **5 AV, 27 SysCore, 23 audio, 2 compositor** (R/final.txt:5–8).
Compositor still waits on the shared boot EVF mask **0xa** (cleanup
trace.txt:5089/68452); missing-bit producer identity remains unsettled.

**[E8, MEASURED]** The run is a **longer successful NP prefix but a shorter
overall ShellCore prefix**. Whole-run actual IPMI server names change
**28 → 16**: the four NP servers in E4 are new; sixteen later r40 names,
including SceUserService, SceAppContent, SceNpEntAccess, SaveData and PlayGo,
are absent. There is no ShellCore app0 nmount attempt, Shell UI exec,
run-level-80 diagnostic, or Vdec/Venc proxy exec in R. P reached all those
attempts except Shell UI exec, and both proxies subsequently aborted.
The earlier assertion prevents using those absences as regressions in the
corresponding implementations or as proof of repairs.

`tryGetMsg() failed` occurrences are **147 → 19** in the terminal files.
R still returns ENOSYS for IPMI queue op **0x252**, e.g. trace.txt:3039–3041
/ **8971**, and connection flags **0x493**, :2815–2817 / **8767**.
The reduced count does **not** establish queue support. ShellCore's nosys
records for **616 rise 12 → 13**, **627 fall 4 → 2**; **638/639 are not
reached** in R (two each in P). SysCore still fails its separate `/data`
nmount (R:924/5819). fs_cleaner still fails getfsstat **395**
(R:4393/46231; terminal.txt:129–130); R:143 subsequently reports the
missing daemon. None is the demonstrated new NP assertion source.

## Ranked blockers and bead routing

**[E9, proposals; ASSUMED implementation order]** IDs are the supervisor's
routing references, not a live database-status claim. No bd command was run
and no bead was created or changed. The ordering favors ShellCore survival,
then actual original-service/UI progress; it does not imply the lower items
are optional for T2.

| Rank / bead | Next bounded work and acceptance evidence |
|---|---|
| **1 — op-gf6.16, IPMI** | Implement the reached **simple mode-0 sync/reply** path in E5, retaining real server dispatch and distinct results. Then complete queue/flags, peer metadata and lifecycle work already scoped there. Acceptance: original NpIdMapper InitService reply, PsnCore passes this unwind/assertion, no manufactured method success. |
| **2 — op-mol.26, RegMgr** | User namespaces/reset/typed runtime writes first, then the measured AV writes and scalar-query profile; resolve op 3's invisible key before claiming a cause. Preserve the passing environment/Push2 prefix. Require domain-result tracing and real state/readback; 3838 fewer errno returns do not prove registry completeness. |
| **3 — op-mol.27 / op-mol.32, AV bootstrap/follow-up** | Restore the actual inherited UMD-to-AV socket/completion path behind fd-3 ENOTSOCK; diagnose the ignored event separately. Continue existing HDMI/display/device work visible in R/pre.txt. Acceptance: genuine event-5 completion and release of UmdManager, plus actual device/readiness progress. |
| **4 — op-5xv.8 / op-gf6.20, app0 nmount** | Retain r40's unresolved mount blocker even though r41 dies before it. Decode the real request and supply confined app0 semantics/cleanup; acceptance is original NPXS20001 exec, not an empty directory or success stub. SysCore's separate mount also remains unsupported. |
| **5 — op-mol.25, mbus; op-gf6.16 transport dependencies** | R/terminal.txt:11 still fails `/dev/mbus`; AV's separate `/dev/mbus_av` is open (final.txt:148). Deliver real mbus/device events and the queue transport they use. Reduced polling errors and immutable mbus-mode zero do not establish a producer. |
| **6 — op-mol.37, readiness producers** | Preserve real shared EVFs; locate actual producers for compositor's mask 0xa and the SYS_DAEMONS/later boot stages. R ends in UMD locking, so it supplies no new CPUSET success. Do not seed completion bits. |
| **7 — op-mol.35 (616), op-mol.36 (627)** | Continue established thread/process-name-query and CPU-accounting contracts, with bounded names and real accounting. Counts remain measurable, but neither return is the cause of this assertion. |
| **8 — op-mol.38 (638/639)** | Keep r40's reached-call classification work; r41 does not reach it. Do not treat absence as implementation success or infer argument layouts from nosys zeros. |

Existing network **op-mol.34 / op-mol.5** work still owns syscall 125 and
remaining network operations (r40 E9); R's successful Net initialization
does not establish external connectivity. Original codec/proxy dependencies
also remain inherited from r40, though no proxy exec is reached in R.

**Proposed new bead, only if not already tracked:** **“T2: fs_cleaner
getfsstat and daemon lifecycle”** — implement the observed read-only
filesystem enumeration contract for 395 and establish why SysCore later
reports the original cleaner missing, without fabricating a persistent
daemon. R:4393/46231 and terminal.txt:129–143 supply the observed symptom;
causation between enumeration failure and that later report is **OPEN**.
All immediate NP/registry/AV issues above fit existing beads; a separate
“missing NpIdMapper server” or “delay ShellCore” bead would misdiagnose E4.

## Source references and limits

**[E10, READ]** Orbdata was read using `git show` in
`~/src/orbkit-dev/orbdata` at
[contracts/orbdata.lock](../../contracts/orbdata.lock)'s
**f35563c2bf5ff4bf8baf0e474a01c445674bab7f**, not its working copy.
The existing facts used here are referenced rather than retyped as contracts:

- `measured/ps4/libkernel/core.json#functions.7NwggrWJ5cA` and
  `measured/ps4/images/libSceRegMgr.sprx/kernel.json#kernel` anchor registry
  syscall/wrapper analysis. The operation-name index and its individual
  userspace VAs are in the linked RegMgr note. Name selectors in
  `external/ps4libdoc/known-names.json#names` include `khaYelw1Ytc`,
  `ffInidSqRss`, `eXxrXkrLXa4`, `eL7sMZaIdac`, `sywg-RnhZMA`,
  `04zv+0zNJkg`, `wQlp94zzrWg`, `x0oTVOySvTU` for E6's named wrappers.
- `external/ps4libdoc/known-names.json#names.kBON3bAtfGs` and
  `#names.DKWSr89zMsI` anchor environment/NonSys identities;
  `#names.LGEIdgILQek` and `#names.JHOtNtQ-jmw` anchor the manager VSH
  start and shared service-client initializer. C's class-method identities
  are in `external/ps4libdoc/system/common/lib/libSceNpCommon.sprx.json`,
  `libraries[].symbols[nid=G4FYQtsjOX0]` and
  `[nid=r7UpNm1Po9s]`; its measured imports are in
  `measured/ps4/images/libSceNpCommon.sprx/kernel.json#kernel.imports`.
  M's imports are in the corresponding libSceNpManager image dataset.
- `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x2010]`,
  `measured/ps4/libkernel/core.json#functions.Hk7iHmGxB18`, and
  `measured/ps4/images/libSceIpmi.sprx/kernel.json#kernel` anchor transport
  identification. Wrapper symbols/config/layout evidence remains in
  [the IPMI plan](t2-ipmi-plan.md#1-transport-and-operation-inventory),
  not a new ABI definition in this note. RegMgr metadata key names come
  from the userspace managed module cited in the RegMgr note and were
  cross-checked with its existing local metadata extractor, not a kernel
  registry table.
- 616/627/638/639 and nmount references remain those in r40 E10 and the
  existing contracts. This run supplies no new layouts for them.

The firmware SHA-256 identities of H/A/I are those recorded in the IPMI
plan; G/M/C metadata/import identities are pinned by the above image
datasets. Temporary userspace inspection output stayed under
`/private/tmp/op-diag41/`; nothing from Sony executables, disassembly or
decompiled code was added to the repository.

**[E11, MEASURED limits / disposition]** R/results.log:59–60 records
2-MiB trace/aggregation buffers. The capture logs failures and selected
successful paths/IPMI/umtx operations, not all successful RegMgr returns,
result words, payloads or caller PCs. Therefore domain-success totals,
per-key r41 values, op-3 attribution, complete user state and an exact
assertion caller stack remain bounded as above. Useful next supervisor VM
evidence is mode/method plus both IPMI result channels, the actual
simple-mode reply, bounded RegMgr op/key/status records and UMD fd
provenance/completion. No further console IPMI measurement is proposed.

Only this research note was written. No retail kernel was read, searched,
dumped or disassembled; no console was contacted, VM run, private
`~/src/orbkit-dev/logs` read, architecture/ADR edited, bd operation, commit,
push or sync attempted. Validation: capture/source cross-checks and
`git diff --check` (including the new note before handoff).
