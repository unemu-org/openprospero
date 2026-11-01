# S28 — `/dev/rng` for old-SDK titles (op-hdt.33)

Scope: Orbis processes, branch `s28/title-services`, 2026-11-01. The existing
S24 svc3 trace at
`/Volumes/Dane/orbkit-dev/private/s28-svc-r3/runs/svc3/trace.txt`, lines
2435522–2435523, records the title's `open("/dev/rng", 0)` returning `ENOENT`.
The supervisor reports that SSL2 start then fails and NP normal start is lost
(`sceNpGetState` / `sceNpGetOnlineId` return `0x80550002`). That is the motivation,
not a claim that this change has been exercised with the title.

**READ** below means decrypted PS4 11.00 **userspace**, inspected read-only
outside the repository with LLVM objdump and ELF/SELF program-header parsing.
No retail kernel was read. No Sony image, byte sequence or disassembly is
included in this change. **ASSUMED** names compatibility policy or behavior
that the callers do not establish. No new console measurements were made.

## READ callers and layout

The request is `0x40445302`: group `0x53`, command 2, OUT, 68 inline bytes.
There is no input count, requested entropy length, handle or nested pointer.
The application-level requested count belongs to the wrapper and never reaches
the device. It is at most 64; a non-NULL buffer with count zero is accepted.

| Offset | Size | Direction / meaning established by userspace |
|---|---:|---|
| +0 | 4 | Output result/status. Older wrappers require the entire word to be zero before copying bytes and return a nonzero word as their result. No particular nonzero result value is established. |
| +4 | 64 | Output random bytes. A successful wrapper copies only the caller's requested prefix. |

In the SDK-gated wrapper, all 68 stack bytes are zeroed before ioctl, but
OUT is not input/output: that initialization is not evidence of input fields.
Older wrappers leave the reply uninitialized and explicitly consume +0 after
transport success, establishing that it is an output result rather than a
requested byte count. There is no reason to return random data in +0.

| Image / function VA | READ device behavior |
|---|---|
| `libSceRandom.sprx` +0x150 | SDK-gated wrapper; open +0x239, ioctl +0x253, close +0x271. |
| `libSceSsl2.sprx` +0xe8630 | Same wrapper; open +0xe8719, ioctl +0xe8733, close +0xe8751. |
| `libSceAbstractTwitter.sprx` +0x12940 | Same SDK-gated wrapper; ioctl +0x12a43. |
| `libSceNpWebApi2.sprx` +0x19cc0 | Same SDK-gated wrapper; ioctl +0x19dc3. |
| `GnmCompositor.elf` +0x2b450 | Same SDK-gated wrapper; ioctl +0x2b553. |
| `SceShellCore.elf` +0xdc71e0 | Same SDK-gated wrapper; ioctl +0xdc72e3. This is separate from its sysctl-only copy. |
| `system/vsh/app/NPXS21001/eboot.bin` +0x46930 | Same SDK-gated wrapper; ioctl +0x46a33. |
| `libSceOrbisCompatForVideoService.sprx` +0x1cdb0 | Older wrapper; ioctl +0x1ce11, embedded status consumed +0x1ce1c. |
| `libSceManxWtf.sprx` +0x1ff0 | Older wrapper; open +0x2031, ioctl +0x204b, status +0x2056, close +0x2071. |
| `ScePlayReady.self` +0x2f670 | Older wrapper; ioctl +0x2f6cc, status +0x2f6d7. |
| `swagner.self` +0x6db20 | Older wrapper; ioctl +0x6db7a, status +0x6db85. |
| `system_ex/app/NPXS20113/libBdplus.sprx` +0x13860 | Older wrapper; ioctl +0x138c1, status +0x138cc. |
| `system_ex/app/NPXS20113/libAacs.sprx` +0x18100 | Older wrapper; ioctl +0x1815a, status +0x18165. |

Every device wrapper above opens the literal `/dev/rng` with flags 0
(`O_RDONLY`), once per wrapper invocation. A negative fd is failure. There is
no cached device fd. After any successful open it issues one ioctl, requires
transport return zero to copy data, and closes the fd on both ioctl-success
and ioctl-failure paths. The close result is ignored. No stream read/write or
other RNG command was found in these paths.

The SDK-gated copies call `sceKernelGetCompiledSdkVersion`; successful SDK
lookup with version >= `0x08000000` selects `kern.rng_pseudo`, otherwise they
use the device. On device transport success these copies ignore +0 and copy
from +4; on transport failure they return the ioctl return value (normally
-1). Invalid arguments return 22 below SDK `0x07000000` or on SDK lookup
failure, otherwise `0x817c0016`. Open failure returns 19 below that threshold
or on lookup failure; newer SDKs map errno 23/24 (ENFILE/EMFILE) to
`0x817c001c`, other errors to `0x817c00ff`. The older, ungated wrappers return
`0x800f0916` for invalid arguments and `0x800f0913` for open failure; after
ioctl transport zero they return +0 if nonzero, otherwise copy and return zero.

**READ libkernel:** +0x1a920 (`WB66evu8bsU`) obtains the executable's procparam,
checks size >= 0x14, magic and nonzero version, then reads the SDK word at
+0x10. `open` +0xdd50 passes flags to syscall 5; `ioctl` +0x970 is syscall 54,
with carry errors routed through +0x570 to thread errno and return -1;
`close` +0xd950 wraps syscall 6. The libkernel images have no `/dev/rng`
string or `0x40445302` request; RNG policy is in their userspace callers.

**Correction to the broad wording in `m3-sysctl-sony.md`:** the inspected
`libSceJitBridge` +0x90a0, `libScePlayReady2` +0x506a0 and `libmono-btls-shared`
+0xf6cf0 functions are sysctl-only wrappers, not identical SDK-gated copies.
Likewise SceSysCore +0x8c140 and ShellCore +0xd16660 use sysctl only. A scan of
the decrypted userspace library/application trees for the RNG path and request
found the device consumers in the table. The inspected ScePlayReady2.self
+0x329d0, coredump +0x2d7e0 and gpudump +0x7190 functions are also sysctl-only
(64-byte stack output, length 64, no fd); these images contain neither device
path nor request. This scan does not prove
absence of constructed paths or indirectly constructed ioctl numbers.

Local SHA-256 identities (reference only): libSceRandom `c5c228a1…b642516`,
libSceSsl2 `d9b634ce…3e8d91e`, libkernel `b3e13917…d5c7c2f`,
libSceManxWtf `8572486b…cc1d31`, OrbisCompatForVideoService `3138e941…def2ea`.
Orbdata's call/NID records supply names; the READ conclusions above also
inspect the local images directly and do not assume digest equivalence to
orbdata's normalized analysis input.

## READ title SDK

`/private/tmp/menu-title-services3/pkg-stage/eboot.bin` has SHA-256
`a4ff2d7629ca492a857893dd58b0bd76a5aff2a47141cb01b4603b2c47e6ae91`.
Its fake SELF embeds ELF at +0x120. PHDR 3 (`PT_SCE_PROCPARAM`) has logical
file offset 0x10000, VA 0xc000, size 0x50; mapping through its SELF segment
provider places the procparam at physical +0xc820. Size is 0x50, version 3,
and the SDK word at procparam +0x10 is **`0x01000051`**. This is below both
thresholds above: the title's SSL2 random wrapper takes the device path.
The observed `O_RDONLY` open failure agrees with that independent parse.

## Implementation and ASSUMED policy

`sce_rng.c` / `sce_rng.h` implement the one READ request. Status zero is the
READ success predicate; the 64 data bytes come from native `arc4random_buf`,
as in `kern.rng_pseudo`. The header asserts size 68 and data offset 4.
Native `sys_ioctl` handles the OUT buffer and copyout; no new syscall adapter,
Sony RNG algorithm, fixed seed or random-byte fixture is introduced.

**ASSUMED** policies, not Sony driver measurements:

- `0444 root:wheel`, allowing ordinary titles to use the READ `O_RDONLY`
  interface. This also agrees with the existing `t2_dev_list.expected` entry
  (`mode 0x2124`), but callers alone do not establish permission policy.
- Existing Sony-device isolation: Orbis sysvec checked at open, ioctl and
  stream entry; native and other sysvecs fail `EPERM`. Ruleset 100 unhides only
  `rng`. As with dipsw/devact, a global cdev may be listed by native root in
  prison0 or the jail, but cannot be used by a native process. No host devfs
  rules, existing host nodes, native `/dev/random` / `/dev/urandom`, or native
  syscall behavior are changed. This is operation isolation, not a claim of
  personality-dependent directory listings.
- Full ioctl identity required. Wrong encoded sizes (zero, short or long),
  directions and unknown operations fail logged `ENOTTY`. There is no separate
  size argument to validate. A genuinely short accessible user mapping with
  the correct request is handled by native copyout (`EFAULT` if inaccessible),
  not a driver-side pointer/length guess. Generic FreeBSD fd/metadata ioctls
  still precede the driver, as for the other Sony devices.
- Stream read fails logged `ENODEV`; write fails logged `ENOTTY` when it reaches
  the driver (fd access permissions can reject it earlier). No caller here
  establishes stream behavior. Unimplemented mmap uses the cdev default.
- No per-open RNG state. `cdevpriv` references prevent module unload while an
  fd survives native exec; allocation failure rolls back its reference. Node
  creation participates in module load rollback and normal unload. Unsupported
  diagnostics use the existing shared rate-limited logger.

## Tests and console experiment

`test_rng.py` executes production handlers with I/O/lifecycle doubles and
host `arc4random_buf`, under ASan/UBSan: exact status/data layout, surrounding
guards, nonconstant output, different successive results, encoded size and
direction errors without writes/random draws, native/other sysvec refusal,
stream errors, descriptor lifetime, and creation/cdevpriv failure rollback.
It compiles against real pinned FreeBSD headers, builds both freestanding
guest fixtures and the console payload, checks devfs wiring and requires the
contract's run.py anchor to select the RNG group. `test_sce_preload.py` also
covers RNG load failure unwinding all prior registrations.

The unrun `rng` guest group opens the device from an Orbis image in the Sony
jail, checks two 64-byte outputs, status/guards, faults, altered commands,
stream refusal and close/reopen. `rng_native` requires native root opens to
fail `EPERM` both outside and inside the jail. It deliberately does not require
`ENOENT`, which is not the existing Sony-device policy. The suite checks the
node's mode/owner and has executable device-contract coverage.

`tests/experiments/s28_rng_readonly.c` is an own-payload-process experiment:
open `O_RDONLY`, two known OUT queries with guarded 68-byte buffers, record raw
return/carry and all four status bytes, compare the 64-byte outputs and check
each for nonconstant data, then close. It never logs random bytes. Only after
both normal transports succeed does it issue the same known OUT command with
NULL output. This tests an invalid destination through the normal read-only
copyout path without allocating a too-small object or inventing a command;
**MEASURED (retail 11.00, 2026-11-01, owner's console):** the open returns a
descriptor; both queries return 0 with status bytes `00 00 00 00` and intact
guards; the two outputs differ and neither is constant; the NULL-output query
fails with EFAULT (14); close returns 0. The run is
`tests/experiments/s28_rng_readonly.expected`. The VM handler and the `rng`
guest group already require these results, including EFAULT for a bad output.

Architecture amendment proposed for the supervisor (no architecture edit in
this task): chapter 07's statement that absence of `/dev/rng` does not prevent
start needs qualification. An old-SDK title's SSL2 preload requires this
read-only query, even though newer userspace uses `kern.rng_pseudo`.

## Validation and handoff

Executed locally, all exit status 0:

- `python3 -m unittest discover -s tests/orbis -p 'test_*.py'`: **950 tests,
  OK, 10 skips**, 140.033 seconds. Includes six RNG-specific tests and the
  module rollback test. Existing build helpers emit ResourceWarnings about
  unclosed files; there were no test failures. Log:
  `/private/tmp/s28-rng-unittest.log`.
- `python3 tools/contracts/contracts.py check`: **OK**, 366 syscalls,
  43 structs; includes the new RNG device record and runnable anchor. Log:
  `/private/tmp/s28-rng-contracts.log`.
- `python3 tests/vhost/build_nodraw.py --out /private/tmp/s28-rng-modules`:
  **OK**, current `orbis/orbis.ko` (including `sce_rng.c`) and
  `opgpu/opgpu.ko`, with `commands.json` in that output directory. Log:
  `/private/tmp/s28-rng-build.log`. This compiles modules with captured pinned
  flags; it is not a kernel/image build or boot test.
- `git diff --check`: **OK**.

At implementation time no VM, S24 or console run was performed. **Update
2026-11-01:** S24 svc5 shows the kit title's NP initialisation succeeding with
this device (`sceNpGetState` returns 0; see `s28-title-services.md`), and the
retail run above matches the handler's results.

Changed areas: production device/header and module lifecycle/build glue;
Sony-jail devfs rules; device contract; host harness/tests; Orbis and native
fixtures plus suite build/run wiring; read-only console experiment; this note.
The worker leaves these changes uncommitted for supervisor review.
