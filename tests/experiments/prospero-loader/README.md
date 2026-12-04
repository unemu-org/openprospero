# Prospero loader probe (op-3p0.1)

This is a userspace-only S12 corpus check and a single native amd64 VM exec
experiment. Input is decrypted PS5 7.00 `system{,_ex}` libraries/executables and
PS4 11.00 common libraries. No Sony kernel is an input. All generated files,
firmware copies and raw traces must stay outside the repository.

## Host checks

```sh
python3 -m unittest discover -s tests/orbis -p 'test_prospero*.py' -v
python3 -m unittest discover -s tests/orbis -p test_sce_image.py -v
python3 -m unittest discover -s tests/orbis -p test_emuldata.py -v
python3 tests/experiments/prospero-loader/survey.py \
  --ps5 "$HOME/ps4-abi-store/ps5/firmware/7.00" \
  --ps4 "$HOME/ps4-abi-store/ps4/firmware/11.00" \
  --out /private/tmp/op-3p0-1/census \
  --baseline-ref 44dc5dc3cea8e528d4e2945c5d100771b47b1b73 --sanitize
```

The existing host harness compiles production `sce_image.c`, dynamic metadata
reads, dynamic parsing, mapping decisions and static/dynamic publication. The
baseline option compiles the corresponding pre-change C from git through the
same host adapter. It compares error/reason, parsed table digests, mapped PHDRs
and SDK snapshots for every PS4 common SPRX. The digest includes symbol and
relocation tables, module/library identities, filenames and init/fini/PLTGOT.
It is a differential check, not a second implementation of the format parser.
The Python census reads ELF metadata only to count S12's differences.

Measured 2026-12-04: 413/413 PS4 modules match the baseline exactly. Of 537 PS5
paths, 536 parse: 535 Prospero-format images and the Orbis-format `store.prx`.
The remaining `libkernel_sys.sprx` is only 60 bytes and is refused; the census
intentionally exits 1. S12 had 536 Prospero images and 525 TLS-zero alignments;
this input has 535 and 524. ProcParam count is still 15. ASan/UBSan processes
949 valid images and that one refusal without findings. The complete counts
and refusal are in the private `results.json`, with a count for each of the
12 differences. Neither the corpus test nor the syntax checks exercise VM
mapping, relocation writes, signals, runtime syscall contracts or initialization.

## VM experiment

`citroncore.elf` in `system/common/lib` is a decrypted `ET_SCE_EXEC_ASLR`
(`0xfe10`), with entry `0x70` inside its X LOAD. The other two decrypted `.elf`
files are also exec-type images, but live in `system_ex/common_ex/lib`.
There is no need to change a module's e_type or fabricate a PS5 executable.

```sh
python3 tests/experiments/prospero-loader/probe.py prepare \
  --firmware "$HOME/ps4-abi-store/ps5/firmware/7.00" \
  --out /private/tmp/op-3p0-1/probe

# Run each heavy job only after the previous one finishes and idle succeeds.
# idle polls both pgrep checks every two minutes while another job exists.
python3 tests/experiments/prospero-loader/probe.py idle
tools/check.sh kernel
# A successful partial kernel check exits 5. Inspect its summary before continuing.
python3 tests/experiments/prospero-loader/probe.py idle
IMAGE_EXTRA=/private/tmp/op-3p0-1/probe/extra \
  tools/build/mkimage.sh /private/tmp/op-3p0-1/probe/image
python3 tests/experiments/prospero-loader/probe.py vm \
  --image /private/tmp/op-3p0-1/probe/image/openprospero.qcow2 \
  --out /private/tmp/op-3p0-1/probe
```

Use the existing pinned, prepatched FreeBSD build environment. Do not apply
patches or edit the FreeBSD tree as part of this experiment. `prepare` copies
only userspace files into its external `extra/` and records hashes/sizes and
missing dependencies. It stages libkernel, libc and Sysmodule plus the target's
recursive DT_NEEDED closure: 59 files, 26,028,500 bytes in the local input.
Six transitive dependencies are absent and explicitly listed in `manifest.json`;
they have no effect before the first unknown 599, which S12 predicted from
libkernel startup.

`vm` reuses the ordinary Sony jail and framed results-port harness. It execs
exactly one original PS5 ELF, under a native 15-second timeout with a two-second
kill grace, and saves `console.log`, `results.log` and the bounded command's
kernel trace in `trace.txt`. Inspect the first `prospero: ... unknown syscall`
line, including process name, number and RIP; if none appears, inspect the
exec error instead. The snapshot VM leaves its image unchanged.

Observed 2026-12-04 (native amd64 VM, branch build): the kernel logs
`prospero: pid … (citroncore.elf): unknown syscall 599, rip 0x800001fac`, the
first libkernel syscall, and the process then dies with SIGBUS (exit 138)
because the call fails. No other unknown number appears before it.

## Scope and next console measurement

The personality is installed with Orbis in the existing `orbis.ko`, so shared
SCE state and activator registration have one owner. Native amd64 only; PS5
exec on arm64 and XI-selected PS5 exec fail before replacing VM. Exec/stack/
signal/FPU mechanics provisionally reuse Orbis hooks. This is an implementation
assumption, not console evidence of a complete PS5 process ABI.

Only 4 and 20 are admitted, with both platforms' stub and argument evidence
beside each table entry. All other slots are unnamed, return ENOSYS, and log
once per number per process image. Numbers outside the 1024-slot table share
one diagnostic bit to bound storage; no out-of-range number gets a name or
arity. FreeBSD indirect dispatch through 0 or 198 is explicitly disabled.
The diagnostic bitmap is process-local, cleared on exec/fork, and independent
of a shared address space. Neither dynlib 599/596 nor exit 1 is assumed safe
merely because its number matches PS4.

S13 (`op-5ry.17`) needs owner console tracing: first capture the earliest
libkernel syscall's argument registers, buffer sizes/layouts, return value,
carry/error path and callsite on firmware 7.00; compare it with the recorded
Orbis contract. Promote one table entry only after that comparison. Then repeat
until initialization advances. Also measure ProcParam +0x10/+0x14/+0x58, the
PS5 module-info ABI and the actual process startup/register contract.
