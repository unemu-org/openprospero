# S19: SSE4a, XSAVEC and misalignsse in TCG and Sony code

Spike `op-5ry.24`. Data: 2026-10-17. Mac (M5 Pro, macOS 27), QEMU 11.1.2 from Homebrew (TCG),
`-cpu EPYC-Rome` with `tools/qemu/run.sh`. FreeBSD stable/15 `03d26200a`. Branch `spike/s19`
from `ce309a0`.

Markers:

- **MEASURED**: run here;
- **READ**: read in the QEMU or FreeBSD code, with references `file:line`;
- **ASSUMED**: a conclusion.

## Contradictions with the architecture

No contradictions. One addition to chapter 13: the list of disabled CPU features includes
`misalignsse`. On KVM the CPUID bit alone disables nothing. The host CPU still honours the
MXCSR.MM bit, so TCG and KVM may differ for code that sets it. Details in section 3.

## Summary

**TCG is fit for Sony ABI tests, with one exception: the misaligned SSE mode (MXCSR.MM).**

- **SSE4a in TCG matches the AMD manual** in every case the manual defines (MEASURED): 8320 cases
  of the register form and 16 of the immediate form, `movntss` and `movntsd` for 16 offsets.
- **Sony code uses SSE4a rarely and only in the defined cases** (MEASURED, statically):
  - PS4 11.00: `extrq` 3, `insertq` 11, `movntsd` 16, in 4 modules out of 413;
  - PS5 7.00: `extrq` 11, `insertq` 26, `movntsd` 16, in 14 modules out of 537;
  - `movntss`: 0;
  - in every hit, index + length ≤ 64.
- **`xsavec`, `xsaves`, `xrstors` and `clzero`: 0 occurrences** in both firmwares (MEASURED).
  The `xsaveopt` and `xrstor` hits in PS4 (WebKit, JSC, ICU) lie in data, not in code.
- **The FreeBSD kernel does not use XSAVEC** to save context (READ). It picks `xsaveopt` when
  CPUID announces it, and TCG announces it. Lacking XSAVEC costs nothing.
- **Exception: MXCSR.MM.** In TCG, `ldmxcsr` with bit 17 passes without #GP, but the bit changes
  nothing. Misaligned `addps xmm, m128` still gives SIGBUS. On AMD hardware with MM=1 this
  instruction would run. Statically I found no Sony code that sets MM. I do not know, however,
  with what MXCSR the Sony kernel starts threads (proposal for the owner).

## 1. Statically: instructions in modules

### Method (MEASURED)

`tools/diagnostics/insn_census.py` (our code, capstone 5.0.7 in a venv outside the repo):

```
~/src/orbkit-dev/venv-s19/bin/python -I tools/diagnostics/insn_census.py \
  --hits ~/src/orbkit-dev/obj/s19/ps4-11.00.hits ~/ps4-abi-store/ps4/firmware/11.00 \
  > ~/src/orbkit-dev/obj/s19/ps4-11.00.tsv
```

- Linear sweep over each `PT_LOAD` with `PF_X`. An undecodable byte is skipped.
- Output: only the counts per module (TSV) and the hit addresses. Sony bytes do not go into the repo.
- Results are in `~/src/orbkit-dev/obj/s19/{ps4-11.00,ps5-7.00}.{tsv,hits,plaus}`.

Caveat: PS4 executable segments contain data. Each of the 413 PS4 modules has undecodable
bytes, 13.05 million in total against 154.1 million instructions. PS5 is clean: 61 thousand such
bytes in 4 modules out of 537. Therefore I checked every hit of a rare instruction separately:
the distance to the nearest undecodable byte and the neighbouring mnemonics.

### Results

| Instruction | PS4 11.00 (413 modules) | PS5 7.00 (537 modules) | Hit assessment |
|---|---|---|---|
| `extrq` | 3 in 1 module | 11 in 5 modules | code (AVX context, far from data) |
| `insertq` | 11 in 3 modules | 26 in 8 modules | code |
| `movntss` | 0 | 0 | — |
| `movntsd` | 16 in 1 module | 16 in 1 module | code (`libSceRazorCpu`, next to `movnti`) |
| `xsavec`, `xsaves`, `xrstors` (and 64) | 0 | 0 | — |
| `clzero` | 0 | 0 | — |
| `xsaveopt` | 5 in 5 modules | 0 | data (1–15 B from garbage, `adc`/`jo` context) |
| `xrstor` | 14 in 5 modules | 0 | data (as above) |
| `fxsave` / `fxrstor` | 33 / 373 | 4 / 4 | not checked; TCG has them |
| `ldmxcsr` / `vldmxcsr` | 102 / 5 | 18 / 4 | see section 3 |
| legacy SSE with an m128 operand requiring alignment | 34 709 in 126 modules | 6 516 in 10 modules | see section 3 |

Modules with SSE4a:

- PS4: `libmono-btls-shared` (extrq 3, insertq 7), `libSceVrTracker` (insertq 3),
  `libSceNKWebKit` (insertq 1), `libSceRazorCpu` (movntsd 16).
- PS5: `System.Data.dll` (extrq 6), `libcairo` (extrq 2), `libSceVdecShevc` and its `.native`
  (extrq 1 each), `libSceVshWebP` (extrq 1), `libSceVrTracker` (insertq 7), `libwebrtc` (insertq 7),
  `libSceVisionManager` (insertq 3), `ScePlayReady2`, `libSceFreeTypeOl`, `libSceFreeTypeOt`,
  `libScePsm` (insertq 2 each), `libharfbuzz` (insertq 1), `libSceRazorCpu` (movntsd 16).

All `extrq`/`insertq` hits use immediate forms. The pairs (length, index) are: (40, 0),
(56, 0), (8, 8), (32, 16), (8, 40), (8, 24), (32, 24), (56, 8), (8, 56), (16, 48). Index + length
≤ 64 in every case, so the behaviour is always defined. These are patterns that LLVM generates for
`-march=btver2`/`znver2` from vector shuffles (ASSUMED).

## 2. Dynamically: tests in the guest (MEASURED, TCG)

Test: `tests/cpu/sse4a.c`, a static FreeBSD program built with clang from the image sysroot.
It is run by `tests/cpu/run_s19.py`, which passes the binary to the guest through a second virtio
disk, without rebuilding the image:

```
python3 tests/cpu/run_s19.py            # TCG: obj/s19/sse4a-tcg-EPYC-Rome.txt
```

Result: `SUMMARY pass=19 fail=0`.

| Test | Result in TCG | AMD manual |
|---|---|---|
| `extrq` imm: length 0 (=64), 1@0, 1@63, 8@4, 16@48, 63@1, 32@32 | PASS | consistent |
| `extrq`/`insertq` imm with bits 7:6 set (0xc8, 0xc4) | PASS: ignored | bits 5:0 |
| `insertq` imm: the same cases | PASS | consistent |
| `extrq`/`insertq` xmm: all 64×64 pairs, with and without garbage in unused bits | 4160 + 4160 defined OK, 0 errors | consistent |
| index + length > 64 | deterministic result (hash `0x2331ff4eda749ceb`) | undefined |
| upper qword after `extrq`/`insertq` | preserved (8192/8192) | undefined |
| `movntss`/`movntsd`, 16 address offsets | 0 bad bytes | consistent |
| `movaps`, misaligned `addps xmm, m128` | SIGBUS | #GP with MM=0 |
| misaligned `vaddps xmm, m128` | no error | VEX has no alignment requirement |
| misaligned `vmovaps` | SIGBUS | #GP |
| `ldmxcsr` with bit 17 (MM) | no error, MXCSR=0x21f80 | #GP when bit 17 is outside MXCSR_MASK |
| misaligned `movaps`/`addps` with MM=1 | SIGBUS | `addps`: no error on a CPU with misalignsse |
| `xsavec` | SIGILL | #UD without the feature |
| `clzero` | SIGILL | #UD without the feature |
| `xsaveopt` | works | — |

Guest CPUID in TCG: `sse4a=1`, `misalignsse=0`, `xsaveopt=1`, `xsavec=0`, `xsaves=0`, `clzero=0`,
`MXCSR_MASK=0xffff`. Dmesg: `XSAVE Features=0x5<XSAVEOPT,XINUSE>`.

QEMU code that explains this (READ):

- `target/i386/ops_sse.h:894-936`: `helper_extrq` and `helper_insertq`. Length 0 is the full mask,
  the field is masked with `& 63`, the upper qword is not touched.
- `target/i386/tcg/emit.c.inc:2021-2027, 2234-2240`: immediate masked with `& 63`, length in the
  first byte, index in the second.
- `target/i386/tcg/emit.c.inc:223-240` (`sse_needs_alignment`): legacy SSE with a 128-bit operand
  gets `MO_ALIGN`, regardless of MXCSR.MM.
- `target/i386/tcg/fpu_helper.c:3302`: `helper_ldmxcsr` does not check reserved bits.
- `target/i386/cpu.c:1012`: `TCG_XSAVE_FEATURES` = XSAVEOPT and XGETBV1; XSAVEC and XSAVES are
  explicitly described as missing.

## 3. MXCSR.MM: the only known divergence

- On AMD with `misalignsse`, setting MXCSR.MM (bit 17) disables #GP for misaligned legacy SSE
  operands (e.g. `addps xmm, m128`). The exception is explicitly aligned instructions, such as
  `movaps` (ASSUMED from the AMD manual, Vol. 1; to be checked with a test on KVM).
- TCG always requires alignment and does not raise #GP when MM is written.
- On KVM the `misalignsse` CPUID bit can be hidden (chapter 13 does this), but the host CPU
  still honours MM (ASSUMED; the test on the Legion will settle it: `mxcsr_mask` and `fault_MM`).
- Sony code (statically):
  - no immediate `mov` of the MXCSR shape with bit 17 stands near `ldmxcsr`: 0 of 84 (PS4)
    and 0 of 202 (PS5) hits;
  - before any of the 107 (PS4) and 22 (PS5) `ldmxcsr`/`vldmxcsr` there is no `or ..., 0x20000`
    or `bts ..., 17` in the previous 15 instructions. Modules: `libc`, `libSceLibcInternal` (fenv),
    `libSceFiber` (context switching), `libSceJpegEnc`, `libSceNgs2`, `libSceRazorCpu`, WebKit/JSC/ICU,
    Mono. Fiber and libc load a previously saved MXCSR, so they carry over whatever the kernel set.
- Conclusion: Sony code does not enable MM on its own (MEASURED, subject to the linear sweep
  caveat). One question stays open: with what MXCSR the Sony kernel starts a process and its
  threads. If it starts with MM=1, games may rely on misaligned operands without knowing it. Then
  they would get SIGBUS in TCG, but not on KVM or on the console. Our kernel starts with the
  FreeBSD `__INITIAL_MXCSR__` = 0x1f80 (measured in the guest).

## 4. Context saving in FreeBSD stable/15 (READ)

- `sys/amd64/amd64/fpu.c:230-243` (`DEFINE_IFUNC fpusave`):
  - without XSAVE: `fxsave`;
  - with XSAVE: `xsaveopt` when `CPUID(0xd,1).EAX` bit 0 is set, otherwise `xsave`;
  - `fpurestore`: `xrstor` or `fxrstor`.
- `sys/amd64/amd64/cpu_switch.S:113-126`: the context switch calls `xsave64`, patched to
  `xsaveopt64` when the CPU has it.
- XSAVEC and XSAVES are not used for FPU context. `xsaves` appears only in the Intel PT driver
  (`sys/amd64/pt/pt.c:238`, requires both features, `pt.c:928-932`).
- The guest in TCG has `XSAVEOPT`, so it takes the `xsaveopt` path, the same one as on Zen 2.
- Cost of lacking XSAVEC: none. The compacted format saves space only with rare components.
  EPYC-Rome has x87, SSE and AVX, so both formats are 832 bytes (ASSUMED from the XSAVE layout,
  not measured).

## 5. Decision per instruction

| Instruction / feature | Use by Sony code | Decision |
|---|---|---|
| `extrq`, `insertq` | rare (PS4 14, PS5 37), only defined cases | safe in TCG |
| `movntsd` | `libSceRazorCpu` (16) | safe in TCG |
| `movntss` | none | unused |
| `xsavec`, `xsaves`, `xrstors` | none; the kernel does not use them either | unused |
| `clzero` | none | unused |
| `xsaveopt` | kernel (ours) | safe in TCG |
| misaligned SSE (MXCSR.MM) | code does not set MM; starting MXCSR in the Sony kernel unknown | KVM only, until we check the console |
| undefined SSE4a cases, upper qword | unused by Sony code | do not test; TCG/KVM comparison for information only |

## Proposed text for chapters 12 and 13

Chapter 12 (test level table, footnote to "ABI: TCG on the Mac"):

> ABI tests in TCG are reliable for SSE4a (`extrq`, `insertq`, `movntss`, `movntsd`) in the cases
> defined by AMD; Sony code uses only such cases (S19). Tests that depend on the misaligned SSE
> mode (MXCSR.MM), on undefined SSE4a results, or on #GP when writing reserved MXCSR bits go to
> KVM only.

Chapter 13 (after the list of disabled features):

> Disabling `misalignsse` in CPUID does not disable MM mode on KVM: the host CPU still honours it.
> TCG never honours it. `xsavec`, `xsaves` and `clzero` do not occur in the PS4 11.00 and PS5 7.00
> modules, and the FreeBSD kernel saves context with `xsaveopt`, so their absence in TCG has no
> effect (S19).

## Steps on the Legion (for the S08b list, `op-5ry.23`)

The Legion has a Ryzen 7 7840HS (Zen 4), so it has SSE4a and misalignsse in hardware.

1. `ACCEL=kvm CPU=EPYC-Rome python3 tests/cpu/run_s19.py --cc clang --sysroot <image stage>`;
   result in `obj/s19/sse4a-kvm-EPYC-Rome.txt`.
2. The same with `CPU=host`.
3. `diff` against `sse4a-tcg-EPYC-Rome.txt` from the Mac. Expected (ASSUMED):
   - the same `PASS` lines;
   - differences in `INFO`: hash of undefined cases, upper qword, `mxcsr_mask`
     (on AMD `0x2ffff`), `ldmxcsr_with_MM` and `fault_MM addps` (no error);
   - with `CPU=host` also `xsavec`, `clzero`: `none`.
4. Any difference in a `PASS`/`FAIL` line is a TCG or test error. Report it.

## Files

- `tools/diagnostics/insn_census.py`: counting instructions in modules (numbers only).
- `tests/cpu/sse4a.c`: tests in the guest.
- `tests/cpu/run_s19.py`: build, boot, run, save the result.
- Results: `~/src/orbkit-dev/obj/s19/` (outside the repo).
