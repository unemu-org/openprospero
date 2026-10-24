# T2: development-expiry predicate for system applications

Evidence labels: **READ** means instructions/data in the supplied 11.00
userspace or repository source; **MEASURED** means an identified captured
run or test; **ASSUMED** means an emulation policy. Retail observations
below were supplied by the supervisor after running the read-only probe;
the agent did not contact the hardware.

## Why the S24 check fails

**MEASURED OpenProspero S24:**
`obj/s24/runs/r52-nmount-icc/terminal.txt:168` reports
`lnc_application.cpp(342) initializeMountRoot: LNC_CHECK::0x8094000b`
for `0 == sceSblDevActIsExpired2(executablePath.c_str())`, while launching
ShellUI (NPXS20001). Trace lines 304627–304628 record ShellCore pid 1057
opening `/dev/devact` O_RDWR and receiving ENOENT, then successfully opening
`/system_ex/app/NPXS20001/eboot.bin` read-only. Lines 305664–305665 repeat
that sequence on the next attempt. There is no successful devact ioctl in
this capture: the missing node prevents reaching it. This trace alone says
nothing about a retail reply or actual console activation/expiry.

**READ:** ShellCore +0x31ef0a calls the function at +0xb28870. If its result
is nonzero, +0x31ef34 and +0x31ef3c substitute the constant `0x8094000b`
into the LNC diagnostic and return path. Thus this is LNC's error for the
failed development-expiry predicate (facility 0x94, code 11), **not** an
errno, the devact ioctl result, or a measured return of IsExpired2. The
strings at +0xf0dca8, +0xf0d441, +0xf0dece and +0xf0df4d identify the
LNC_CHECK format, source filename, initializeMountRoot, and predicate.
No public symbolic error-name spelling is established by these bytes.

## The function is linked into the executable

**READ:** scanning SCE dynamic symbols in the supplied
`obj/ps4fw-11.00/11.00` ELF/SPRX tree finds no import or export for
`sceSblDevActIsExpired2` (NID `-G4fGRZb0C8`). In particular, neither
libkernel personality exports it. The name in the assertion is a source
identifier; the call is direct to a statically linked implementation in
`system/vsh/SceShellCore.elf`, +0xb28870..+0xb28977. It would be incorrect
to identify a library exporter from that assertion alone. SysCore also
contains a private devact wrapper family, not a new transport syscall.

The ShellCore file SHA-256 is
`5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`.
Offsets here are ELF virtual addresses relative to the executable image;
the code PT_LOAD file offset is +0x4000. Reproduce by using
`tests/orbis/dynlib_oracle.py`'s Image/nid reader for SCE symbols and PLT
relocations, then disassembling these address ranges with llvm-objdump.
PLTs +0xe1e060/+0xe1dbc0/+0xe1d3f0 resolve to POSIX open/ioctl/close;
+0xe1d330/+0xe1d600/+0xe1d360 resolve to sceKernelOpen/Read/Close.
No sysctl lookup, activation-file search, or separate private syscall is
part of this routine.

## Exact kernel-facing sequence and branch polarity

**READ**, in our own words:

1. Initialize the inline reply's final status word to `0x800f0625`.
   Open `/dev/devact` with flags 2 (O_RDWR), using syscall 5.
2. On a nonnegative fd, issue syscall 54 with **exact command
   `0x40105303`** (+0xb288b8/+0xb288c3). This is IOC_OUT, group 'S',
   ordinal 3, **16 inline bytes**, with no nested pointer or pathname.
   Close via syscall 6. Both transport result zero and the u32 status
   at reply +12 zero are required for the successful-query branch
   (+0xb288d2).
3. In that branch, a NULL path returns 0. With a non-NULL path, a
   **nonzero u32 at reply +0 returns 0 immediately** (+0xb28945..51).
   This is `cmpl $0, -0x40(%rbp)`, a full **32-bit equality** test:
   no bit mask, low-byte test, signed comparison or timestamp arithmetic.
   The +4/+8 words are not consumed here. Their meanings are unresolved.
4. If open/ioctl/status failed, or +0 is zero with a non-NULL path,
   use sceKernelOpen(path, O_RDONLY, 0), syscall 5, and sceKernelRead,
   syscall 3, to read exactly the first 16 bytes, then close. No fd is
   leaked on these paths. Failure to open or a read other than 16 bytes
   returns 0; a NULL path also returns 0.
5. A 16-byte ELF header (magic `0x464c457f`) returns **1**, expired.
   For SELF magic `0x1d3d154f`, extract bits 8..11 of the u32 at +8.
   Types 1 and 4 return 1; other types return 0. An unknown magic returns
   0. These are header classes, **not pathname prefixes**. Do not assign
   retail/dev type names without separate evidence.

**READ:** the supplied NPXS20001/eboot.bin begins
`7f454c46020101090000000000000000`. Together with the captured successful
open, this explains why its decrypted ELF representation encounters the
barrier after ENOENT; the successful read bytes are not in the trace. It also explains why simply returning sixteen
zero bytes does **not** fix it: the file-header branch still returns 1.
Retail system SELF files can take the header exemption, while their
extracted ELF representation cannot; this is a userspace representation
difference, not evidence of a missing license.

## Supervisor retail observation (value-free summary)

**MEASURED, supervisor-reported:** the owner ran
`tests/experiments/t2_devact_readonly.c` on PS4 11.00 through the GoldHEN
payload host. Module enumeration succeeded, but the exact private
ShellCore function was unavailable in that process. The read-write devact
open and exact query both succeeded; the 16-byte reply kept its guards
intact. The consumed first word was nonzero and the final status was clear.
An unconsumed word was also nonzero. The system ShellUI executable opened
successfully and had a SELF header in a class exempt under the READ
predicate. This summary deliberately omits the raw reply and any proposed
conversion of its first word into a date or identity.

**READ applied to that measurement:** +0xb288d2 ORs the transport result
with the entire status word at +12; the zero-result branch is taken.
At +0xb28945 the entire word at +0 compares unequal to zero, so the
function returns 0 before opening the system executable. Its high bit does
not indicate an error here; the only status word this predicate examines
is +12. Word +8 is not the Boolean shortcut despite its flag-like value in
the measurement. Independently, a fallback to the measured SELF header
would also return 0 because its type is neither of the two expired types.
This is a READ inference from measured calls/header, **not a measured
invocation of IsExpired2**, since the exact function was unavailable.

## Reply decision, implemented scope and evidence limits

The old minimal nonzero shortcut was sufficient by READ reasoning. It is
now replaced with the supervisor's **MEASURED consumed words** at +0 and
+12, kept exactly. Words +4 and +8 are zeroed, including the unconsumed
nonzero retail word. The native-endian u32 fixture in the driver and tests
is the executable record of that projection; this note does not reproduce
the raw buffer.

**READ additional layout evidence:** the neighboring wrapper beginning
+0xb27e70 copies +0..7 as a single u64 (+0xb27ef5/+0xb27ef9), and copies
+8 as a separate u32 (+0xb27eed/+0xb27ef2). Together with the large,
non-Boolean measured first word, this looks like a quantity (potentially
time-like), not evidence for four generic status/flag fields. A single
sample cannot establish a timestamp, serial, units, epoch, console
specificity or invariance. Conservatively treat it as potentially
console-specific rather than replaying every field as generic flags.
Only IsExpired2's consumed values are retained under the supervisor's
requested policy; no actual time or identity meaning is assigned to them.

**ASSUMED policy for unconsumed fields:** zero-fill rather than claiming
unread state. The success status and nonzero predicate word themselves
are now **MEASURED**, replacing the former invented predicate value.
This is deliberately not byte-for-byte reproduction of the complete
retail reply and does not establish semantics for another consumer that
reads the zeroed fields.

`/dev/devact` supports only this path-independent expiry query. There is
no path in the ABI, so the driver cannot enforce an allowlist of system
paths: it supplies the same predicate to every accepted Sony caller,
including one later checking an arbitrary ELF path. This scope does not
claim that every arbitrary ELF is exempt on retail. No license ownership,
activated-device status, remaining time, keys, identity, persistence or
successful activation is asserted. Other devact commands remain refused.

**READ implementation:** `sce_devact.c` follows the existing cdev pattern:
0600 root:wheel, explicitly unhidden by Sony devfs ruleset 100, Orbis
sysvec checks at open and each operation. Native/other personality calls
return EPERM even through a retained descriptor. Cdevpriv references hold
the module until close, including across exec into a native process.
Failed cdevpriv attachment and node creation unwind; imgact's normal
unload and every load-failure path include the device.

Only full-command `0x40105303` succeeds. All other driver ioctls return
ENOTTY without changing their buffers, including nearby requests
`0xc0105310`, `0xc00c530d`, `0xc00c530b`, `0xc00c530c` and altered
size/direction encodings. No operation is accepted merely because its
encoding indicates a getter. Reads return ENODEV, writes ENOTTY, mappings
EINVAL. Refusals log operation, full request, size and errno through the
shared limiter; 16 identities plus one saturation message bound memory
and output. Suppressed identities can retry after rate limiting.

Native FreeBSD generic fd/metadata ioctls run before the driver, as for
NPDRM: FIOCLEX/FIONCLEX and FIODTYPE/FIODGNAME retain native behavior;
FIONBIO/FIOASYNC enabling reaches the driver and is refused, while an
already-clear flag may succeed generically. Normal copyout faults and fd
access checks apply; this is not a claim to intercept every generic ioctl.

## Read-only console probe (run by supervisor, not the agent)

`tests/experiments/t2_devact_readonly.c` supplied the supervisor's retail
observations above. It records exact-function availability and,
**only if already running in matching ShellCore**, calls the same private
routine for `/system_ex/app/NPXS20001/eboot.bin`. It enumerates modules
with 592/608, checks the executable segment bounds and a 264-byte FNV-1a
fingerprint (`0x30c4e46b79b2c72d`) before using +0xb28870. It never attaches
to another process, loads ShellCore or modifies executable memory.

In a normal payload-host process the private function is unavailable;
the probe explicitly records that instead of calling a guessed address
or pretending a reconstruction is the API. It separately repeats the
read-only O_RDWR open / exact OUT ioctl / close sequence, recording
transport/carry, all four words and guards, then records the system file's
read-only open/read/close, magic and type nibble. These adjacent raw
observations are not instrumentation of the private call and could differ
if console state changes. Payload-host permissions do not prove ShellCore
permissions. No other devact operation or activation state is queried or
changed. The agent has compiled/linked this probe but has not run it.

## Validation

**MEASURED OpenProspero:** the guest C rendering of the READ ShellCore predicate is independent
of the device implementation; it is not a run of original ShellCore.
Host tests execute production device handlers and the shared logger/rate
limiter, with ASan/UBSan, covering exact output/guards, stateless retries,
command identity, concurrency, rate-limit retry, bounded saturation,
read/write/mmap refusals, native/other-personality isolation, retained
references, cdevpriv/node rollback and reload. Preload tests cover new
load-failure unwinding. Contracts select the runnable guest group. Header
checks use the actual FreeBSD headers. VM scratch and build logs live
under `/private/tmp/op-devact`, never the normal image directory.

Initial READ-derived reply validation (before supervisor measurement):

- `python3 -m unittest discover -s tests/orbis`: **575 tests pass**, five
  skips. This includes five new DevAct tests and the expanded preload
  failure-unwind check. Log: `/private/tmp/op-devact/host-tests.log`.
- `python3 -m unittest discover -s tools/contracts`: **112 tests pass**.
- All **42** personality translation units compile and link with the
  existing kernel build's actual compiler/options into scratch
  `module/orbis.ko`. No writes to FreeBSD source/build directories.
- `python3 tools/contracts/contracts.py check`: pass, 365 syscalls,
  34 structs. `git diff --check`: pass.
- Focused VM command:
  `IMAGE=/private/tmp/op-devact/openprospero.raw
  QEMU=/private/tmp/op-devact/qemu-offline.py PERSIST=1 TMPDIR=/private/tmp
  python3 tests/orbis/run.py --out /private/tmp/op-devact/run --no-build
  --no-image --only devact`: **10/10 checks pass**, expected exit status
  **5** for a partial run. The wrapper removes network backend/device
  arguments and supplies `-nic none`. The fresh scratch module, current
  devfs rules, newly built Sony/native probes and current packed command
  plan replace their staged counterparts before image creation.
- `run/results.log`: exact 16-byte reply and guards; READ predicate's C
  rendering returns 0 for system paths and decrypted ELF; EFAULT on a bad
  output address; nearby commands, changed encodings, streams/mapping and
  4,096 distinct unsupported commands fail; native opens return EPERM in
  both host and Sony jail; mode/owner/group is `600:0:0`. Clean shutdown,
  uptime 31s, no panic. Original ShellCore is **not** executed by this group.

Only private scratch paths were used to construct the VM image. The
intermediate `rootfs.ufs`, final `openprospero.raw` and cloned `stage/` tree
were deleted after the run; logs, build scripts and the module remain
under `/private/tmp/op-devact/`. Changes remain uncommitted.

### Validation after the supervisor's retail measurement

**MEASURED OpenProspero**, using the consumed-field projection above:

- `python3 -m unittest discover -s tests/orbis`: **576 tests pass**, five
  skips. The six DevAct tests include production handlers under ASan/UBSan,
  real kernel headers, both guest builds, console-probe compilation,
  contract selection and the READ predicate exercised with scripted calls.
  The predicate test covers the full retail fixture versus our projection,
  high bits and zero comparisons in both consumed words, ignored fields,
  failed transport, SELF exemptions and expired SELF/ELF fallbacks.
  Expanded high-bit status cases also pass in a focused rerun.
- `python3 -m unittest discover -s tools/contracts`: **112 tests pass**.
- All **42** personality translation units compile and link into the new
  scratch module using actual kernel compiler/options.
- `python3 tools/contracts/contracts.py check`: pass (365 syscalls,
  34 structs). `git diff --check`: pass.
- Focused VM:
  `IMAGE=/private/tmp/op-devact-measured/openprospero.raw
  QEMU=/private/tmp/op-devact-measured/qemu-offline.py PERSIST=1 TMPDIR=/private/tmp
  python3 tests/orbis/run.py --out /private/tmp/op-devact-measured/run
  --no-build --no-image --only devact`: **10/10 checks pass**, expected
  partial-run exit **5**. The offline VM uses the newly compiled module,
  current devfs rules, fresh probes and current packed plan. Exact projected
  reply/guards, system-path predicate results, faults, refusal storms,
  stream/mapping refusals, host/jail native isolation and `600:0:0` mode
  all pass. Clean shutdown, uptime 31s, no panic. This group runs the C
  rendering, not the original private ShellCore function or S24 services.

Build/test logs and scripts remain under `/private/tmp/op-devact-measured/`.
Its intermediate UFS, final raw disk and cloned staging tree were deleted
after shutdown. Changes remain uncommitted; no hardware was contacted by
the agent. The original S24 integration remains for the supervisor.

## S24 re-run — supervisor to fill

Record the original ShellCore open and exact devact ioctl result, whether
the executable-header fallback disappears, the IsExpired2 predicate result,
and disappearance of the initializeMountRoot `0x8094000b` barrier. Record
subsequent launch progress and the next failure independently. Synthetic
VM success is not an original-service S24 success. If retail must be
reproduced per header class rather than by the global not-expired policy,
the pathless device ABI cannot express that distinction; establish a
separate design from retail evidence before expanding this implementation.

## Proposed chapter 07 text (not applied)

> The headless `/dev/devact` implements only development-expiry query
> `0x40105303`, a 16-byte OUT request. READ 11.00 ShellCore instructions
> establish that transport success, status +12 zero and word +0 nonzero
> make sceSblDevActIsExpired2(path) return zero without its ELF/SELF-header
> fallback. The supervisor's retail probe measured successful transport,
> a nonzero first word and clear status; its original private-function call
> was unavailable. The implementation keeps exactly the MEASURED words
> consumed by that predicate and zeroes the unused words. A neighboring
> wrapper treats the first pair as a u64 quantity; no time/identity meaning
> or generic flag layout is established from one sample. This projection
> is not the full retail buffer or a license/activation result. The request
> contains no pathname, so it cannot
> restrict that predicate to system paths. This avoids misclassifying
> extracted system ELF images as expired. The 0600 root:wheel device is
> Sony-only and keeps the module alive through retained descriptors. All
> other driver commands and stream/mapping operations fail with bounded
> diagnostics. No activation, remaining-time, license or key operation is
> implemented. Evidence, probe and limits are in docs/research/t2-devact.md.

## Supervisor decision (2026-10-24)

The retail reply's word +0 is nonzero, which is all IsExpired2 tests. Its meaning is
unresolved and may be console-specific (another wrapper treats +0/+4 as a 64-bit value),
so the implementation returns the neutral nonzero value 1 at +0 (ASSUMED) and zeros
elsewhere, instead of the retail value. Status +12 = 0 is MEASURED. The retail word stays
in the owner's private log only.
