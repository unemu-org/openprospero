# M2 — duplicate LOADs in OpenOrbis fake SELF (op-s98.22)

2026-10-21, implementation for `m2/self-overlap`. Samples were read in place at
`~/src/orbkit-dev/obj/exp-host-s22/pkg-stage/sce_module/{libc,libSceFios2}.prx`.
Only structural numbers and comparison results are recorded here. No sample
payload or copy of either file belongs to this change. Console acceptance is
reported by the owner; the checks below are host measurements, not a guest run.

## Measured dump

All numbers below are hexadecimal except indices/counts. Ranges are half-open.
Both files have these SELF header fields:

| Field | Value |
|---|---|
| magic; version/mode/endian/attributes | `1d3d154f`; `00/01/01/12` |
| key_type; header_size; meta_size | `101`; `3d0`; `470` |
| nentries; flags; reserved | 10; `22`; `0` |
| file_size (also actual size), libc / Fios2 | `ce40` / `ce50` |

The inner ELF starts at `160 = 20 + 10 * 20`. Common ELF header fields:
ELF64, little endian, AMD64 (`e_machine=3e`), `e_version=1`, `e_type=fe18`,
`e_entry=0`, `e_phoff=40`, `e_ehsize=40`, `e_phentsize=38`, `e_phnum=8`,
`e_flags=0`, `e_shoff=10418`, `e_shentsize=40`, `e_shnum=19`,
`e_shstrndx=17`. Section offsets describe the original ELF and are not followed
by this loader. Extended info is at `360`: PAID `3800000000000011`, fake
`ptype=1`, app/fw versions `0/0`. Header plus main metadata ends at `840`.

SELF entries (identical between files except the last size):

| Entry | properties | physical offset | filesz = memsz | Index meaning |
|---:|---:|---:|---:|---|
| 0 | `110004` | `840` | `20` | metadata → SELF 1 |
| 1 | `002804` | `860` | `4000` | data → PHDR 0 |
| 2 | `310004` | `4860` | `40` | metadata → SELF 3 |
| 3 | `102804` | `48a0` | `8000` | data → PHDR 1 |
| 4 | `510004` | `c8a0` | `20` | metadata → SELF 5 |
| 5 | `202804` | `c8c0` | `28` | data → PHDR 2 |
| 6 | `710004` | `c8f0` | `20` | metadata → SELF 7 |
| 7 | `302804` | `c910` | `28` | data → PHDR 3 |
| 8 | `910004` | `c940` | `20` | metadata → SELF 9 |
| 9 | `702804` | `c960` | `4e0` / `4f0` | data → PHDR 7 |

Properties decode identically in each pair: order/encrypted/compressed/window
bits are zero and signed is one. Metadata has digests (bit 16), no blocks
(bit 11), block exponent zero, no extents (bit 17). Data has blocks, exponent
two (16 KiB), no digests and no extents. Bits 20–35 are the paired SELF data
index for metadata, and the ELF PHDR index for data. Physical entries do not
overlap; both duplicates have independent, correctly sized digest entries.

Inner ELF program headers (`p_paddr == p_vaddr` for every row):

| PHDR | type | flags | p_offset | p_vaddr | p_filesz | p_memsz | p_align |
|---:|---|---:|---:|---:|---:|---:|---:|
| 0 | LOAD (`1`) | `5` | `4000` | `0` | `4000` | `4000` | `4000` |
| 1 | SCE_RELRO (`61000010`) | `4` | `8000` | `4000` | `8000` | `8000` | `4000` |
| 2 | LOAD (`1`) | `6` | `10000` | `c000` | `28` | `38` | `4000` |
| 3 | LOAD (`1`) | `6` | `10000` | `c000` | `28` | `38` | `4000` |
| 4 | SCE_MODULEPARAM (`61000002`) | `4` | `10000` | `c000` | `18` | `18` | `8` |
| 5, libc | DYNAMIC (`2`) | `6` | `10ba8` | `10ba8` | `210` | `210` | `8` |
| 5, Fios2 | DYNAMIC (`2`) | `6` | `10bb8` | `10bb8` | `210` | `210` | `8` |
| 6 | GNU_EH_FRAME (`6474e550`) | `4` | `41cc` | `1cc` | `34` | `34` | `4` |
| 7, libc | SCE_DYNLIBDATA (`61000000`) | `4` | `108d8` | `0` | `4e0` | `0` | `10` |
| 7, Fios2 | SCE_DYNLIBDATA (`61000000`) | `4` | `108d8` | `0` | `4f0` | `0` | `10` |

The failing logical overlap is **PHDR 2 == PHDR 3**, both covering
`[10000,10028)`. SELF payloads `[c8c0,c8e8)` and `[c910,c938)` compare equal
over all `28` bytes in each sample. Every field of those two PHDRs is identical.
They also describe the same virtual range `[c000,c038)`, including BSS
`[c028,c038)`, and the same rounded mapping `[c000,10000)`.

The remaining overlaps are ordinary ELF subviews: MODULEPARAM is inside the
RW LOAD; EH_FRAME `[41cc,4200)` is inside text; DYNAMIC is inside DYNLIBDATA
(`[10ba8,10db8)` inside `[108d8,10db8)` for libc, offsets ending in `dc8` for
Fios2). DYNLIBDATA's zero VA/memsz does not request a mapping. None of these
subheaders has its own SELF data provider. The failure is therefore neither
an info segment mistaken for data nor an overlapping physical metadata entry.

## Source reading and decision

Read `sce_image.c`, `imgact_sce.c`, the mapping/fill/protection loops in
`sce_dynlib.c`, architecture chapter 04, `m2-self-entry.md`, `s16-authinfo.md`
and the SELF measurements in `s98-17-eboot-blockers.md`.
`imgact_sce` uses the shared reader before changing VM; dynlib uses it for
modules as well. Previously the reader required disjoint logical providers;
removing that rejection alone would still fail the virtual-overlap checks in
both preflight and dynlib, and leave multiple providers for MODULEPARAM reads.

Searches under `~/src` found no create-fself implementation. The installed
OpenOrbis SDK contains binaries and the reference
`~/.local/opt/openorbis/scripts/make_fself.py`. Its `ElfFile.load` reads each
PHDR's original file slice independently. `SignedElfFile._prepare` emits one
metadata/data pair per selected PHDR, without deduplicating equal LOADs.
Consequently equal PHDRs produce independent copies of the same slice. This
explains the measured container shape; it does not establish which upstream
ELF conversion step originally introduced the duplicate PHDR. The reference
script was read for format understanding; none of its implementation was copied.

Accept this narrowly defined redundancy only in the existing fake SELF profile:
two distinct PHDR indices must both be LOAD, match **all eight PHDR fields**,
and have equal complete payloads. Existing entry bounds, physical disjointness,
metadata sizing/linking, properties and one-entry-per-PHDR checks still apply.
Compare through checked vnode reads in 16 KiB chunks with 32 KiB scratch storage;
short reads and differing bytes yield ENOEXEC, other I/O errors retain errno.
No digest, signature or PAID is treated as authority.

Retain the LOAD with the **lowest PHDR index** as the single logical provider,
independent of SELF entry order. If a lower-index copy is encountered later in
the SELF table, replace the range's provider and physical offset and mark the
higher-index PHDR redundant. This also handles three or more equal LOADs.
After validating every entry and PHDR's coverage, replace redundant LOAD types
with PT_NULL in the **in-memory loader view**. Original PHDR indices, counts and
on-disk header bytes remain intact. The mapper then handles the canonical LOAD
once for text selection, entry validation, span, fill, BSS, protections,
writable ranges, RELRO and module information, in the same PHDR order as an
image without the duplicate.
Partial containment, differing mapping/protection/BSS fields, differing bytes,
non-LOAD aliases and physical overlaps remain refused. Plain ELF behavior is
unchanged. This refines the disjointness rule recorded in `m2-self-entry.md`.

The P2 review found that retaining the first SELF provider also retained its
PHDR, which could change text selection. For executable PHDRs `[A, B, A]`, with
two distinct executable LOADs A and B, listing PHDR 2's SELF entry before PHDR
0's incorrectly nulled PHDR 0. `sce_image_text()` then selected B, refusing an
entry inside A and accepting one inside B. The lowest-index rule preserves A
in both SELF entry orders; only PHDR 2 becomes PT_NULL. No mapper-specific
change is needed because all consumers receive this normalized PHDR view.

## Validation

`tests/orbis/test_sce_image.py` builds its own eight-PHDR synthetic module and
SELF in a temporary directory. It checks exact duplicates, BSS sizes, every
PHDR read against the synthetic ELF, preserved header bytes, one canonical
mapping/provider, a third duplicate and every provider ordering for two and
three duplicates. Separated executable duplicates `[A, B, A]` are checked in
both SELF entry orders against a duplicate-free `[A, B]` baseline: text remains
PHDR 0, the later copy alone becomes PT_NULL, and the surviving PHDR types
(including RELRO) and provider count match the baseline. For both executable
types, entries at A's start, interior and last byte are accepted; its end and
entries inside B are refused. These regressions reproduced the review finding
before the fix. Negative cases change each PHDR field, bytes in either copy
(including the second comparison chunk), metadata/properties, provider presence
and physical bounds.
It also checks I/O/short-read behavior, virtual overlap and unchanged plain ELF
refusal. No test depends on the owner's samples.

- Image reader after the P2 fix: 18 tests passed, compiling production C with
  `-Wall -Werror` (also included in the host suite below).
- Initial production `sce_image.c`: syntax compilation against local FreeBSD
  stable/15 kernel headers passed with `-Wall -Wextra -Werror`.
- Initial external sample checks: production image-open and dynamic-table
  parsing passed; PHDR 3 becomes PT_NULL and four logical providers remain.
  Samples were only
  read; no payload bytes were written to the repository or a temporary copy.
- Orbis host suite: `python3 -m unittest discover -s tests/orbis -p 'test_*.py'`
  passed after the P2 fix (187 tests, three skipped because `M2_FIXTURE_DIR`
  was not supplied).
- Contract unit suites: 86 tests passed, selecting all classes in
  `tools/contracts/test_contracts.py` except `Git`, `Repo`, `Sysent`, plus all
  of `tools/contracts/test_authinfo.py`. The excluded classes invoke git,
  directly or through the FreeBSD pin check; the task forbids running git.

No kernel boot or console run is claimed. No git or bd command was run.
