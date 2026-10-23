# T2 — minimal empty NPDRM interface (op-mol.43)

2026-10-23, PS4 11.00, branch `t2/npdrm`. Owner decision: expose an
empty Sony-only interface without keys, licenses, RIF processing, activation
or decryption. **READ** means original userspace or our source; **MEASURED**
means the cited retail fixture or an explicitly identified OpenProspero test;
**INFERRED** is a control-flow interpretation; **ASSUMED** is implementation
policy; **OPEN** is not established. No retail kernel was inspected.

## Consumer gate, before implementation

**READ**, original decrypted `system/vsh/SceShellCore.elf` under local
`obj/ps4fw-11.00/11.00/`, SHA-256
`5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`.
Addresses below are image-relative ELF VAs, not runtime PCs. Rechecked with
LLVM objdump and the ELF dynamic relocations; the wrapper's imported target
at H+0xe1dbc0 resolves to `ioctl`. The reached NPDRM/Rif code is linked into
ShellCore; there is no separate `libSceNpDrm` image in the supplied system
library inventory. No Sony code, byte sequence or disassembly is reproduced
here or added to the repository.

| Location | Consumer behavior, in our words |
|---|---|
| H+0xd15750…0xd15779 | Opens `/dev/npdrm` read-write and caches the descriptor. |
| H+0xd15830…0xd1588a | Allocates one four-byte word, initially zero. Issues `0xc0044e05`, passing its address. A negative cached fd returns `0x800f0a13`; nonzero ioctl transport returns `0x800f0a05`; successful transport returns the word itself. |
| H+0x7d9d50…0x7d9e08 | Calls that wrapper and translates selected negative domain errors. All nonnegative results, including zero, pass through unchanged. |
| H+0x6e1118…0x6e112f | In normal/default backup mode, RifManagerInit requires this operation. It rejects a negative result; zero continues the remaining initializer calls. It does not test license-present, activation, validity or debug bits. |
| H+0x6e1330…0x6e1343 | A second caller invokes the same operation and discards its result before continuing its own work. |
| H+0xd15e20…0xd15eae, H+0x7133f4…0x7134b4 | A **different**, twelve-byte command, `0xc00c4e0f`, retrieves two status words plus an operation result. Its consumer separately interprets a state and a detail/error value. A diagnostic identifies this as `sceSblNpDrmGetInitStatus`. This command stays unsupported. |

**READ field layout for 0xc0044e05:** offset 0, width 4, signed operation
result; total size 4. There are no additional fields, pointers or state
flags in the buffer the original wrapper supplies. Zero is **operation
success**, negative values are failures; no observed enumeration assigns
zero to “activated”, “license present”, “license valid” or development mode.
The above consumer does not establish a license count or an “empty” enum
value. Calling this an activation query would conflate it with a different
interface. **INFERRED:** accepting this operation lets initialization
proceed; it does not itself assert possession of a license. The exact
internal retail operation and its side effects remain **OPEN**.

**ASSUMED: empty/no-license state** describes the owner-selected interface
policy, not a measured retail state encoding. Returning a zero operation
result is supported by the consumer's success convention. No claim is made
that the result enumerates license absence. The gate found no positive
activation/license/debug interpretation of zero. Every other NPDRM operation,
including the separate state query, remains refused rather than fabricated.

**MEASURED retail provision:** `tests/experiments/t2_dev_list.expected:92`
lists a character device with mode 0600, uid/gid 0. That probe does not open
the node or establish any ioctl result. **MEASURED OpenProspero r43:** the
earlier open fails ENOENT, and the negative cached descriptor explains the
later RifManager error; see [r43 E2/E3](t2-diag-r43.md).

## Implementation policy and lifetime

`sce_npdrm.c` creates `npdrm` as 0600 root:wheel; ruleset 100 unhides it in
the Sony jail. Open and driver ioctl/read/write/mmap check the Orbis sysvec,
so a native root caller is refused with EPERM, including a caller retaining a
descriptor across exec. Open-file cdevpriv references keep module code
loaded even after native exec. Failed cdevpriv installation rolls back its
hold. Module load failure unwinds already-created devices; unload drains
the node before destroying its diagnostic mutex.

Only exact `0xc0044e05` zeros its four-byte kernel ioctl buffer and returns
0. The native syscall layer copies the buffer; there is no embedded user
pointer or direct userspace access in the handler. Every other command that
reaches the driver returns ENOTTY, including direction/length variants.
Read/write return ENODEV and mmap EINVAL. These are **ASSUMED** refusal policies.

**READ FreeBSD generic exceptions:** `kern_ioctl` (`sys/kern/sys_generic.c`)
handles FIOCLEX/FIONCLEX by setting/clearing FD_CLOEXEC without the driver.
FIONBIO/FIOASYNC return success without the driver when the requested boolean
already matches FNONBLOCK/FASYNC. Both flags start clear on the tested fresh
open, so an integer argument of zero succeeds; nonzero reaches NPDRM and
returns ENOTTY, leaving the flag clear. `devfs_ioctl`
(`sys/fs/devfs/devfs_vnops.c`) handles FIODTYPE, returning the driver's type
bits (D_OTHER, zero here), and FIODGNAME, copying `npdrm` including its NUL to
the supplied buffer. FIODGNAME returns EINVAL for a length below six and
EFAULT for an invalid destination. Its FreeBSD32 form is likewise generic
when COMPAT_FREEBSD32 is enabled; no 32-bit Sony ABI is claimed or tested.
Normal descriptor validation and ioctl copyin/copyout errors also precede
or follow the driver. Generic paths do not execute the driver's personality
check, including on a descriptor retained across native exec; they disclose
only generic descriptor/device metadata. These exceptions remain intact.

Diagnostics retain at most 16 full command values under a mutex, with no
allocation. A command occupies a slot only after the shared unsupported
logger emits its line; a rate-limited command can be retried. Lookup,
emission and insertion are serialized to prevent duplicate concurrent logs.
After all slots are occupied, a saturating unsigned counter counts calls
for commands outside the table (not distinct commands). A single warning,
`npdrm: further unsupported commands not individually logged`, is retried
until the shared limiter accepts it, then suppressed for the module lifetime.
Already recorded commands remain suppressed. Table and counters reset on
load. Only command numbers and diagnostic counters are retained; no DRM data
or persistent device state exists.

## Validation

**MEASURED OpenProspero review-fix validation, 2026-10-23:**

- `python3 -m unittest discover -s tests/orbis -p 'test_*.py'`: **522 tests,
  no failures, five skips**. This includes the four focused NPDRM checks:
  ASan/UBSan execution of the production handlers, shared unsupported logger
  and FreeBSD `eventratecheck` limiter; real kernel-header compilation;
  guest-probe compilation; and the runnable contract anchor. The host supplies
  clock ticks and the final log sink, not an always-accepting logger.
- Host assertions cover shared-budget exhaustion by another subsystem, later
  retry and emission of the same command, concurrent deduplication, over 8,000
  distinct commands while retaining exactly 16 slots, one saturation warning
  after limiter rejection/retry, counter saturation without wrapping, and
  load/unload reset. Status guards, native-exec descriptor holds and failed
  load/open rollback remain covered.
- The full host run exposed an existing dmem contract test's positional
  assumption after NPDRM became the first device record. It now selects
  `dmem` by name; the full rerun above passes.
- All 38 personality module translation units compiled with the existing
  kernel build's compiler/options and warning policy, and linked successfully.
  Outputs stayed under `/private/tmp/op-npdrm/module/`; neither FreeBSD sources
  nor the shared object tree was modified. The build record is retained as
  `/private/tmp/op-npdrm-review/module-build.log`.
- `python3 tools/contracts/contracts.py check`: pass (365 syscall records,
  34 structs). `git diff --check`: pass.
- Focused VM command: `IMAGE=/private/tmp/op-npdrm-review/openprospero.raw
  python3 tests/orbis/run.py --out /private/tmp/op-npdrm-review/run --no-build
  --no-image --only npdrm`. **10/10 checks pass**, exit **5** as specified for
  a partial run; clean poweroff, no panic. The private image used the rebuilt
  complete personality module, current devfs rules, freshly built probes and
  current dispatch plan. This was not the full merge gate.

Guest `run/results.log:59–77` under `/private/tmp/op-npdrm-review/` records
zero transport/four zero bytes, repeat queries, EFAULT, unsupported-command
ENOTTY, zero FIONBIO/FIOASYNC success with unchanged flags, FIOCLEX/FIONCLEX
flag changes, FIODTYPE/FIODGNAME results and name-buffer errors, 4,096 distinct
unsupported commands followed by a successful empty query, stream/mmap refusal,
and native root open denial outside and inside the jail. All three probe
return codes are zero; mode/owner/group are `600:0:0`.

The intermediate UFS, final raw disk and private staging tree were deleted
after the run. Logs remain under `/private/tmp/op-npdrm-review/`. These are
synthetic tests, not evidence of successful original RifManager initialization
or retail semantics. No hardware console was used.

## S24 re-run (r44, 2026-10-23)

No S24 success is asserted. Record the original ShellCore device open,
query transport/result, RifManagerInit, Rif IPC server publication and next
PsnCore barrier here. No license, key, account, entitlement or RIF files
should be seeded to make this run pass.

## Proposed chapter 07 amendment text (not applied)

> **2026-10-23, empty NPDRM interface (op-mol.43, owner decision).**
> `/dev/npdrm` is a 0600 root:wheel Sony-only cdev, exposed by devfs ruleset
> 100. Original ShellCore opens it read-write and uses `0xc0044e05` with a
> single signed four-byte operation result during RifManager initialization
> (READ). The empty/no-license interface returns zero transport and a zero
> result for this command only (ASSUMED policy, not a measured license-state
> enum). It holds no keys or licenses and performs no activation, RIF
> processing or decryption. Other driver ioctls return ENOTTY, with bounded
> diagnostics; FreeBSD generic flag and devfs metadata ioctls retain their
> behavior as detailed above. Read/write/mmap refuse. Personality checks apply
> to open and driver operations; open-file references prevent unload across native
> exec. Research and tests: `docs/research/t2-npdrm.md`, the `npdrm` group in
> `tests/orbis/run.py`. S24 integration remains for the supervisor.

Supervisor result: run `r44-npdrm`, image `tmp/integ11` (main a5ad5bc + this branch +
`t2/evf-named`). MEASURED: no `0x800f0a13`; ShellCore logs `PsnCore 613 msec`, then
NetService and BGFT. ShellCore lives 34 s (r43: 10.8 s) and then aborts on
`[ScePthread] Error: This mutex is already destroyed` (diagnosis: t2-diag-r44.md).
