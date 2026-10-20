# M3 mname — op-gf6.15

Local implementation on `m3/mname`, 2026-10-20. Orbis syscall 588 names
live virtual ranges using the existing GPU/SYSTEM mapping metadata. No
architecture documents, native syscall implementations, console tooling or
Sony artifacts are changed. All descriptions below are behavioural facts
in our own words, or explicitly labelled compatibility choices.

## Evidence

- **MEASURED (OpenProspero guest, previously recorded):**
  [S98.17 section 15](s98-17-eboot-blockers.md#15-część-b-przebieg-7),
  `38c8c6c`, shows the successful 16 MiB RW SYSTEM|ANON heap mapping at
  `0x880000000`, followed by 588 returning ENOSYS. Libc then calls 601 op 3
  (DebugRaiseException) and traps at libc offset `0x2f383`. This establishes
  the startup blocker, not successful Sony mname edge semantics.
- **orbdata:** the lock is
  `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`.
  `measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0x1c90]`
  identifies 588. `core.json#functions.DGMG3JshrZU` identifies the wrapper
  at `0x18290`, its three-argument ceiling and its syscall path.
  `kernel.json#kernel.stub_calls` includes the unchanged register path at
  `0x18294` and named-mapping call sites `0x1830c`, `0x183d3`, `0x18503`, `0x185c9`,
  `0x196a4`, `0x19946`. These are wrapper observations, not console kernel
  validation measurements.
- **READ (local libkernel 11.00):** `sceKernelSetVirtualRangeName` at
  `0x18290` forwards its arguments unchanged. The named-flexible wrapper
  at `0x182c0`, call at `0x1830c`, supplies the actual mapped address,
  requested length and name pointer in that order. It converts the syscall's
  BSD error convention to the library's error codes. These call sites do
  not bound the name or settle truncation. Local file SHA256:
  `b3e13917da667d01a353ccf49025d6b1308a32cf86f3f351f96b3a13cd5c7c2f`.
  No binary, disassembly or decompiled code was added to this repository.
- **Existing research:** [S02](s02-direct-memory.md) describes named direct,
  flexible and SYSTEM wrappers mapping first, then calling 588;
  [S05](s05-init-libkernel.md) records 588 as fatal during libc heap startup;
  [S06](s06-syscalls-orbis.md) classifies it as Sony and lists the exports.
- **MEASURED (console, existing experiment):**
  `tests/experiments/s02_dmem.expected`, D3, has a successful 572 response
  containing mapping bounds, protections and the string `anon:000000015357`
  beginning at byte 33 of its raw buffer. D6 returns EACCES after release.
  This was an unnamed direct mapping, not a test of 588 or name limits.
  No dedicated mname edge measurement was found in `tests/experiments`.
- **Name capacity evidence gap:** orbsdk's
  `runtime/liborbis/src/orbis_jit.c`, beside `ORBIS_JIT_ARENA_NAME`, describes
  a 32-character name returned by `sceKernelVirtualQuery`. That is useful
  corroboration for a bounded field, not proof that mname accepts 31 versus
  32 characters. The pinned orbdata wrapper record and the available
  experiment do not establish that distinction. The implementation's
  32-byte capacity including NUL is **ASSUMED**, not an orbdata limit fact.

## ABI decisions

| Input / behaviour | Implementation | Evidence status |
|---|---|---|
| Number and argument order | `588(void *addr, size_t len, const char *name)` | orbdata stub/wrapper plus READ named-wrapper call site above |
| Return value | zero on success; BSD errno/carry on failure | READ wrapper error conversion; same kernel convention as other personality calls |
| Nonaligned address/length | Cover all 16 KiB pages touched: round start down, end up | **ASSUMED**, same `sce_page_range` as existing 73/74; no global PAGE_SIZE change |
| Zero length, rounded-size overflow, end wrap | EINVAL | **ASSUMED**, nonempty naming operation and existing checked range helper |
| Unmapped or partially mapped rounded range | EINVAL, no metadata changes anywhere | **ASSUMED**, consistent with `kern_munmap` rejecting holes; native `vm_map_range_valid` and `vm_map_check_protection(..., VM_PROT_NONE)` validate coverage |
| Adjacent live VM entries | May name across them; GPU/SYSTEM attributes remain per original interval | **ASSUMED**, coverage rather than one-entry restriction |
| PROT_NONE / GUARD entries | Count as mapped; no read/write permission required to label them | **ASSUMED**, naming changes metadata only |
| Name copy | `copyinstr`, 32-byte destination; at most 31 non-NUL bytes | **ASSUMED** capacity as explained above; native copying primitive |
| Overlong / unterminated first 32 bytes | ENAMETOOLONG; no truncation or partial update | **ASSUMED**, native `copyinstr` policy, no console boundary evidence |
| NULL or unreadable name | EFAULT | **ASSUMED**, native `copyinstr`; NULL is not a clear-name sentinel |
| Empty string | Success, store an empty name | **ASSUMED**, explicit clearing operation |
| Validation precedence | Zero/overflow first, name copy second, map coverage third | **ASSUMED**, no observed error precedence |
| Unmap, successful replacement, failed destructive FIXED, exec/exit | Trim/split/remove names with GPU/SYSTEM records | Existing op-gf6.14 mechanism, extended by the name field; host-tested |
| Native 588 | Remains native `kcmp`, or ENOSYS if absent | Pinned stable/15 source; no native table change |

No Sony error-code translation is done in the kernel. Libkernel performs
that conversion as for the other personality calls. The contract is
`partial`: unmeasured choices are not upgraded to console facts.

## Metadata and exposure

`sce_mmap_attr.name[32]` lives beside `gpu_prot` and `system` in
`sce_proc.mmap_attrs`. The list is now sorted and disjoint. 477 inserts
records in address order. 588 copies the user string before taking
`sp->lock`, validates the entire normalized native VM range under its read
lock, releases the VM lock before any M_WAITOK allocation, splits records
at the naming boundaries, renames intersections and creates records for
previously metadata-free gaps. It never changes VM protections, placement,
backing, budget or native page size. Adapter 477/73 share `sp->lock`, so
mapping replacement/removal cannot race the metadata update through those
implemented interfaces. Existing 74 only changes protections.

All attributes on either side of a partial rename survive, including names.
Existing successful munmap/replacement and failed FIXED reconciliation now
carry the name along with the other attributes. An ordinary new mapping
gets an empty name. `sce_proc_release` frees the entire inline-name record;
exec gets independent empty state even if another reference keeps the old
state alive temporarily. Fork inheritance remains the pre-existing
op-s98.9 work item, which must copy the extended records too. Future mapping
mutation facilities must join the same serialization and cleanup mechanism.

**No implemented call exposes this name yet.** In particular 572
`virtual_query` and 674 `virtual_query_all` remain missing. The native
`kern.proc.vmmap` view continues to report native VM data, not the side-list
name; adding a native VM-entry name would expose these Orbis labels through
an unrelated ABI and is not done here. On the console the intended query
surface is `sceKernelVirtualQuery` (572), with its returned mapping name;
the existing D3 raw-buffer measurement above shows a mapping name there.
Crash-dump/debugger display is described by orbsdk, not newly measured here.
This change does not synthesize Sony default `anon:*` names.

## Contract, tests and validation

The existing 588 record retains its pinned orbdata stub fact, adds the
three-argument adapter prototype and the explicit native-kcmp override,
and anchors `tests/orbis/run.py#Orbis mname ranges and native 588 isolation`.
Both the master and generated syscall/prototype/trace files were regenerated
using the existing contract and FreeBSD syscall generators.

- Guest `images/mname.c`: libc-shaped SYSTEM heap naming, byte preservation,
  partial naming, name-length boundary, EFAULT, NULL, empty name, zero length,
  overflow, unmapped/partially mapped rejection, unmap/remap and renaming.
  `images/mname_native.c` ignores SIGSYS and requires native kcmp's EINVAL
  for an invalid type (or ENOSYS). Runner registration builds both images
  and requires both zero exits, every named check and no FAIL marker.
- Guest name persistence/clearing cannot be read back until 572 exists.
  Those guest checks establish range lifetime and return values; they do
  not claim to observe private metadata. Host tests inspect stored names.
- `test_mmap_bits.py` compiles the production adapter with native VM and
  copyinstr doubles: exact stored names after 16 KiB widening and splitting,
  preservation of GPU/SYSTEM attributes, adjacent native mappings and gaps
  in metadata, atomic errors, boundary strings, guards, unmap/remap and failed
  FIXED deletion. `test_namedobj.py` also checks inline-name lifetime through
  process-state detach, a fresh exec state and final-reference cleanup.
- `test_run.py` rejects missing guest markers, missing/nonzero exit statuses
  and failure output. Contract checks require the live anchor to exist.

Completed local validation: Orbis host suite **73 tests, 71 passed and two
existing skips**; contract host suite **82 passed**; pinned contracts and
generated files check passed. Both new guest images compiled, linked and
passed the build helper's Sony/native ELF checks. `sce_vm.c`, `sce_dynlib.c`,
`orbis_sysent.c` and `orbis_syscalls.c` cross-compiled against the local
FreeBSD generated kernel options/headers with Wall/Wextra/Werror (unused
parameters and existing SHA1 pointer-sign warnings exempted). `git diff
--check` passed. No VM, console, network, `tools/check.sh`, commit, push or
merge was run. This does not establish that libc startup passes the next
blocker; a fresh guest trace remains outstanding by the task's constraints.

Beads could not open the shared database lock outside this worktree's
writable sandbox (`openat LOCK: operation not permitted`); op-gf6.15 could
not be read, claimed or closed here.

## Open questions

Console measurements are still needed for 31/32-character boundaries and
truncation, NULL versus empty names, unaligned/zero/overflow ranges, holes
and errno precedence, naming guards, cross-entry naming and fork inheritance.
572 must eventually intersect the stored interval attributes with live VM
entries; it cannot assume a side record covers an entire native entry.
Successful real-libc startup after 588 is implemented remains unmeasured.

## Independent review addendum

The second review (read-only, local libkernel/libc 11.00) found that the startup heap call passes
`"SceLibcInternalHeap"` (19 bytes plus NUL) for `[0x880000000, 0x881000000)`, which the 32-byte
assumption accepts. Other fixed labels seen at 588 call sites: `"SceLibcHeap"`,
`"SceLibcInternalMutexPool"`, `"SceKernelPrimaryTcbTls"`, `"SceLibcMutexPoolForMonoVM"`,
`"stack guard"` (its length can be zero and libkernel ignores the result), thread stacks
(`"tid %8d"` or the thread name). The longest fixed label found is 31 bytes. Mspace allocation may
forward a NULL or long caller name; console acceptance of those cases is unverified. The guest test
uses the real startup label.
