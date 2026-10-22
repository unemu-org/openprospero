# T2: plain static Orbis executables

Research for `op-mol.28`, 2026-10-22. The research and proposed design below
record step 1; the Implementation section records the subsequent changes.

## Result and evidence limits

Claim plain ELF64 little-endian AMD64 ET_EXEC only in the administrator-named
`sony` jail, and only with structurally valid PT_SCE_PROCPARAM contents.
OSABI is not a discriminator. Outside that jail, return “not mine” for
plain ET_EXEC and leave native branding to FreeBSD, including for real
Sony static images that may then fail under the native ABI. The explicit
ET_SCE_* executable types retain the existing prison0 EPERM rule.

**ASSUMED:** this is a compatibility predicate for OpenProspero, not a
recovered Sony kernel predicate. The available evidence establishes what
these userspace images require; it does not establish how Sony chooses its
sysvec. A second essential change is activator precedence: native ELF must
not consume a marked ET_EXEC before `imgact_sce` sees it.

Evidence labels used below:

- **READ:** inspected local source, ELF metadata or userspace control flow;
  this does not imply a successful run on Sony's kernel.
- **MEASURED (existing VM):** the saved S24 r29 run, not a new experiment.
- **ASSUMED:** unverified Sony behavior or a proposed compatibility policy.

Only behavioral descriptions and source/address references are recorded.
Sony files were read in place; no bytes, assembly listing or decompiled code
were saved in the repository. No console was contacted.

## Sources and reproduction boundary

Required project context: [CLAUDE.md](../../CLAUDE.md), chapters
[03](../architecture/03-personality.md) and
[04, including process start op-s98.1](../architecture/04-loader-dynlib.md),
[authinfo policy](../../runtime/policies/authinfo.toml), and
[imgact_sce.c](../../kernel/sys/compat/sce/imgact_sce.c). Related analysis:
[S04](s04-dynlib.md), [S05](s05-init-libkernel.md),
[SELF/process entry](m2-self-entry.md), and
[exec libkernel selection](t2-libkernel-sys.md).

External local inputs, all read-only:

- `~/src/orbkit-dev/orbdata`, inspected HEAD
  `194369bc600ab2c6a58f24529e456eb1ddbb828b`. For existing ABI facts use the
  repository's lock, `f35563c2bf5ff4bf8baf0e474a01c445674bab7f`, through
  `git show`, rather than copying definitions out of the working tree.
- `~/src/orbkit-dev/obj/ps4fw-11.00/11.00/{SceSysAvControl,mini-syscore}.elf`.
  SHA-256 respectively:
  `dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7` and
  `2e30b6f08391448d6f18a4a251856e1b46bf144cabb081f63d5f135b71acea39`.
  References below are virtual addresses in these decrypted files. ELF
  headers/program headers were read with `llvm-readelf -h -l`; selected
  startup routines were inspected with local LLVM tools without saving
  their output as an artifact.
- `~/src/orbkit-dev/obj/s24/runs/r29-avcontrol/results.log`, especially the
  core report at lines 1520–1564.
- `~/src/orbkit-dev/freebsd-src/sys/kern/{kern_exec,imgact_elf,kern_linker}.c`,
  `sys/amd64/amd64/exec_machdep.c`, and `sys/sys/{exec,kernel}.h`. These were
  read to check the local exec mechanism; that checkout was not modified.

Orbdata's `README.md` and `orbatlas.toml` describe userspace measurements,
external definitions and saved hardware runs. The inspected data does not
supply a Sony kernel activator or a static-process initial-stack capture.
Do not infer kernel recognition from a library syscall stub. Relevant
existing facts remain references, not a second ABI table here:

- `orbdata@f35563c2bf5f:measured/ps4/libkernel/kernel.json#kernel.stubs.found[address=0xf70]`
  for the TLS system operation used by libkernel;
- the same path's `address=0x1d70` for procparam lookup and `address=0x1d90`
  for dynamic startup;
- [contracts/orbis/syscalls.toml](../../contracts/orbis/syscalls.toml)
  records the implementations and evidence for those calls and process type.

The static-image findings below are separate READ evidence because orbdata
does not provide those startup contracts. Existing dynamic startup readings
are referenced through S04/S05 rather than redefined here.

## Why r29 fails, and what recognition is actually known

**READ:** both images are plain ET_EXEC with FreeBSD OSABI, no PT_INTERP,
PT_DYNAMIC, PT_SCE_DYNLIBDATA or notes, and entry `0x400080`. Both contain
PT_SCE_PROCPARAM, PT_TLS and GNU_EH_FRAME. Their LOADs start on 16 KiB
boundaries. In mini-syscore the writable LOAD is at `0x490000`; in
SceSysAvControl it is at `0x4c4000`. The ELF/program-header table is outside
the LOADs: the first LOAD starts at file offset `0x4000`. Thus the kernel
must not invent a mapped program-header address from `e_phoff`.

**READ (OpenProspero):** `imgact_sce()` returns `-1` for plain ET_EXEC at
its first filter, before searching for PT_SCE_PROCPARAM. Native
`imgact_elf` accepts ET_EXEC and can select FreeBSD from EI_OSABI without a
note. Its sysvec has different high-numbered syscalls and SIGSYS behavior.

**MEASURED (existing VM), with READ interpretation:** the r29 core stops
at `0x447e8c`, just after the SceSysAvControl syscall instruction at
`0x447e8a`. The containing stub at `0x447e80` selects raw syscall 610.
This identifies the failing call more precisely than “no traced syscall”:
absence from the Orbis trace does not mean no syscall executed. The core's
native-style growing/executable stack is further evidence of the wrong
exec path. This is not evidence that Sony rejects this image.

**ASSUMED (Sony recognition):** PT_SCE_PROCPARAM is the strongest visible
discriminator for these ordinary ET_EXEC files. The OSABI cannot distinguish
them from native FreeBSD. We have not read Sony's kernel decision, including
any contribution from the original SELF/authinfo metadata, firmware build
configuration or the lack of a separate native ABI in that kernel. It is
therefore unjustified to claim that Sony itself uses precisely
`ET_EXEC && PT_SCE_PROCPARAM`, or that its kernel applies our jail rule.
Our jail rule is an OpenProspero constraint and must remain mandatory.

## Start contract of the two static images

### Stack, registers and auxv

**READ:** at `0x400080` both entries take the initial argument block from
`%rdi`, read its leading argc, and preserve that pointer across their first
startup call. The argument setup routines (`SceSysAvControl@0x486720`,
`mini-syscore@0x45dd50`) derive argv immediately after argc and envp after
the argv terminator. They do not consume auxv in these routines. The
inspected entries do not depend on an incoming cleanup function in `%rsi`.
This supports using the existing amd64 argument block:

`argc (64-bit), argv[argc], NULL, envp[envc], NULL, auxv pairs, AT_NULL`.

**READ (host implementation):** `orbis_exec_setregs` calls FreeBSD's
`exec_setregs`, then sets Orbis FPU state. FreeBSD sets `%rdi` to argc's
address and `%rsp = ((ap - 8) & ~15) + 8`; `%rsp` need not equal `%rdi`.
It clears FSBASE and other initial general registers, including `%rsi`.
Retain this shared path, the fixed 2 MiB RW Sony stack, its 16 KiB guard,
and the Orbis auxv writer. No custom static stack builder is required by
the inspected code.

For static entry, proposed auxv values are `AT_ENTRY=e_entry`, `AT_BASE=0`,
the executable's PHENT/PHNUM, and the existing Sony page-size/stack values.
Keep `AT_PHDR=0` for these files, whose PHDRs are not mapped. These are the
current shared-path choices, **ASSUMED** compatible for these static
programs beyond the inspected argc/argv/envp consumers. No exact Sony
static auxv ordering or complete set of tags has been measured here.

### Procparam

**READ:** `SceSysAvControl@0x43f7c0` returns the address of its own process
parameters; `mini-syscore@0x43cad0` does the same. Their early libc setup
(`0x47d810` / `0x454b90`) follows the parameter block into libc parameters
after checking sizes. This path uses a linked-in address, rather than
requiring dynlib syscall 598 to discover procparam first.

The loader still has to map the containing LOAD unchanged, preserve its
fixed addresses, validate the parameter range, and retain its address and
size as exec metadata. The PT_SCE_PROCPARAM header describes bytes already
in a LOAD; it is not another mapping. Do not synthesize a replacement
block, rewrite its SDK/libc pointers, or derive process privileges from
its contents. Supporting 598 from that metadata is sensible shared
behavior, but its necessity on this early static path is not established.

### TLS

**READ:** both images have PT_TLS; “no dynlib” does not mean “no TLS”.
Their linked startup initializes it itself:

- SceSysAvControl: TLS setup `0x486770`, allocation/copy/zero work
  `0x4865b0`, thread-pointer installation through `0x486c90` and
  `0x4531c0`, reaching the syscall stub `0x454e40`.
- mini-syscore: setup `0x45dda0`, allocation/copy/zero work `0x45dbe0`,
  installation through `0x45e320` and `0x434470`, reaching `0x443d60`.

These routines use linked addresses for the TLS template and extent,
allocate a TCB/TLS area, copy initialized data, clear the remaining TLS,
and set FSBASE through raw sysarch with AMD64_SET_FSBASE. They do not need
a dynamically loaded libkernel to do this. The kernel should validate and
map the template through the normal image path; it should not allocate a
second TCB or preinstall FSBASE. Existing Orbis syscall 165 already permits
the operation. Whether every possible static Orbis image follows this
startup convention remains **ASSUMED**; the claim here covers these reads.

### Raw syscalls and comparison with existing startup

**READ:** SceSysAvControl's first startup helper (`0x439660`) obtains
random data for its guard through the linked sysctl stub at `0x447a40`.
Its embedded process-type stub is the one identified in the r29 core.
The FSBASE stub described above is also embedded in the image. These use
the ordinary amd64 syscall register/carry convention already handled by
the Orbis sysvec. Absence of a libkernel mapping does not make the calls
native FreeBSD calls.

For a **dynamic** Sony image, exec maps the profile-selected libkernel and
enters it; libkernel performs 599, reads the argument block/AT_ENTRY,
obtains procparam through 598, initializes TLS and modules, then jumps to
the executable with its cleanup pointer (S04/S05). For a Sony-typed image
**without dynamic tables**, today's loader already skips libkernel and
enters the executable directly. Plain static ET_EXEC should join that
direct-entry branch, with the same identity, stack, auxv, cpuset and
process-state setup. “Dynamic image without dynlib” is not an additional
accepted format: a lone PT_DYNAMIC or lone DYNLIBDATA remains malformed.

## Proposed implementation boundary

### First refusal before native ELF

**READ:** `kern_exec` tries activators until one returns something other
than `-1`; `exec_register()` appends to that list. Native ELF uses
`EXEC_SET` at `SI_SUB_EXEC/SI_ORDER_ANY`. `sce` currently registers at the
same order. A later type-check change cannot help if native ELF has already
claimed the image. Registering another FreeBSD brand alone also does not
run the Sony mapping/identity setup.

**Design:** for the supported T2 boot, register the preloaded Sony
activator at `SI_SUB_EXEC/SI_ORDER_FIRST`, before native ELF. The image
builder already writes `orbis_load="YES"`. FreeBSD's `linker_preload`
adds preloaded module SYSINITs to the global startup ordering, so this
has a source-supported route without changing `freebsd-src`, pins or
patches. Keep sysvec initialization complete before any userspace exec;
review the earlier module callback's dependencies and rollback paths.
Boot-test this ordering; no changed kernel was run during this research.

**Limitation:** changing SYSINIT order cannot prepend an activator on a
late `kldload` or an unload/reload after boot. Plain ET_EXEC support through
late loading is unresolved with the inspected append-only API. Do not
advertise that case as working or rely on equal-priority/link order. If
late loading is required, it needs an explicit registration mechanism
beyond this boot-preload design; no upstream hook is proposed as an
already available facility.

### Classification before Sony validation

Use a bounded ELF/PHDR recognition pass before `sce_image_open()` applies
Sony mapping restrictions. For ordinary ET_EXEC without the Sony marker,
return `-1` and leave validation and execution to native ELF, including
native 4 KiB layouts and native static TLS. Do not run the full Sony parser
and return its 16 KiB-alignment error for an unmarked native binary.

For the added class require FreeBSD OSABI, the normal ELF64/LE/AMD64 header,
ET_EXEC, and PT_SCE_PROCPARAM. Read PHDRs with checked file bounds and a
bounded count; do not assume they fit in `image_header`. Once the marker
establishes a Sony candidate, errors are errno values, never fallback to
native execution. Require exactly one nonempty procparam fully contained
in an appropriate mapped, file-backed LOAD; reject PT_INTERP and dynamic
headers for this new static class. Validate entry in executable LOAD,
all existing mapping/file bounds and TLS before replacing VM. Keep the
existing SCE-type and supported fake-SELF recognition rules intact.

Apply the jail refusal before `exec_new_vmspace`; a marked image outside
a jail must get EPERM and must not fall through to native ELF. Retain the
existing previous-ABI/p_emuldata ownership check. No path whitelist,
environment toggle, OSABI-only claim or authinfo heuristic is needed.

The type decision must also reach `sce_dynlib_load` (its current exec-role
check only allows SCE types) and `sce_image_structure` (its entry preflight
currently only covers those types). Share the executable classification
instead of adding incompatible checks to each layer. For ET_EXEC preserve
absolute LOAD addresses with zero load bias; reject an unsupported layout
rather than applying the zero-origin SCE executable relocation convention.

### Shared mapping, empty dynlib state, and ownership

**READ:** today's static loader branch sets `obj->dynlib=NULL`, no dynamic
symbols/relocations, and `relocated=true`. It nevertheless publishes a
handle-0 `sce_obj` in `sce_aspace.objs`. That list is observable through
592/659; it is not literally an empty dynlib module table. Also, 598
currently finds procparam through that object. These details must be
handled explicitly if static processes are to have an empty dynlib table.

**Design:** retain normal `sce_proc`/`sce_aspace` state for identity,
memory, events, fork and exec, but keep the static dynlib module list
empty. Reuse the common validated mapping path and a static executable
descriptor (potentially the existing `sce_obj` representation), owned
separately by `sce_aspace` instead of publishing it as a dynlib module.
It carries the mapped range, entry, procparam and TLS metadata, with no
dynamic data, imports, relocations or libkernel object. Let 598 read the
executable metadata for either start mode. Empty enumeration is a proposed
OpenProspero policy, **ASSUMED**, not a measurement of Sony's static 592.

This requires corresponding destruction, failed-exec cleanup and fork
copy/share handling for the descriptor. In particular, merely removing
TAILQ insertion would lose ownership and make 598 return ESRCH. Preserve
the same lock order and old-sysvec cleanup boundary as dynamic exec.
Existing static SCE fixtures must be checked for handle-list assumptions.
Any requested later dynamic load needs an explicit policy; an empty table
must not make exec invent a libkernel or run dynamic startup implicitly.

The smaller alternative is today's metadata-only handle-0 object with
empty symbol/relocation tables; it shares more existing lifecycle code,
but exposes a singleton module list. It does **not** meet a literal empty
dynlib-table requirement and is not the design selected here.

Assign authinfo with the existing vnode-based policy for static exec too.
Neither new filename is listed today, so both get the default profile.
That may expose later T2 behavior gaps, but it is separate from ABI
recognition. Do not invent system caps, add policy entries, or choose a
libkernel variant for a static image as part of this fix.

## Tests using our own fixtures (proposed, not executed)

Extend the existing `tests/orbis/build.py` toolchain path, not the Sony
files. Its `build_image()` already links freestanding static ET_EXEC and
then changes e_type in `make_sce()`. Add a fixture mode that retains
ET_EXEC and checks the result, using the existing pinned LLVM compiler,
`IMAGE_CFLAGS`, lld `-static -nostdlib --no-dynamic-linker --build-id=none`
and `-z max-page-size=0x4000`. Use our own assembly entry and linker script
derived from `images/sce.ld`, with two LOADs and a numeric
PT_SCE_PROCPARAM PHDR describing our own parameter block. No post-link
conversion to a Sony e_type. Inspect ELF headers to assert OSABI, e_type,
marker, entry, alignment and absence of INTERP/DYNAMIC/DYNLIBDATA/notes.
Keep generated files under the gate's output directory.

The primary fixture should include PT_TLS with initialized and zero-fill
data, using explicit `.tdata`/`.tbss` and TLS PHDR placement. Its own CRT
allocates aligned TLS/TCB storage, copies/zeros it and installs FSBASE
through 165 before testing a local-exec TLS variable. Use an assembly
entry to capture the initial argument pointer/register state before a C
prologue changes it. None of this CRT is copied from Sony. A no-TLS
variant isolates ABI selection from the TLS exercise.

| Scenario | Required evidence in the VM gate |
|---|---|
| Marked static ET_EXEC inside Sony jail | `ps -o emul` reports Orbis ELF64 while the fixture waits; raw process-type call reaches `syscall:orbis`, expected fixture profile result, normal exit, no SIGSYS |
| Initial stack/auxv | Several argv/envp strings and both terminators; captured `%rdi=ap`; documented initial `%rsp` alignment; AT_NULL, AT_ENTRY, AT_BASE=0, 16 KiB page size and PHDR=0 for an unmapped header fixture |
| Procparam and no runtime | 598 returns our exact parameter address/size; our direct parameter reference agrees; 592/659 enumerate an empty table under the selected design; no libkernel mapping or open, and success with runtime libraries absent |
| Static TLS | Initialized and zero-fill values, correct alignment and independent per-thread storage if a thread is created; startup explicitly sets FSBASE and the kernel does not preallocate a second TLS area |
| Unmarked native static ELF | Build with existing `build_native()`/`native_crt.S`, no Sony marker; runs both inside the same jail and in prison0, `ps -o emul` reports FreeBSD ELF64, native page-size/stack behavior, native syscall trace |
| Marker is the discriminator | A matched-layout native ET_EXEC twin with PT_SCE_PROCPARAM changed to PT_NULL still runs natively; OSABI, static linkage, 16 KiB alignment and jail alone must not switch ABI |
| Jail boundary | A native exec-error driver gets EPERM for the marked fixture in prison0 and continues running; no Sony mapping or native fallback |
| Invalid marked inputs | Duplicate/empty/out-of-LOAD procparam, bad PHDR bounds, bad TLS, INTERP, unmatched dynamic headers, non-executable entry and bad alignment fail with ENOEXEC before old VM destruction where structurally detectable |
| Regression and lifecycle | Existing FE00/FE10 static fixtures and dynamic libkernel fixture still pass; copying fork, shared-VM fork, static-to-native and native-to-static exec release/copy the new descriptor correctly; repeated failed execs do not leak it |
| Activator registration | Actual preloaded-module boot exercises the marked and native twins together; document/test that late reload is unsupported until precedence is solved there |

Use separate DTrace observation of both native and Orbis syscall providers;
an Orbis-only empty trace was insufficient in r29. Do not use absence of
SIGSYS alone as proof of the selected sysvec. Inspect the fixture's ELF
before each run so a build helper cannot silently turn it back into FE10.
Production classifier/parser host tests should exercise unmarked native
4 KiB inputs as well as malformed marked images; source-text assertions
alone cannot verify activator precedence or initial register state.

Run the relevant loader/personality host checks and the guest Orbis gate
after implementation. Replaying the original r29 service later can show
the next T2 blocker, but acceptance of this change should rest on these
redistributable fixtures. No new fixture, kernel build or guest run was
performed in step 1.

## Implementation

The activator probes plain AMD64 ET_EXEC only in the jail whose current
administrative name is exactly `sony` (not descendants or other jails).
The credential pins the prison; its mutex protects the name read against
renaming. In prison0 and every other jail the probe returns `-1` before
reading PHDRs, even if the process parameters would validate. This is an
OpenProspero context policy, not recovered Sony kernel recognition.

**READ (review correction):** libkernel_sys 11.00's
`sceKernelGetCompiledSdkVersion` at `0x1b490` checks the u64 size at +0
against `0x14` (`0x1b4d3`), the u32 ORBI magic at +8 (`0x1b4d9`), and a
nonzero u32 version at +0xc (`0x1b4e2`), before reading SDK at +0x10.
These fields were inspected in place; no binary bytes or instruction
listing were saved here. No exact-version allowlist is justified.

The probe reads the complete file-bounded PHDR table, including oversized
tables and tables beyond the first header page. A PHDR type alone does not
claim ET_EXEC: its file-backed contents must pass the above checks, with
size at least `0x14`, size no larger than p_filesz, and p_filesz no larger
than p_memsz. A validated candidate claims the file; subsequent format
errors return ENOEXEC rather than falling through. Full preflight also
requires a unique procparam in a readable file-backed LOAD at the matching
offset, no interpreter/dynamic tables for ET_EXEC, and a valid entry.
Invalid fake procparam contents return “not mine”; native static and
dynamic collision fixtures therefore run natively even inside `sony`.
A native ET_EXEC deliberately carrying fully valid procparam contents in
`sony` opts into Sony validation; dynamic headers then cause ENOEXEC.
There are no per-binary recognition lists and no OSABI test in this claim.

`sce` registers at SI_SUB_EXEC/SI_ORDER_FIRST, before native ELF's
SI_ORDER_ANY. MOD_LOAD now requires the linker's LINKER_FILE_MODULES preload flag.
It is established by
`linker_preload` before scheduling the preloaded module SYSINITs, and
cleared by `linker_preload_finish`, after SI_SUB_EXEC. `cold` cannot be
used here: x86 clears it during device configuration before SI_SUB_EXEC.
A rejected MOD_LOAD is followed by MOD_UNLOAD in FreeBSD; the handler
tracks successful initialization and skips unregistering after refusal.
Thus even a cold-boot load which missed
preload enrollment is refused with EOPNOTSUPP and a clear message, before
fork hooks or exec registration. Runtime kldload/reload is also refused.
The module must be boot-preloaded; the append-only activator list is never
accepted with native ELF ahead of sce.

TLS count, filesz/memsz, size limit, power-of-two/alignment limit and
initial-image span checks run in `sce_image_open`, before
`exec_new_vmspace`. The mapper consumes the validated metadata. Malformed
TLS returns ENOEXEC to the existing caller instead of reaching a fatal
post-VM loader error. Host parser tests cover ELF and fake SELF; the
`static-exec` guest group uses the native exec-error driver for 32 attempts
per malformed TLS case, checking caller VM, personality and allocations.

All executable types use the same validated mapper, Sony sysvec, fixed
stack, auxv, authinfo, budget and cpuset setup. Plain ET_EXEC uses zero load
bias. Images without dynamic tables enter directly, with AT_BASE zero and
AT_ENTRY of the executable. FSBASE starts clear as before; the statically
linked startup owns its TLS allocation and installs FSBASE through 165.
Procparam bytes and pointers are mapped unchanged. The newer main policy
already lists `/SceSysAvControl.elf` and `/mini-syscore.elf` as system
services; this change does not replace or augment that policy.

Plain static ET_EXEC metadata is owned by `sce_aspace.static_exec`, separate
from `objs`. Existing Sony-typed ET_SCE_EXEC/ET_SCE_EXEC_ASLR images without
dynamic tables retain their handle-0 descriptor in `objs` and their existing
runtime 594 module-loading behavior (used by the fork fixtures). The new
empty-list/no-runtime-loader policy applies only to plain static ET_EXEC.
The separate descriptor holds the entry, mapping, procparam and TLS
information, with no dynamic data. Thus 592/659 see an empty module list and exec never
opens libkernel for a static image. 598 uses the separate static descriptor
or the dynamic handle-0 object as appropriate. Failed exec removes the
static mapping/descriptor; exit releases it; copying fork clones it and
RFMEM shares its aspace. Static 594 returns ENOEXEC before module rollback,
preserving the executable and its metadata. Empty enumeration and this
594 result are compatibility policies, not newly measured Sony behavior.
The existing syscall prototypes, numbers, generated tables and partial
contract statuses are unchanged; the contracts file links this policy.

Our new `static_orbis` fixture is linked with the existing toolchain and
IMAGE_CFLAGS as ordinary static ET_EXEC, without `make_sce`. Its headers
are outside the LOADs, and it has our own procparam and PT_TLS template.
Its CRT checks the kernel's argument/register layout and auxv, copies and
zeros local-exec TLS, installs FSBASE, inspects the actual sysvec through
`kern.sce.proc_state`, issues raw 610, checks 598, and checks empty 592.
`static_native` has the same layout with the Sony PHDR changed to PT_NULL
and exercises native state, page size and TLS. `static_native_marked`
retains valid process parameters and proves native branding in prison0.
The `static-exec` guest group also runs our native static and rtld-linked
collision fixtures, each linked with a fake 0x61000001 PHDR, in prison0,
`sony`, and a separate non-Sony jail. All six must report the native sysvec.
The native exec-error driver checks malformed TLS without losing its VM.

Host parser tests execute production recognition/validation code against
the linked twins, native alignment, out-of-header PHDRs, oversized marked
tables and malformed marked inputs. The ASan/UBSan fork/lifetime test also
clones and releases the separate descriptor. Validation results are
recorded below; these fixtures contain only our own code and data.

### Validation (original implementation, before review corrections)

- `python3 -m unittest discover -s tests/orbis`: **444 tests**, OK with
  four optional-tooling/fixture skips. This includes the production
  parser and ASan/UBSan lifecycle tests and a regression for the three
  static-exec guest verdicts. Log: `/private/tmp/op-static-host-final.log`.
- All 32 Orbis module translation units compile as optimized AMD64 kernel
  objects and link with the kernel's relocatable module linker script.
  Commands use the real module build flags recovered by
  `tools/dev/compile_commands.py`, including `-Werror`, `-Wall`,
  `-Wstrict-prototypes`, `-Wmissing-prototypes` and `-Wcast-qual`, with
  LLVM 21 and the existing generated kernel headers. Outputs are under
  `/private/tmp/op-static-kernel`; no shared build object or source was
  overwritten.
- `tools/contracts/contracts.py check` passes with unchanged generated ABI
  outputs. Research links and `git diff --check` pass.
- **MEASURED (own-fixture VM):** `tests/orbis/run.py --typed --no-build
  --no-image --only static-exec --only syscalls` passes **13/13 checks**,
  exit 5 as expected for a partial gate, with
  `IMAGE=/private/tmp/op-static-vm/openprospero.raw` and
  `--out /private/tmp/op-static-vm`. The scratch image clones the
  existing staged FreeBSD world and kernel and replaces only the Orbis
  module/adds our linked fixtures. Boot preloads the new module; both raw
  610 and the existing Sony-typed syscall smoke test pass. The native twin
  exits zero inside and outside the jail; 32 marked static execs in prison0
  return EPERM without changing the native driver's VM or allocation count.
  TLS initialization/zero-fill, initially clear FSBASE, procparam after a
  refused static 594, empty module enumeration, clean exits and shutdown
  all pass. Logs: `/private/tmp/op-static-vm/{gate,results,console}.log`.
  This is a partial fixture gate, not the full merge gate or an S24 run.

### S24 re-run — supervisor to fill

The original Sony services have not been re-run by this worker. Record the
supervisor's S24 run identifier, raw-output location, first traced Orbis
syscalls, service survival and next blocker here. Own-fixture VM results
do not establish that either Sony service completes initialization.

### Proposed chapter 04 text

> Plain static ELF64 AMD64 ET_EXEC with valid process parameters is claimed
> only in the `sony` jail; elsewhere native ELF gets first refusal.
> Recognition is an explicit compatibility policy, independent of OSABI.
> PT_SCE_PROCPARAM alone is insufficient. SCE executable types retain
> prison0 EPERM. Boot preloading is mandatory; late module loading fails
> before activator registration. Procparam and TLS structural checks run
> before replacing the caller's VM. Static execution uses the shared Sony
> mapping and start path, enters its own entry with AT_BASE=0, and leaves
> TLS initialization to its linked runtime. Procparam remains available
> through 598; static metadata is separate from the empty dynlib list.
