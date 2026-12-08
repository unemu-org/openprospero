# S35: T# base address and the L2 memory type bits

2026-12-08. Branch `fix/s35-tsharp-hi`. No architecture or ADR files changed. No console
run or VM. Private evidence was read only: Little Nightmares ln17 on the BC-250
(`~/op-private/s35-ln17/`) and the Celeste r25/r26 captures. No Sony code and no kernel were
used. The independent implementation below was read for field facts only; no code was taken
from it.

## Problem

In Little Nightmares ln17, every compute T# that is not refused for `BASE_LEVEL` has
word1[7:0] = 0x40. Admission refused all of them with "image range exceeds the 40-bit guest
VA space". `ImageRsrc::base` decoded word1[7:0] as address bits 47:40, so 0x40 became address
bit 46. The same check in `gcn-spirv/src/image/resource.rs` refused one vertex-shader T#
(ln17 `gpu-requirements.json`: 50x50, 32_32_32_32 UINT, tile 13).

## Sources

**Documented, generic GFX7.** AMD *Sea Islands Series Instruction Set Architecture*, rev. 1.3
(December 2013), section 8.2.5, Table 8.11 "Image Resource Definition":

- bits 39:0, 40 bits, "base address, 256-byte aligned";
- bits 51:40 min lod, 57:52 data format, 61:58 num format;
- bits 63:62 `MTYPE[1:0]`, "Memory type - controls cache behavior";
- bit 122 `MTYPE[2]`, bit 123 ATC.

Mesa `src/amd/registers/gfx7.json` (`SQ_IMG_RSRC_WORD1`) agrees: `BASE_ADDRESS_HI` is
word1[7:0], `MTYPE` is word1[31:30]. `ac_build_gfx6_texture_descriptor` writes
`S_008F14_BASE_ADDRESS_HI(va >> 40)`. These sources describe a 48-bit address. They do not
say what a 40-bit-VA part does with bits 47:40.

**Documented, Liverpool, by an independent implementation.** shadPS4
`src/video_core/amdgpu/resource.h` (read 2026-12-08), first 64 bits of `struct Image`:
`base_address : 38`, `mtype_l2 : 2`, `min_lod : 12`, `data_format : 6`, `num_format : 4`,
`mtype : 2`, with `Address() = base_address << 8`. So the base field is word0 plus
word1[5:0] (address bits 45:8), and word1[7:6] is an L2 memory type. In the same file the
buffer is `base_address : 40` followed by eight padding bits. That is the V# rule this
runtime already uses ([`t5-setup-page.md`](t5-setup-page.md), round 4).

**Project rule.** The Liverpool GPU VA is 40 bits (`runtime/src/memory.rs` `VA_END`,
`gcn-spirv/src/mem.rs`; see the round 4 note above).

**History.** unemups4 folded "address bit 46 (the non-cached view)" into its V#/T# decode.
The drawstate port removed that as address translation ([`port-drawstate.md`](port-drawstate.md),
finding 19). unemups4 is not reviewed code. It is mentioned here only because it saw the
same bit.

## Measurements (ln17, Celeste)

**MEASURED, ln17 user-data T#s** (PM4 `SET_SH_REG` payloads in the skip records and IB files;
the scan accepts only well-formed 8-dword image descriptors):

| stage | word1[7:0] | MTYPE[1:0] (word1[31:30]) | MTYPE[2] (word3 bit 26) | instances |
|-------|-----------:|--------------------------:|------------------------:|----------:|
| CS (storage images) | 0x40 | 3 | 0 | 106 (log) / 56 (IB files) |
| PS (sampled) | 0x00 | 0 | 1 | 149 / 187 |
| VS (sampled) | 0x00 | 0 | 1 | 4 |

The 0x40 value appears only together with the other memory-type bits, and it is the same on
every storage image. An address bit would not behave like that.

**MEASURED, aliasing.** The IB files contain 7 distinct compute T# word0 values with word1[7:0]
= 0x40. For 6 of them, the same title programs the same value as `CB_COLOR0_BASE`, a 32-bit
field in 256-byte units that can only hold a 40-bit address. Examples: 0x88bd48000, 0x88bed8000
and 0x88f100000. So the compute pass writes, as an image, a surface that the graphics pass
renders to at the low 40-bit address. The seventh (0x885820000) is not a colour target in this
capture.

**MEASURED, Celeste.** The texture inventories of the r25 and r26 captures hold 51 distinct T#
bases, all decoded with the old 48-bit rule. The largest is 0x1087f8fa00, and none is at or
above 2^40. Every Celeste T# recorded there therefore has word1[7:0] = 0.

## Rule

A T# byte base is `(word0 | word1[5:0] << 32) << 8`. word1[7:6] is the L2 memory type, a
cache policy, and is not part of the address.

- Bits 45:40 (word1[5:0]) stay in the address. Nonzero means at or above 2^40, outside the
  Liverpool VA, and stays a named refusal: "image range exceeds the 40-bit guest VA space", in
  both the runtime and the recompiler.
- The runtime's memory is coherent, so the L2 cache policy has no visible effect. It is
  ignored. The raw T# words are not changed, so the recompiler keys still carry them.
- The V# rule does not change: word1[7:0] are address bits 39:32 and word1[15:8] is padding.

Provenance:
- Bit 6 not being an address bit is MEASURED: the aliasing above, and the 40-bit Celeste
  bases.
- The layout is documented by the independent implementation.
- That bit 7 is the second memory-type bit and not an address bit is documented there only.
  No title was seen setting it, so it is ASSUMED.
- That the GPU ignores both bits for addressing, and does not alias them as a separate
  aperture, is ASSUMED. It follows from the field layout and the aliasing measurement.

## Change

- `drawstate::descriptor::ImageRsrc::base` masks word1 to [5:0]. Every T# consumer decodes
  through it: `surface::resolve::image`, runtime compute images, native and sampled textures
  through `gcn-spirv` `Resource`, the inventory, capture and fault-dump logs. No call site needs
  its own mask.
- The two 40-bit range checks are unchanged. They now refuse only real out-of-range bases.
- `gcn-spirv/oracle/image_fields.py` applies the same rule on top of Mesa's field locations,
  and `tests/data/image_fields.txt` was regenerated from mesa-ps4 `gfx7.json`. Before the edit
  the unchanged script reproduced the old file byte for byte.

## Tests

- `drawstate` `liverpool_image_base_excludes_the_l2_memory_type`: the ln17 word pair decodes to
  0x88bd48000. A sweep of all 256 values of word1[7:0] checks that only [5:0] move the base and
  only [5:0] can reach 2^40. `tsharp_fields` now expects the masked base.
- `runtime/tests/compute_images.rs` `l2_memory_type_bits_do_not_move_the_image`: with word1[7:0]
  0x40, 0x80 and 0xc0 and MTYPE 3, the store/load round trip on linear and tiled RGBA8 UINT
  images writes the texels at the mapped 40-bit base, and nothing is mapped higher. The refusal
  table gains 0xe0 (bit 45 under the memory type), which is still refused.
- `gcn-spirv/tests/images.rs` `l2_memory_type_bits_are_not_address_bits`: memory-type values
  are admitted with the same base and surface and with the raw words kept; 0x01, 0x20, 0x41 and
  0xff are refused by name.
- Celeste SPIR-V and keys stay identical by construction. Only T#s with word1[7:6] != 0 decode
  differently, and the Celeste captures have none (above).

## Open

- The ln17 vertex-shader T# is loaded from memory, and its words are not in the evidence. It is
  admitted after this change only if its word1[5:0] is zero. The next LN run shows which.
- The meaning of the individual memory-type values (and of `MTYPE[2]`) is not needed for
  emulation and was not established.
