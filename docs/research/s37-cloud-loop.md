# S37 PS Cloud Daemon restart investigation (op-1y2.48)

2026-12-07. Branch `fix/s37-cloud-loop`, based on `main` c18b2163.
Status: board capture identified the rejected bandwidth-policy input; exact
admission fix applied. Post-fix board boots remain unverified (SSH blocked).
Clean room: saved OpenProspero logs, our source, orbdata userspace metadata and
existing console fixtures only. No Sony executable, retail kernel, code bytes
or disassembly was opened or added.

## What the initial offline logs establish

The requested private `cloud/<run>/results.log` files give these counts. The
post-launch column starts at the first `launchApp(CUSA11302)` line, inclusive.

| Run | Title launch line | Restarts total | Restarts after launch |
| --- | ---: | ---: | ---: |
| st32 | 2281 | 41 | 37 |
| bl40 | 2248 | 94 | 91 |
| st1 | 2144 | 1 | 0 |
| idl2 | 2123 | 2 | 0 |

In bl40, lines 2206/2211 create NPXS21010 with PID `0xdd7`; line 2223 reports
that PID's NOTE_EXIT, before title launch at 2248. In idl2, lines 2101/2106
create NPXS21010 with PID `0xddf`; that PID has no subsequent NOTE_EXIT, and
the title launches at 2123. This corroborates the private stutter diagnosis.

The disconnect warning is **one line**, not one per restart: st32:2120,
bl40:2112 and clean idl2:2069; st1 has none. It reports `0x80020039`.
The following exit in st32:2121 is PID `0xda3`, but the warning has no PID.
Its source label is a common cloud-client library, so adjacency does not
establish that the daemon emitted it. ShellCore's client is also a possible
emitter. Nor do the available logs establish an exit status, fault signal,
failing startup syscall, IPMI endpoint name or service reply for that PID.

## What our implementation explains

`sce_ipmi.c:ipmi_disconnect` returns FreeBSD `ENOTCONN` (57/0x39) when the
client connection is NULL or is not established. The library's errno-shaped
`0x80020039` matches that path. This explains the teardown error condition,
not the earlier reason for process exit or the emitting PID.

`ipmi_connect` distinguishes absent discovery with an explicit zero timeout
(`ESRCH`), a finite discovery/acceptance deadline (`EAGAIN`), and a NULL
timeout (wait). A 212 reply establishes the connection only when its answer
is nonnegative and a session exists. A negative handshake closes it. Peer
removal/death and interrupted connection attempts can also leave no connection.
Thus `ENOTCONN` alone does not distinguish absent service, handshake rejection,
timeout, prior close, or teardown of an unused client. Making 310 succeed
would only hide this evidence; it does not establish a viable startup path.

`runtime/policies/authinfo.toml` already binds the cloud executable to its
measured profile from `s27_authinfo_daemons.expected`: authid
`0x3801000000000013`, both first capability words all ones, ptype 2. Party
shares that authid, so selecting a trace by authid would conflate processes.
612 flags remain explicitly assumed, not evidence for a new identity change.

The registry policy's PSCLOUD entries are version strings `0x76010000` and
`0x76020000` (provisional marker initial values), and streaming resolution
`0x76800000` (initial `0xffffffff`). None establishes an enable/off switch or
an observed startup read by this daemon. Changing them to disable a service
would be a new guess. The current general SYSTEM write admission includes
the cloud profile's capability bit 62; there is no evidence here of a denied
write by this daemon.

Precedent e53023c8 had a specific observed netcontrol 99 rejection, a READ
160-byte setter shape from NPXS21006, and a measured policy GET. Our
`sce_netif.c` already admits that setter. The initial offline cloud logs
contained no equivalent failed netcontrol request. The subsequent board
capture below supplies the cloud input itself.

## Orbdata boundary

Checked data at the contract lock **f35563c2bf5ff4bf8baf0e474a01c445674bab7f**,
including `measured/ps4/callers/npxs/libSceNetCtl/core.json`, function NID
`obuxdTiwkF8` (`sceNetCtlGetInfo`, named by external ps4libdoc). Its six
NPXS21010 sites use selectors 1, 7, 8, 9, 10 and 16 respectively at
`0x7d13d`, `0x7d23f`, `0x7d3ea`, `0x7d47a`, `0x7d35a`, `0xe9edd`.
The recorded userspace image SHA-256 is
`6b4c0c5d9b1cc3b2e2cbb74ff91d6c2bcbde49d55072463e9ca47a1c70d260ca`.
These are static call-site facts, not proof a call runs or fails at startup.
The reviewed userspace caller/result metadata does not supply the missing
runtime ordering or a measured cloud-off path. No new ABI fact is asserted.

## Startup observer

`tests/orbis/dev_cloud_startup.d` uses the existing **dev deploy --observer**
interface to observe startup; the kernel probe below separately covers IPMI
retry targets.
It selects the first four new NPXS21010 images by our resolved exec policy
path, with a 3-second/4096-call detail budget per image. It captures syscall
arguments/errno, 64-bit native returns, IPMI names/KIDs, connect timeout and
handshake, method results, registry status, file paths and native exit/signal.
It additionally captures at most 6000 peer IPMI create/connect/disconnect
calls to identify which process reports the disconnect error. Only metadata
is read; there is no userspace code or service/registry payload dump.

Mandatory preflight in the **OpenProspero guest**, with its orbis module/CTF:

```sh
dtrace -e -s dev_cloud_startup.d JAILID
```

Do not pass `-Z`. An optimized-out selector or absent CTF must fail visibly.
No SELECT means no new cloud image was observed; it is not evidence that
startup succeeded. An existing image is not adopted halfway through its
startup. Discard captures with ERROR, BUDGET, drops or missing CLOUD END.
The macOS DTrace invocation fails in darwin.d before compiling this script.
The board diagnosis reports that declaring `int selected; int peers;` after
the pragmas fixes guest compilation. Those declarations are now included,
along with four NETPOLICY records covering input words 0..39, copied from
the board's `cloud_fixed3.d`. This edited repository script still needs
guest preflight; the fixed private observer was exercised in cn1/co1.

See `/private/tmp/op-s37/CLOUD-LOOP-HANDOFF.md` for exact capture commands,
interpretation branches, checks and board acceptance.

## Fix (2026-12-07)

The private board diagnosis `cloud/fable/CLOUD-AND-LOCKS-DIAGNOSIS-2026-12-07.md`
section 1 records cn1/co1 on our kernel at 1d11e9b0. Four newly selected
NPXS21010 images completed their IPMI connects, handshakes and methods, then
called `orbis_netcontrol(-1, 0x20000012, buffer, 160)` about 170 ms after exec.
Each received errno 45 and began teardown immediately, eventually calling
`_exit(0x8041012d)` without a signal. All images supplied identical input:
40 uint32 words, word1=0x100, word2=1, word9=0x100000, word25=0xf00000,
all others zero. cn1 had BEGIN, four SELECT/EXIT1 pairs and END, 1070 peer
records, no ERROR/BUDGET/drops, and 55 restarts during 40 seconds.

**OBSERVED** here means the original daemon executing on OpenProspero,
not a retail measurement or a userspace binary reading. No retail kernel
was accessed. The supervisor authorized the e53023c8 approach: admit this
one additional exact layout, preserving the existing input-only per-VNET
policy-1 storage and return zero. Success on the cable-less backend remains
**ASSUMED**; there is no bandwidth shaper/data plane. No units, directions,
retail setter result or more general selector-1 rule are inferred.

The original two admitted layouts remain available. Full 160-byte comparison
rejects all other layouts. The authored netcheck.c cloud row lists all 40
words, repeats the call, checks input/guards, mutates every word, and checks
unsourced pairs, size, index and pointer errors. The host production-code
suite also mutates each byte, checks retained policy on every rejection and
copyin failure, switches among all three admitted layouts, and proves no
copyout is attempted. Contract comments preserve the provenance boundary.

## IPMI connect diagnostic

`sce:::ipmi-connect-failed` is an opt-in SDT probe using the existing SCE
provider. It fires after ipmi_connect returns a nonzero transport errno,
with (pid_t pid, uint32_t kid, char *endpoint, int error). The syscall's
object reference pins the immutable endpoint name for the probe, including
concurrent teardown; no domain lock is held. A successful transport with a
negative service handshake retains its existing semantics. Invalid KIDs
rejected before ipmi_connect have no endpoint and do not fire this probe.

It is disabled by default, adds no retry-loop kernel logging and changes no
transport result. On the rebuilt OpenProspero guest, as root, aggregate for
ten seconds to identify every failing endpoint without per-retry output:

```sh
kldload -n sdt dtraceall
dtrace -q -n 'sce:::ipmi-connect-failed
{ @failures[args[0], args[1], stringof(args[2]), args[3]] = count(); }
tick-10s { exit(0); }
END { printa("pid=%d kid=0x%x endpoint=%s errno=%d count=%@d\n", @failures); }'
```

The PID/KID identify the caller and its endpoint in that boot; 0x96/0x8e/0x8f
from an older session must not be used as stable service identifiers. The
host regression covers distinct missing names/ESRCH, no firing on success,
and ECONNRESET while client teardown occurs, with the original result and
handshake channels preserved.

## Validation and board boundary

Passed on macOS: netcontrol 21 tests, IPMI 92, contract tooling 133 (existing
subprocess ResourceWarnings), observer harness 14, the contract checker
(366 syscalls, 52 structs, 16 exports, 23 authinfo profiles against fixtures),
freestanding FreeBSD-target compilation of netcheck.c, and git diff --check.
These are host checks, not a FreeBSD kernel build or a board result.

Board verification is pending: SSH to bc250 failed with
`ssh: connect to host 192.168.2.2 port 22: Operation not permitted`.
No post-fix restart counts, endpoint names, guest probe preflight or pacing
improvement are claimed. Rebuild with these uncommitted changes explicitly
transferred (dev_remote sends committed HEAD only); verify about 20 fresh
boots with varied ordinary launch timing, retaining complete results logs
and counting RESTART PS Cloud Daemon both overall and after title launch.
Require at most two restarts per boot and after launch, and a surviving
daemon through idle/title operation. Run pacing acceptance without detailed
observers. Pre-fix clean boots already passed; one passing boot is insufficient.

Beads show/claim remain blocked by the shared Dolt LOCK permission error.
No commit, push, merge, bead close or protected-path edits were performed.
