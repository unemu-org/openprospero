# T2 UVD/VCE boot contract (op-mol.30)

2026-10-25. Inventory written before implementation. Scope: inert startup
interfaces, no decoding, encoding, firmware execution, frames or completions.
No kernel image was inspected. All offsets below are module-relative virtual
addresses in decrypted **11.00 userspace** under
`~/src/orbkit-dev/obj/ps4fw-11.00/11.00/system/`.

## Evidence and request inventory

**MEASURED-retail:** `tests/experiments/t2_dev_list.expected` lists `/dev/uvd`
and `/dev/vce`, both character devices, mode 0600, uid/gid 0.
**MEASURED-VM:** `~/src/orbkit-dev/obj/s24/runs/r76/trace.txt` shows VdecProxy's
`open("/dev/uvd", 2)` failing ENOENT at 100984 ms; it aborts at 103988 ms.
VencProxy aborts at 103573 ms, before opening VCE. Both cores stop in libc's
abort trap; terminal.txt reports the UMD watchdog missing VdecProxy. The
older diagnosis is [r32](t2-diag-r32.md). These captures do not measure any
successful codec-driver response.

**READ:** LLVM ELF disassembly, dynamic symbols/PLT relocations resolved with
orbdata's `external/ps4libdoc/known-names.json`. SceVdecProxy and SceVencProxy
contain their own device adapters. libSceVdecCore and libSceVencCore{,ForNeo}
use the proxy sockets; their presence does not add a startup hardware ioctl.
No disassembly, embedded firmware blob or Sony executable is checked in.

### VdecProxy

| Order / callsite | Request and exact layout | Consumer / effect |
| --- | --- | --- |
| +549d / +11a10 | allocate/map temporary 16-KiB direct RAM | released at +54cb after device admission, before event subscription |
| +10ae6/+10aed | open `/dev/uvd`, O_RDWR | failure propagates to the three-second abort |
| +10afa | `4004830b`, OUT u32 | must equal `0x20000` at +10b0e |
| +10b1f | `4008830c`, OUT u64 | preferred VA for three 16-KiB direct-memory regions; +1fb0 checks allocation returned that VA |
| +10b41/+10b50 | `20008301`, VOID | start/admit idle UVD; +110ca reuses it on restart |
| +111c0/+11cc0 | kevent ident 0, filter **-16**, EV_ADD | completion subscription, no event until actual work |
| +1fab / +11a10 | allocate/map named direct memory, prot `0x33`, flags 0 | UVD heap at returned preferred VA, length `0xc000`; not a codec-fd mmap |
| +23c8/+23dc | bind/listen `/system_tmp/gpvdec_proxy` | CPU service waits for client sockets and UMD messages |
| +1101b/+1114a | `20008302`, VOID | stop/close admission |

UVD request adapters outside idle startup: `80188304`, `80188305`,
`80188306`, `80188307`: 24 bytes (u32 selector at +0, padding +4,
u64 address +8, u64 length +16; some padding/selector bytes uninitialized).
`80188308` at +113bd/+113fb/+1148d is submission (24 bytes: u64 context,
u64 aligned command address, u32 size, u32 flags). `403c8303` at +1163d
is a 60-byte timeout diagnostic, reached after waiting for completion.
These remain ENOTTY: no work or completion is admitted. Unknown sizes,
directions and commands likewise remain ENOTTY with bounded diagnostics.

### VencProxy

Before the device, +e93 calls `sceKernelGetMainSocId`; +3a28..+3ab8 only
accepts `(id & 0xffffff00)==0x710f00` or `(id & 0xffffff80)==0x740f00`.
The library reads CPUID leaf 1, with EAX masked by ~15. r76's EPYC-Rome
identity fails this check. This task does not alter the kernel CPU identity.
A focused VM may explicitly choose family 22/model 16/stepping 0 to exercise
the accepted base-console branch; that is an ASSUMED test environment.

| Order / callsite | Request and exact layout | Consumer / effect |
| --- | --- | --- |
| +3a0f/+92f0 | allocate/map `0x105000` bytes direct RAM | CPU copies embedded firmware as data, without executing it |
| +851e/+8525 | open `/dev/vce`, O_RDWR | retained by the daemon |
| +8535..+854a | `c0048406`, INOUT u32 | must equal `0x700` at +8615 |
| +8626 | `80488401`, IN 72 bytes | configuration: u64 RAM VA +0, control +20 = 0, u32 firmware offset +24 = 4096, scan-in offset +28 = 0x101000, words +32/+36 = 64/8, firmware length +40, queue sizes +48/+52 = 0x80000/0x40000, mode +64 = 2; unused bytes ignored; admits configuration without touching firmware |
| +8a6d | `c0188402`, INOUT 24 bytes | input u64 +0=0, u32 +8=0, i32 +16=-1 (padding undefined); output i32 event handle +16; +8b73 stores it |
| +8a3f/+8a5c | kevent ident 0, filter **-17**, EV_ADD | idle completion subscription (before the event-handle ioctl) |
| +92d7 | `c0608407`, INOUT 96 bytes | output scan-in region descriptors; +3c87..+3eb9 relocates packed address/offset words against the scan-in base |
| +913e/+9168 | open `/dev/dce`, O_RDWR; `c020820e`, INOUT 32 bytes | output direct-memory token u64 +0, mapped length u32 +24; other input bytes undefined; fd closed before map |
| +91ab | MapNamedDirectMemory(token, length, prot `0x10`, flags 0) | GPU-read-only alias, normal owned direct RAM; not a DCE-fd mmap |
| main initialization | bind/listen `/system_tmp/gpvenc_proxy` | idle socket service, UMD listener blocks on inherited fd 3 |
| +87ad/+8964 | `80048405`, IN u32 | shutdown/configuration release, observed wrapper supplies 0 |
| +8ba1 | `80048404`, IN u32 | releases event handle |

`c0308403` at +8d29 submits a 48-byte envelope (nested command pointer +0,
command VA +8, event handle +16, context +20, selector +24, size +28,
auxiliary values +32/+36, result +40). It remains ENOTTY, before dereferencing
nested addresses. No request is accepted as encoded work.

## ASSUMED response and lifetime policy

Version outputs are **READ required constants**, not retail measurements of
hardware. UVD returns preferred VA `0x1000000000` (16-KiB aligned hint, never
mapped or written by the driver). Start/stop are idempotent per open.
VCE admits only the READ base-console configuration shape, with a nonzero
aligned VA, bounded nonzero firmware size, and a live GPU-read
mapping covering the 0x105000-byte layout. It records admission, never reads firmware bytes. The scan-in reply
is 96 zero bytes: empty regions, no frames. Its relocated empty-region bases
remain within the mapped zero page. Event handle 0 is local to an opening
file; repeated creation is idempotent, deletion requires handle 0.

DCE `c020820e` supplies one 16-KiB type-0 allocation in the calling address
space's direct bank 0, shared by repeated queries/opens. The domain owns it,
because Venc closes DCE before mapping it. Release of that reserved allocation
is EBUSY; exec/last domain reference reclaims it normally. Allocation is
bounded to one page per address space even if the outer ioctl copyout fails.
It is RAM with no producer, physical address, MMIO or frame contents.

Codec descriptors use cdevpriv: hold the opening aspace and module until the
last duplicated/inherited fd closes, gate every operation by Sony sysvec and
aspace identity, and serialize mutable state with an interruptible sx. Copying
fork/exec cannot reuse old admission; RFMEM can until exec. Read/write are
unsupported; codec mmap is EINVAL. Nodes are root:wheel 0600, unhidden in
ruleset 100. Unknown full ioctl identities are logged at most 16 per node per
module load, plus a saturation message/counter; generic devfs ioctls retain
FreeBSD behavior. Filters -16/-17 admit idle subscriptions but have no codec
producer. They must remain empty after rejected submissions.

The independent CPU gate, direct memory, named sockets and inherited UMD fd 3
are prerequisites for an original-process experiment. Device unit tests alone
do not establish that the daemons reached their service loops.

## Validation

**MEASURED-HOST:** `python3 -m unittest discover -s tests/orbis` passes
639 tests, 8 skips. The 117 contracts tests pass; `contracts.py check` and
`git diff --check` pass. Production codec, graphics, VM and direct-memory
handlers execute under ASan/UBSan; the harness checks node/open failure
unwind, precise outputs, malformed encodings, state, interruptible lock
errors, bounded diagnostics, Sony/aspace isolation and domain reclamation.
All 54 translation units compile/link with real FreeBSD kernel headers and
flags into `/private/tmp/op-uvdboot/module/orbis.ko`, without writing the
shared FreeBSD source/build tree.

**MEASURED-VM:** 8-CPU focused TCG fixture run, **12/12 runner checks** pass,
including codec_boot, gc_boot and the existing S03 events. The codec fixture
prints 59 passing assertion lines; duplicated-fd configuration survives close,
fresh opens are independent, copying fork and either exec invalidate old
admission, RFMEM retains it, and native opens fail inside/outside the jail.
Both codec completion subscriptions remain empty after refused submissions.
The DCE direct page maps zero after closing the DCE fd, repeated queries
return the same owned token, and explicit release fails EBUSY. No panic.

```sh
IMAGE=/private/tmp/op-uvdboot/openprospero.qcow2 \
QEMU=/private/tmp/op-uvdboot/qemu-offline.py \
python3 tests/orbis/run.py --no-build --no-image --out /private/tmp/op-uvdboot \
  --only codec_boot --only gc_boot --only events
```

Exit 5 is a successful partial runner result, not a complete merge gate.
Artifacts: `/private/tmp/op-uvdboot/{all-host-final.log,contracts-host-final.log,
contracts-final.log,build-final.log,vm-fixtures-final.log,checks.txt,results.log,console.log}`.
The existing backing image is read-only; scratch qcow2/payload images are
separate, and the wrapper disables host networking. No firmware bytes enter git.

### Focused original-process follow-up: local socket prerequisite

The first original-proxy experiment completed every codec startup ioctl above,
including VCE configuration/event/scan-in and UVD's version/base/start. Both
then died on local socket group 0x93. Vdec's +22d0 issues `80049301`, IN u32
1, before bind/listen; Venc's +11fe requests `40049303`, OUT i32, on an
accepted self-connection and checks it against its own PID. The same query
at Vdec +3dcb and Venc +19ee classifies the connecting process. **READ:** the
query's output is a peer PID, not FIONREAD or FIONBIO; both consumers already
use fcntl separately for O_NONBLOCK. **MEASURED-VM:** native socket ioctl
returned EOPNOTSUPP (45), logged as VDECPROXY A01B0266 and VENCPROXY 00AA021F.

The necessary adapter lives in `sce_socket.c`, outside the codec drivers.
Only these two full ioctl identities are routed there. It holds the selected
file through capability/command checks and native peer-credential retrieval.
Only AF_UNIX SOCK_STREAM is admitted. **ASSUMED** command 1 with value 1
admits native credential collection, which FreeBSD already performs at
listen/connect/socketpair. Other values fail EINVAL. Command 3 obtains the
actual connection-time peer PID from native SOL_LOCAL/LOCAL_PEERCRED; it
never substitutes the caller PID. Unconnected sockets and bad descriptors,
types, pointers and capability restrictions retain real errors. Native
processes keep their unmodified ioctl dispatch. This narrow transport
prerequisite is required to reach the original proxy service loops.

### Original daemons: final focused result

**MEASURED-VM:** both original 11.00 daemons remain alive for the native
launcher's full **30-second** observation. At the 12-second inspection,
Vdec PID 980 holds `/dev/uvd`, Venc PID 981 holds `/dev/vce`, and both
`/system_tmp/gpv{dec,enc}_proxy` sockets exist. Each main thread sleeps in
`kern_pselect`; each named UMD listener sleeps in `uipc_soreceive_stream_or_seqpacket`
on its real inherited fd-3 socket. `wait4(WNOHANG)` at 30 seconds returns 0
for each child, then the launcher explicitly SIGKILLs/reaps both. There are
no codec cores, and the VM powers down cleanly without panic.

Launcher source: `tests/orbis/codec_proxy_native.c`, built with the existing
`build_native`, `native_crt.S` and `fork_child.S`. It supplies socket peers,
not fake responses, UMD events or codec work. The scratch payload privately
stages the original proxies plus libkernel_sys (as libkernel), libc,
Sysmodule, Ipmi, UserService and RegMgr; no SysCore or supervisor starts.
Environment: `CPU=EPYC-Rome,family=22,model=16,stepping=0`, 8 CPUs, offline
QEMU, the same scratch image and rebuilt module used by the fixture run.
The default EPYC-Rome identity still fails Venc's independent CPUID check;
this device change does not claim to resolve that prerequisite on that CPU.
No whole-system watchdog/S24 result is claimed.

Evidence: `/private/tmp/op-uvdboot/proxies-console.log`. The final optional
DTrace observer failed to enable (its event-flag probe lacked `orbis_`), so
there is no final syscall trace or observed boot-flag publication claim.
The process/socket/fd/stack and 30-second liveness evidence is independent
of that observer. The successful codec-init request trace preceding the
socket fix remains in `proxies-before-socket.log`; the inventory's ordering
is READ from userspace control flow, with VCE's scan-in-region query before
DCE's backing query/map.

Final fixture output has **59 codec passing assertion lines**. Local-socket
tests additionally verify a copying child's query returns the connection-time
parent PID, exact output width, invalid controls/pointers/types, unconnected
socket errors, and unchanged native socket ioctl dispatch. Final host suite:
639 tests, 8 skips; contracts: 117 tests, contracts check and diff check pass.
Two scratch disks (qcow2 overlay and payload UFS) are removed after shutdown;
logs/build objects remain. No Beads, commit, push, S24, pins/patches,
FreeBSD-source, architecture or ADR writes occurred.

## S24 re-run (r79, 2026-10-25)

Run `obj/s24/runs/r79` (mini-syscore boot, retail CPUID leaf 1 in QEMU). MEASURED: VdecProxy stays
alive and SysCore's daemon watchdog no longer requests a reboot. VencProxy still dies: its
`SceVencUmdEventList` thread reaches the libc abort trap (SIGBUS); diagnosis follows. ShellUI is
relaunched three times after SysCore's UMD times out waiting for the AV control server (event 5).
