# T2 boot-mode sysctls (op-mol.45)

2026-10-23/24; PS4 11.00; worker branch `t2/bootmode`, base `b685a50`.
Read [r45 diagnosis](t2-diag-r45.md), especially E2/E3, first.
**READ** means our source, pinned orbdata or original Sony **userspace**;
**MEASURED-OP** means OpenProspero execution; **ASSUMED** means a provisional
personality policy; **OPEN** means unresolved. **MEASURED-CONSOLE** marks the
supervisor's read-only retail probe (2026-10-24, section "Retail probe result"):
it confirmed the four-byte width and the normal-boot value 0 of all three names.
Private MIB numbers, metadata, error policies, write semantics and authorization
stay ASSUMED or OPEN.

## Evidence and scope

**MEASURED-OP, existing r45 capture:**
`obj/s24/runs/r45-namedobj/trace.txt` in the supervisor's shared object tree
records SysCore's `kern.backup_restore_mode` lookup at physical line 567;
ShellCore queries it at 2964, 3271, 3482, 4411, 5269 and 5664. Each name
lookup fails `ENOENT`. DataTransfer's line-170/546 failure follows the lookup
at 5267-5269, as r45 E3 explains. ShellCore's `kern.init_safe_mode` lookup
fails at 7166-7168, before its reboot request. These are OpenProspero errors,
not retail values or retail error-policy measurements.

The additional related boot-policy read is **`machdep.curr_manumode`**:
ShellCore name lookups fail at trace lines **3290-3292** and **5170-5172**.
An explicit census of ShellCore/SysCore `sysctl name` rows found no other
recovery/boot-state name. `machdep.bootparams.is_main_on_standby` at line 76
belongs to **SysAvControl**, not ShellCore/SysCore. Its standby lifecycle is
outside this task. Hardware/QA predicates (`machdep.rcmgr_*`), telemetry and
memory queries are also separate contracts; their failures are not boot-mode
measurements.

**READ, pinned orbdata** `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`,
`measured/ps4/libkernel/kernel.json#kernel.calls.found`:

| Entry | Userspace observation |
|---|---|
| 138 | `sysKernelGetManufacturingMode`, function `0x1bf20`, calls `sysctlbyname("machdep.curr_manumode")` at `0x1bf57`. |
| 210 | `sceKernelGetSafemode`, function `0x1db00`, uses `kern.init_safe_mode` at `0x1db36`. |
| 211 | `sceKernelSetSafemode`, function `0x1db70`, uses that same name at `0x1dba3`. |
| 212 | A separate setter uses `kern.init_safe_mode_direct` at `0x1dc13`; this is not evidence of a read consumer. |
| 213/214 | Getters use `machdep.bootparams.is_main_on_standby`. |
| 215 | `sceKernelGetBackupRestoreMode`, function `0x1dd30`, uses `kern.backup_restore_mode` at `0x1dd66`. |

**READ, original 11.00 userspace recheck:** addresses below are ELF VAs in
`system/common/lib/libkernel_sys.sprx`, not the retail kernel. The safe-mode
getter at **0x1e670**, backup getter at **0x1e8a0** and manufacturing getter
at **0x1ca90** each supply a four-byte old buffer and no new value to
`sysctlbyname`. The manufacturing getter returns the read integer on success
and -1 on failure. The safe setter at **0x1e6e0** passes its input as a
four-byte new value with no old buffer. **0x1e750** separately writes
`kern.init_safe_mode_direct`. No direct-mode read occurs in r45.

ShellCore imports the safe getter/setter/direct setter and the backup
getter; SysCore imports the backup getter. ShellCore also imports the
manufacturing getter. The r45 E2 startup caller at H+0x608947 calls
`sceKernelSetSafemode(1)` after any initializer failed, then requests reboot
without checking the setter result. Providing normal-boot reads therefore
does **not** bypass that recovery policy or guarantee T2 acceptance.

**READ, backup/transfer coherence:** libkernel_sys **0x1e910/0x1e920** read
and set next-boot backup policy through **RegMgr `0x020c0000`**, not through
the current-boot sysctl. Data-transfer mode uses RegMgr **`0x02110000`**.
ShellCore H+0x232d69/+0x232d81 obtains transfer and backup modes separately;
H+0x232d8e..+0x232df8 maps the pair **(0,0) to its internal mode 1**. Do not
confuse that internal mode with either raw sysctl value or seed a transfer
file to manufacture success. The existing measured RegMgr policy entry for
`0x02110000` is integer zero. This change leaves RegMgr ownership, writes
and persistence to op-mol.40 and adds no parallel registry state.

Userspace identities are the SHA-256 values already recorded in r45 E8:
libkernel_sys `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5`,
ShellCore `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`,
SysCore `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb`.
Symbols/imports were resolved using pinned orbdata's
`external/ps4libdoc/known-names.json#names`. Only userspace was inspected;
no retail kernel was dumped, read, searched or disassembled. No Sony bytes
or disassembly are committed.

## Implemented contract and safety boundary

Only Orbis **202** sees these leaves in `sce_sysctl.c`. They are never
registered as native sysctls or under `kern.sce.*`.

| Name | Adapter-private MIB | Read | Evidence |
|---|---|---|---|
| `kern.backup_restore_mode` | `{1,0x53434504}` | Four-byte integer 0: no backup/restore | Name/width READ; normal value MEASURED (retail probe 2026-10-24) |
| `kern.init_safe_mode` | `{1,0x53434505}` | Four-byte integer 0: normal boot | Name/width READ; normal value MEASURED (retail probe 2026-10-24) |
| `machdep.curr_manumode` | `{7,0x53434506}` | Four-byte integer 0: retail, no manufacturing mode | Name/width READ; normal value MEASURED (retail probe 2026-10-24) |

All three numeric MIBs, metadata and error policies are **ASSUMED adapter
policy**, not measured Sony numbers. The console probe must resolve the
actual numbers by name; it never tries these private numbers on retail.
Name2oid `{0,3}` accepts a name with/without NUL or trailing dot. The shared
table provides name, oidfmt (`CTLTYPE_INT | CTLFLAG_RD | CTLFLAG_MPSAFE`,
`"I"`), description, absent label, and ordered next/nextnoskip iteration.
Size queries report 4; short buffers copy a prefix, report bytes copied and
return `ENOMEM`; invalid user pointers return `EFAULT`. Extra MIB components
on a read return `EINVAL`, without native fallback.

**Writes are deliberately unsupported**, including the observed safe-mode
setter. All three owned leaves and their malformed numeric descendants
reject a nonnull `new` **or** nonzero `newlen` with **`EOPNOTSUPP` (45)**,
through `sce_unsupported`, before accessing new memory, copying an old value,
or delegating. Zero writes, empty writes, combined reads/writes, bad pointers,
title callers and listed system callers receive the same refusal. No write
can change a boot value or report false success. Logging uses the existing
bounded `sce_unsupported` facility and includes the leaf name, never user
values.

**OPEN:** the safe setter's authorization, persistent state, distinction
between current boot and next boot, direct-mode effect, clearing rules and
reboot integration. A userspace four-byte store establishes an attempted
operation, not those kernel effects. Therefore no write meets the task's
"effect is understood" condition. A read-only probe cannot settle write
semantics. Supporting a mutable latch requires a separate clean-room
contract and jail-domain ownership; neither a host boot setting nor a
module-global writable integer is acceptable. Native syscall 202 and all
unrelated native write/jail checks remain in force.

This respects chapter 03's confinement rule. Existing `kern.sce.*` diagnostics
are native administrative surfaces; the test-only event-post sysctl uses
`CTLFLAG_PRISON` because its effect is confined to the caller. These immutable
personality leaves need **no `CTLFLAG_PRISON` or `CTLFLAG_ANYBODY`**, and grant
no jail caller a new native privilege. There is no allocation, mutable boot
state, user access under a kernel lock, reboot request or host setting write
in this handler.

The executable contract remains syscall 202's existing
`tests/orbis/images/sysctl_sony.c#Sony sysctl read contract`, still **partial**.
Its record now names the boot-mode assumptions and rejected writes. The
contract tool has no per-OID schema, so no inert schema is invented.

## Read-only console probe: supervisor command, not run by this worker

[`t2_bootmode_sysctl.c`](../../tests/experiments/t2_bootmode_sysctl.c) follows
the ps4-abi payload pattern of `t2_regmgr_initval.c`. For each of the three
names it calls the resolved original `sysctlbyname`, then independently
performs raw 202 name2oid and reads the returned MIB. Both paths perform a
size query, exact four-byte consumer read and bounded 64-byte read. Every
leaf call passes `new=NULL, newlen=0`; only name2oid receives a name in its
metadata input. There are no setters, identity changes, hooks, module loads
or reboot operations. Failed resolution is reported and never replaced by
guessed retail MIB numbers.

`bootmode_summary` records contain path, requested/returned size, result,
carry where available, errno and guard checks. They contain **no value
bytes, checksums, comparisons with expected values or numeric MIBs**.
`bootmode_private` records contain the host pid, resolved MIB components
and complete bounded hex buffers (including sentinel bytes after failures).
Use returned length/result to interpret those buffers; sentinel bytes are
not measurements. The entire capture remains private, outside the repo.
`errno=-1` on the library path means `__error` was unavailable, not a retail
errno. The host is a GoldHEN payload process, not ShellCore/SysCore; its
results cannot establish those services' authorization. Do not change its
identity to obtain a different answer.

Exact commands, starting at this worktree root; **only the supervisor runs
the final `ps4-abi run` command against an already normally booted console**:

```bash
umask 077
ABI="$HOME/src/orbis-ports/ps4-abi-console-run"
RUNROOT="$(mktemp -d /private/tmp/t2-bootmode-retail.XXXXXX)"
mkdir -p "$RUNROOT/hardware"
ln -s "$PWD/tests/experiments" "$RUNROOT/hardware/experiments"
ln -s "$ABI/abi-core" "$RUNROOT/abi-core"
ln -s "$ABI/pins.toml" "$RUNROOT/pins.toml"
shasum -a 256 tests/experiments/t2_bootmode_sysctl.c > "$RUNROOT/source.sha256"
"$ABI/target/release/ps4-abi" run t2_bootmode_sysctl --root "$RUNROOT" \
    --out "$RUNROOT/build" --hardware "$RUNROOT/records" \
    --captures "$RUNROOT/captures"
```

Preserve source/binary hashes, firmware and host identity, normal boot
context and complete private capture. Publish only value-free summary
records until the owner authorizes recording the measured scalar contract.
Record actual MIBs, size/value/error results for both paths and any access
failure separately. Do not create an `.expected` retail fixture before a run.

## Proposed chapter 03 amendment text (not applied)

> Orbis syscall 202 additionally supplies current-boot
> `kern.backup_restore_mode`, `kern.init_safe_mode` and
> `machdep.curr_manumode` as four-byte zero integers for normal retail boot
> (ASSUMED until the read-only console probe). Their MIB numbers are private
> to the adapter; metadata and iteration use the same table. Boot-mode
> writes fail with logged EOPNOTSUPP until authorization, state ownership,
> persistence and reboot effects have a clean-room contract. No native
> sysctl or jail privilege is added. See `docs/research/t2-bootmode.md`.

## Validation

**MEASURED-OP, final worker validation:**

- `PYTHONDONTWRITEBYTECODE=1 python3.14 -m unittest discover -s tests/orbis
  -p 'test_*.py'`: **524 tests, pass, five existing skips**. The focused
  `test_sysctl_sony.py` suite has 19 passing tests, including all three
  leaves' name/value/metadata/iteration, sizes, prefix copies, user faults,
  descendant rejection and unchanged native delegation. Write tests cover
  title/system callers, input shapes, no output mutation and diagnostic calls.
- `PYTHONDONTWRITEBYTECODE=1 python3.14 -m unittest discover
  -s tests/experiments/host -p 'test_*.py'`: **66 tests pass**; these are the
  existing host harness/double tests, not an execution of this console probe.
- `PYTHONDONTWRITEBYTECODE=1 python3.14 -m unittest discover
  -s tools/contracts -p 'test_*.py'`: **112 tests pass**.
- `PYTHONDONTWRITEBYTECODE=1 python3.14 tools/contracts/contracts.py check`:
  **pass**, 365 syscall/34 structure records, pinned orbdata/orbsdk/FreeBSD.
  The system `python3` is 3.9.6 and cannot run this checker; 3.14 was used.
- All production Orbis module translation units compiled with the existing
  real build's kernel flags and `-Werror`, then linked into a fresh module.
  Compilation commands are retained in
  `/private/tmp/op-bootmode/build/commands.json`. No FreeBSD source or shared
  build outputs were changed. The VM reused the generic prebuilt FreeBSD
  kernel; this was a complete **module rebuild**, not a full kernel build.
- The console payload compiled/linked with `tests/orbis/build.py`'s exact
  ps4-abi payload flags/runtime and passed its entry-zero/no-relocation/
  no-writable-section checks. It was **never executed, sent or installed in
  the VM**. Source SHA-256:
  `8db49e3dc9a91340602d415f741c230acf078c380ae961e01aa0b2e9a3b5145e`;
  payload SHA-256 (local uncommitted stamp):
  `f9193b2aa1a6df2a34400946ebcbec80316f6dad570bd758ab2f661e9958a00f`.
- `git diff --check` passes, including separate whitespace checks for the
  new probe and note.

The focused VM command was:

```bash
PYTHONDONTWRITEBYTECODE=1 IMAGE=/private/tmp/op-bootmode/openprospero.raw SMP=8 \
    python3.14 tests/orbis/run.py --typed --no-build --no-image \
    --only sysctl --out /private/tmp/op-bootmode/vm
```

**10/10 checks pass; exit 5 is the expected successful PARTIAL result**.
The current guest fixtures test name/OID reads, metadata, iteration, lengths,
faults, unchanged reads after rejected writes and malformed requests. The
same fixture runs as an ordinary title and from the listed SysCore path,
checking process type 0/2 respectively; both exit zero. The fixture staging
refuses to replace an existing image or symlink. Native callers in prison0
and inside the Sony jail both require the new names/private MIBs to remain
absent and the existing native environment/name semantics to remain intact;
both exit zero. The runner checks every guest assertion via syscall 202's
contract anchor. The VM shuts down cleanly, without a panic.

VM module SHA-256 (debug-stripped):
`2640ed777c32e23c16b99b4a3d5d7c45896c5b935cde4e07a39b2e786f57e1b5`.
Reused FreeBSD kernel SHA-256:
`627b5e727578c7541fe4e43b945bfc311cdfb2bae348740bb5cb809d206a223a`.
Logs, build/image helper scripts, module and payload artifacts are under
`/private/tmp/op-bootmode/`; the intermediate UFS and completed disposable
VM disk/stage were removed after validation. At most two worker-owned images
existed at once. This focused run is **not** the full merge gate, a retail
measurement, or an S24 original-service rerun.

Changes are left **uncommitted**. No console contact, `bd`, bead closure,
commit, push, Dolt sync, retail-kernel inspection, forbidden log-directory
read, architecture/ADR edit or changes to pins/build patches/FreeBSD source
were performed.

## S24 re-run — supervisor to fill

**OPEN; not run by this worker.** Record integration commit, kernel/module
hashes, RegMgr policy version and capture directory. Check original
DataTransfer mode resolution and full initializer result: no line-170/546
or critical error, and no fabricated transfer state. Observe safe-mode
reads and any rejected setter/reboot request. AutoMount/MediaEventListener
and process suspend are independent remaining r45 blockers; surviving a
read is not acceptance of them. Preserve the original recovery policy and
record whether SysCore survives and Shell UI actually executes. Reconcile
each ASSUMED retail value with the separate console probe before upgrading
its evidence label.

## Retail probe result (2026-10-24)

**MEASURED-CONSOLE**, supervisor run of `t2_bootmode_sysctl` through `ps4-abi run` on the
owner's PS4 11.00 (GoldHEN payload host; values private under
`~/src/orbkit-dev/logs/console-2026-10-24/t2_bootmode_sysctl/`). All three names resolve
(name2oid, two components), read as exactly four bytes by name and by OID, with no bytes
written past four, and each value is **0**: `kern.backup_restore_mode`, `kern.init_safe_mode`,
`machdep.curr_manumode`. This confirms the normal-boot values used here. The OID numbers
retail assigns and the write semantics were not measured; our private MIB numbers and the
refused writes stay ASSUMED.
