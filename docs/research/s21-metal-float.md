# S21: internal compiler error in Metal under register pressure; host floats and the GCN MODE

Spike `op-5ry.53`. Date: 2026-10-18. Branch `spike/s21` from `caccf1c`. It feeds fragment 8b of the
recompiler port (`op-bmr.33` and later; design: `docs/research/port-gcn-spirv-design.md`) and
chapter 09 ("Shaders").

Labels:

- **MEASURED**: run here (Apple M5 Pro, macOS 27, MoltenVK 1.4.2, SPIRV-Cross from MoltenVK,
  glslangValidator, SPIRV-Tools v2026.4);
- **READ**: read in the primary source (Sea Islands ISA guide, table 3.3 "MODE";
  Vulkan specification);
- **ASSUMED**: a conclusion without measurement.

## Summary

| Question | Answer |
|---|---|
| Where is the ICE? | In the Apple AGX backend (AIR → GPU code), not in MoltenVK (MEASURED) |
| Threshold | No failure below 135 live 32-bit values; from 135 failures are rare (≈ 6–9 % of modules in 135–700), non-monotonic and deterministic per module (MEASURED) |
| Game needs | RSRC1 allocation up to 128 VGPR + 88 SGPR = 216 in one shader (LN, VS); Celeste ≤ 40 (MEASURED) |
| Strategy | Native first; on `VK_ERROR_INITIALIZATION_FAILED` recompile with the registers in a Function array indexed dynamically (3.3–6.0× slower, rescues 128/128 failures); interpreter as the last rung (≈ 3 500× slower) |
| f32 floats | Arithmetic flushes denormals on input and output, RTE, canonical NaN `0x7fc00000`, `0 × −1 = +0`; float-controls execution modes change nothing (MEASURED) |
| MODE in games | `FLOAT_MODE 0xC0`, `DX10_CLAMP 1`, `IEEE 0` in every write except 64 CS writes with `FLOAT_MODE 0x00` (MEASURED) |
| f64 | `shaderFloat64 = false`; no f64 in the unemups4 corpus (MEASURED) |
| Architecture change | Yes, a small one: chapter 09 should record the compilation ladder (native → spill → interpreter) and the 8b float policy; the risk map gets an ICE row. I did not edit `docs/architecture/` |

## Question 1: ICE under register pressure

### Where the error arises

- **MEASURED.** With a large number of live values `vkCreateComputePipelines` returns
  `VK_ERROR_INITIALIZATION_FAILED`. The MoltenVK log gives the Metal error "Internal compiler error".
- **MEASURED.** I compiled the MSL emitted by MoltenVK (modules N = 256, 296, 500) directly through `MTLDevice`
  (`spike-s21/info.swift`, `spike-s21/stage.swift`). The stages are separated:
  - `makeLibrary` (MSL → AIR) passes for all three;
  - `makeComputePipelineState` (AIR → AGX) for N = 296 and 500 fails with
    `AGXMetalG17X` code 3 "Internal compiler error", for N = 256 it passes.
- Conclusion: the error is in the Apple AGX compiler. SPIRV-Cross gives correct MSL. A workaround must
  change the shape of the program, not the translation.
- **MEASURED.** `xcrun metal` is unavailable without downloading the component ("missing Metal Toolchain;
  use xcodebuild -downloadComponent MetalToolchain"). I did not download it; the `MTLDevice` path gives
  the same answer.
- `maxTotalThreadsPerThreadgroup` of a successful pipeline is always 1024, so it says nothing about
  register use (MEASURED).

### Generator and threshold

The test `graphics/gcn-spirv/tests/s21_pressure.rs` (branch only, `#[ignore]`) builds a module
through `Spv` from 8a:

1. N 32-bit registers loaded from a buffer (per lane: `lane·N + i`; scalar: index `i`);
2. a `mix` of random xor/add operations between registers (seed `seed`);
3. a write of all N.

Storage variants: separate Private variables (as 8a does), a Private array, a Function array, SSA,
a Function array indexed by `i ^ zero` (`zero` is 0 loaded from the buffer, so the compiler does not
know the index). Each module passes `spirv-val` and pipeline creation.

Results (MEASURED):

| Scan | Modules | Failures |
|---|---|---|
| N 8–140 step 1, eight `mix`/`seed` configurations, Private variables | ≈ 1 060 | only N = 135 (mix 8, seed 3) |
| N 135–700 step 1, mix 8, seed 3, Private variables | 566 | 32 (5.7 %), lowest 135, 150, 201 |
| N 135–700 step 1, mix 16, seed 11 | 566 | 53 (9.4 %), lowest 193, 227 |
| N 135–700 step 1, mix 16, seed 13 | 566 | 43 (7.6 %), lowest 189, 210 |
| mix 4, seed 17 | dense scan | lowest 142 |
| mix 0 and mix 256, N up to 640 | dense scan | 0 |
| All scalar loads (uniform) | dense scan | first at 584 |
| SSA | dense scan | first at 396 |

- A failure is deterministic for a given module, but non-monotonic in N: module N = 135 fails,
  while 136–149 pass. Bisection does not work; a dense scan is needed.
- A Private array and a Function array give the same failure list as separate variables. The compiler
  promotes constant indexes to registers, so a plain array gains nothing.
- Uniform (scalar) values hurt less: the AGX compiler most likely keeps them in uniform registers
  (ASSUMED, conclusion from the threshold 584).
- **Working threshold: ≈ 134 live 32-bit values per call.** Below it I saw no failure.
  This is the lower bound of observation, not a guarantee (ASSUMED).

### How many registers real shaders need

The test `graphics/drawstate/tests/s21_rsrc1.rs` (branch only, `#[ignore]`) decodes every
`SPI_SHADER_PGM_RSRC1_*` write (through `Rsrc1::decode` from 8-0) in the captured command buffers.
The files are read from an unemups4 checkout and do not go into the repository.

| Capture | Max VGPR | Max SGPR | Max VGPR + SGPR in one shader |
|---|---|---|---|
| Celeste (`celeste-real-dcb`) | VS 16, PS 12 | VS 24, PS 16 | 40 |
| Little Nightmares `ln` | VS 68, PS 60, GS 24, CS 12, ES 12 | PS 104, VS 88, CS 32 | 164 (PS 60 + 104) |
| Little Nightmares `ln-rings` | VS 128, CS 48 | PS 104, CS 56 | 216 (VS 128 + 88) |

(MEASURED; the numbers are the allocation `(VGPRS+1)·4` and `(SGPRS+1)·8`.)

- The allocation is an upper bound on live values. The real number of live values at a given point
  of the program is usually lower; without the game shader code it cannot be measured (ASSUMED).
- In the 8a recompiler the SGPRs are separate Private variables per call, so they count toward pressure
  together with the VGPRs. Lowering temporaries (EXEC, VCC, SCC, M0) come on top of that.
- The unemups4 corpus (`crates/gcn/tests/corpus`, 116 hand-written `.s` files) uses at most v17 and
  s27 (MEASURED). The files have no RSRC1 and no MODE writes.
- The LLVM corpus (`graphics/gcn/tests/data/llvm_corpus.txt`) is a set of single instruction encodings,
  not shaders. It has no allocation and no MODE. Known from 8-0: the PS amdpal LLVM writes RSRC1
  `0x2f0000` (FLOAT_MODE `0xF0`, DX10 1, IEEE 0), HSA kernels `0xaf0000` (IEEE 1) (MEASURED
  earlier).

**Conclusion:** Celeste fits with a large margin. Little Nightmares exceeds the threshold 134 in some
shaders (up to 216 allocated), so the native path may hit the ICE in a real game (ASSUMED,
conclusion from comparing the allocation with the threshold).

### Strategies and cost

Benchmark `spike-s21/gen_live.py` + `spike-s21/run.c`: a GLSL shader with N live values,
`mix 64`, 64 iterations, 1 024 groups × 64 invocations. Best time over repetitions, GPU timestamps
(MEASURED):

| N | Variables (ms) | Dynamically indexed array (ms) | Ratio |
|---|---|---|---|
| 64 | 0.68 | 2.27 | 3.3× |
| 128 | 0.65 | 2.63 | 4.0× |
| 160 | 0.68 | 2.69 | 4.0× |
| 192 | 0.64 | 2.99 | 4.7× |
| 256 | 0.79 | 3.46 | 4.4× |
| 320 | 0.95 | 5.54 | 5.8× |
| 384 | 0.95 | 5.66 | 6.0× |
| 512 | 1.43 | 7.00 | 4.9× |

1. **Spill to a Function array with dynamic indexing.** Each of the 128 modules that failed as Private
   variables in the three scans 135–700 builds after this change (128/128, MEASURED).
   A scan of the dynamic array alone, N 8–700 step 4 (mix 16, seed 7): 0 failures out of 174 (MEASURED).
   Cost: 3.3–6.0× slower shader (MEASURED). Compile cost of a single module ≈ 0.05 s
   (MEASURED for variables; for the array similar, not measured separately).
2. **Spill to workgroup memory.** `maxComputeSharedMemorySize = 32 768` B (MEASURED). A wave of 64
   lanes gives 128 words per lane, with a few waves per group fewer (arithmetic). This does not fit
   the allocation of 216 and competes with the shader's LDS. Not measured; rejected as the main path (ASSUMED).
3. **Splitting live ranges** (moving only some registers to the array, e.g. uniform SGPRs or registers
   unused in the hot loop). Not measured. It requires liveness analysis in the recompiler; it is an optimization of
   path 1, not a separate path (ASSUMED).
4. **Interpreter (`gcn::interp`) on the CPU.** Test `graphics/gcn/tests/s21_interp.rs` (branch,
   `#[ignore]`, `--release`): 2 000 waves × 1 024 VALU f32 instructions with full EXEC, one core:
   2.1 M wave instructions/s = 136 M lane operations/s (MEASURED). The native shader from `fbench.comp`
   does 2.15·10⁹ operations in 4.48 ms = 479 G operations/s (MEASURED). The interpreter is therefore
   ≈ 3 500× slower on one core (arithmetic). For tests and diagnosis, not for playing.

**Recommendation for 8b:** keep 8a unchanged (separate Private variables) as the native path.
The pipeline error `VK_ERROR_INITIALIZATION_FAILED` is detectable (MEASURED), so the executor does this:

1. builds the native pipeline;
2. on error emits the module with a spill (all registers in a Function array, index `i ^ zero`)
   and builds it again;
3. on a second error reports a named shader error; the interpreter stays a diagnostic tool.

The choice is made per shader and without per-game policies (rule S11). The recompiler stores the choice in the
shader cache (ASSUMED, the cache design belongs to 8c).

## Question 2: float behaviour and the 8b VALU policy

### What GCN says (READ, guide, table 3.3)

- `FP_ROUND[3:0]`: bits [1:0] f32, [3:2] f64 and f16; 0 = nearest even, 1 = +∞, 2 = −∞,
  3 = toward zero.
- `FP_DENORM[7:4]`: bits [5:4] f32, [7:6] f64 and f16; 0 = flush input and output, 1 = preserve input / flush output,
  2 = flush input / preserve output, 3 = preserve both.
- `DX10_CLAMP` (bit 8): with `clamp` a NaN gives 0; without the bit a NaN passes through.
- `IEEE` (bit 9): quieting of signaling NaN and min/max according to IEEE.
- RSRC1 `FLOAT_MODE` is the initial MODE[7:0].

### What the host does (MEASURED, `spike-s21/float.comp` + `gen.c`, 48 cases with a CPU value)

Vulkan features: `shaderDenormPreserveFloat32 = false`, `shaderSignedZeroInfNanPreserveFloat32 = true`,
`shaderRoundingModeRTZFloat32 = false`, `shaderFloat64 = false`, `shaderFloat16 = true`.

| Behaviour | Host | IEEE / CPU |
|---|---|---|
| f32 add/mul/fma/div with a denormal on input or output | 0 (flushed input and output) | denormal |
| Copy, `neg`, `abs` of a denormal or NaN | bits preserved | same |
| NaN from arithmetic (add, mul with a NaN with payload) | `0x7fc00000` (canonical) | input payload, quieted |
| `inf − inf`, `0 × inf`, `sqrt(−1)` | `0x7fc00000` | same |
| `min`/`max` with one NaN | second argument | same |
| `min(−0, +0)` / `min(+0, −0)` | `+0` / `−0` (order dependent) | `−0` / `−0` |
| `0 × −1` | `+0` | `−0` |
| `−0 + −0`, `+0 + −0`, `1 − 1` | `−0`, `+0`, `+0` | same |
| Rounding of add (ties, both signs) | RTE | RTE |
| `1/3`, `rcp(3)`, `sqrt(2)` | correctly rounded | same |
| `fma()` | fused | fused |
| `precise` mul + add | not combined | same |
| f16 add/mul with a denormal | denormal preserved (`0x0001 + 0x0001 = 0x0002`) | same |
| `packHalf2x16` of a denormal, `unpackHalf2x16(0x0001)` | preserved (`0x0001`, `0x33800000`) | same |
| f16 NaN from arithmetic, pack NaN | `0x7e00` (canonical) | payload |

- Execution modes `SignedZeroInfNanPreserve 32`, `DenormPreserve 32`, `RoundingModeRTZ 32`,
  `DenormFlushToZero 16`, `DenormPreserve 16` (`spike-s21/patch.py`) change no result
  (MEASURED). `MVK_CONFIG_FAST_MATH_ENABLED = 0/1/2` do not either (MEASURED).
- Note: the device reports `shaderSignedZeroInfNanPreserveFloat32 = true`, and still
  `0 × −1 = +0` with and without the mode (MEASURED). The declaration of this feature cannot be relied on.
- `clamp` with NaN (`DX10_CLAMP`) was not among the cases. Lowering through an explicit `select` is exact
  by construction (ASSUMED).

### MODE in games (MEASURED, `s21_rsrc1.rs`)

| Capture | FLOAT_MODE | DX10_CLAMP | IEEE | Writes |
|---|---|---|---|---|
| Celeste, `ln`, `ln-rings` (all stages) | `0xC0` | 1 | 0 | all except the ones below |
| `ln-rings`, CS | `0x00` | 1 | 0 | 64 |

- `0xC0`: RTE everywhere; f32 flushes denormals on input and output (mode 0); f64/f16 preserve
  both (mode 3). This is the default MODE of the PS4 shader compiler (ASSUMED, conclusion from uniformity).
- `0x00`: as `0xC0`, but f64/f16 also flush.
- Rounding other than RTE, f32 with denormals preserved, and `IEEE = 1` did not occur even once.
- `s_setreg` on MODE in game shader code: not measurable without the shader code. The unemups4 corpus
  has no `s_setreg` (MEASURED).

### Cost of exact emulation (MEASURED)

`spike-s21/soft.glsl`: multiplication and addition of f32 IEEE using integers only
(denormals, RTE, NaN payload propagation). Verification `verify.comp` + `vgen.c` on 262 144
random pairs (denormals, ∞, NaN, overflow): bit-for-bit identical to the CPU except for 1 532 pairs in
which both arguments are NaN. ARM then selects the signaling NaN first; GCN does not document this
(READ: the guide is silent).

`spike-s21/fbench.comp`: 4 096 groups × 64, 1 024 iterations × 4 chains × (mul + add):

| Variant | ms | Relative to native |
|---|---|---|
| Native | 4.48 | 1× |
| Full soft-float | 40.5 | ≈ 9× |
| Native + NaN payload fix (when the result is NaN, pick the quieted input NaN) | 5.70 | 1.27× |
| Native + denormal guard, slow path on demand, normal data | 8.35 | 1.86× |
| Same, data full of denormals | 47.5 | 10.6× |
| Native + sign-of-zero fix for multiplication | 4.77 | 1.07× |

### Policy for 8b

The decision is taken from MODE in RSRC1 (constant per shader); `s_setreg`/`s_setreg_imm32` on MODE in the
shader body is a named error until it appears in real code.

| Case | Path |
|---|---|
| f32, `FP_DENORM[5:4] = 0`, RTE (`0xC0`, `0x00`, every write in games) | native; the host flushes just as GCN does |
| f32, denormals preserved in any direction (mode 1, 2, 3; e.g. LLVM `0xF0`) | guard + soft-float on demand (1.86× on normal data, 10.6× on denormals) |
| f16, denormals preserved (mode 3) | native; the host preserves |
| f16, flushing (mode 0, e.g. `0x00`) | native + explicit flushing of the result and inputs (`abs(x) < 2⁻¹⁴ ? ±0 : x`); cost not measured, order of the sign-of-zero guard (ASSUMED) |
| Rounding ≠ RTE (any precision) | named error; the host has no RTZ (`shaderRoundingModeRTZFloat32 = false`) |
| `IEEE = 1` | named error until the first occurrence; the difference concerns only sNaN and min/max |
| NaN payload from arithmetic | fix by default (1.27×) or a named deviation; owner's decision, see below |
| `0 × −x` (sign of zero) | fix in `v_mul_*`/`v_mad_*`/`v_fma_*` (1.07×) |
| `min`/`max` with ±0 | fix by comparing the sign bits; cost as for the sign of zero (ASSUMED) |
| `DX10_CLAMP` with the `clamp` modifier | explicit `select`, exact |
| f64 instructions | see question 3 |

For the owner's decision: the NaN payload. The payload does not affect the image except in shaders that pack data
into NaNs. The fix costs 27 % on every f32 operation. I propose the fix disabled by default and a
named deviation in chapter 09, with a switch in the differential tests (ASSUMED, assessment).

## Question 3: f64

- **MEASURED.** `shaderFloat64 = false` on the M5 Pro through MoltenVK. `shaderInt64 = true`.
- **MEASURED.** The unemups4 corpus has no `v_*_f64` instructions. The captures contain no shader code,
  so I do not know how often they occur in games.
- Path: VALU f64 instructions (`v_add_f64`, `v_mul_f64`, `v_fma_f64`, `v_cvt_*_f64`, `v_rcp_f64`
  etc.) are a named error in 8b (proposed variant name: `Float64`). When they appear in a game, f64 soft-float on
  `uint64` is possible (Int64 is available). The cost will be higher than ≈ 9× of full f32 soft-float
  (ASSUMED). Conversions f32↔f64 without arithmetic can be done bitwise much more cheaply (ASSUMED).
- Alternatively a shader with f64 goes straight to the interpreter (≈ 3 500×). This makes sense only for
  shaders called rarely (ASSUMED).

## What changes in the architecture

Proposed, not edited:

1. Chapter 09 ("Shaders"): a per-shader compilation ladder: native → spill to a Function array with dynamic
   indexing after `VK_ERROR_INITIALIZATION_FAILED` → named error. The interpreter as a diagnostic tool,
   not as a game path.
2. Chapter 09: the 8b float policy from the table above. An important fact: the host flushes f32 denormals and this
   cannot be disabled, while games use a mode that flushes.
3. `docs/architecture/15-risks.md`: a row "AGX ICE above ≈ 134 live values; mitigation:
   spill 3–6×; probability: affects LN shaders", and "no f64 on the host".

## Files

On branch `spike/s21` (the spike code stays on the branch, rule B):

- `graphics/gcn-spirv/tests/s21_pressure.rs`: register pressure generator. Running:
  `S21_SCAN=mode:from:to:step:scalar:mix:seed`, `S21_FALLBACK=from:to:step:mix:seed`,
  `S21_N`/`S21_MODE`/`S21_MIX`/`S21_SEED`/`S21_SCALAR`;
- `graphics/drawstate/tests/s21_rsrc1.rs`: RSRC1 inventory in the captures (`UNEMUPS4=…`);
- `graphics/gcn/tests/s21_interp.rs`: interpreter throughput;
- `graphics/gcn-spirv/spike-s21/`: Vulkan harness in C (`run.c`), float cases (`float.comp`,
  `gen.c`, `float_cases.txt`), soft-float (`soft.glsl`, `verify.comp`, `vgen.c`), benchmarks
  (`fbench.comp`, `gen_live.py`), execution-mode patch (`patch.py`), MSL compilation through
  `MTLDevice` (`info.swift`, `stage.swift`).

Candidates for `main` as reusable cases: the 48 float cases
(`float.comp`/`gen.c`) and `soft.glsl` with verification, as a differential test of the 8b float policy.
They need rewriting into an `ash` harness with `tests/support/vk.rs` (ASSUMED, a review decision).
