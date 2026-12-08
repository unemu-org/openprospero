# S35: IB VMID and descriptor-only image queries

2026-12-08, `op-1y2.22`, starting revision `1b2c8c77`.

The reported ln16 controls `0x01800039` and `0x0180008a` describe 57 and
138 dwords, VALID bit 23 and VMID 1 in bits 24–27. The detailed executor
`validate_jump` already ignores VMID, but its earlier `packet_form_refusal`
and the inventory walker still used `0x009fffff`. Their mask is now
`0x0f9fffff`, including the inventory refusal diagnostics. Only VMID was
added: swap, preemption, bit 22, cache-policy bits, reserved high bits and
addresses above bit 39 retain their previous early refusals.

VMID is hardware address-space metadata, not a runtime context selector.
Every IB fetch still uses the submitting context's MAP table and its permissions;
no mapping or address translation changed. The public GFX7 sources are Linux
v6.12 [gfx_v7_0.c](https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/amd/amdgpu/gfx_v7_0.c)
(`gfx_v7_0_ring_emit_ib_gfx/compute`) and
[cikd.h](https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/amd/amdgpu/cikd.h).

Authored tests follow both reported lengths for every VMID in ordinary execution
and discovery, observe the child label write in the original MAP context, and
check that the other refused control bits remain refused. A compute-ring test
demonstrates the VMID child supplying the label needed by a graphics wait.
This supports the proposed ln16 wait explanation but does **not** confirm its
two ctx3/queue-41 faults: this session's sandbox denied SSH to `bc250`
(`connect ... port 22: Operation not permitted`). No ln16 captures were available
locally; the actual producing packets and refused resinfo flags remain unverified.

`image_get_lod` now permits BC1–BC7 and 2_10_10_10 through the existing
descriptor/sampler LOD arithmetic, including bias, clamps and quad validation.
The calculation needs no texel or sampled view, including when native BC support
is absent. Native sampling of those formats keeps its previous admission rules.

[AMD's CI ISA, revision 1.3](https://docs.amd.com/api/khub/documents/YO8RUh~LIQ5Cx3M_Kq9qkg/content),
sections 8.2.2 (table 8.8) and 12.16, defines opcode 14 `image_get_resinfo`
as a samplerless integer mip query returning width, height, depth and mip count.
The new lowering admits base-zero 1D/2D descriptors, packs selected components
by DMASK, preserves inactive lanes and source/destination aliases, and ignores
sampling-only UNORM/DA and cache hints. No swizzle or numeric conversion applies.
TFE/LWE, empty masks and shaped/base-level views remain named refusals.
An out-of-chain mip requesting extents faults explicitly with ImageCoordinate;
the public description does not define that boundary. Mip-count-only queries
do not need a valid mip. Array/cube/volume queries require separate evidence.

Validation uses authored fixtures and SPIR-V validation, without image memory.
The 26 Celeste modules from local r25/r26 captures and their 26 compilation keys
match the starting revision byte for byte. Private captures and generated shader
bytes remain outside the repository. GPU execution was unavailable in this sandbox.
