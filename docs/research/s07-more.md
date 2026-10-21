# S07: further console probes (op-5ry.56)

The sources are in `tests/experiments/m2_s07_*.c`, next to empty `.expected` files.
This is preparation for measurements, **without console results**. The payloads have no libc
and no writable statics; each line gives the raw `rc`, `failed` (CF)
and, in brackets, the behaviour of the current OpenProspero. Buffer read lines repeat the
`rc` and CF of the operation that filled it. Synthetic values for `SKIP` are
marked explicitly and are not the result of a syscall.

## Order for the person doing the measurements

1. `m2_s07_file_offset`: creates its own file with `open(O_RDWR|O_CREAT|O_EXCL)`
   in `/data` (room for data), and if the open fails, in `/user/temp`
   (alternative temporary directory). It does not overwrite an existing file.
   It writes 32 KiB: the 4 KiB block with number `p` has bytes `(17*p+i)&255`.
   It tries offsets `0x1000` and the control `0x4000`, then `MAP_FIXED`
   with offset `0x1000` at an address aligned to 16 KiB and at an address
   shifted by `0x1000`, in its own reservation. At the end it closes and removes
   the created file; write errors also lead to cleanup. An interrupted process
   may leave the file behind — `O_EXCL` deliberately prevents overwriting it on a rerun.
2. `m2_s07_mincore`: fresh anonymous 32 KiB, with only the first
   4 KiB touched. For lengths `0x8000`, `0x1000`, `0x4000` it fills again the
   64-byte vector with `0xa5`, gives the length of the changed prefix,
   the number of changed bytes and all 64 values, sentinels included.
3. `m2_s07_mprotect_part`: writes and reads markers at `+0` and `+0x3000`,
   then checks writability through `sysctl(hw.pagesize)` with the result buffer
   at the tested location. After `mprotect(+0x1000,0x1000,PROT_READ)` it repeats
   both probes, restores RW and repeats the checks.
4. `m2_s07_mprotect_top`: **last**, although it also does not plan a process error.
   `kern.proc.vmmap` gives the highest end of a mapping. The payload asks
   `mmap` for its own 16 KiB above it, only through an address hint.
   A second full read of the map must confirm that this is the last mapping,
   and must contain the stack, the payload code and the map image buffer. Only then
   does `mprotect` change the protection from `a+0x1000` to `0x800000004000`, that is above
   the upper user limit even for full LA48. The address does not wrap;
   the widened start lands at the start of its own page. The kernel write checks
   are done before the change, after it and after restoring RW.

All four probes avoid a deliberate fault in user mode. `mincore`
and `msync` do not take a write permission, and `mprotect` has no query mode.
`sysctl` performs a `copyout` checked by the kernel: an expected `EFAULT` does not
kill the host. The probe writes four bytes instead of one, entirely
inside the tested fragment. Success of the RW check before and after the change
is necessary to tie `EFAULT` to protection. We do not install `sigaction(416)`:
we do not need `si_addr`, and signal handling would also require a checked
trampoline and a return from the signal in this runtime.

The upper-limit probe requires an unchanged map during the short measurement;
the other host threads must be idle. It recognizes only the common
prefix `kinfo_vmentry` of FreeBSD 9/15 (`size`, `type`, `start`, `end`), and checks
sizes, order and entry bounds. An unknown format, a truncated result, a refusal of
`sysctl`, no free page above the last entry, or a downward relocation mean
`SKIP`, without an unsafe change of protection of the stack or of a shared page.
`SKIP` does not answer the question about trimming. If there is no free space above the last entry,
a host with a different mapping layout will be needed.

## How to read the answers for `sce_vm.c`

| Probe | Answer and meaning |
|---|---|
| File, offset `0x1000` | `EINVAL` means the need to reject such offsets. Success, `low14=0`, bytes `00 01 02 03` indicate rounding the file down. `low14=0x1000`, bytes `11 12 13 14` confirm the current `pageoff = pos & 0x3fff` and its addition to the result. `low14=0` with bytes `11 12 13 14` indicates a different rule, e.g. offset handling at 4 KiB granularity. The control `0x4000` should give `low14=0`, `44 45 46 47`. |
| `MAP_FIXED`, offset `0x1000` | Current adapter: an aligned address gives `EINVAL`, the address `base+0x1000` gives success and block pattern 1. A different result requires changing the rule of compatibility of the address and file offsets. |
| `mincore` | Prefixes 2/1/1 for 32/4/16 KiB point the vector to 16 KiB pages; 8/1/4 — to 4 KiB pages. The other values and bits must be kept, without reducing them to just "resident". One 4 KiB touch does not by itself decide OR/AND if the hardware immediately activates the whole 16 KiB page. The `mincore` adapter does not exist yet: number 78 is currently `UNIMPL`, so OpenProspero will return `ENOSYS`, leaving the sentinel. |
| `mprotect` fragment | Two `EFAULT` after the change, with successful RW checks, confirm widening of the protection to the whole 16 KiB page. Two successes indicate protection of a smaller fragment; mixed results require a separate rule for subpages. An error of `mprotect` itself is also a result, not proof of a protection change. |
| Upper limit | `rc=0, CF=0` and loss of write confirm trimming of the range by `vm_map_protect`, as it currently is in OpenProspero. `EINVAL, CF=1` and kept RW mean the need to reject the range before the FreeBSD call. Success without a protection change, or an error with a protection change, confirm neither of these two simple rules. |

Number 78 was checked in the local `sys/kern/syscalls.master` from commit
`03d26200a599dfab5dfe4a1b5f1d2356d6210ef7` indicated by `tools/pins`.
The `vmmap` prefix was also compared with the local FreeBSD 9
`4e26149e5c0c0cd171a9ea428eafec0c80946c30`. This justifies the construction of the probe,
but does not assume console compatibility. In this branch `open(5)`, `unlink(10)`
and `getpid(20)` are also `UNIMPL`; the predictions for the file and the upper limit
concern the VM adapter once the preparation conditions are met.

## Build check without sending

All four sources were copied to a separate temporary directory
`hardware/experiments`, with links to `abi-core/runtime` and `pins.toml`
from `~/src/orbis-ports/ps4-abi-console-run`. `PS4ABI_RUNS` points to a
scratch subdirectory; each call `ps4-abi run <name> --no-send --root <scratch>`
succeeded, with a check for no relocations and no writable sections.
There was no sending and no network connections; the VM and
`tools/check.sh` were not run. The scratch directory is not a repository, so the stamp is
`commit unknown`; reproducing the bytes needs the same sources,
runtime, LLVM 22.1.8 and this stamp. The runtime comes from a clean directory
`abi-core/runtime` at HEAD `e53bd78fc2b3da158ce8f0f10ce78dc014a50c9b`
of the ps4-abi-console-run checkout. The binaries were not added to the repository.

| Experiment | ELF bytes | SHA-256 |
|---|---:|---|
| `m2_s07_file_offset` | 12720 | `201b766d781b7efcff4133b9c947749a7f4a7fea6dbd6c1c662b9dafa156e39d` |
| `m2_s07_mincore` | 11592 | `c7c81daecdae02f505617d464f28a0f5bd10cfad007bc562c7314f9b8851767c` |
| `m2_s07_mprotect_part` | 11488 | `54b2a7e7ee234f26bd1b171bdc8a2c36977472204cad79bc035acd73438d4203` |
| `m2_s07_mprotect_top` | 12912 | `7967f6269514aaebd142cd75ef751f235d06fc55d42b60e53da6f18ca4daac48` |

The bead notes also contain further topics (e–g: `munmap` above the limit,
`MAP_STACK`, `RLIMIT_STACK`); this set covers the range a–d.

## Result on PS4 11.00 (2026-10-19, host SceSpZeroConf, MEASURED)

- **(a) file offset 0x1000 without `MAP_FIXED`:** the mapping succeeds, the address has `low14 0x1000`, and under it
  lie the file bytes from offset 0x1000. The console shifts the address by `pos & 0x3fff`, as `sce_vm.c` does.
  Offset 0x4000: the address is aligned, bytes from 0x4000. `MAP_FIXED` with offset 0x1000: an address with another
  `low14` gives `EINVAL`, an address with `low14 0x1000` succeeds. Consistent with OpenProspero.
- **(b) `mincore`:** one byte of the vector per 16 KiB page (len 0x8000: 2 bytes, 0x1000 and 0x4000: 1
  byte). A page with the first 4 KiB subpage touched: `0x1f`, untouched: `0x00`. This measurement does not
  decide OR versus "first subpage" (the first one was touched); the variant with only the +0x3000 subpage touched is still to be decided. OpenProspero: `mincore` is `missing` today (ENOSYS).
- **(c) `mprotect(+0x1000, 0x1000, R)`:** returns 0 and removes write from the whole 16 KiB page (`+0x0` and
  `+0x3000` give `EFAULT` in `copyout`). Consistent with OpenProspero.
- **(d) `mprotect` beyond the end of user space** (range end 0x800000004000): returns 0 and
  changes only its own page, so the console **trims** the range, as FreeBSD and OpenProspero do after
  op-s98.14. Incidentally: the highest mapping of the process on the console ends at 0x880308000, much
  lower than ours (stack at 0x7fffffffc000); the layout of the Sony process address space is a separate
  question.
