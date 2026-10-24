# T2 ICC: idle, cool headless console

## Evidence and scope

READ means inspection of the decrypted 11.00 userspace modules under
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00`, described here in our own words.
MEASURED means an existing repository console record, the supplied S24
capture, or the supervisor-reported retail probe described below. ASSUMED
identifies the headless reply policy; static recognition of
an enum does not turn our chosen reply into a retail measurement.

**MEASURED S24 r50:** inputs are `trace.txt` and `terminal.txt` in
`~/src/orbkit-dev/obj/s24/runs/r50-ipmi46/`. Trace line 1107 records SysCore's
`/dev/icc_power` open failing ENOENT. Lines 2261/2263/2265 record ShellCore's
three `/dev/icc_configuration` opens failing ENOENT; lines 3231/3234 record
its power opens, and 3237 its `/dev/icc_device_power` open, all ENOENT.
All use flags `0x10002` (read-write plus close-on-exec). These failures occur
before the device ioctl: r50 does **not** measure a successful ioctl result.
Terminal line 342 begins the 8,484 occurrences of
`sceKernelIccGetThermalAlert() returned 0x80020002`. Trace lines 7187–7198
show the failed thermal0 name lookup followed by reads using zero MIBs.
Trace line 11012 names `machdep.icc.err_log`.

**MEASURED retail device existence/modes:**
`tests/experiments/t2_dev_list.expected:141` onwards lists `icc_nvs`,
`icc_thermal`, `icc_fan`, `icc_configuration`, `icc_indicator`, `icc_power`,
`icc_sc_config`, `icc_device_power`; the four nodes implemented here are
0600 uid/gid 0. This record measures existence/modes, not reply values.

## Supervisor retail probe (value-free summary)

The supervisor reports that `t2_icc_readonly` succeeded on retail for every
listed open, ioctl and sysctl read, with successful transport. This is
supervisor-reported MEASURED evidence; the agent did not contact the console.
The successful device paths are `icc_power`, `icc_configuration` and
`icc_device_power`. Successful queries comprise GetPowerUpCause and its
secondary shutdown-cause query, ReadPowerBootMessage, GetCpuInfoBit for both
listed selectors, GetUSBPowerState, boot/shutdown counts and operating time
for all listed selectors, all three thermal-alert leaves, and GetErrLog.

Applied **MEASURED** categories are the complete power-cause reply and
secondary shutdown-cause byte, complete boot-message reply, both measured
CPU-info selector replies, USB power state, and the no-alert thermal
replies. The headless implementation and executable test fixtures use those
supplied replies exactly; the note does not reproduce the retail buffers.
Other CPU-info selectors remain unmeasured and return logged ENOTTY.

Retained **ASSUMED: fresh console** categories are selector echoes with
zero boot/shutdown counts, selector echoes with zero operating time, and
an empty error history. The retail counts/time and non-empty error log are
console-specific and were not copied into the implementation, tests or
contracts. A successful read establishes transport/layout evidence without
requiring that console's accumulated history to be reproduced.

**READ inventory method:** inspect the SCE dynamic symbol table and jump
relocations, resolve imported NIDs against names, then follow the wrapper
instructions and caller branches. Among the executable/module paths opened
in r50, SysCore imports only `sceKernelIccGetPowerUpCause`; ShellCore imports
the 18 ICC functions represented below. The opened `libkernel.sprx` is the
userspace implementation; the system-personality `libkernel_sys.sprx`
contains the corresponding private wrappers documented at its relative
addresses below. No separate `libSceIcc*` module exists in the supplied
11.00 tree. There is no new kernel syscall, and the existing native ioctl
transport owns copyin/copyout. All device payloads below are inline bytes,
not nested pointers. The tables record static callsites, not proof that
all branches executed in r50.

## Device and wrapper inventory

All offsets in this table are relative to 11.00 `libkernel_sys.sprx`.
Transport success is zero; device wrappers generally close the descriptor
and translate a negative ioctl/open result using errno into Sony's
`0x80020000 + errno` error space. Several old NULL-argument checks return
plain 22 rather than that translated value. A driver refusal must therefore
remain a real errno, not an invented in-band status.

| Device | Wrapper / address | Exact ioctl and inline layout (READ) | Implemented reply |
| --- | --- | --- | --- |
| `icc_power` | GetPowerUpCause, `0x207c0` | `0xc0099902`, INOUT 9 bytes: u32 cause at +0; bytes +4..8 consumed as flags. On first success, also issues `0x40019907`, OUT 1 byte, and replaces caller byte +5 with that byte. | MEASURED supervisor retail power-cause and secondary query replies applied. |
| `icc_power` | ReadPowerBootMessage, `0x20890` | `0xc1009903`, INOUT 256 bytes passed directly to ioctl. ShellCore reads a u16 length at +8 and copies that many bytes from +32 only when length <=224. | MEASURED supervisor retail boot-message reply applied. |
| `icc_power` | GetPowerNumberOfBootShutdown, `0x20d60` | `0xc00c9904`, INOUT 12 bytes. Caller supplies selector at byte 0; reads two u32 counters at +4/+8. ShellCore uses selectors 1 and 2. | ASSUMED: fresh console; preserve selector, zero bytes 1..11. |
| `icc_power` | GetPowerOperatingTime, `0x20de0` | `0xc0109905`, INOUT 16 bytes. Caller supplies byte-0 selector; ShellCore reads u32 at +8 and uses selectors 0, 1, 2. Remaining field meanings are not inferred from width alone. | ASSUMED: fresh console; preserve selector, zero bytes 1..15. |
| `icc_power` | NotifyBootStatus, `0x20e60` | `0xc0019901`, INOUT 1 byte from the argument. Wrapper expects transport success, not a status word. | Logged ENOTTY; boot-state control. |
| `icc_configuration` | GetCpuInfoBit, `0x20550` | `0xc0029203`, INOUT 2 bytes: +1 selector, +0 output. Wrapper copies the low byte into the caller's output; on ioctl failure it writes zero there before returning the error. ShellCore uses selectors 0 and 1. | MEASURED supervisor retail replies for selectors 0/1; other selectors refused. |
| `icc_configuration` | SetCpuInfoBit, `0x204a0` | `0x80029204`, IN 2 bytes: +0 value (second function argument), +1 selector (first argument). | Logged ENOTTY, even when the requested value is zero. |
| `icc_device_power` | GetUSBPowerState, `0x211d0` | `0x40019c04`, OUT 1 byte. Wrapper initializes its byte to zero, copies it on success, and substitutes zero on error. | MEASURED supervisor retail USB-state reply applied. |
| `icc_device_power` | ControlUSBPowerState, `0x21130` | `0x80019c03`, IN 1 byte. | Logged ENOTTY. |
| `icc_device_power` | ControlBDPowerState, `0x21290` | `0x80019c07`, IN 1 byte. | Logged ENOTTY. |
| `icc_indicator` | SetBuzzer, `0x206b0` | `0x80019501`, IN 1 byte. | Logged ENOTTY. |
| `icc_indicator` | IndicatorBootDone, `0x20910` | `0x20009506`, VOID, no payload. | Logged ENOTTY. |
| `icc_indicator` | IndicatorShutdown, `0x20980` | `0x20009507`, VOID, no payload. | Logged ENOTTY. |
| `icc_indicator` | IndicatorStandby, `0x209f0` | `0x20009508`, VOID, no payload. | Logged ENOTTY. |
| `icc_indicator` | IndicatorStandbyShutdown, `0x20a60` | `0x20009509`, VOID, no payload. | Logged ENOTTY. |
| `icc_indicator` | IndicatorStandbyBoot, `0x20ad0` | `0x2000950a`, VOID, no payload. | Logged ENOTTY. |

The last two imported functions use sysctl, described below. Thus the table
contains all 18 ShellCore ICC imports when counting the six indicator
functions, both CPU functions, three device-power functions, five power
functions, and two sysctl functions. The extra shutdown-byte query belongs
to GetPowerUpCause, not a nineteenth import.

**READ caller implications:** ShellCore at `0x60a840` / `0x60a853` and
`0x60b3d8` / `0x60b3ee` reads CPU selectors 1 and 0. Error paths already
substitute zero; either bit equal to one selects its previous-failure path.
It then tries SetCpuInfoBit, whose return is ignored at these callsites.
Both selector replies now follow the supervisor's measurement, replacing
the earlier assumed clear-bit shortcut. This does not establish that the
original services progress through their subsequent recovery predicates;
the S24 integration run remains separate. ShellCore's USB reads
at `0x57e7e7`, `0x57ef64` and others also substitute zero on failure.

**READ power cause:** ShellCore's decoder at `0x587300` recognizes 1 as
cold power-on (`BOOTUP_AT_POWERON`); zero selects its unknown-cause case.
The implementation now uses the supervisor's MEASURED reply instead of
the earlier assumed cold-power-on reply. No extra meaning is assigned to
unresolved flag bytes. At `0x587a1a` and `0x587ea0`, successful queries allow
subsequent decoding
and boot-message reads; a zero message length follows the bounded empty
copy path at `0x587b46`. The descriptor is reopened for each wrapper call;
no state is consumed here.

Additional controls visible in the same wrapper family are deliberately
refused: power `0x20009908` (VOID, wrapper `0x20f00`), `0x80019909` (one-byte
IN, `0x20f70`), `0x2000990a` (VOID, `0x21010`); configuration
`0x80019206` (one-byte download-mode IN, `0x20610`) and `0x80019208`
(one-byte CP-mode IN, `0x214b0`). The power `0x20f00` wrapper can terminate
its process after success, another reason not to acknowledge it.
The unrequested getters `0x4004990b` (power, four bytes), `0x40019207`
(CP mode, one byte), and `0x40019c08` (BD state, one byte) also remain
ENOTTY; no r50 consumer of these getters was found. Command direction is
never used as a shortcut for accepting a request.

## Thermal query is sysctl, and zero means alert

**READ GetThermalAlert (`libkernel_sys` `0x20b40`):** initialization at
`0x20c00` resolves `machdep.aeolia.alert.thermal0`, `thermal1`, `thermal2`
to cached MIBs. Each resolution reserves four ints, and each read passes
exactly four components and an output size of four bytes. Only the low byte
is copied to the API caller. There is no `/dev/icc_thermal` open or ioctl in
this API. Although the wrapper's range check permits selector 3, its
initializer only builds three MIBs; no valid fourth channel is inferred.
ShellCore uses precisely selectors 0, 1, 2 at `0x447679/0x44769b/0x4476bd`.

**READ critical inversion:** at ShellCore `0x4476d6` it tests the three
bytes for zero. Any zero starts thermal-alert handling and sets the event
bit; when all are nonzero, it stops the alert. Its own nearby log strings
identify those two transitions. Consequently a zero-filled query is **not**
a cool-console reply. All three leaves now use the supervisor's
**MEASURED** no-alert reply, which agrees with this READ polarity.

The aliases are private to the Sony syscall-202 adapter:
`{7,0x53434507,0,channel}`, channel 0..2. Their numbers are ASSUMED adapter
identifiers, not Sony numeric-OID measurements. Four-component name2oid
results preserve the wrapper's cached-MIB ABI. They support size queries,
normal short-buffer prefix copies/ENOMEM, and EFAULT. Writes, including
malformed descendants, return logged EPERM before native dispatch. Native
FreeBSD sysctl registration is unchanged.

**READ GetErrLog (`0x219e0`):** reads `machdep.icc.err_log` with output size
`0x404`, no new value. The adapter provides a private two-component alias
`{7,0x53434508}` and **ASSUMED: fresh console** 1,028 zero bytes as empty
history. The wrapper
passes those bytes through; no unmeasured event record layout is claimed.
These two APIs account for the remaining two ShellCore ICC imports.

## Other ICC paths found during the inventory

The broader retail device list is not a request to emulate nonvolatile
storage. ShellCore contains dormant direct paths not opened in the r50
trace: `/dev/icc_nvs` at `0x3d6917` uses `0x20009701` (flush, VOID,
transport success expected); `/dev/iccnvs2` at `0x3d5b84` uses positional
reads and writes, followed by flush; `/dev/iccnvs4` at `0xd973d0` compares
positional reads and conditionally writes. These have no additional
query ioctl layout to implement. They remain absent and devfs-hidden;
no persistent NVS data is invented, and their writes cannot reach hardware.

Libkernel additionally contains `icc_nvs`/`iccnvs1` and `icc_fan` paths.
NvsFlush (`0x20750`) uses the same `0x20009701`. Neither that export nor the
fan/NVS wrappers is an import of a module opened in r50. The presence of
these strings is not evidence of a reached startup dependency. `icc_sc_config`
and `icc_thermal` are retail nodes but have no identified r50 wrapper open.

## Implementation policy and validation

`sce_icc.c` creates only `icc_power`, `icc_configuration`,
`icc_device_power`, `icc_indicator`, all 0600 root:wheel, exposed explicitly
by devfs ruleset 100. Open and every driver operation require the Orbis
sysvec; native and Prospero callers are rejected with EPERM. Per-open
cdevpriv references prevent unloading the module while a descriptor or
its destructor may survive native exec. Partial node creation and failed
cdevpriv attachment unwind correctly.

Reads return ENODEV; writes return logged ENOTTY; mmap returns EINVAL.
Successful queries are silent and stateless. Other driver ioctls return
ENOTTY without changing data, including wrong-device requests and altered
size/direction encodings. Each node retains at most 16 full command values
and emits at most one further saturation warning per module load. A shared
10-per-second limiter bounds emission; commands suppressed by that limiter
remain eligible for a later retry. Lookup, emission and insertion are
serialized. Stream-write refusals use diagnostic key zero. Sysctl write
refusals use the same shared rate limiter; polling reads emit no diagnostics.

FreeBSD generic ioctl handling precedes the driver: FIOCLEX/FIONCLEX and
devfs FIODTYPE/FIODGNAME keep their native behavior, including on a passed
descriptor. FIONBIO/FIOASYNC enabling reaches the driver and is refused;
requesting an already-clear flag can succeed generically. Ordinary ioctl
copy faults, access checks and invalid-fd errors still apply. This is the
same boundary documented for NPDRM, not a claim that every possible native
generic ioctl invokes the Sony gate.

The console probe `tests/experiments/t2_icc_readonly.c` was run by the
supervisor as summarized above. The agent compiles it without executing it.
Its explicit allowlist contains only the queries above,
selectors used by ShellCore, and read-only sysctl lookups; no hardware
control, indicator, persistent write, identity change or network operation.
It opens O_RDONLY and records refusal if retail requires another mode.
Captures should stay private outside the repository: a payload host's
permissions and current hardware state do not prove ShellCore semantics.
Measured replies cover power/configuration/USB/thermal queries. The full
semantics of flag bytes, operating-time units and error-history records
remain unresolved; console-specific history is intentionally represented
by the explicit fresh-console policy.

**MEASURED OpenProspero validation (after applying supervisor retail replies):**

- `python3 -m unittest discover -s tests/orbis`: 562 tests, pass, five skips.
  ICC tests execute the production handlers, shared logger and FreeBSD rate
  limiter with ASan/UBSan; cover guards, immutable replies, controls, full
  command/device identity, concurrency, rate-limit retry, bounded saturation,
  native/Prospero isolation, retained descriptors and partial-load rollback.
  They also compile against real kernel headers, build both guest probes,
  compile/link the read-only console payload and resolve the runnable anchor.
  Sysctl tests cover metadata, four-component MIBs, short buffers, faults,
  malformed descendants, write refusals and absence of native delegation.
- All 40 personality translation units compile and link with the existing
  kernel build's compiler/options. Outputs are private under
  `/private/tmp/op-icc/module`; neither FreeBSD sources nor its build tree
  were modified.
- `python3 tools/contracts/contracts.py check`: pass, 365 syscalls, 34 structs.
  `git diff --check`: pass.
- Focused VM: `IMAGE=/private/tmp/op-icc/openprospero.raw
  QEMU=/private/tmp/op-icc/qemu-offline.py PERSIST=1 TMPDIR=/private/tmp
  python3 tests/orbis/run.py --out /private/tmp/op-icc/run --no-build
  --no-image --only icc`: **10/10 checks pass**, exit 5 as specified for a
  partial run. The wrapper removes QEMU's network backend/device arguments
  and adds `-nic none`. No network device or hardware console was contacted.
- `run/results.log` records assertions of exact MEASURED replies, selector-specific
  CPU replies, ASSUMED: fresh console history, Sony/native return codes,
  four `600:0:0` mode/owner/group results and bounded device diagnostics.
  Three thermal loops total 9,000 successful four-byte no-alert reads;
  the synthetic caller is not the original ShellCore thermal worker.
  Rejected controls, bad pointers, altered directions/widths, wrong nodes,
  streams and mmap are exercised. Shutdown is clean, without a panic.

Build/test logs and the offline launch scripts remain under
`/private/tmp/op-icc/`. VM scratch used only `rootfs.ufs` and
`openprospero.raw`; the intermediate UFS, final raw disk and private staging
tree were deleted after validation. Changes are uncommitted.

## S24 re-run — supervisor to fill

Record the original SysCore/ShellCore opens, all reached ioctl numbers,
thermal name2oid success and disappearance of the 8,484-error pattern,
power/configuration caller progress, refused-control diagnostics and the
next barrier. No S24 success or original-service lifetime improvement is
asserted by the synthetic VM group. If a new query or selector is required,
add its READ layout and a measurement or explicit ASSUMED policy before
accepting it. The retail probe above is supervisor-reported; the agent
did not perform a hardware run.

## Proposed chapter 07 text (not applied)

> Headless ICC provides `/dev/icc_power`, `/dev/icc_configuration`,
> `/dev/icc_device_power` and `/dev/icc_indicator` as 0600 root:wheel
> Sony-only nodes under devfs ruleset 100. READ 11.00 wrappers determine
> exact ioctl numbers and inline widths. MEASURED supervisor retail replies
> supply power cause, shutdown cause, boot message, both CPU-info selectors
> and USB state. Counts, operating time and empty error history use
> ASSUMED: fresh console values, retaining selector echoes without copying
> console-specific history. Unmeasured CPU selectors are refused.
> Hardware controls and stream writes fail with logged ENOTTY, with
> bounded diagnostics; unsupported
> commands never report success. Open descriptors hold the module across
> native exec. Generic FreeBSD metadata/flag ioctls retain their native
> pre-driver behavior.
>
> Thermal alerts use Sony syscall-202 leaves, not an ICC device ioctl.
> `machdep.aeolia.alert.thermal0/1/2` resolve to four-component private MIBs
> and return the four-byte MEASURED no-alert reply. READ ShellCore treats
> any zero as an active thermal alert, so zero is unsuitable for a cool
> headless console. `machdep.icc.err_log` returns 0x404 zero bytes
> (ASSUMED: fresh console). These aliases do not register host sysctl nodes
> and reject writes. NVS storage and hardware operations remain unavailable. Evidence,
> query/refusal inventory, read-only probe and validation are in
> `docs/research/t2-icc.md`; original S24 integration belongs to the supervisor.
