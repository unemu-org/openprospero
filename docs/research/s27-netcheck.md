# S27.6 — first-boot network environment check

2026-10-29 · `op-hdt.8` · `s27/netcheck`, from `main` `6969bec`.

**Initial investigation (committed in `61f5998`):** the strongest supported blocker is an exited IPv4 NetCtl worker,
followed by setup waiting for asynchronous Disconnect completion. Its immediate
IPMI request succeeds. A separate Ethernet driver query fails with `ENXIO`.
There is no sourced one-line “no link” fix. No production behavior is changed;
home-screen progress and live managed cancellation at this page remain unproved.

**Implementation amendment, 2026-10-29:** the supervisor selected a faithful
cable-less console. The implementation below adds a real, isolated Ethernet
ifnet and the reached Orbis enumeration, event and link-query ABI. The original
investigation above describes the baseline, before this change. Acceptance
results for the implementation are recorded below. A subsequent net3/DNS
amendment records the remaining Disconnect investigation; the earlier handoff
limit is historical.

## Evidence boundaries

`VM` identifies observations in OpenProspero, not retail kernel behavior.
`READ` identifies inspection of the owner's decrypted 11.00 **userspace** or
the named FreeBSD source. `INFERRED` identifies conclusions from those
sources. No console or external network was contacted; the retail Sony
kernel was not read. Original files, listings and VM captures stay outside
the repository. Source addresses below are module-relative virtual addresses.

The supplied, read-only captures are
`/Volumes/Dane/orbkit-dev/private/s27-net-r2/runs/net2` and
`/Volumes/Dane/orbkit-dev/private/s27-net-r1/runs/net1`.
The first supplies the timestamps and counts below. Its `trace.txt` clock
and `pad-script.txt` clock have different origins; use the script's joined
`trace_ms` values in `pad-ipmi-summary.json`, not a subtraction of unlike
uptime samples. The related setup and VNET evidence is in
[s27-setup.md](s27-setup.md), [t2-vnet.md](t2-vnet.md),
[t2-net-init.md](t2-net-init.md) and [t2-diag-r40.md](t2-diag-r40.md).

Userspace source root: `~/ps4-abi-store/ps4/firmware/11.00`.

| Key | Image | SHA-256 |
|---|---|---|
| N | `system/common/lib/libSceNet.sprx` | `43f8e3411acdcf5fe21f51aa770586a05e76471c9fc8200dd4422017e110a8ae` |
| C | `system/common/lib/libSceNetCtl.sprx` | `8b918e5049a5b54eb82c7a170b94dc64956021de0f8b582944b3a3c360756c3a` |
| I | `system/common/lib/libSceIpmi.sprx` | `e822682e289111cf87e903042cfb8b27cf94b0fa61cdd3867c6d4d3be4f9f743` |
| U | `system_ex/app/NPXS20001/eboot.bin` | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |
| A | `system_ex/app/NPXS20001/psm/Application/app.exe.sprx` | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |
| S | `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |

Imports were joined through Sony dynamic symbols and PLT relocations using
`tests/orbis/dynlib_oracle.py:Image`, with names from the pinned OrbAtlas
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f` known-names data. Managed MethodDef
names were joined to AOT bodies by the method-address table, using the same
method as S27 setup. The embedded IL bodies for these methods are empty;
they are **not** evidence of empty native implementations.

## What the existing run establishes

**VM:** `setup.txt` lists only the Sony VNET's `lo0`, configured UP with
IPv4/IPv6 loopback. There is no Ethernet/WLAN interface. A VNET namespace
does not supply a Sony network device or implement its driver controls.
The supplied net2 **host** interface listing does contain `vtnet0`; the
loopback-only observation applies to the **Sony jail**, not the whole VM.
The worker's offline runs remove that host NIC as well. This is a material
environment difference when comparing their unsuccessful UI reproduction.

| Trace time (ms) | Observed boundary | Result |
|---|---|---|
| 25617–25618 | ShellCore `netcontrol(-1, 0x20000012, ..., 160)` four times; `0x20000025`, 32 bytes, once | `ENOSYS` |
| 25631, 25638 | ShellCore `socketex(name, AF_INET, 12, 241)` | `EPROTONOSUPPORT` |
| 25635 | ShellCore ioctl `0x80206919` | `EADDRNOTAVAIL` |
| 25638, 27377 | ShellCore syscall 125 (`netgetiflist`) | `ENOSYS`; the old generic observer has no argument decoder for this slot |
| 26644–686503 | ShellCore `netcontrol(-1, 0x10000028, ..., 64)` | 644 `ENOSYS` returns, starting long before the network page |
| 27378 | ShellCore `bind(fd, ..., 16)` | `EACCES`; address/port absent from this capture |
| 88635 | ShellUI `netcontrol(-1, 0x20000025, ..., 32)` | `ENOSYS` |
| 101010–101157 | ShellUI `socketex(name, AF_INET, 12, 0)` five times | `EPROTOTYPE` |
| 177863 | ShellCore `socketex(name, AF_INET, 12, 0)` | `EPROTOTYPE` |
| **210342** | **ShellUI ioctl `0xc028697b`, fd 61** | **`ENXIO`**, immediately after the 210-second Next press |

The 125 register layout must come from its userspace wrapper, not from the
printed zero `argN` fields. Likewise, lack of a failure line for an ioctl
does not prove a particular successful output. Ordinary successful socket,
ioctl and wait admissions were not comprehensively recorded by this observer.

**VM:** the original terminal reports loading
`id_first_easy_settings_checking_network_env`. All 17 scripted state changes
succeeded. Raw sample records include the later Circle/Cross transitions in
`ScePsP:InputCtrl`; that proves delivery to the native reader, not to the
managed page. ShellUI main continues submitting successful service requests
after Next, including at about 360 and 470 seconds. A final `sceevf` sleep
alone is not evidence that this thread is stuck inside a network request.
Its final userspace stack capture failed (`gcore: short write`); the scheduled
thread fallback timed out. Do not assign it a network userspace stack.

The IPMI summary has complete aggregate tails but explicitly sets
`absence_claims_supported=false`: detailed syscall admissions hit their 4096
budget and unrelated service names are collapsed into `other`. Its 31 pending
calls and 53 pending requests are not a list of 84 stuck network operations.

## Earlier blocker: the IPv4 NetCtl worker exits

**READ + VM:** the important failing socket is the **type 12, protocol 241
event-callback socket**, not a TCP connection or a DHCP data socket.

* S+0x2da78b..+0x2da7ab creates `SceNetCtlInet`, entry S+0x2dea60.
  The entry initializes its state, then registers network callbacks for
  interface selectors -1, 1 and 4 at +0x2dea9b, +0x2deab8 and +0x2dead8.
* Each negative registration branches to **S+0x2deba4**, where the thread
  calls its exit wrapper and returns. This occurs before its state-machine
  loop and its EVF processing. The IPv6 worker is separate.
* `sceNetEventCallbackCreate`, N+0x1840, calls N+0x5430 at +0x189b.
  That helper calls N+0x56b0 at +0x551e. Its first registration creates
  `socketex(name, AF_INET, 12, 241)` at **N+0x5707**. A negative result at
  +0x5710 is returned immediately. The named socket is not an ordinary UDP
  descriptor and cannot faithfully be replaced by one just to pass creation.
* net2 records two such failures at 25631 and 25638 ms. Its process/thread
  inventories contain **`SceNetCtlInet6` but no `SceNetCtlInet`**. The other
  callback consumer at S+0x2d37a0 is `SceNetApctl`; it has the same failure
  prerequisite, not the IPv4 worker under a different name.

**VM:** Next is followed by two successfully completed requests to the
NetCtl dispatcher TID 100346:

| Time (ms) | Method | Server finish |
|---|---|---|
| 211168 → 211171 | `0x20014`, 32-byte envelope | transport error 0, method result 0 |
| 211186 → 211189 | **`0x2000d` Disconnect**, 24-byte envelope | transport error 0, method result 0 |

**READ:** C+0x3740 `sceNetCtlDisconnectIpcInt` calls C+0x770; its marshaller
selects method `0x2000d` at +0x784. C+0x3280 GetState uses C+0x360, method
`0x20004`; its 7751 requests/finishes all have zero method status in net2.
That status is **not** the returned network state scalar. C+0x3bb0
SetErrorNotificationEnabled uses C+0xbb0, method `0x20014` at +0xbf1.

**INFERRED:** setup is waiting for the **asynchronous disconnect completion**,
after the immediate request has returned. The IPv4 worker's callback-creation
failure removes the normal producer of that completion. This explains why
there need not be a pending synchronous IPMI call or blocked UI syscall at
the final snapshot. The trace and source establish a much earlier defect
than link-state handling. They do not establish a working DHCP, route socket
or external connection attempt during this page.

The remaining callback contract is already visible in READ form: after
successful socket creation, N+0x5718..+0x5730 passes an eight-byte registration
to `netcontrol(..., 0x20000003, ..., 8)`; the callback dispatcher uses
`0x10000002` and `0x20000005`, each with a 32-byte block. The full event
record, readiness, cancellation and lifecycle semantics are not established
by a creation failure. A synthetic successful socket alone would move the
failure to these operations. None is implemented as success here.

There is also an enumeration dependency after that first registration:
N+0x54fc calls N+0x5c80 for an explicit interface. That helper obtains an
interface record through N+0x5cf0/`sceNetGetIfList`; it requires a count of
exactly one at +0x5cbb and otherwise returns `0x804101a4`. Thus implementing
125 as “success, zero interfaces” would still not satisfy the original
worker's later registrations for interfaces 1 and 4. Interface enumeration,
name mapping and event registration must describe the same backend.

## The reached ioctl is driver-specific

**READ:** U+0x3aa800 is the native `NetConfigEtherGetLinkMode` bridge.
U+0x3aa820 initializes a local mode to zero; +0x3aa827 calls
`sceNetConfigEtherGetLinkMode`; +0x3aa82c copies the local mode to the managed
output and returns the library status.

N+0x23780 is `sceNetConfigEtherGetLinkMode`. It passes selector
**`0x40200001`**, an output pointer and length **4** to N+0x237e0 at +0x237aa.
That helper gets the interface name through N+0xc00, opens a temporary IPv4
datagram socket, and constructs a **40-byte `ifdrv`**:

| Offset | Width | Meaning established by the caller |
|---|---|---|
| 0 | 16 | Interface name; copied with limit 15 |
| 16 | 8 | Sign-extended driver selector |
| 24 | 8 | Payload length |
| 32 | 8 | Userspace payload pointer |

At N+0x23879..+0x23897, selector bit `0x20000000` chooses the outer ioctl
direction. This getter produces **`0xc028697b`**. N+0x23210 implements a
similar driver-control helper for a different family; recognizing the outer
command alone must not conflate its selectors with Ethernet controls.

**READ:** pinned FreeBSD `sys/sys/sockio.h` defines command 123 as
`SIOCGDRVSPEC`. Standard `SIOCGIFMEDIA` is command **56**, not 123.
`sys/net/if.c:ifioctl` performs an interface lookup before driver dispatch;
a missing named interface produces `ENXIO`. OpenProspero's ordinary ioctl
fallback currently reaches that native path. Thus the observed error is
consistent with an absent Sony-named interface, not a DHCP timeout or a
pending routing read. No decoded driver payload was present in net2.

**READ:** N+0xc00 delegates `sceNetGetIfName` to N+0x5af0, which bounds the
index and reads its name table at N+0x38000. The relevant mappings are
**0 → `lo0`, 1 → `eth0`, 4 → `wlan0`**. Interface 1 in the managed Ethernet
task therefore means `eth0`, not FreeBSD's loopback index or a request to
choose any available interface. Returning loopback for the Ethernet selector
would misrepresent the required network state.

## Managed completion and cancellation paths

**READ:** A MethodDef 26925,
`PageEasySettingCheckingNetworkEnv.OnPageActivated`, is A+0x3ac330.
It checks manager/data gates before starting work. The related manager's
`StartEasySettingFirst` is A+0x3a9dc0 and `StartLinkMode` is A+0x3aa440.
The latter allocates an asynchronous frame task. Its callback is
`CallGetLinkModeTaskEventHandler`, A+0x3aa520. Network work is not intrinsically
a blocking call on the page thread.

`NetworkEthernetCheckTask.Update`, A+0x3ac9b0, asks for interface **1**,
checks a nonnegative result, then tests **bit 0** of the returned mode at
+0x3ac9f7. A negative result or a clear bit leaves the task incomplete.
Its constructor uses a seven-second timeout; `StartWithTimeoutTimer` starts
the timer, whereas a plain base-task start must not be assumed to do so.
`NetworkEasySettingManager.StartLinkMode` uses the latter virtual start.
Consequently, returning zero mode is not by itself proof of a route to
“set up later”: the inspected task's ordinary completion predicate requires
a link. A fabricated successful zero output would need an end-to-end test
and an explicit backend policy even if it changed the earlier page gates.

`OnPressCancel` is A+0x3ac520. It checks the triggering widget and the page's
byte at +0x38, calls the manager stop path, then latches +0x38. `OnBackButtonPress`
is A+0x3ac5a0; it likewise calls stop only before that latch is set and marks
the event handled. `StopEasySetting`, A+0x3a9f00, records cancellation in
manager +0x51 and branches on its state at +0x54; several states wait for
an outstanding completion before navigating. A latched Cancel with an
unfinished operation can therefore ignore later presses while the main loop
continues running. Whether that is the live state requires the native probes;
it must not be inferred solely from a static page image.

The managed `EasySettingStatus` constants identify state **1** as
`STATUS_LINK_MODE_DISCONN`, **2** as `STATUS_LINK_MODE_DISCONN_FOR_END`,
and **3** as `STATUS_LINK_MODE_GETTING`. These values come from A's Constant
metadata, not from naming nearby native code. `StartEasySettingFirst` sets
state 1 at A+0x3a9ece after a successful disconnect submission.
`StopEasySetting` sets its cancellation byte first and, when state is 1,
returns without starting another operation (A+0x3a9f90..+0x3a9f9e).
`DisconnResultCallbackHandler`, A+0x3aa180, tests that cancellation byte
before proceeding with the normal next stage. This is the concrete sourced
mechanism by which both forward navigation and cancellation can depend on
the same missing asynchronous completion. The live state still needs the
network-page observation specified below.

## Architecture amendment proposal

For chapter 07, after supervisor review: “The isolated Sony VNET initially
contains only loopback. First-boot network setup additionally reaches Sony
driver-specific interface controls; the Ethernet link getter uses
`SIOCGDRVSPEC` with a nested four-byte mode output. Native interface absence
and a present interface with no carrier are distinct results. VNET isolation
does not establish either Sony interface enumeration or link-state ABI
compatibility. Keep service policy and setup navigation in original userspace.”

The worker does not edit architecture/ADR files, close the bead or commit.
`bd prime`, `bd show op-hdt.8` and `bd update op-hdt.8 --claim` were attempted;
the shared Dolt store could not open its `LOCK` outside the writable worktree.

## Additional offline VM observations and limitations

Artifacts are under `/private/tmp/s27-netcheck/observe/runs/`:

* `baseline` failed before launching Sony userspace: the older temporary
  `orbis.ko` lacked CTF needed by the observer's `struct ipmi_request` access.
  This run supplies no behavioral evidence.
* `baseline-ctf` used the supervisor's exact `6969bec` module, SHA-256
  `a0cc1a6b24c5db85ff60ed9e3b08998b4675dd96bbd42f4169546123c3ebb25d`.
  Its extra native point mistakenly requested an unresolved image kind, so
  native observation was explicitly refused. Do not use it to infer absent
  managed callbacks. The general syscall observer continued.
* `native` corrected that point set and reused the prepared private boot
  overlay. **S24 result `ok`; native worker status 0, phase complete;
  34 probes registered; ready/end present.** The original pad edges all
  reached the native input reader. The early managed getter returned a
  connected type-1 controller; 480 getter admissions and returns were counted.
  However, its page stayed at `display_logo` after database recovery. None
  of the network-page probes fired. Its sampled output was black, and the
  backend reported draw faults. This is **not a reproduction of the supplied
  network-page run**, and does not settle whether the later Back/Cross edges
  reached that page's managed handlers. No recovery/graphics workaround was
  introduced to force a different path.
* `delayed` caught a missing DTrace associative-array declaration in the
  newly bounded diagnostic variant before Sony startup; it supplied no UI
  evidence. The declaration was corrected.
* **`delayed-fixed`: S24 `ok`, native worker status 0/complete, 34 registered,
  ready/end present, empty diagnostics and saturation.** This executes the
  final saved tracer, including its shared per-thread native scratch and
  detail cap. It uses PS at 200/220/240 seconds, Cross at 280/320, Circle at
  380 and Cross at 400, with a 440-second window. All scripted changes
  succeed, but the UI again stays on `display_logo`; no network-page points
  fire. The managed getter has 648 admissions/returns, with one neutral
  connected type-1 state exported for slot 0. Later input is visible at
  the native input gates, not demonstrated in this managed getter. Delaying
  the input therefore does not reproduce the supplied setup path.

  The targeted EVF capture strengthens the worker diagnosis: `SceNetCtlInet`
  records one successful set (544), pattern **2**, before 0 → after 2, at
  26353 ms, and **no wait admissions/returns**. `SceNetCtlInet6` has **4700**
  wait admissions and **4699** timeout returns. The failing type-12 socket
  is again attributed directly to `SceNetCtlInet` and `SceNetApctl`, one
  `EPROTONOSUPPORT` each. No DHCP or original network-page behavior is
  inferred from this startup-only evidence.

The `native` run nevertheless establishes the startup dependency directly:
`net-result` attributes one type-12 socket failure with errno **43** to
**`SceNetCtlInet`**, and another to **`SceNetApctl`**. Their corresponding
`net-return` records complete immediately, rather than remaining pending.
`SceNetBweVsh` accounts for the repeated `0x10000028` failures. Ordinary
loopback configuration succeeds: `0xc0206911`, `0x80206910`, `0x8080691a`
and `0x8040691a` each have a zero-errno return. This further distinguishes
the missing Sony callback socket from VNET configuration failure.

The worker's new runs used the offline QEMU launcher with `-nic none`, private boot/disk
overlays and snapshot-mode retail storage. The supplied run directories and
original storage inputs were read only. QEMU processes exited after export.

## Smallest faithful next implementation

Restore the **network event-callback boundary used by the original IPv4
worker**, then retest its real disconnected-state transition. This does not
require an external NIC, DHCP server or internet access. It does require
establishing the Sony type-12/protocol-241 socket's event registration,
delivery/readiness and teardown behavior, including the reached `netcontrol`
operations above. The source presently establishes the caller's required
sequence, not complete kernel-side event semantics.

Returning zero for `SIOCGDRVSPEC` alone neither revives the exited worker nor
produces its disconnect notification. Returning successful Disconnect replies
in the kernel would replace service policy that is already executing and
replying successfully. Mapping the event socket to UDP would admit the wrong
protocol and merely expose the next unsupported control. None is a faithful
fix supported by this evidence, so no such implementation is included.

Before changing behavior, the next successful network-page capture should
show `net-page` and `net-start`, the manager state at `net-stop`, and whether
the disconnect callback follows. A later Circle/Cross with a `managed-result`
button change followed by `net-back`/`net-cancel` establishes managed delivery;
a latched page without completion supports the asynchronous cancellation
explanation. A main thread continuously inside one measured syscall would
instead require revising it. This distinction remains explicit here.

## Repeatable S24 diagnostic command

The authored [s27_netcheck.py](../../tests/experiments/s27_netcheck.py) experiment
wraps the existing S24 driver in its own Python process. It adds named NetCtl
IPMI aggregation, selected network syscall return/latency records and 14
fingerprinted app points to the existing 20 pad probes. It preserves the
normal native worker's fingerprint, bounds, exact-jail and record-budget
checks. The standard driver is unchanged. The added syscall detail is bounded
to 64 records per CPU/process/function/selector; aggregate counts are uncapped.
The new points were enabled in the last run, but their network-page paths
were not exercised there. Keep that validation limit when using the tool.

Use the same fresh first-boot image and storage inputs as the working net2
baseline. `QEMU` below is the private isolated launcher: it preserves the baseline VM's
existing host NIC/PCI slot but replaces its user-network backend with a
single-port QEMU hub. The hub has no host socket, forwarding or external
connection. The Sony VNET receives only its owned cable-less `eth0`; no NIC
is added to the implementation. An offline launcher using `-nic none` is
also supported, but changes the baseline host PCI topology. The replacement
Orbis module below is the worker build, including CTF for the S24 observer.

```sh
MAKEOBJDIRPREFIX=/private/tmp/s27-netcheck-verify/obj \
QEMU=/private/tmp/s27-netcheck-impl/qemu-isolated.py SMP=8 MEM=4G \
python3.14 tests/experiments/s27_netcheck.py --private-lock \
  --out /private/tmp/s27-netcheck-verify run --label netcheck \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/s27-netcheck-impl/module/orbis.ko \
  --pad-module /Volumes/Dane/orbkit-dev/obj/s27main-6969bec/s24_pad_test.ko \
  --pad-native-trace --evf-name SceNetCtlInet --evf-name SceNetCtlInet6 \
  --opgpu-draws \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --opgpu-frames /private/tmp/s27-netcheck-verify/frames \
  --opgpu-frame-interval-ms 2000 --wait 600 \
  --pad-script '60:attach,130:press:ps,132:release:ps,170:press:cross,171:release:cross,210:press:cross,211:release:cross,320:press:cross,321:release:cross,380:press:cross,381:release:cross,440:press:cross,441:release:cross,500:press:cross,501:release:cross'
```

Require the same scene transition as net2 before interpreting cancellation.
Inspect `net-result`, NetCtl method aggregates, named EVF records and
`pad-native-summary.json`. An `ok` driver result alone does not establish
navigation. After a faithful callback implementation, require the IPv4 worker
to survive, its disconnect completion to reach the client, and the original
page to take its error/skip/back path; reaching home remains the final visual
acceptance test, not an inferred consequence of syscall success.

Validation of the saved experiment: Python compilation and CLI help pass;
S24 fragment generation and combined pointer-type lint pass; all 14 added
points are present in the manifest/template and fit the registrar name bound.
The exact final variant runs successfully in `delayed-fixed`, including guest
DTrace compilation; its network-page points remain unexercised. **59 focused
host tests pass** (`test_pad_native_trace`, `test_pad_trace`,
`test_syscore_trace`, `test_s24_nodraw`). Research links and whitespace checks
pass. No production kernel code or contracts changed. Beads updates remain
blocked as described above; the supervisor can append these findings to
`op-hdt.8` after handoff.

## Cable-less implementation amendment — 2026-10-29

The supervisor's selected hardware policy is one wired interface with no cable,
no carrier and no host networking. This supplies the device that a cable-less
console still has; it does not make absence of every network device look like
successful initialization. The original findings above remain the baseline.

### Additional 11.00 caller readings

All addresses use the image keys and fingerprints above. These are authored
layout descriptions, not copied source or listings. A userspace caller can
establish widths and offsets without establishing the retail kernel's complete
semantics; those gaps are explicitly **ASSUMED** in `contracts/orbis/types.toml`.

| Boundary | READ layout and use |
|---|---|
| `125` | N+90e0 passes buffer, signed capacity and zero third argument. N+f469 calls with NULL/zero to obtain the count. N+5d54 supplies capacity ten and allocates 4800 bytes; N+5dc0 advances rows by 480 bytes. N+5db7 compares the first 16 bytes to the interface-name table. N+5cc0 returns the 32-bit word at row+32 as the native index. |
| Interface names | N+5af0 indexes a static name table, with public selector 1 naming `eth0` and 4 naming `wlan0`. N+5df3 returns count one for the matching row. The backend gives the ifnet its actual name `eth0`, so ordinary FreeBSD interface ioctls use the same namespace without an alias to host `vtnet0` or jail `lo0`. |
| Other row fields | N+f533 formats row+80 as a MAC address; +f541 consumes index+32; +f557 switches on the 32-bit word at +76. N+f5cd refers to flags+72. N+f66e and +f6a7 format address and mask within two 16-byte IPv4 slots beginning at +40, with mask at slot+12; the broadcast formatting uses slot+4. The remaining row extent is not interpreted. The table indexed at N+f568 names kind 1 Ethernet. Native flag values, first-address selection and zero/empty slots remain **ASSUMED**. S+2ddd5e consumes a 32-bit word at row+88; the backend supplies the native MTU there, with its meaning marked **ASSUMED**. |
| Missing Wi-Fi | N+54ff calls the interface lookup helper. A negative lookup goes directly to +5527, which links the callback object and returns success, leaving its native-index field at -2. It does **not** take +5574's socket/registration failure path. This corrects the earlier suggestion that every public callback selector requires a present row: only a present interface's lookup must yield exactly one. Thus the wired-only implementation does not invent a WLAN interface to keep S+2dead8 alive. |
| Event socket | N+56f5..5707 passes domain 2, type 12, protocol 241. N+a840 registers its descriptor with `EVFILT_READ`, `EV_ADD`, and the callback object as `udata`; +a940 waits for a single native 32-byte kevent. |
| `0x20000003` | N+5718..5730 submits 8 bytes, descriptor at +0 and a 32-bit word at +4. First registration writes zero there; a later update writes one. The syscall's first argument is the enumerated native interface index, or -1 for the global callback, not the socket descriptor. |
| `0x10000002` | N+55ee..561b clears a 32-byte block except its first eight bytes, copied from the registration pair. It consumes a 64-bit event mask at +16 and saves a 32-bit error at +24 before invoking the callback. |
| `0x20000005` | N+5652..5687 clears the block, restores the descriptor pair, places the callback's 64-bit return at +16 and writes zero at +24. S+2dbb27..2dbb34 returns a subset of the incoming mask. Retention/coalescing semantics are **ASSUMED**, consistent with that consumer. |
| Event bits | S+2dba02 recognizes the low nibble for the wired selector and re-queries Ethernet link mode, testing bit 0. S+2dbbbb/+2dbbc7 distinguish the address-result group `0x20000000`/`0x40000000`; +2dbc10 handles the error group. Precise individual link/admin bits and mapping address add/delete to those result bits are **ASSUMED**, not measurements of retail event production. No DHCP-complete or error event is fabricated. |
| `0x20000012` | N+4f20 forwards 160 bytes. S+609227..6093ae zeroes the entire block for each of four policies. The word at +4 is `0x100`; +8 selects 16, 17, 1 or 0. Policy 16 sets words +36/+100 to `0x10000`/`0x40000`; policy 17 sets 16-bit values +42/+106 to 30; policy 1 sets both +36/+100 to `0x40000000`; policy 0 leaves both zero. This is `sceNetBandwidthControlSetPolicy`, not a no-link query. Only these complete shapes are admitted. |
| `0x20000025` | N+4f80 forwards 32 bytes for `sceNetBandwidthControlSetDefaultParam`. S+6093b3..6093e8 supplies 32-bit words 16 and 4 at +0/+4 and zero elsewhere. Other shapes fail. |
| `0x10000028` | N+5080 only permits public selector -1 and forwards 64 bytes. S+2d4df5 presets selector `0xffff00` in the first word, clears the rest, then +2d4e12/+2d4e24 consume 64-bit totals at +16/+24. RX/TX ordering and attribution of this class mask to the sole wired interface remain **ASSUMED**. The implementation reads the actual ifnet byte counters; it does not return an opaque all-zero success buffer. |
| Ethernet mode | N+23780 requests selector `0x40200001` with a four-byte result. N+237e0 constructs a 40-byte driver envelope: name[16], 64-bit selector+16, 64-bit length+24, user pointer+32. The getter issues `0xc028697b`. S+2dba33..2dba3b and the managed Ethernet task test result bit 0 as carrier. No speed or duplex encoding is claimed. |

### FreeBSD mechanism and scope

`kernel/sys/compat/sce/sce_netif.c` creates an Ethernet ifnet using `if_alloc`,
`ether_gen_addr` and `ether_ifattach`, inside the Orbis caller's VNET. Creation
is lazy and serialized by a VNET-local sleep lock. Prison0/default-VNET calls
are refused; a pre-existing unrelated `eth0` produces `EEXIST`. The one owned
ifnet is published under the VNET mutex and remains until VNET or module
teardown. No physical interface is moved, and no epair peer, bridge, netgraph
path, external address, default route or DHCP process is installed. Native
loopback and jail routing behavior remain FreeBSD's mechanisms.

The interface starts administratively down with `LINK_STATE_DOWN`. Ordinary
FreeBSD flag, address, MTU and multicast handling goes through `ifioctl` and
`ether_ioctl`. Bringing it administratively up does not supply carrier.
Transmission frees the mbuf and returns `ENETDOWN`; it cannot forward bytes to
a host endpoint. The narrowly supported driver getter copies bit 0 from actual
`if_getlinkstate`. A native media query describes Ethernet auto-selection with
no active medium. Other driver selectors remain errors.

Syscall 125 counts or copies exactly the owned wired row, excluding loopback
and unrelated interfaces. It returns the actual native index, flags, MAC and
first configured IPv4 address/mask/broadcast. In the intended cable-less state
there is no IPv4 address. Flags other than zero, invalid capacities and bad
user pointers fail without copying a fictitious list. Public selector-to-name
mapping remains libSceNet's sourced mapping; native ioctls see a real `eth0`.

The event ABI is an Orbis-only FreeBSD `protosw` for AF_INET/type 12/protocol
241. Its attach hook rejects native FreeBSD personalities and validates the
requested protocol, including the zero wildcard passed by `pffindproto`.
Orbis `(AF_INET, 12, 0)` retains its measured `EPROTOTYPE`. `socreate`, native
socket buffers, `socketops`, poll/kevent knotes and the ordinary descriptor
table provide readiness and lifetime. The socket has no IPv4 PCB and cannot
bind, connect, send or receive packets. Unsourced data-plane calls return
`EOPNOTSUPP`. No host UDP listener or custom polling thread is used.

An initial attempt used a private Unix datagram socket as a readiness adapter.
The guest rejected that implementation: FreeBSD 15's Unix datagrams use
`PR_SOCKBUF` private receive queues, so appending to the generic buffer did
not satisfy readiness. It was replaced by the explicit event `protosw` using
the generic FreeBSD socket-buffer implementation. That failed adapter run is
not acceptance evidence for the final event implementation.

FreeBSD `ifnet_link_event`, `ifnet_event` and IPv4 `ifaddr_event_ext` hooks
coalesce actual changes into each registered callback. A one-byte internal
socket-buffer record makes `EVFILT_READ` ready; it is not a Sony packet layout
and is never delivered as application data. Allocation failure signals the
socket's read error rather than silently stranding a pending event. Querying
copies the pending mask; acknowledgement retains only delivered bits returned
by the callback. A per-socket `sx` serializes registration, query copyout and
acknowledgement across duplicate/forked descriptors. Only successful copyout
establishes a **nonempty** outstanding snapshot; subsequent queries repeat that
immutable snapshot until acknowledgement. Empty queries remain polls: original
libSceNet skips their acknowledgement (N+5620..5627). Pinning an empty snapshot
was a regression in `72ce984`, corrected in the follow-up below. An acknowledgement
without a successful nonempty query is rejected. Events arriving during copyout or
between query and acknowledgement survive in a separate mask, including another
arrival of the same bit. A failed copyout cannot enlarge the mask an older
acknowledgement may consume. These transaction rules are **ASSUMED** behavior
for concurrent callers, not a measured retail guarantee. Same-index registration
is idempotent and preserves the transaction; changing a registered socket's index
returns `EINVAL`, preserving the separate wired/global namespaces.
There is no unsolicited initial completion or synthetic
Disconnect response. Unknown controls still return `ENOSYS`; unrecognized
bandwidth/driver shapes return an explicit error.

The socket destructor removes its callback under the VNET mutex and destroys
its control lock. Native close/dup/fork and kqueue teardown own descriptor
references. The callback allocation is socket OSD owned by a registered Khelp
helper. Its class mask is zero: unrelated sockets allocate no Orbis OSD and
hold no Orbis reference. Only successful Orbis callback attach installs OSD
and acquires the helper reference; allocation failures unwind without a count.
The destructor deliberately neither frees that allocation nor drops the count.
FreeBSD `sodealloc()` invokes `khelp_destroy_osd()` **after** `sofree()` has
finished its last cached `protosw` access. Native Khelp cleanup frees the OSD
and drops the helper reference. Thus both `MOD_QUIESCE` and forced
`MOD_UNLOAD` refuse with `EBUSY` while a callback can still reach module code,
including the destructor's return and the remaining `sofree()` protocol reads.
Helper deregistration takes the native helper-list write lock, draining any
completion still returning through the helper framework before its zone is
removed. Protocol/interface publication alone no longer pins an idle module.

Each VNET has an ioctl admission gate, active-entry count and drain CV under
its existing mutex. The count covers the complete driver body, including
nested faultable `copyout`. Detach closes admission (`ENXIO` for later entries),
detaches the Ethernet interface, replaces its dispatch with native `if_dead`
functions, waits for network epochs and drains admitted ioctls. It then waits
for native ifnet references to return to the driver's sole owner reference.
Those references cover `ifioctl`'s dispatch window **and its return tail**, which
the driver entry count alone cannot cover. Softc, mutex and CV remain alive
through that wait. VNET shutdown's abbreviated `if_detach` skips `if_dead`, so
the driver applies it explicitly there too. Interface storage is freed only
after these drains. Unload deregisters/drains event handlers, unregisters the
protocol, removes the idle helper and runs the VNET interface teardown.

There is a separate conservative **bounded dispatch grace**: after protocol
unregistration, unload waits one second before releasing protocol/module
storage. FreeBSD `pffindproto()` does not provide a dispatch rundown for a
native caller that fetched the pointer before unregistration; rejected native
attaches have no callback OSD. This delay is a bounded scheduling assumption,
not an epoch proof for an arbitrarily suspended native `socket()` caller.
The exact socket final-use completion and driver reference drain above do not
rely on that delay. The boot-long refusal policy was rejected because it broke
the existing idle-unload, absent-personality and late-load-fail-closed gate.
No registry of interface pointers keyed by host PID is introduced.

Bandwidth setters retain only the exact reached settings under the VNET
mutex. Applying a shaper to a device with no carrier/data plane is outside this
change; storage-only behavior is **ASSUMED**. The getter reads that device's
native counters. All provisional values and unsupported extents are recorded
in the contracts rather than presented as console measurements.

Primary FreeBSD readings at `03d26200a599`: `sys/net/if.c` (`if_up`,
`if_down`, flag ioctls and link notification), `if_ethersubr.c`
(`ether_ifattach`/`ether_ioctl`), `if_var.h`, `netinet/in.c` (address hooks),
`kern/uipc_domain.c` (`protosw_register` and default unsupported operations),
`kern/uipc_socket.c` (`socreate`, destructor, generic readiness),
`kern/uipc_syscalls.c` (descriptor creation), `kern/uipc_usrreq.c`
(Unix private buffers), `sys/socketvar.h`, and `net/vnet.h` (VNET lifecycle).
These are read-only upstream sources; no pinned source or patch was changed.

### 2026-10-29 review corrections (#1, #2, #3, #5, #6)

The original correction used a sticky publication pin. That policy is
superseded by the lifetime synchronization above (2026-10-29 follow-up):
Khelp OSD completion covers `sofree`'s final protocol reads; native ifnet
references supplement the driver entry gate. A bare `NET_EPOCH_CALL` from the
socket destructor would not suffice: the pinned `sofree` does not execute in
`NET_EPOCH`. No epoch wrapper or change to FreeBSD source is required for the
Khelp completion. The remaining native protocol lookup window has the explicit
bounded dispatch grace described above, rather than a claim of full rundown.

Review fixes **#3/#5/#6 remain**: protocol zero is rejected before interface or
socket allocation; registration cannot change a socket's wired/global index;
query/acknowledgement retains one immutable successfully delivered nonempty snapshot
across duplicates and copyout faults. New arrivals, including the same bit,
survive acknowledgement. Findings #4 (prison0 VNET reassignment) and #7 (VNET
identity versus exact-jail admission) remain supervisor-owned P4 isolation
follow-ups.

Host regressions execute production socket attach/destruction and admission,
production module event handling, and the production ioctl gate and VNET
teardown. A real pthread sleep lock still exercises callback transactions.
The new driver test blocks the ioctl body, closes detach admission, rejects a
second entry, then holds the native reference after the driver count reaches
zero: teardown must wait for that return tail too. These are controlled kernel
service doubles, not proof of native VM behavior.

Guest `netcheck.c` retains all #3/#5/#6 regressions. Its optional lifetime mode
creates a callback and execs the authored native helper while retaining the
descriptor. The terminal `modules` group first unloads `systrace_orbis`, so
neither a Sony process nor a dependent KLD can mask the callback guard. The
native helper checks normal and forced `EBUSY`, including after closing the
original descriptor while a duplicate remains; native driver ioctls alternate
valid and faulting nested outputs. It closes the last descriptor and exits.
The existing Sony-spin refusal test then runs. A terminal **idle-unload
success** mode races native ioctls until detach returns `ENXIO`, requires actual
`kldunload` success, and verifies `eth0` disappeared from the persistent VNET.
The absent-module Sony exec and late-load refusal checks remain. The modules
group depends on netcheck so `--only modules` also creates and exercises the
interface first. This guest race is not a deterministic blocked-page-fault
test; the host gate test supplies the controlled sleeping-body case.

Follow-up validation in this sandbox:

- 76 host tests pass: `test_netcheck*.py` (16), `test_sce_preload.py` (1),
  `test_selection.py` (9), `test_run.py` (38), `test_net_init.py` (5) and
  `test_vnet.py` (7). Contract validation passes: 365 syscalls / 43 structs.
  `git diff --check` passes.
- All three network guest images cross-compile and link with pinned LLVM.
  `sce_netif.c` compiles with the pinned FreeBSD/generated OPENPROSPERO headers
  and kernel `-Werror` flags. Outputs are under `/private/tmp`.
- `tools/check.sh orbis --only netcheck --only modules` was attempted and exited
  **3**: `check: could not take /Users/mikolajmikolajczyk/src/orbkit-dev/obj/image.lock`.
  The sandbox cannot acquire the shared build/image lock; no guest run or full
  gate pass is claimed. No lock was removed and no shared build was modified.
- Beads `bd prime`/`bd search S27` cannot open the shared Dolt LOCK in this
  sandbox (`operation not permitted`); no task status update or closure.

Primary final-use evidence, read-only at FreeBSD `03d26200a599`:
`sys/kern/uipc_socket.c:sofree/sodealloc`,
`sys/kern/kern_khelp.c:khelp_destroy_osd/khelp_remove_osd/khelp_deregister_helper`,
`sys/net/if.c:ifioctl/if_detach_internal/if_free`, and
`sys/net/if_dead.c:if_dead`. Khelp is standard kernel infrastructure; this adds
no separate module, process, protocol or upstream patch. No architecture/ADR,
FreeBSD source, pin or patch file was edited. No commit.

### Proposed architecture amendments (supervisor applies)

Chapter 07, after the Sony VNET amendment:

> The cable-less Orbis console owns one Ethernet ifnet, `eth0`, created lazily
> in its Sony VNET by the personality. It has no peer, carrier or external
> transport. Loopback and routing remain native FreeBSD facilities. Orbis
> syscall 125 exposes only the owned wired row, with its actual native index;
> libSceNet's public interface selector 1 resolves to its sourced `eth0` name.
> The reached Ethernet driver getter reports carrier from ifnet state.
> Address, flag and link changes use FreeBSD interface mechanisms. Unknown
> driver selectors remain errors. The VNET teardown path owns interface
> detachment, and prison0 interfaces are never moved or configured.

Chapter 08, networking/event boundary:

> The reached Orbis network callback socket uses AF_INET/type 12/protocol 241
> through a personality-admitted FreeBSD protocol switch. It has native socket
> buffers, descriptor and kqueue lifetime, with no packet data plane. Controls
> `0x20000003`, `0x10000002` and `0x20000005` register, query and acknowledge
> a callback using the sourced 8-/32-byte envelopes. Actual ifnet link/admin
> and IPv4 address hooks drive readiness. New arrivals survive acknowledgement;
> only successful nonempty query copyout establishes a snapshot, repeated queries share
> it until acknowledgement, and registration cannot change a socket's index.
> Callback sockets retain a native Khelp OSD reference through `sodealloc`,
> after `sofree`'s final protocol access; normal and forced unload return `EBUSY`
> while such references remain. Driver detach closes ioctl admission, drains
> active entries and native ifnet references, then frees the interface. An idle
> module can unload. Protocol unregistration retains a conservative one-second
> dispatch grace for rejected native attaches; this is a bounded scheduling
> assumption, not an epoch guarantee for arbitrary suspended native callers.
> No service response or DHCP result is fabricated. The reached bandwidth
> setters admit only caller-sourced shapes and retain VNET-local configuration;
> the traffic getter reads native ifnet counters. Unsupported controls remain
> errors. Unsourced bit assignments and resource/retention policy are ASSUMED
> in the contracts. See `s27-netcheck.md` for source addresses and VM limits.

### Implementation validation before review corrections

The following results describe the earlier implementation, before the lifetime
review. Its successful unload did not exercise the final-use synchronization
introduced here. Current validation and the outstanding guest run are recorded
in the dated review-corrections section.

Host validation: **75 tests pass** (`test_netcheck`, `test_net_init`,
`test_vnet`, `test_pad_native_trace`, `test_pad_trace`, `test_syscore_trace`,
`test_s24_nodraw`). The new host harness executes the production callback and
bandwidth handlers with faultable user-memory and descriptor doubles. It
checks all four admitted policy shapes, rejection without mutation, exact
bounds, real counter reads, unknown-operation errors, socket admission and an
arrival between query and acknowledgement. It does not claim to model native
socket locking or VNET lifetime. `tools/contracts/contracts.py check`,
`git diff --check`, experiment Python compilation/help and the pinned-header
66-source KLD compile/link pass. The worker KLD includes merged CTF.

The authored Orbis guest probe, `tests/orbis/images/netcheck.c`, passes before
and after destroying/recreating the Sony jail. It verifies count one and a
bounded 480-byte wired row, actual Ethernet identity, no carrier, nested bad
pointer handling, native `EVFILT_READ` readiness after administrative changes,
query/acknowledgement, real IPv4 address addition/deletion and matching row
content, duplicate-descriptor lifetime, unsupported data-plane rejection and
bandwidth controls. The native probe `netcheck_native.c` rejects the private
protocol, both in prison0 and inside Sony. The existing `net_init` probe also
passes. Native host interface snapshots compare equal across the test, native
`ifconfig eth0` in Sony reports `status: no carrier`, jail recreation and final
module unload succeed, and the VM powers off normally after explicit jail
removal. Earlier experiments which unloaded the personality while retaining
the persistent jail reached the rc.shutdown watchdog; they are not evidence
of a clean shutdown. The clean test explicitly removes the jail first.

Reproduction entry point for an ordinary rebuilt disposable test image:

```sh
tools/check.sh orbis --only netcheck --only net_init --only vnet
```

No repository build pins, patches, FreeBSD source, architecture or ADR files
were edited. No retail console or external network was used. Private VM images,
listings and screenshots remain outside the repository. Worker artifacts and
logs are under `/private/tmp/s27-netcheck-impl/`.

Original-userspace S24 observations (all private image/storage snapshots):

| Run | Boundary established |
|---|---|
| `s24/runs/cableless` | Rejected Unix-datagram adapter experiment. Driver `ok` is not acceptance of the final socket implementation. |
| `s24b/runs/cableless` | Native event protocol; host NIC removed. Driver `ok`, 600-second observation, teardown status 0 and no remaining Sony clients. Original `SceNetCtlInet` survives in the final stack snapshot. Its two registrations and two acknowledgements succeed; 414096 callback queries return success. The four ShellCore policy setters, default setter and 665 BWE queries succeed. High query frequency alone is not evidence of a pending request or correct state-machine completion. |
| `s24c/runs/cableless` | Native protocol, baseline host PCI topology retained with an isolated single-port QEMU hub. Driver `ok`, 600-second observation, teardown status 0 and no remaining clients. Original enumeration returns 1; callback registration shows global index -1 and actual wired native index 4 (not hard-coded). The IPv4 worker survives; two registrations, two acknowledgements and 477432 queries succeed. There are 649 successful BWE queries. The native observer completes with 34 registered probes and no diagnostics. |

The `s24b`/`s24c` module hash is
`b8e46cf9aa28a7ab42ea1e19cdf8b23160649d64f4b1b8446a75849b6842805a`.
Those builds precede the last row-MTU/coherency and OOM-readiness hardening;
the final guest probe covers the later code. The original image's separately
loaded `systrace_orbis.ko` still has the old slot-125 argument decoder: its
printed `arg1=0` is not a measured capacity. The return value 1 and the actual
native-index callback registration are usable observations. Rebuild that
provider with the new generated table when individual 125 arguments matter.

Neither run reproduces net2's Next-to-network transition. `s24b` records
managed PS input at about trace 130604 ms, while the controller page first
checks a connected wired pad at 228238 ms with PS already released and the
latch clear. `s24c` first checks that page at 244958 ms. Both also report
renderer execution faults. Therefore the original script's PS at 130 seconds
is not a valid acceptance stimulus for these slower captures. This supports
a delayed authored input run, not a conclusion that the network check has
completed. The observer sees later native button edges and some managed
results, but its admission budgets make absence of a later managed Cancel
sample inconclusive. The original supplied net2 evidence and static
asynchronous-cancellation analysis above still describe that page's failure.

The final delayed capture, `s24d/runs/delayed`, uses PS at 260 seconds, Cross
at 300/340 and later Back/Cancel inputs. Its module hash is
`fd8a715d9d7487e92979c88e73ec809e6a35a04e91ac99283148b6f3ea158d1e`.
Driver status is `ok`, with 600 seconds observed and teardown-left/status 0.
`SceNetCtlInet` remains in the final snapshot; its two callback registrations,
two acknowledgements and 644430 queries return success, and 648 BWE queries
succeed. Native observation registers all 34 probes, completes with status 0
and no diagnostics. However, it records only the early neutral managed pad
results, no controller-page check and no network-page activation; no reached
Ethernet-mode query is captured. Renderer execution faults continue. Thus
changing the script timing does not establish the missing setup transition.
There is no claim that this run reached the network check, processed Cancel
there, completed the check, or reached home.

The final reviewable KLD adds coherent native driver flags to the row and
has SHA-256
`1726163d9d1795dd1628b8732af066ee143838920a98aa43c640aa1f30802bca`.
Its exact guest run is `vm-final-coherent-console.log`: **38 checks pass**,
including driver flags after administrative UP, native-personality rejection
inside and outside Sony, address changes, duplicates, recreation and final
unload. `NETCHECK-GUEST-PASS`, `S24-TEST-RC=0` and normal VM poweroff are all
present. The latest host race test also verifies a second arrival of the
**same** bit survives an acknowledgement of the earlier snapshot.

**Handoff limit:** the requested cable-less ABI/backend and its host/guest
validation are implemented. S24 establishes that the original IPv4 worker
survives. Original network-page completion remains unverified because these
captures do not reproduce net2's working first-boot scene progression. This
is a remaining acceptance dependency, not a reason to synthesize service
completion, change managed code, or add host networking. Use the full command
above (also saved privately as `verify-s24.sh`) against a working scene setup,
and require `net-page`/`net-start`, the Disconnect completion and the original
cannot-connect/setup-later scene before accepting the end-to-end behavior.


## Net3 / DNS-info amendment, 2026-10-29

Supervisor commit `bba438b` contains the preceding cable-less implementation.
The supervisor's read-only `s27-net-r3/runs/net3` is the first successful scene
reproduction with it: the original IPv4 worker remains alive, and the original
page still checks for roughly six minutes. Its opgpu backend reports no
renderer execution faults. This supersedes the earlier worker captures as
scene evidence. The supervisor's boot module has SHA-256
`c5e709cf19e9eea3b6196f20c1af3ca5af448e057f48f8d5c28c2fc7bcf76a3f`.

### The reached 40-byte operation is DNS information

**READ:** N's resolved export `sceNetGetDnsInfo` is at +0xe10. It validates
library state, serializes the operation, then calls +0x4af0 at +0xe5b. That
helper requires a non-null public output and zero flags. At +0x4b1a..+0x4b2d
it passes a **40-byte, output-only** scratch block to
`netcontrol(-1, 2, block, 40)`. The scratch block is not initialized first;
requiring zero-filled input would reject this original caller.

| Offset / extent | Reading and supported meaning |
|---|---|
| +0, 4 bytes | +0x4b6e..+0x4b71 copies the first IPv4 DNS server to public output. |
| +4, 4 bytes | +0x4b73..+0x4b76 copies the second DNS server. |
| +8, bit 0 of one byte | +0x4b36 tests it; when set, +0x4b3e invokes the same cache-clearing helper as `sceNetClearDnsCache` (+0x1359..+0x135b). |
| Remaining bytes/bits | Not consumed by this getter; zero output is **ASSUMED**. |

At +0x4b79..+0x4b7d, an absent first server yields public count **0**. A present
first server yields count **1** or **2** according to whether the second is
absent. A process-local override can replace that pair (+0x4b43..+0x4b6c);
this does not change the kernel layout. The diagnostic caller at +0xfd9a
prints the pair as IPv4 addresses. The related setter at +0x4bd0 presets two
words followed by zero bytes for op `0x20000002`, also 40 bytes. It is not
reached in net3. After fixing UP completion, teardown reaches its empty-clear
form; that form is now admitted as described below.

This operation is **not an interface/link-state getter**. FreeBSD ifnet IPv4
addresses are not DNS server addresses. The implementation admits only the
sourced global selector -1 and exact extent 40, selects the caller's Sony
VNET, ensures its owned wired interface, and checks actual
`if_getlinkstate(...) == LINK_STATE_DOWN`. That carrier-less device has no
DHCP or resolver configuration, so the output contains no DNS servers. It
never inherits the host resolver or substitutes the interface's own address.
Other link states return `EOPNOTSUPP`; adding a configurable resolver backend
is outside this fixed cable-less device. The reached all-zero clear is
idempotent; nonempty DNS setter blocks remain errors. The initially clear cache-change
bit, unused zero bytes and structure alignment are **ASSUMED** in
`contracts/orbis/types.toml`. The handler copies out exactly 40 bytes and
returns normal pointer/shape errors. Unknown operations still fail.

**VM, net3:** op 2 fails five times in ShellUI and four times in ShellCore.
These are now identified DNS lookups rather than evidence of a synchronous
link-mode wait. Next submits SetErrorNotificationEnabled at 212183 ms and
Disconnect at 212206 ms. Both immediate IPMI requests finish successfully.
The final `SceNetCtlInet` thread is runnable, `SceNetCtlInet6` sleeps on its
EVF, and the NetCtl IPMI dispatcher sleeps awaiting another request. A final
UI main-thread EVF sleep alone does not prove it is blocked synchronously
inside Disconnect. Net3 did not select the named NetCtl EVFs or the new
managed completion probes, so it cannot establish where the later completion
is lost.

### Targeted completion observation

**READ:** the service-side Disconnect wrapper at S+0x2d6c98 calls
+0x2d8190, which reaches +0x2db370. This clears a worker flag and sets bit
**4** on the EVF stored at S+0x140c700. Worker state 0 is handled at
+0x2debd0, from the dispatch table at +0x139a030. It waits for bits 0x0f
through +0x2dbfa0; +0x2dbff0 gives each wait a 100000-microsecond budget,
and +0x2dc032 polls original `sceNetEventCallbackWaitCB(0, ...)` afterward.
On a returned Disconnect bit, +0x2ded4a..+0x2ded70 sets the next state to
0 and notification selector to **1**. The main loop stores those results at
+0x2deb00..+0x2deb16 and dispatches notification through +0x2dac90.
These are userspace state-machine facts, not invented kernel completions.

C+0x25a0 polls IPMI connection flags, with mode 0x22 and a single bit
(+0x25d0..+0x25ec), then invokes registered library callbacks only if that
bit was returned. The private callback mapping at +0x27b2/+0x2b14/+0x2bef
maps flag mask **2** to private event **3**, the Disconnect-request completion
(+0x27c3/+0x2bef). Flag mask 1 is a different completion.
The authored `netctl_disconnect.c` diagnostic uses the existing S22/S23 IPMI
contracts to connect to the **original NetCtl server** and submit the same
zero-descriptor method 0x2000d as C+0x770. It is a request stimulus. The
observer verifies the subsequent bank-0/mask-2 set on the **real ShellUI
connection**, using the fingerprint-resolved UI PID and original ShellCore
actor PID. The request must precede that set by at most 20 seconds. The
conversion to private library event 3 is separately READ at C+0x27c3/+0x2bef;
the fixture does not execute the managed callback. It submits no network
address, packet or synthetic service reply. The test's connection and wait
budgets are not retail timeout claims.

The opt-in S27 observer now also captures `net-disconnect-done` at the managed
callback A+0x3aa180, callback query/retained masks, one live callback stack per
second and five bounded ShellCore scalar points: Disconnect entry, worker
state dispatch, wait return, notification dispatch and network callback entry.
The ShellCore probes require its exact fingerprint, an unambiguous process
in the selected jail and addresses within the diagnostic loader's text/extent
bounds. They share the existing native observer's lifecycle. Counts and change
counts are uncapped; records have a per-stage/per-CPU budget. Absence after
budget saturation is not evidence of no call.

Additional proposed chapter 07 text:

> The reached 40-byte `netcontrol(-1, 2)` operation supplies IPv4 DNS
> information, not interface state. For the owned LINK_STATE_DOWN Ethernet
> device, which has no resolver configuration, it returns no DNS servers.
> Host DNS and interface addresses are never substituted. Unsupported link
> states and nonempty/unsourced setter forms remain errors; see the contract's ASSUMED
> cache-change and unused-byte policy.

Additional proposed chapter 08 text:

> Disconnect completion remains original NetCtl userspace policy: the service
> sets its worker EVF, the worker transitions and publishes the client
> notification, and the original client library dispatches callbacks. Network
> syscall admission must not manufacture that completion. Diagnostic tests
> distinguish the immediate method reply from private completion event 3.


### Pending operation found after the DNS change

The DNS-only worker capture is
`/private/tmp/s27-netcheck-dns-verify/runs/netcheck`, module SHA-256
`1c494276f87eca07172b7eba29cdb118183daf4b254d599c1123d2a106c4f173`.
Driver status is `ok`; the named EVF and native observers finish. Op 2 now
succeeds in ShellUI (five calls) and ShellCore (four calls). The IPv4 worker
makes 541012 successful callback queries but only two acknowledgements.
Its named EVF records show the initial wait for 0x0f, startup bit 2 being set
and consumed at 27081–27082 ms, then the poll for bit 8. There is no further
named IPv4 EVF wait in that observation. The only delivered callback masks
are 4, one on the global subscription and one on the wired subscription.
Subsequent sampled masks remain zero. The old formatted stack aggregate
printed counts without stack keys; it is not usable stack evidence. The
observer now exports that aggregate with DTrace's default stack formatter.

**READ:** S+0x2d8545..+0x2d85db drains earlier notifications, clears local
result bits and calls original `sceNetConfigUpInterface` (+0x2d85ae), then
calls +0x2dbf20 waiting for local result mask **0x5000** on wired Ethernet.
The +0x2dbf60 loop repeatedly calls
`sceNetEventCallbackWaitCB(100000, context, 0)` until its callback produces
a nonzero result. Unlike +0x2dbfa0, this helper does **not** poll the worker
EVF. Thus Disconnect can remain queued on its EVF while this earlier
interface operation never finishes.

N+0x124d0..+0x12586 implements that UP request with native-shaped
`SIOCGIFFLAGS` / `SIOCSIFFLAGS`, including IFF_UP. In the callback,
S+0x2dbbdf..+0x2dbc51 maps a successful interface configuration event
**0x20000000** to local bit **0x1000** and an error event **0x04000000**
to local bit **0x4000**. A mere carrier-change bit 4 cannot satisfy this wait.
S+0x2dbbc7..+0x2dbbda maps **0x40000000** to the stopped result 0x2000.
These are configuration-result groups, not exclusively IPv4-address groups
as the earlier implementation's wording implied.

**INFERRED:** the live worker is stranded in that startup UP-completion loop;
the missing notification precedes setup's Disconnect. The corrected producer
maps actual FreeBSD `ifnet_event` administrative UP/DOWN transitions to the
configuration-success/stopped groups. The physical carrier hook remains a
separate link-change indication and the driver still reports no carrier.
The native-hook-to-Sony-event mapping remains explicitly **ASSUMED/INFERRED**
in the contract: the source establishes the consumer's required result,
not a measurement of retail kernel production. No Disconnect response,
error notification or DHCP result is injected.

Interface events now go only to the subscription for that actual native
interface index. The global -1 subscription is a separate namespace:
S+0x2dbbfa and the type-specific branches at +0x2db8bd qualify interface
configuration results by the concrete selector, while the global low bit 8
has separate network-mode semantics (+0x2dba7e). Sending local administrative
changes as global carrier/mode bits was not faithful. The guest probe now
requires the configuration-success bit after native UP, the stopped bit
after DOWN, and no corresponding event on a simultaneously registered
global socket. Native kqueue readiness, carrier-down queries, real address
changes and lifetime checks are retained.

The first opt-in original-client run,
`/private/tmp/s27-netcheck-disconnect-verify/runs/netcheck`, is a rejected
harness run, not completion evidence. The legacy authored SDK CRT could not
find its app-local Fios library and terminated before main; the native
observer also rejected an undeclared D associative array. A later rejected harness attempt supplied an alias to the original firmware
Fios library, and the observer now declares its maps in BEGIN. No original firmware bytes
are changed. The ordinary first-boot command does not install that alias or
launch the diagnostic client.


### Reached link snapshot and empty DNS clear

The configuration-completion build (`d56b1185701e12b9da947e67739964bacd39b541ced18806737dd191f1e80fb9`)
gets past the old UP wait. Its live console records new calls to
`netcontrol(native_wired_index, 0x20000010, ..., 4)` and
`netcontrol(-1, 0x20000002, ..., 40)`. These are sourced, newly reached gaps,
not evidence that DNS query op 2 failed again.

**READ:** N+0x23920 is exported as
`sceNetConfigEtherPostPlugInOutEvent`. It constructs a zero u32 at +0x23948,
sets op **0x20000010** and extent **4** at +0x23934/+0x23939, and calls the
general control wrapper +0xd70. That wrapper translates public wired selector
1 to the enumerated native index (+0xda8..+0xdc1). S+0x2d8635 calls this
explicit notification request before waiting for Ethernet link status. The
implementation validates the owned index, exact extent, zero input and
actual DOWN carrier state, then wakes that interface's existing subscribers
with the link-change mask. The original callback queries the existing driver
mode and obtains **no carrier**. The request does not change carrier, add an
interface/address or manufacture a service completion. The choice of low
mask 4 remains **ASSUMED** within the consumer-sourced low-nibble group.

**READ:** the DNS setter N+0x4bf5..+0x4c1c writes the two IPv4 words and zeros
the remaining 32 bytes before op **0x20000002**. S+0x2ddcc7..+0x2ddcd5
supplies an all-zero pair during teardown. Only this exact 40-byte empty
clear is admitted, with selector -1 and real DOWN carrier. The cable-less
VNET already has no resolver configuration, so clearing it is idempotent.
Nonempty server pairs, nonzero unused bytes, other link states, bad pointers
and wrong shapes return errors. There is no hidden host DNS configuration.

The final guest probe also requests a link snapshot without changing
carrier, observes native kqueue readiness, retrieves the link mask,
re-queries mode 0 and acknowledges it. It checks the empty DNS clear and
rejects a nonempty pair. **44 guest checks pass** across two Sony jail
lifetimes, with host interface snapshots unchanged, no carrier, final unload
and normal poweroff (`vm-nolink-console.log`, `NETCHECK-GUEST-PASS`,
`S24-TEST-RC=0`). **80 selected host tests pass**, including faultable copy
bounds for both DNS directions and the explicit link request. The complete
66-source KLD builds, links and carries merged CTF. Final private module:
`/private/tmp/s27-netcheck-impl/module/orbis.ko`, SHA-256
`ded1e0840064255d97660776e209271e056f2748759d19692e407f24216756a6`.

The rejected original-library client attempts required app-local Fios and
libc paths. After supplying those aliases, the runtime proceeded to unrelated
application GPU/NP initialization and aborted before the test reached NetCtl.
The modern-SDK attempt used 0x11008001, read from the 11.00 U/S userspace
process parameters, but was also rejected as test evidence. The final authored
fixture is freestanding: it uses the same sourced IPMI request and reads the
real server's completion flag without this application runtime. Neither the
normal setup command nor the final diagnostic installs library aliases or
modifies original firmware bytes. The original-library attempt remains only
in private worker artifacts, not repository test code.


### Direct Disconnect trace and completion-flag correction

The first freestanding request, in
`/private/tmp/s27-netcheck-server-verify/runs/netcheck`, reaches the real
service: kind 0x8041, method 0x2000d, 24 bytes. Transport and immediate method
result are zero. At trace **90915 ms** ShellCore sets `SceNetCtlInet` EVF bit
**4**; the worker consumes it at **90916 ms** from its 0xec wait. Native
scalar observation records Disconnect entry, wake with bits 4 in state 1,
then a real DOWN-completion callback (0x40000000). At uptime 135158 ms the
worker dispatches **old state 1, new state 0, notification selector 1**;
at 135161 ms it is back in state 0 with flags 2. It subsequently waits on
its normal 0x0f EVF mask. This is the service transition missing in net3's
old UP-completion spin. The native observer completes without diagnostics.
The ordinary missing-address delete returns `EADDRNOTAVAIL` (49) during
teardown; there was no IPv4 address to delete, and this does not strand the
state transition. Reached link snapshot and DNS clear both return success.

That first raw test polled the wrong flag, mask 1, and correctly reports test
failure; its S24 driver `ok` alone is not acceptance. **READ:** the registered
IPMI notifier is S+0x2d56a0 (registered at +0x2d558f..+0x2d55a6). For the
worker's notification selector 1, +0x2d5860..+0x2d5880 calls the session's
flag setter with **bank 0, mask 2**; +0x2d5894..+0x2d58a1 also publishes it
to bank 1. C+0x27c3 converts this bit to private event 3 and
+0x2bef..+0x2c05 dispatches that event to the IpcInt callback table.
The correction is in the authored test and note, not the kernel. The fixture
now drains/polls mask 2, and the opt-in driver requires both its successful
completion marker and clean exit before reporting success. Host tests cover
missing completion, failed exit and preservation of other observer errors.

The source/trace distinction matters: selector 1 in the worker is not bit
index 0 in the client. No new IPMI flag production was added to make the test
pass. The original service owns that mapping and notification.


### Notification delivery to the original client

The more specific flag observation in
`/private/tmp/s27-netcheck-flags-verify/runs/netcheck` distinguishes the
notifier's worker state from its target connection. Original IPMI notifier
S+0x2d56a0 runs after the 1-to-0 worker transition. At trace 90983–90984 ms
it successfully sets banks 0/1/2, mask 2 on ShellCore's original client;
at **90985–90986 ms** it does the same on **ShellUI PID 2707's original
SceNetCtl connection**. All six native flag-set operations return zero.
The FBT observation reads the selected endpoint and actual connection's
client owner; it does not infer the target from a reused descriptor or actor
PID. Its aggregates retain all selected sets/polls and errors.

The authored raw connection is not among those notification targets in this
capture. Polling its own flag was therefore an invalid acceptance test,
even after correcting mask 1 to mask 2. That test's nonzero exit is preserved
as rejected harness evidence. The final diagnostic verifies the actual UI
connection instead: successful authored request/exit, followed by an original
ShellCore flag set to the resolved real ShellUI PID within the observation
window. A raw-client flag, stale flag, wrong actor, wrong mask or wrong target
cannot satisfy it. No original service state or IPMI production was changed
to obtain a pass.

The diagnostic connection now matches the READ defaults of I+0x11b0..+0x1223:
flag 0 at +0x11c2, no queues at +0x11db, one sync/async slot, and the
3840-byte capacities read from I+0x7540. NetCtl overrides the flag-bank count
to 7 at C+0x1a93. Earlier copied fixture flags/queue values are not presented
as original NetCtl connection semantics. Their meaning remains outside the
production networking change.

For the selected native boundary, the original worker no longer waits
forever in UP-completion polling: Disconnect's immediate reply, EVF
consumption, state transition, teardown and original UI connection flag
publication are separately observable. `SceNetCtlInet6` can wait on its own
0x107 mask after the IPv4 notification; that wait does not gate the already
published wired client flag. Native routing cleanup completes. Missing IPv4
address deletion retains its real EADDRNOTAVAIL result. There is no reached
DHCP transaction or pending external network socket to fix on this path.

Back/Cancel source still has its asynchronous semantics: while setup is in
its initial Disconnect state it latches cancellation until its completion
callback. The old native UP-completion spin prevented the producer from
handling that request; it was not a long synchronous DNS syscall on the UI
thread. Actual network-page cancellation and the cannot-connect/setup-later
scene must still be checked with the working supervisor renderer. These
worker captures encounter Vulkan `ERROR_INCOMPATIBLE_DRIVER` and do not
establish the original network-page transition or home screen.


### Accepted boundary run and verification

Final diagnostic:
`/private/tmp/s27-netcheck-ui-completion/runs/netcheck`, driver **ok**, native
observer complete, no DTrace diagnostics, normal VM poweroff. The authored
request at trace **92125 ms** is the sourced 24-byte 0x2000d envelope. Its
transport and method results are zero, its request marker is present and it
exits zero. The original notifier successfully publishes **bank 0, mask 2**
to **real ShellUI PID 2727** at **92779 ms**, followed by banks 1/2 at
92780/92781 ms. The actor is the resolved original ShellCore PID 2407. The
opt-in validator accepts this correlation, rather than equating an immediate
reply or arbitrary client's flag with UI completion.

The final guest validation is `vm-sony-up-console.log`: **44 checks pass**,
including the original caller's 0x01000001 wired-UP flag shape, real no-carrier
mode after UP, global/concrete subscription separation, link snapshot,
empty DNS clear, exact bounds, native kqueue, address changes, duplicate
lifetime, jail recreation and final module unload. Host validation is
**80 tests** across `test_netcheck`, `test_net_init`, `test_vnet`,
`test_pad_native_trace`, `test_pad_trace`, `test_syscore_trace`,
`test_s24_nodraw`. Contract check reports 365 syscalls / 43 structs at the
existing pins. Generated layout assertions, Python compilation, composed
DTrace pointer checks and `git diff --check` pass. No architecture/ADR,
FreeBSD source, pin or patch file was edited. No commit or bead closure.

The ordinary S24 first-boot command earlier in this note now uses net3's
130/170/210-second PS/language/Next timing and the final CTF-bearing module.
It is also saved privately as:

```sh
sh /private/tmp/s27-netcheck-impl/verify-final-s24.sh
```

Require original network-page activation, a UI-originated Disconnect, the
worker's completion and a bank-0/mask-2 set to ShellUI, then managed
`net-disconnect-done` / link checking and the original cannot-connect or
setup-later scene. A transport `ok` or delivered flag alone is not home-screen
acceptance. This worker's Vulkan instance creation remains unavailable, so
that final visual/managed scene progression is explicitly unverified.

The optional request-stimulus executable can be reproduced without original
runtime libraries (only its own authored code is staged):

```sh
python3 - <<'PY_BUILD'
import sys
from pathlib import Path
sys.path.insert(0, 'tests/orbis')
import build
out = Path('/private/tmp/s27-netcheck-impl/netctl-probe')
out.mkdir(parents=True, exist_ok=True)
build.build_image('/opt/homebrew/opt/llvm@21/bin/clang',
    '/opt/homebrew/opt/lld/bin/ld.lld', 'netctl_disconnect',
    [str(Path('tests/orbis/images') / n) for n in
     ('sce_crt.S', 'netctl_disconnect.c')], str(out))
PY_BUILD
```

For this separate diagnostic, add
`--disconnect-probe /private/tmp/s27-netcheck-impl/netctl-probe/netctl_disconnect`
and `--disconnect-probe-delay 90` to the experiment command, retain
`--pad-native-trace`, use `--pad-script '60:attach'`, a distinct output
directory/label and at least 140 seconds of observation. It sends an extra
Disconnect and is not the untouched first-boot acceptance stimulus. The final
validator preserves all normal S24/native-observer failures and additionally
requires a clean request-client exit and original ShellCore publication to
the resolved real ShellUI PID after that request.


Additional proposed chapter 08 text for the newly sourced operations:

> Administrative UP/DOWN completion uses the configuration-result groups
> consumed by original NetCtl, separately from carrier change. Notifications
> belong to the concrete native interface subscription; the global subscription
> has a separate event namespace. The reached zero-input 0x20000010 request
> posts a snapshot notification backed by the owned ifnet's actual carrier
> state. The reached all-zero 0x20000002 request clears the already empty
> VNET-local DNS configuration. Unsupported shapes/states remain errors.
> See the contracts for provisional producer mapping and reserved-byte policy.

## 2026-10-30 regression: empty callback polls

Worker branch `s27/after-eula`, `op-hdt.8`, after supervisor commit `bbdcceb`.
The supplied regression run is
`/Volumes/Dane/orbkit-dev/private/s27-eula-r1/runs/eula1`. The working
comparison is the supervisor's four runs using `a7ce482` (net4/net6/net7/net8).
All supplied files and decrypted userspace remained read-only. No retail
kernel, console, external network, protected source, architecture/ADR file,
commit or push was used in this investigation.

**Cause: `72ce984`, specifically the empty outstanding snapshot.**
`c4ae47c`'s Khelp ownership and ioctl draining are retained. Protocol-zero
validation, same-index registration, index-change rejection, per-socket
serialization and nonempty snapshot retention are also retained. There is
no rollback of the reviewed safety fixes.

**VM:** eula1's `stacks.txt:99` retains a runnable `SceNetCtlInet` thread.
Its trace aggregate records **1,790,281** ShellCore netcontrol calls
(`trace.txt:5142808`). This is consistent with polling, not proof of the
returned masks: the ordinary run did not capture those payloads. The
supervisor observed the network-check screen remaining for over ten minutes.
The CreateUser gate is later in setup and is not reached in that capture.

**READ, libSceNet N in the source ledger above:** N+`0x55ee..0x561b` issues
the 32-byte `0x10000002` callback query. N+`0x5620` loads the event mask;
N+`0x5624..0x5627` tests it and **returns without invoking the callback or
acknowledging when it is zero**. Only the nonzero path invokes the callback
at N+`0x564f`, then passes its unconsumed mask to `0x20000005` at
N+`0x5667..0x5687`.

The review change marked *every* successful query outstanding, including
zero. Consider an idle registration followed by its first query:

1. Query returns zero, and the old implementation sets `outstanding=true`.
2. Original libSceNet does not acknowledge that zero result.
3. An actual native UP completion enters `later` and makes the socket readable.
4. Repeated queries return the immutable `delivered=0`, never merging `later`.
5. The callback never sees `0x20000000`. The original worker cannot finish its
   configuration wait and service subsequent Disconnect work.

That source path explains why keeping the worker alive and returning syscall
success did not make the check complete. A queued readiness byte and a
successful query are insufficient when the query hides the pending mask.

**Fix:** after successful query copyout, set `outstanding` only when
`block.events != 0`. Empty polls still copy the full sourced envelope, but
cannot reserve a transaction requiring an acknowledgement the client never
sends. An arrival during that empty copyout remains in `later` and is visible
on the next query. Nonempty snapshots retain all reviewed behavior: duplicate
queries cannot enlarge the older acknowledgement, failed copyout publishes
no new snapshot, same-bit arrivals survive, and the per-socket sleep lock
covers state changes and copyout. A zero acknowledgement without a nonempty
snapshot remains invalid. No Khelp or driver-lifetime code changed.

### Regression coverage

Two added host cases execute production `net_callback_control`: repeated
empty queries before UP/link/DOWN completion, and an event arriving during
an empty copyout. **Both fail before the fix** by returning zero instead of
`0x20000000`, and pass after it. The existing nonempty transaction, failed
copyout, concurrent acknowledgement, index and lifetime tests still pass.

The guest probe [netcheck.c](../../tests/orbis/images/netcheck.c) now replays
original libSceNet's callback *sequence* using authored code:

* Public registrations **-1, 1, 4**, in the original order. Global -1 creates
  its own socket, public 1 resolves `eth0` to its enumerated native index,
  and absent public 4 (`wlan0`) remains inactive at index -2. The public
  selector 4 must not be confused with a native wired index of 4.
* Multiple empty queries on the active callbacks **without empty acknowledgements**.
* Actual native administrative UP, readiness, nonzero query and acknowledgement.
* Empty polls, explicit wired-link snapshot, the real nested driver link-mode
  getter, and acknowledgement of the consumed link event.
* More empty polls, actual native DOWN, and delivery/acknowledgement of the
  `0x40000000` stopped-result group consumed by Disconnect. Global delivery
  stays empty and native readiness clears after consumption.

No re-registration or synthetic event injection unblocks the test. The
producer is the real ifnet ioctl/event path. This replay tests the callback
boundary used by Disconnect, not a mock service reply or an actual NetCtl
IPMI completion. The separate original-service diagnostic below covers that
latter boundary. The existing `netcheck` selection and marker oracle include
all four new guest checks automatically.

**Before-fix guest reproduction:** the same rebuilt guest probe was run
against **the actual module copied read-only from eula1**. Registration
passes; UP completion, link snapshot and Disconnect DOWN checks fail;
`NETCHECK-REPLAY-RC=1`, `S24-TEST-RC=1`. Jail removal and module unload still
succeed (`NETCHECK-UNLOAD-RC=0`). Thus the regression is reproduced without
executing Sony services or relying on frame timing.

Private reproduction files are under `/private/tmp/s27-callback-regression/`:
`before-host.log`, `before-guest-console.log`, `before-driver.log`,
`vm_test.py`, `module/compile.json` and `module-build.log`. The VM uses a
snapshot of the existing fixture image, eight vCPUs and an offline launcher
with no host NIC. The input image is unchanged.

**After-fix guest result:** the identical guest probe against the rebuilt
module passes **all 25 checks**, including the four original-sequence
checks and the pre-existing duplicate/fault retention, protocol-zero,
index-change rejection, driver getter, kqueue, IPv4 and descriptor-lifetime
checks. `NETCHECK-REPLAY-RC=0`, `NETCHECK-UNLOAD-RC=0`, `S24-TEST-RC=0`, normal
poweroff. Logs: `after-guest-console.log`, `after-driver.log`. Only the empty
snapshot condition changed in production between these guest runs.

Host validation with `PYTHONPATH=tests/orbis` passes **33 tests** across
`test_netcheck`, `test_netcheck_driver_lifetime`, `test_net_init`,
`test_selection` and `test_sce_preload`. Contract checks pass at the same
365-syscall/43-struct pins. The local fallback cross-build compiles all
66 module sources and merges CTF, without changing shared kernel objects or
FreeBSD source. Corrected module:
`/private/tmp/s27-callback-regression/module/orbis.ko`, SHA-256
`0efbb257618e17eece1e35728436a54b48dbed11586fe76165e5b68ba8956a08`.
The normal `tools/check.sh kernel` remains unavailable under this sandbox's
shared object-directory permissions, as recorded in
[s27-after-eula.md](s27-after-eula.md#validation-and-build-handoff).

### Original-service Disconnect diagnostic

**VM:** `/private/tmp/s27-callback-s24/runs/callbacks`, driver **ok**. This
runs the unmodified original services with the corrected module and an
opt-in authored Disconnect request; it is not a visual first-boot rerun.
At trace **90976 ms**, authored PID 4433 sends the sourced `0x2000d`
24-byte request (sequence 689). Transport and method results are zero;
`netctl-probe-rc=0`. At **90995 ms**, **original ShellCore PID 2414** sets
bank **0**, mask **2**, on **real ShellUI PID 2734's connection**, errno zero.
Banks 1/2 follow at 90995/90996 ms. References: `trace.txt:299695` and
`299753–299755`; `stdout.txt:1–9`. The opt-in validator accepts this exact
request-to-original-UI notification correlation.

The original IPv4 worker's aggregates report two successful registrations,
2858 successful queries and three successful acknowledgements. The nested
link-mode getter, explicit link snapshot and empty DNS clear succeed. These
observations independently confirm the source-level empty-poll diagnosis;
the driver admission did not reject the real link-mode getter. The native
observer completes with status 0; teardown leaves zero clients and returns
status 0. QEMU eventually powers off. Its later `rc.shutdown` jail watchdog
message in `console.log` is outside that callback/completion acceptance and
is not presented as a clean full-system shutdown gate.

Reproduction from this worktree (uses existing private inputs, writes only
private run outputs; no console hardware or external network):

```sh
MAKEOBJDIRPREFIX=/private/tmp/s27-callback-s24/obj \
QEMU=/private/tmp/s27-netcheck-impl/qemu-isolated.py SMP=8 MEM=4G \
python3.14 tests/experiments/s27_netcheck.py --private-lock \
  --disconnect-probe-delay 90 \
  --disconnect-probe /private/tmp/s27-netcheck-impl/netctl-probe/netctl_disconnect \
  --out /private/tmp/s27-callback-s24 run --label callbacks \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --firmware "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --module /private/tmp/s27-callback-regression/module/orbis.ko \
  --pad-module /Volumes/Dane/orbkit-dev/obj/s27main-6969bec/s24_pad_test.ko \
  --pad-native-trace --evf-name SceNetCtlInet --evf-name SceNetCtlInet6 \
  --opgpu-no-draw \
  --opgpu-module /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu.ko \
  --opgpu-backend /Volumes/Dane/orbkit-dev/obj/t5-modules-0ad5057/opgpu-live \
  --wait 140 --pad-script '60:attach'
```

Use a new output directory/label for another run. For the supervisor's
untouched first-boot check, use the net8/eula1 input plan and rendering
arguments with this corrected module, **without** the extra Disconnect
probe. Reaching the next original scene still needs visual acceptance.
The normal gate regression is `tools/check.sh orbis --only netcheck` on a
host permitted to write the shared build outputs. No commit or bead closure
was performed; the shared Beads database remains inaccessible to this
sandbox (`openat LOCK: operation not permitted`).
