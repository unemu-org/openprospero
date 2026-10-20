# M3 — Orbis sysctl reads (op-gf6.9 and the READ part of op-gf6.5)

Scope: Orbis syscall 202 only, on `m3/sysctl-sony`. The adapter translates
before dispatch to FreeBSD. It registers no sysctl nodes and does not change
native `sys___sysctl`, `sys___sysctlbyname`, or the FreeBSD source tree.
Implementation: `kernel/sys/compat/sce/sce_sysctl.c`. Other Orbis reads keep
native dispatch. Writes retain their previous dispatch; their policy is the
separate known gap op-s98.11. Name2oid's `new` is an input name, not a value write.
The old pagesize adapter's zero-newlen exception is preserved.

## Read namespace and evidence

| MIB / name | Result | Evidence / decision |
|---|---|---|
| `{1,14,35,pid}`; `kern.proc.appinfo` plus appended pid | Exactly 0x48 opaque bytes of the target's SCE appinfo | **MEASURED size**: `tests/experiments/s05_init_values.expected`, V2. **ASSUMED contents/policy**: zero default, visible Orbis targets only, as detailed below. Sony number/read shape documented in S05/S16. |
| `{1,14,41}`; adapter alias `kern.proc.41` | Exactly four bytes, int32 zero | **MEASURED**: S05 V3, PS4 11.00 game process. The Sony name, meaning and behavior for other process classes are unknown. The numeric name is adapter policy, not a Sony measurement. No pid is accepted. |
| `kern.sdk_version` | Exactly four bytes, `0x11008001` | **MEASURED** firmware stamp and procparam/compiled SDK in S05 V5. S98-17 section 4 records this name's use in the firmware stamp. **ASSUMED policy**: fixed 11.00 personality firmware, not the executable's compiled SDK. Name2oid returns adapter-private `{1,0x53434501}`; this number is **not** a Sony measurement and is never installed in the native namespace. |
| `kern.proc.ptc` | Name2oid returns `ENOENT`, logged via `sce_unsupported` | **ORBDATA** establishes use of the name, not its numeric MIB, width, value, or meaning. **ASSUMED unavailable policy**; no fake zero. S05's local startup prototype tolerated its absence; that is not a PS4 measurement of `ENOENT`. |
| `vm.ps4dev.trcmem_total`, `vm.ps4dev.trcmem_avail` | Name2oid returns `ENOENT`, logged via `sce_unsupported` | S02/S05 describe both direct-memory lookup names; width/value/MIB are not measured here. **ASSUMED unavailable policy** until direct-memory accounting exists. No invented memory budget or available-byte count. |
| `machdep.tsc_freq` | Native name2oid, then native uint64 Hz value (8 bytes) | **FREEBSD source**: `sys/x86/x86/tsc.c`, `sysctl_machdep_tsc_freq`. Native handler returns `EOPNOTSUPP` if frequency is zero. Do not substitute console Hz for the host TSC. |
| `{6,7}` / `hw.pagesize` | Four bytes, 16384 | Existing S07 adapter; size handling now uses the shared FreeBSD-style output helper. Console value is in `tests/experiments/pages16k.expected`. |
| `kern.smp.cpus`, `kern.sched.cpusetsize`, `{1,37}` (`kern.arandom`) | Native reads/name2oid | Existing passthrough. No new Sony value assumptions. |

Name2oid is `{0,3}`, with the name bytes in `new/newlen`. It accepts names
with/without a terminating NUL and a trailing dot, as FreeBSD does.
`kern.proc.appinfo` resolves to `{1,14,35}`; the caller appends a pid.
The supported scalar firmware name resolves to the adapter-private numeric MIB.
Unsupported Sony names return the explicit error above, rather than falling
through to a possible unrelated native node. Unknown names still use FreeBSD.
There are no established numeric MIBs for ptc/trcmem in the checked evidence;
this change does not invent them. No other startup `trcmem_*` names were found
in the repository research. Direct `__sysctlbyname` is outside this adapter;
libkernel's documented path uses 202 name2oid followed by a numeric 202 read.

## OID metadata (independent review P2)

At `dff37df`, numeric reads were translated but metadata still used the host
tree: `{0,1,1,14,35,pid}` named appinfo as `kern.proc.env.pid`, MIB 41 named
itself `kern.proc.sigtramp`, and oidfmt of the SDK name2oid result failed with
native `ENOENT`. The fix keeps all metadata translation inside Orbis 202;
it adds no native nodes or changes to native syscall dispatch.

One adapter table now supplies name2oid, name, kind/format and descriptions
for each Sony leaf. These are **ASSUMED adapter metadata**, not console
measurements of Sony names, flags or format strings:

| OID | `{0,1,...}` name | `{0,4,...}` type / format | Value size |
|---|---|---|---|
| `{1,14,35}` or `{1,14,35,pid}` | `kern.proc.appinfo` or `kern.proc.appinfo.pid` | `CTLTYPE_OPAQUE` / `S` | 72 bytes when a pid is appended |
| `{1,14,41}` | `kern.proc.41` | `CTLTYPE_INT` / `I` | 4 bytes |
| `{1,0x53434501}` | `kern.sdk_version` | `CTLTYPE_INT` / `I` | 4 bytes |

Oidfmt returns a four-byte unsigned kind (`CTLFLAG_RD | CTLFLAG_MPSAFE` plus
the type), then the NUL-terminated format. `S` means uninterpreted opaque
bytes, without an invented structure layout. Oidfmt does not encode length;
value size queries establish the sizes above. Metadata accepts the appinfo
prefix without a pid; reading its value still requires one. Metadata for a
pid instance does not access or authorize the process; the value read does.
Extra components on these shadowed OIDs return `EINVAL` instead of leaking
host metadata. Other OIDs, including `hw.pagesize`, retain native metadata.
Name2oid rejects the shadowed native names `kern.proc.env` and
`kern.proc.sigtramp` with `ENOENT` for Orbis callers, so those names cannot
resolve to Sony values under a misleading identity. `kern.proc.41` round-trips
as an explicitly numeric adapter alias with no claim about Sony semantics.

`{0,5,...}` returns adapter descriptions and `{0,6,...}` returns `ENOENT`
because no aggregation label is defined, matching an unlabeled FreeBSD OID.
`{0,2,...}` and `{0,7,...}` (next/nextnoskip) merge the Sony leaves with a
live `kernel_sysctl` native walk, choosing the first numeric OID strictly
after the cursor. Colliding native numbers appear once; the private SDK leaf
is included even though it is absent from the native tree. Only the appinfo
handler prefix is enumerated, not individual pids. Native iteration errors
other than end-of-tree `ENOENT` are preserved. All successful metadata uses
the existing size-query, prefix-copy/`ENOMEM`, and copy-fault helper.

Local stable/15 source establishes these wire conventions in
`sys/kern/kern_sysctl.c` (`sysctl_sysctl_*` handlers). Its
`lib/libc/gen/sysctlnametomib.c` uses `{0,3}`; its
`sbin/sysctl/sysctl.c` consumes name, oidfmt, oiddescr and next/nextnoskip.
Supporting the whole metadata set avoids depending on one libkernel call
sequence; this is not a claim that the Sony libkernel uses every operation.
Native callers retain FreeBSD's `env`/`sigtramp` names, formats, descriptions
and iteration because they never enter this adapter.

## Appinfo lifetime, contents and access

`struct sce_proc` owns `uint8_t appinfo[0x48]`, protected by its existing sx
lock. `sce_proc_get` uses `M_ZERO`; the activator creates a fresh state after
the previous image's `sv_onexec_old` detaches its state. Thus each exec starts
with zero appinfo. No allocation is done when reading another process.
Readers use `pfind`/`PROC_LOCK`, verify Orbis `p_sysent`, apply `p_cansee`, and
take `sce_proc_hold` before dropping the proc lock. They copy a snapshot under
the sx lock and release the state before copying to userspace. A concurrent
exec/exit cannot free that snapshot's source while it is being read.

Policy (**ASSUMED**, not established by the available console experiment):

- Own positive pid and other visible live Orbis pids return their stored blob.
- Missing, nonpositive (including -1), exiting, non-Orbis, or detached-state
  targets return `ESRCH`. Never reinterpret a native `p_emuldata` as SCE state.
- Access to an existing Orbis target follows FreeBSD `p_cansee`, including its
  `EPERM` / jail-visibility `ESRCH` decisions. There is no blanket cross-uid read.

S05 V2 measured one game's nine little-endian uint64 words, not universal
initial values:

| Byte offset | Measured word | Default here / reason |
|---|---|---|
| 0x00 | `0x0000000160000504` | Zero; flags/type encoding and initialization policy not established. |
| 0x08 | `0x0000000000000000` | Zero; no field interpretation established. |
| 0x10 | `0x303031325358504e` | Zero; title-specific bytes (ASCII `NPXS2100`), no title policy in this change. |
| 0x18 | `0x0000ff0000020032` | Zero; no field interpretation established. |
| 0x20 | `0x8000000000000000` | Zero; no field interpretation established. |
| 0x28 | `0x0000000100000000` | Zero; no field interpretation established. |
| 0x30 | `0x000000000000004a` | Zero; no field interpretation established. |
| 0x38 | `0x0000100000200000` | Zero; no field interpretation established. |
| 0x40 | `0x0000000000000000` | Zero; no field interpretation established. |

All 72 bytes are deliberately zero at exec, as requested; this is an explicit
compatibility baseline, not a reproduction of that measured game. S05 notes
that bit 0x2 at +4 affects a libkernel mmap hint; it is clear in this baseline.
There is no appinfo write API in this change. There is currently **no SCE fork
copy hook** in this checkout; no fork behavior was added. The existing general
personality/fork gap remains op-s98.9. When that hook is implemented it must
copy this blob with the rest of the per-process personality state.

## Orbdata and contracts

At `contracts/orbdata.lock` (`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`):

- `measured/ps4/libkernel/kernel.json#kernel.calls.found[119]` records
  `kern.proc.ptc`; entries 121, 122, 124 record `kern.sdk_version`. These facts
  establish names/use, not values or Sony OID numbers.
- `measured/ps4/libkernel/structures.json#structures.libkernel:G-MYv5erXaU:arg1`
  has **no callee accesses**, and explicitly does not establish a size. Its
  caller writes zero the first 72 bytes and also write beyond that region;
  chapter 11 forbids treating those later writes as appinfo fields or a size.
  Exact 0x48 size therefore rests on the S05 console result, not an invented
  orbdata size assertion. The C assertion checks the opaque array's exact size.

The current contract reader loads `[[syscall]]` and `[[struct]]`, with no
sysctl-MIB record/validator. No inert new record schema was added. Syscall 202
stays `partial`, with its existing orbdata stub fact and a new executable
anchor `tests/orbis/images/sysctl_sony.c#Sony sysctl read contract`.

## Validation and supervisor questions

Host: `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis -p test_sysctl_sony.py -v`.
It executes the complete production adapter with kernel I/O/process doubles:
values, query lengths, short prefixes/ENOMEM, bad pointers, absent/exiting/
non-Orbis targets, visibility errors, independent stored target contents,
reference/lock balance, name2oid, and unchanged write/native dispatch. Metadata
tests cover name2oid/value/name/oidfmt round trips for all three Sony leaves,
appinfo pid suffixes, exact kind/format bytes, descriptions, absent labels,
queries/short buffers/faults, malformed shapes and native metadata passthrough.
A native-tree double exercises ordered next/nextnoskip merging, collision
deduplication, the private SDK leaf, pid cursors and native errors. It models
`kernel_sysctl`'s separate input capacity and returned byte count. The suite
also checks production C against actual local stable/15 kernel headers and
both guest translation units with `-fsyntax-only` and warnings as errors.
`tools/contracts/contracts.py check` passes.

Guest fixtures are built by `tests/orbis/build.py` and wired into `run.py`:
`sysctl_sony` reads each supported MIB directly and through each supported
name, checks exact bytes/sizes, short buffers and faults, and checks explicit
ENOENT for ptc/trcmem. It checks name2oid/value/name/oidfmt round trips for
appinfo (prefix and pid), MIB 41 and SDK, with size/prefix/fault tests for the
metadata too, descriptions, absent labels and next/nextnoskip for all three.
It reads a separately launched Orbis process and rejects
the native shell's pid. The expected uint64 TSC Hz comes from the native
`sysctl -n machdep.tsc_freq`, not a guessed constant. `sysctl_sony_native`
reads `{1,14,35,self}` and requires its exact NUL-delimited environment marker,
proving the numeric collision still means `KERN_PROC_ENV` for native sysent.
It also queries `{0,1,1,14,35,self}` and requires `kern.proc.env.<self>`.
The native shell launches the Orbis peer, so this test needs no Orbis fork.
Guest/VM/console execution is intentionally **not performed** for this task.
The complete `tests/orbis` host suite ran 39 tests (2 fixture-dependent skips);
the contract unit suite ran 82 tests. Both suites passed. Python syntax and
`git diff --check` also passed. This is not a full kernel build or a guest
execution result.

Questions for the supervisor:

1. Obtain console measurements for cross-pid/cross-uid/non-Orbis appinfo reads
   before claiming Sony access-policy parity; current `p_cansee`/ESRCH is a
   deliberate host visibility policy.
2. Establish field semantics and a title-specific appinfo initialization
   policy; do not transplant the nine S05 game words into every executable.
3. Measure ptc/trcmem numeric MIBs, widths, and values; until then these names
   remain explicitly unavailable. S05's prototype tolerating failure does not
   establish that every title tolerates it.
4. Keep write policy (op-s98.11), fork state ownership/copy (op-s98.9), and
   future non-game-process MIB 41 semantics separate from this read change.

Beads inspection/status changes were blocked by the sandbox: this review's
`bd show op-gf6.9` and `bd update op-gf6.9 --claim` report
`openat LOCK: operation not permitted`
against the shared database outside this writable worktree. No issue data was
imported, copied, or synchronized to work around that restriction.


## Changed files

- `kernel/sys/compat/sce/sce_sysctl.c`, `sce_sysctl.h`: Orbis read adapter,
  private name namespace, metadata/iteration, size assertions and shared output
  semantics. The P2 follow-up edits only the C implementation.
- `kernel/sys/compat/sce/sce_dynlib.h`, `sce_dynlib.c`: process-owned appinfo
  storage and explicit documentation of zero initialization.
- `kernel/sys/compat/sce/sce_vm.c`,
  `kernel/sys/compat/orbis/orbis_misc.c`, `kernel/sys/modules/orbis/Makefile`:
  move 202 out of the VM file, update its pointer and build wiring.
- `contracts/orbis/syscalls.toml`: 202 read scope, partial status and guest anchor.
- `tests/orbis/images/sysctl_sony.c`, `sysctl_sony_native.c`: Orbis value and
  metadata round trips and native environment/name collision regressions.
- `tests/orbis/test_sysctl_sony.py`: production adapter host execution and
  real-header compilation checks.
- `tests/orbis/test_sce_unresolved.py`: include path for the new production
  header dependency in the existing extracted relocation harness.
- `tests/orbis/build.py`, `run.py`: guest fixture build and execution wiring.
- `docs/research/m3-sysctl-sony.md`: this evidence, policy and handoff record.
