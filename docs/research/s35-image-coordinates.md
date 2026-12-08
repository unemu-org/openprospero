# S35: non-finite and out-of-range image coordinates

2026-12-08. Branch `fix/s35-ln15-shader`. No architecture or ADR files changed. No
console run, VM, private capture bytes or Sony code were used.

## Problem

The recompiler and the CPU wave interpreter refused some float operands of an
image sample: a coordinate, LOD, bias, derivative input or depth reference that was
NaN, infinite, denormal, or 2^20 or larger in magnitude. The refusal applied both
before and after the coordinate was scaled to texels. The recompiler raised
`Fault::ImageCoordinate` (bit 13), and the draw and its submit failed. The
interpreter returned `InterpError::Image { why: "image coordinate outside the
admitted finite domain" }`.

GCN hardware does not fault on a coordinate. The texture unit converts each float
operand to its internal fixed-point form and samples. In Little Nightmares
(ln15, private notes `LN-LN15-2026-12-08.md`), shaders pass NaN coordinates. The
fault failed whole frames in those titles where the console simply renders.

## Rule (ASSUMED)

Each float operand of an image sample, and each texel-scaled coordinate, goes
through this conversion before addressing:

| input                                  | result                                   |
|----------------------------------------|------------------------------------------|
| NaN (any sign, any payload)            | +0                                       |
| denormal                               | zero of the same sign                    |
| +-infinity, or magnitude >= 2^20       | +-`0x497fffff` (largest f32 below 2^20)  |
| any other value                        | unchanged                                |

The basis is the Direct3D 11 functional specification's float-to-fixed conversion.
There, NaN converts to 0 and infinities and out-of-range values saturate to the
range ends. GCN implements that API on the same texture unit. The saturation bound
2^20 is the edge of the domain the recompiler already admitted. Because of it,
every integer conversion that follows (texel index, wrap, mirror and so on) stays
inside the ranges the existing code was proven for. Direct3D 11 does not fix the
exact fixed-point range of the hardware. The bound is therefore an assumption: in
wrap and mirror modes, a coordinate of 2^24 can select a different texel on the
console than the saturated value does here.

The rule lives in one place per engine:

- CPU oracle: `opgpu_gcn::interp::texture::coordinate` (`graphics/gcn/src/interp/texture.rs`).
- Recompiler: `finite` in `graphics/gcn-spirv/src/image/mod.rs`, the same mapping in integer
  operations (no host float policy).

## Diagnostic, not a fault

A converted value is counted, and the draw still runs:

- The recompiler reports `abi::Diagnostic::ImageCoordinate` when a converted
  operand was actually used.
- The production ABI records it as status bit 28 (`opgpu_vulkan::DIAGNOSTIC_STATUS`,
  runtime name `ImageCoordinateConverted`).
- `opgpu_vulkan::draw_failed` ignores that bit, so the batch, the submit and its
  labels complete.
- The draw engine logs once per pixel shader:
  `opgpu: shader_diagnostic class=ImageCoordinateConverted ps=0x… logged once per shader`.
- `Fault::ImageCoordinate` (bit 13) is reserved and no longer emitted. Its
  name and message format stay for old logs.
- Every other fault is unchanged.

## Compute

Graphics-queue compute dispatches run on the CPU interpreter and admit only
`image_load`, `image_load_mip`, `image_store` and `image_store_mip`. Those
instructions take unsigned integer coordinates (`s35-storage-images.md`), so the
float rule does not apply to them. A compute sample instruction, if one is ever
admitted, would get the rule through the shared interpreter code.

## Tests

- `graphics/gcn-spirv/tests/images.rs`:
  - `non_finite_coordinates_sample_what_the_conversion_predicts` (CPU): runs NaN,
    +-Inf, +-denormal, 2^20, -2^24 and ordinary X, Y and LOD values in wrap, clamp
    and border modes, with and without mips. It checks that each lane's result equals
    the result for the converted value. The modules pass spirv-val.
  - `non_finite_coordinates_render_the_converted_texel_on_gpu` (ignored, MoltenVK):
    the translated shader on the GPU matches the interpreter with no fault bit.
- `graphics/runtime/src/shader_shape_tests.rs`:
  `image_coordinates_are_converted_and_reported_without_stopping_the_draw`. It runs
  the production ABI on the SPIR-V CPU evaluator. The invocation is not killed, the
  published status is bit 28 only, `draw_failed` is false, and the colour equals
  the run with the converted coordinate.
- `graphics/runtime/tests/draws.rs`:
  - The CPU fixtures with coordinates 65536 and 2^20 and the NaN fixture now
    complete in the interpreter.
  - The ignored Vulkan replays check that hybrid and software routes complete, log
    one conversion, and give identical pixels.

## Console probe (to turn ASSUMED into measured)

The probe is owner-operated: a PS4 homebrew app with a pixel shader, no payload.

1. Create a 4x4 RGBA8 texture with 16 distinct texels and a full mip chain whose
   levels have distinct colours.
2. Draw a full-screen pass. Each pixel column selects one X value and each row one Y
   value from this list: NaN (`0x7fc00000`, `0xffc01234`), +-Inf, +-denormal, 2^20,
   2^20 - 1 ulp, 2^24, -2^24, 1e30, 0.5/4.
3. Run the pass once per sampler mode: wrap, mirror, clamp-to-edge and border.
4. Repeat with NaN and +-Inf as LOD (`image_sample_l`) and as bias (`image_sample_b`).
5. Read back the render target, and compare each pixel with this rule and with
   `opgpu_gcn::interp`.
6. If the measurement differs, change `coordinate` and `finite` together, and
   replace ASSUMED here with the measured rule.
