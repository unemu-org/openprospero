# Remote Play daemon registry writes — op-1y2.13, rounds 3–5

Round-5 status (2026-11-13): implemented the general SYSTEM write rule under
**supervisor decision 2026-11-13, op-1y2.13**. That decision resolves the round-4
design stop and supersedes T2/S27's provisional per-key admission for SYSTEM
callers. The supervisor supplies the architecture amendment at merge.

Clean room: existing OrbAtlas facts, repository research, approved policy and
saved userspace experiment records only. No retail kernel access or new firmware
inspection. No per-title policy, connectivity or service reply changes.

## Round 5: verified SYSTEM callers may write every known key

The decision retains [T2 design item 4](t2-regmgr.md#proposed-jail-tree-design):
a known writable entry, the caller's verified access class, matching type and
validated size/value. For SYSTEM callers, a known writable entry now means any
entry in `runtime/policies/regmgr.toml` unless a cited source marks it read-only.
The consulted T2, S27, S28 and policy evidence identifies no such key. The earlier
counter refusals were provisional admission policy, explicitly **not a measured
retail ACL** (S27 line 465). This implementation is the supervisor's compatibility
policy; it does not claim a newly measured retail ACL.

SYSTEM is the existing exec-assigned `sce_proc.authinfo.caps[0]` **bit 62**
(`0x4000000000000000`, authinfo offset `+0x08`). Evidence:

- [Measured system services](t2-authinfo-measured.md) and
  [`t2_authinfo_services.expected`](../../tests/experiments/t2_authinfo_services.expected):
  all nine services have `caps[0] = 0x40001c0000000000`, including ShellCore
  (fixture line 60), SysCore (117) and mini-syscore (155).
- [`s27_authinfo_daemons.expected`](../../tests/experiments/s27_authinfo_daemons.expected),
  SceRemotePlay PID 48: successful 587 at line 305, `+0x08` at line 307 is
  `0x40001c0000000000`. `runtime/policies/authinfo.toml` binds this measured
  profile to `/system/vsh/app/NPXS21006/eboot.bin`.
- [`m3_authinfo.app.expected`](../../tests/experiments/m3_authinfo.app.expected),
  A1 587 getpid/pid0: title `caps[0] = 0x2000000000000000` (bit 61), bit 62
  clear. Unlisted/unresolved executables receive this default title profile.
- [S16 predicate evidence](s16-authinfo.md#authinfo-predicates), and
  [M3 section 3](m3-authinfo.md#3-default-profile-and-entries), describe existing
  userspace consumers of bit 62. The bit values/class distinction are measured;
  applying that distinction to write admission is the supervisor decision.

`regmgr_system()` snapshots this word under `sce_proc.lock`. It neither derives
identity from the launching parent's type nor checks a process/title name, budget
ptype, appinfo or UID. Exec already selects the trusted backing-vnode policy via
`sce_authinfo_exec`; fork copies it, and exec of an unknown child resets it. Its
existing trust precondition remains the supervisor-protected system file tree
([M3 section 2](m3-authinfo.md#2-how-the-kernel-gets-the-policy)). The explicit
development `lnc_kick` profile also has bit 62 under its existing assumed system
classification; this change neither adds nor changes an authinfo profile.

Typed setter preparation uses that access class before copying input or creating
state. SYSTEM callers admit all 4,132 policy entries, including REMOTEPLAY_ap_flag
`0x41820000` (int/4), DATE_time_zone `0x05010000` (int/4),
SYSTEM_HDD_WRITE_STATS_last_report `0x02bc0100` (bin/8) and NET_AP_ssid
`0x142d0200` (str/33). Their name/type/size provenance is the reviewed userspace
metadata/read-only survey already cited below, not a new OrbAtlas per-key table.
Runtime motivation is the r194 fatal REMOTEPLAY setter described below, the
supervisor's 45 respawns per 240 s, and the DATE/HDD setter diagnostics.

Title callers keep exactly the existing USER template, seven integer settings
and SSID allowlist. A title's SetInt `0x41820000` still returns `800d0219`.
Unknown IDs retain PRM_REGID; type/size, NULL, copy faults and canonical string
validation retain the existing errors/order. A successful write passes through
the existing durable commit. Every caller reads the same current overlay within
its Sony jail tree; initial-value reads still use immutable policy initials.
NonSys aliases also read that shared typed current. The existing measured
numeric parental-key getter restriction is unchanged.

## Round-5 persistence and migration

The version-2 record keeps magic `OPREG001` but writes version **2**. The generated
`SCE_REGMGR_POLICY_BYTES` is the sum of the policy capacities (85,750), so each
known key has exactly one bounded storage area. The record is **86,299 bytes**
(32-byte header, 517-byte presence bitmap, 85,750 current bytes). Compile-time
limits are 96 KiB for the record and 192 KiB for the complete per-domain allocation
including both live and transaction-scratch records. Setters reuse that allocation;
no caller input length, unknown ID or file length sizes an allocation.

The first 63,581 current bytes retain the round-3 layout: seven integer slots,
33-byte SSID, then USER fields. Other policy fields are appended in policy ID
order. Storage offsets are separate from title write admission. The contract
generator supplies only the total byte bound; it does not change policy facts.

Exactly three length/version/schema combinations are accepted: version-1
**64,097** bytes (pre-round-3), version-1 **64,130** bytes (round 3), and the new
version-2 layout. The VFS backend rejects any other actual length and requires
the encoded length to match. Each old generation is checked against its own
schema, CRC, sequence, allowed presence bits and canonical string rules **before**
migration. The pre-round-3 USER region moves past the inserted SSID area; round-3
currents retain their offsets. New absent areas are zeroed. All existing presence
bits, currents and the sequence survive; the in-memory record is resealed as v2.

The existing two-generation selection, equal-sequence conflict refusal,
CRC, temp-file write, file fsync, rename and directory fsync contract is retained
([S28](s28-regmgr-persist.md)). Normalization precedes equal-sequence comparison,
so equivalent old/new peers agree. Reads do not rewrite saved files; the next
admitted commit publishes v2 while its old peer remains recoverable. Invalid or
unknown layouts never become fresh defaults. Older kernels cannot read v2;
rollback after writes replace both peers requires a saved pre-change data snapshot.

CntlStart (op `0x37`) retains its round-4 unsupported control behavior. Syscall
542 remains evf_wait. No kernel/image build or VM experiment was performed.

## Round-5 validation and next VM expectation

Production-path host tests cover all policy setters and reloads; the four named
runtime writes with system and title readback and immutable initial values;
authinfo-bit admission independent of ptype bookkeeping; title denial and retained
allowlist writes; unknown/type/size/string/copy faults; migration of **every**
admitted current from both v1 layouts (3,463 / 3,464 keys); mixed-format peers;
corrupt-peer recovery; bounded allocation; and the production VFS backend for
both migration sizes and all four runtime writes. Existing fault-injection,
concurrency, jail lifecycle and CntlStart refusal checks remain active.

The handoff `/private/tmp/rpd/handoff.md` records exact check results. The expected
next VM acceptance experiment is one NPXS21006 exec surviving 240 s, no later
`RESTART Remote Play Daemon`, no `800d0219` typed setter errors from system
services, and a measured FPS gain toward the SIGSTOP controls (13.98/14.23 versus
12.48/11.70). Host tests establish the admission/persistence behavior, not daemon
survival or FPS. Later unsourced control/IPC behavior may still surface.

## Historical rounds 3–4

The following sections retain the earlier evidence and implementation history.
Their stop, SSID-only admission and VM-expectation statements describe those
rounds and are superseded by round 5 above.

## Round 4: known-key admission conflicts with the existing design

The requested rule is: every known key accepts a matching typed/size-validated
SetInt/SetStr/SetBin into the existing durable current overlay, except for any
sourced read-only key; unknown IDs and mismatches keep their errors. This is
not implemented: the task explicitly says to stop if the existing design
forbids it. The following are explicit admission requirements, rather than
evidence of a retail key ACL:

- [T2 design, item 4](t2-regmgr.md#proposed-jail-tree-design), line 448, requires
  a "known writable entry" and "the caller's verified access class", as well as
  type/size/value validation. Table membership alone does not satisfy them.
- [S27 proposed overlay](s27-user.md#step-2-proposed-bounded-current-overlay),
  lines 246–249: "A readable template is not blanket write authorization."
  Lines 271–272 require global counters to have their own sourced allowlist
  entries and baselines. The implemented policy at lines 459–469 retains
  NOTSUPPORTED for non-allowlisted setters, including three named counters.
- [S28 scope](s28-regmgr-persist.md#evidence-and-scope), lines 33–36, persists
  admitted currents without expanding admission. This is a scope statement,
  not by itself a perpetual prohibition; T2/S27 supply the actual conflict.

S27 line 465 explicitly says the admission/error policy is **not a measured
retail ACL**. No consulted source establishes a key that must remain read-only
on retail. In particular, the three unsupported counters are implementation
boundaries, not measured immutable keys. No ACL or per-title rule is invented.
ADR-010 and ADR-015 do not settle this admission question. A supervisor design
decision can replace the provisional allowlist rule, but this task's conditional
stop does not authorize silently treating it as already replaced.

Key triples from the reviewed policy (type tags int/str/bin = 0/1/2):

| ID | Policy name | Type / bytes | Policy line |
| --- | --- | --- | --- |
| `0x41820000` | `REMOTEPLAY_ap_flag` | int / 4 | 2979 |
| `0x142d0100` | `NET_AP_ap_flag` | int / 4 | 2067 |
| `0x142d0200` | `NET_AP_ssid` | str / 33, NUL included | 2075 |
| `0x05010000` | `DATE_time_zone` | int / 4 | 947 |
| `0x02bc0100` | `SYSTEM_HDD_WRITE_STATS_last_report` | bin / 8 | 739 |

Provenance is the same userspace metadata/reviewed read-only survey described
below and in T2's "Key source and build-time extraction" / "Wide survey result
(2026-10-23)"; OrbAtlas does not supply a per-key type/size table. The defaults
do not establish setter permissions. No new firmware inspection was performed.

r194 observer (29,369 lines), PIDs 7526/7545/7571: SetInt `0x41820000`, length
4, returns native success and result `800d0219` at lines 7217/17231/26100;
main logs that same exit code at 7247/17285/26164. The key/type are valid,
but `regmgr_prepare` rejects its absent overlay offset before input copy/commit.
DATE_time_zone and last_report likewise lack offsets. Terminal lines 968/991
corroborate those named setter errors. This is the same admission gap as r189;
the SSID-only change cannot fix it. Values/credentials were not inspected.

`sceRegMgrCntlStart` is **op `0x37`, id 0, value NULL, length 0**, sourced by
T2's operation inventory (`read:libSceRegMgr.sprx@11.00#0xbb0`) and mini-syscore
caller (`#0x4013d0` → `#0x44ef60`). Terminal line 38 logs its `800d0219`.
This hits the syscall switch's default NOTSUPPORTED branch, not typed setter
preparation. [S28 remaining boundaries](s28-regmgr-persist.md#validation-and-remaining-boundaries),
lines 220–224, explicitly leaves its effects unproven and unsupported. Neither
the wrapper nor a failure log establishes what successful start must do. It
is therefore a separate unsourced control-effect gap, left unchanged; treating
it as IsInitOK/load-only would invent semantics.

Round 4 adds documentation only. No success tests for the proposed admission
rule are added because no implementation is authorized under the stop condition.
The round-4 handoff in `/private/tmp/rpd/handoff.md` records validation results
and the unchanged VM expectation: the demonstrated SetInt fatal error remains.

## Key facts and evidence limits

| ID | Name | Type / capacity | Initial-value evidence |
| --- | --- | --- | --- |
| `0x142d0200` | `NET_AP_ssid` | string / 33 bytes including NUL | `PlayStation4`, measured initial getter, approved policy |
| `0x142d0300` | `NET_AP_wpa_key` | string / 65 bytes including NUL | Retail default is **not established** here. The policy intentionally substitutes an empty string for an excluded console-specific secret. |

The key triples and reviewed initial values are in
[`runtime/policies/regmgr.toml`](../../runtime/policies/regmgr.toml), entries by
ID. Its provenance is the userspace managed metadata and owner's read-only
11.00 survey described in [T2 registry research](t2-regmgr.md), sections
"Key source and build-time extraction" and "Wide survey result (2026-10-23)".
Metadata source identity: `Sce.Vsh.Registry.dll.sprx`, SHA-256
`36a4528fdec0649a7be20d6c96187fc31296b716e58f52b75c1e29bb49654e0e`.
That research explicitly reports no OrbAtlas key/type/size table; the policy's
reviewed extraction is the available per-key source, not an invented OrbAtlas
key fact. A successful initial getter is evidence for its returned initial
value, not proof of an untouched factory installation.

Ops **3/4 are SetStr/GetStr**: key ID, caller bytes, input length/output
capacity. See [T2 operation inventory](t2-regmgr.md#syscall-contract-and-operation-coverage),
`read:libSceRegMgr.sprx@11.00#0x2f0` / `#0x350`. The underlying syscall is 532,
NID `7NwggrWJ5cA`, stub `0x17f0`: OrbAtlas pinned at
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`,
`measured/ps4/libkernel/kernel.json` and `core.json` function of that NID.
`measured/ps4/images/libSceRegMgr.sprx/kernel.json#kernel.imports` records 55
calls to that import. The corresponding names/NIDs are in
`external/ps4libdoc/system/common/lib/libSceRegMgr.sprx.json`:
SetStr `ffInidSqRss`, GetStr `CTplLrrndUg`. The same names are NPXS21006 imports
in `external/ps4libdoc/system/vsh/app/NPXS21006/eboot.bin.json` (catalog firmware
coverage through 9.00; the 11.00 call is corroborated by the guest trace).

**Access boundary:** the sources do not contain a measured retail setter ACL
for either key or this caller identity. The read-only survey cannot establish
one. r189 proves the original daemon requests SetStr of SSID; accepting that
known configuration write is an **inferred compatibility admission**, as
requested for this task, not a claimed retail write measurement. This follows
the existing admission convention in [s27-user.md](s27-user.md), which also
explicitly distinguishes current-field admission from a measured retail ACL.
No evidence establishes that every readable string is writable, or that these
keys are restricted to a particular application title. There is no new caller
identity/title check. WPA-key writes remain unadmitted: this capture only reads
that neighbour. Its readability and proximity alone do not authorize a write.

## Observed refusal and fix

O = private `m9a-dev-23.m9a-rpd3-r189.observer.txt`. In the copy inspected here:
25,480 physical lines, BEGIN O:2, END O:25168 (`taken=3`), zero RPD3 ERROR lines.
The supplied description's 24,701 total differs, but the first two failing
write/error line pairs match. The selected third main-error line is O:22121.

| PID | Successful SSID/WPA reads | Failed SSID SetStr | Daemon's main error |
| --- | --- | --- | --- |
| 7744 | O:5681 / 5685 | O:5901 | O:5933 |
| 7773 | O:13877 / 13881 | O:14346 | O:14416 |
| 7792 | O:21873 / 21877 | O:22089 | O:22121 |

Every failing write has length 17, native errno 0 and valid result word
`0x800d0219`. `sys_orbis_regmgr_call` dispatches op 3 to `regmgr_prepare`.
The key exists and matches type 1, but before this fix has neither a generated
USER offset nor membership in the seven-integer legacy allowlist. Thus the
negative-overlay-offset check returns NOTSUPPORTED. The default unsupported-op
case is **not** reached. The supplied trace observes envelopes/results only;
no SSID, credentials or setter value were extracted.

The explicit non-USER byte-setting admission table now admits this ID only
when its policy type/capacity match 1/33. Its common offset helper serves
SetStr, GetStr and durable record validation. This extends the earlier
integer-only non-USER admission mechanism without authorizing arbitrary known
strings or unknown IDs. Unadmitted known keys retain NOTSUPPORTED; absent IDs
retain the existing PRM_REGID error. Those refusals are not asserted to be
measured retail read-only ACL results.

Existing preparation enforces a bounded nonempty input length, a NUL within
that length and zero padding after the first NUL. Existing commit persists
before success. InitVal remains immutable. Storage belongs to the highest Sony
jail below prison0; child sandboxes and later processes share it, other trees
do not. See [s28-regmgr-persist.md](s28-regmgr-persist.md) for its native UFS
backend, generation selection and durability/fault rules. This is a persistent
OpenProspero overlay, not a new volatile cache or a Sony disk-format claim.

## Saved-state compatibility

The new record is 64,130 bytes (formerly 64,097), still below 64 KiB. Its bitmap
and seven legacy integer offsets are unchanged. The 33-byte SSID area follows
the legacy integers, before USER bytes. Both domain buffers remain under the
existing compile-time 130 KiB bound.

Only the exact previous size/schema and current size/schema are accepted.
The backend verifies actual file length against its encoded length, zeroes
the bounded destination and reads only that validated length. Previous records
are checked using their own CRC, offsets, presence and string rules **before**
migration. Migration moves all USER bytes, clears the new absent field, and
reseals with the same sequence/current schema in memory. Equal-sequence peers
are compared after normalization. Reads do not rewrite disk. The next normal
commit publishes an enlarged generation through the unchanged durable path;
an old peer remains recoverable. Unknown layouts and corrupt generations do
not turn into fresh defaults. Old kernels cannot read the enlarged generation;
retain a pre-change data snapshot for rollback after subsequent writes replace
both generations.

## Other startup errors

LncService 30023 is completed by original ShellCore, transport errno 0,
method result `0x8094000f` (O:4858 / 13025 / 21260). The daemon labels it
`getApp0DirPath` (O:4947 / 13036 / 21279), then continues through login
initialization and the registry calls. That result is not a kernel-generated
service reply and is not propagated as the observed main error.

ShellCore logs `setEventFlag` `0x80020039`/ENOTCONN inside the login connect
handler (O:5650 / 13846 / 21847), but finishes each connect with errno/result 0
(O:5652 / 13850 / 21849). The daemon continues through both reads and SetStr;
login termination starts only after that write's refusal (O:5917 / 14364 /
22103). `ipmi_flags` currently rejects a connection before establishment;
the server-side syscall arguments are outside this selected-client trace, so
attribution to a particular flag/index/pending session is unproved. This may
be a separate notification gap, but no available evidence establishes a fatal
post-SSID path. No flags are invented or preseeded, and no IPC rule is changed.

The expected next VM result is removal of this exact SetStr refusal and its
immediate main-error/teardown chain. One surviving NPXS21006, no subsequent
Remote Play daemon restarts in a matched 240 s window, and the supervisor's
paired-run FPS benefit remain the acceptance experiment. This capture ends
the useful startup path at the old refusal; it cannot prove that later code
will not expose another unsupported call, including a WPA-key write. Do not
broaden admission preemptively or claim a measured FPS gain from host tests.
