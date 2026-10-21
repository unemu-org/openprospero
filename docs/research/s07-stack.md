# S07: experiment m2_s07_stack (process stack layout on PS4)

Source: `tests/experiments/m2_s07_stack.c`. The note covers the measurement and the probe;
it does not change the OpenProspero stack design. `.expected` stays empty for rev2.

## First run: PS4 11.00, SceSpZeroConf

Raw output: `/tmp/m2_s07_stack.run1.txt` (local input material).

- `getrlimit(194, RLIMIT_STACK=3)`: `rc=0`, CF=0, `cur=max=0x200000`,
  that is **2 MiB**. Both 64-bit fields replaced the `a5` pattern.
  This is a working read of the limit in SceSpZeroConf, not a measurement of the stack
  mapping size or proof of its growth. The probe does not change the limits.
- `getpid(20)`: `71`, CF=0.
- `sysctl(202, {CTL_KERN=1, KERN_PROC=14, KERN_PROC_VMMAP=32, 71})`:
  `rc=0`, CF=0, **11376 B**. The three dumped records have `kve_structsize=144`
  (`0x90`); `11376 / 144 = 79` expected entries. The first write does not
  contain the remaining 76 records, so it does not confirm their sizes separately.
- The input `rsp=0x7ed567f38` belongs to the **payload thread, not the main thread**.
  The dump was taken after the 64 KiB work frame had been created and after runtime calls;
  `rsp` itself was captured before the C prologue.

The previous decoder wrongly tied type 9 to the modern
`KVME_TYPE_GUARD` and rejected an entry with protection 7. The raw data shows that PS4
also uses type 9 for available memory. This semantics must not be carried over
from FreeBSD 15. The previous reading does not prove the stack size, the guard or its growth.

## Deriving the FreeBSD 9 layout

Locally available header:
`~/.cache/ps4-abi-freebsd-4e26149e5c0c/sys/sys/user.h`, pinned to
FreeBSD `release/9.0.0`, commit `4e26149e5c0c0cd171a9ea428eafec0c80946c30`.
No sources were downloaded from the network. The local `sys/sys/user.h` of the `freebsd-src` tree,
pinned by `tools/pins` to stable/15
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`, was also compared.

From the FreeBSD 9 declarations, with `int`/`uint32_t` = 4 B, `uint16_t` = 2 B,
`uint64_t` = 8 B and 8 B alignment, the following offsets follow:

| Field | Offset (decimal) | Bytes |
|---|---:|---:|
| `kve_structsize`, `kve_type` | 0, 4 | 4 each |
| `kve_start`, `kve_end` | 8, 16 | 8 each |
| `kve_offset`, `kve_vn_fileid` | 24, 32 | 8 each |
| `kve_vn_fsid` | 40 | 4 |
| `kve_flags` | 44 | 4 |
| `kve_resident`, `kve_private_resident` | 48, 52 | 4 each |
| `kve_protection`, `kve_ref_count`, `kve_shadow_count` | 56, 60, 64 | 4 each |
| `kve_vn_type` | 68 | 4 |
| `kve_vn_size` | 72 | 8 |
| `kve_vn_rdev` | 80 | 4 |
| `kve_vn_mode`, `kve_status` | 84, 86 | 2 each |
| `_kve_ispare[12]` | 88 | 48 |
| `kve_path[PATH_MAX]` (`PATH_MAX=1024`) | 136 | 1024 in the full structure |

The full structure is 1160 B. The header comment at the path says that it is shortened
before copyout in sysctl: we walk by **`kve_structsize`**, not by `sizeof`.
A 144 B record leaves only bytes 136–143 for the path and alignment. In all
three dumps these eight bytes are zero; this fits an empty path
with alignment, but it does not prove the packing method for all PS4 records.
Rev2 does not read or require the path. Stable/15 keeps these offsets of the initial
fields, but some of the former padding is taken by new 64-bit fields; we do not
carry their interpretation over to PS4.

Check of all three records from run1 (addresses, mapping size, protection and flags in hex; type and counters in decimal):

| # | Start–end | Size | Type | Protection | Flags | Resident / private | Ref / shadow |
|---|---|---|---:|---:|---:|---|---|
| 0 | `4000–38000` | `34000` | 1 | 7 | 0 | 13 / 0 | 1 / 0 |
| 1 | `400000–474000` | `74000` | 9 | 7 | 7 | 28 / 32 | 2 / 1 |
| 2 | `474000–478000` | `4000` | 9 | 1 | 1 | 1 / 0 | 1 / 0 |

For example, the word `0000000700000000` at offset 40 in entry 1 splits into
`vn_fsid=0` and `flags=7`, and `0000000200000007` at offset 56 into
`protection=7` and `ref_count=2`. These are not shifted protection fields.
The offsets of the printed fields agree with the header and the three raw records;
`p=7` means RWX according to FreeBSD, `p=1` means R. The interpretation of the vnode fields, the padding,
the counters and the meaning of PS4 type 9 remains unconfirmed on the console;
zeros are not independent proof of their semantics.

FreeBSD 9 exports only `COW=1`, `NEEDS_COPY=2`, `NOCOREDUMP=4`.
**It does not define `GROWS_DOWN` or `GROWS_UP`.** Stable/15 has `0x20` and `0x10` respectively,
but there is no confirmation of compatibility on PS4. Rev2 keeps the full
hex flags without giving these bits growth names. The absence of a bit does not prove the absence
of growth; type 9 nor `MAP_GUARD` identify a guard here.

## Rev2 and local validation

Rev2 prints one short line for **each** entry: index, start,
end, `size=end-start`, protection, type and flags. `RSP` marks the entry containing
the saved stack pointer, `CODE` the address of `ps4abi_main`. Validation checks the whole
record frame, ranges, ordering and address alignment; it does not reject
unknown types, flags or a missing path. A missing RSP/CODE is reported explicitly and
does not block printing of a correctly framed map.

An additional read `sysctl(202, {CTL_KERN=1, KERN_USRSTACK=33})` fetches the 64-bit
top of the stack; the OID number comes from the local FreeBSD 9 `sys/sys/sysctl.h`,
and its support on PS4 requires the result of rev2. The highest RW entry ending
no higher than this top gets `MAIN?` if it differs from the payload entry.
This is a **candidate**, without proof of thread ownership. A read error of the top,
an invalid length or the lack of a separate entry are reported without guessing the
USRSTACK address. We do not recognise growth from unconfirmed bits.

For 79 entries the probe and runtime markers give 90 lines. The limit is 96 entries
(107 lines with markers); a larger map gives an explicit `SKIP`, without filtering or
printing an incomplete map. The buffer still has 64 KiB. There is no deliberate fault,
mapping change or access to addresses read from the map. The guard and growth
remain unmeasured. The OpenProspero values (top `0x7fffffffc000`,
reservation 512 MiB, guard 4 KiB) are not PS4 measurements.

A local script reproduced the field layout and `sizeof=1160`, compared the decoder constants
with the derived offsets, and decoded all three raw records
with assertions on the values above. Build only:
`ps4-abi run m2_s07_stack --no-send`, in a scratch directory outside the repository, LLVM 22.1.8,
runtime `ps4-abi-console-run` at HEAD `e53bd78fc2b3da158ce8f0f10ce78dc014a50c9b`.
No network, no contact with the console, no commits, no Sony binaries and no architecture changes.
Rev2 was not run on the console.

Rev2 result: ELF **12992 B**, SHA-256
`96492727ae909a5b2f61e43d93ffa803db1461745279f3c91a9f868d23a8fc3e`.
The ELF check confirmed no relocations and no writable sections; disassembly
confirmed `mov rsp,rdi; jmp stack_main` before the C prologue.
Stamp `commit unknown` (the scratch directory is not a repository). Artifact:
`/var/folders/ld/sqcsw3vx3vq0b773c9nvvhvr0000gn/T/m2-s07-stack-rev2-ysyejjoz/runs/m2_s07_stack/m2_s07_stack.elf`.

## Rev2 result on PS4 11.00 (2026-10-19, SceSpZeroConf, MEASURED)

- `kern.usrstack` = 0x7eeffc000. Entry #44 0x7eedfc000–0x7eeffc000: **2 MiB RW, one entry, flags 0**
  (no growth marking), exactly below `usrstack` — most likely the main thread stack. Below it
  #43: **16 KiB with no access rights** (guard zone). Above it #45 0x7eeffc000–0x7ef000000: 16 KiB r-x
  (type 5; shared page/sigcode).
- Thread stacks (#7–#42): 2 MiB RW each (some 128 KiB and 64 KiB) and below each one 16 KiB with no access rights.
- `RLIMIT_STACK` cur = max = 2 MiB.
- All 81 boundaries are multiples of 16 KiB.
- Conclusion: the main process stack on PS4 has a fixed size of 2 MiB, is mapped in full and has a
  16 KiB guard zone; nothing points to growth on demand. This confirms the fixed-stack design from
  `op-s98.14` (S = 2 MiB, 16 KiB zone). Caveat: a system process, not a game.
