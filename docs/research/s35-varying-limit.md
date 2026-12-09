# S35 ln20: stored corners for draws over the varying limit

2026-12-09. Base `f329cb9f` (main), worktree `s35-varying-limit`, branch `port/s35-varying-limit`.
Evidence: the ln19 and ln20 refusal records (`skipped_maxVertexOutputComponents`, register values
only; see `s35-ln19-depth.md` on `fix/s35-ln19-depth`). No title shader bytes are in this note or
its tests.

## Problem

Exact GCN interpolation passes the three corner values of every parameter the PS reads, plus two
barycentric vec2s, through the vertex-to-fragment interface (`shader::varying_components`):
`(3 * params + 2) * 4` components. Little Nightmares has four VS/PS classes with 11, 12, 16 and 17
read parameters (140 to 212 components). RADV GFX1013 allows 128, MoltenVK 124, and RADV has no
`VK_KHR_fragment_shader_barycentric`. Per-channel packing fits at most 40 channels and the classes
need 42 to 66, so the factor of three has to go.

## Design

Main already has the pieces. The vertex prepass (`VertexMode::Precompute`, a compute dispatch
before the render pass) runs the guest VS once per expanded vertex and writes a 16-byte record per
output (position, then parameters 0..highest read) at push word 56. The cached VS
(`VertexMode::Cached`) reads the records `first + k` (k = 0, 1, 2) of its host triangle and passes
them as the corner varyings. The barrier after the dispatch already covers the fragment stage, and
push constants are visible to all stages.

The stored-corner route (`GraphicsAbi::with_stored_corners`) moves those record reads from the VS
to the PS:

- VS (cached): loads only its own record's position (the value the corner loop would select),
  writes the same barycentrics as today, and writes `first` (its triangle's first record index) to
  a flat u32 varying. Interface: Locations 0 and 1 (barycentrics) and 2 (`first`), 12 components
  (13 on the fragment side), whatever the parameter count.
- PS: `interpolate` reads parameter `ctl & 63`, channel `chan` of records `first + k`. FLAT_SHADE
  reads only P0 (record `first`); RECTLIST flat reads the provoking record
  `first - first % 6 + (0 or 2)`, the record the VS reads for `rect_flat`. The GCN P1/P2/MOV
  arithmetic after the reads is unchanged.

Exactness: the PS reads the same bits from the same records the cached VS passes as flat varyings
today, and the barycentrics are produced by the same code. All three host vertices write the same
`first`, so the provoking-vertex convention cannot change it. Strips, indexed draws, restart and
RECTLIST expansion are handled by the expanded vertex stream that both routes share; the route
adds no mapping of its own.

Selection (`draw::varying_route`): the route is taken only when the corner interface exceeds the
device limits (or under the `force_stored_corners` test control). It forces the prepass for the
draw. Draws that fit keep their exact modules and keys. The compilation key gains a flag that
hashes nothing when off (`StoredCorners`), and the prepass module and key do not depend on it.

## Admitted and refused

- Admitted: any parameter count up to 32 when the route's 12/13 components fit (always true on a
  Vulkan device), with the prepass record budget below.
- Prepass records: the Vulkan layer accepted 16..80-byte records (position and four parameters);
  it now accepts up to 528 (position and 32 parameters). `draw_vertex_count` budgets 84 bytes per
  output vertex; records above 80 bytes are checked with their real size (`draw::prepass_budget`):
  `skipped_varying_storage_budget` on the stored route, `skipped_geometry_resource_budget`
  otherwise. Before this change, a prepass draw (4096 or more vertices, or RECTLIST) with 5 to 10
  parameters failed in `prepare` with "vertex prepass extent"; it now runs within the budget.
- Named refusals kept: `skipped_maxVertexOutputComponents` / `skipped_maxFragmentInputComponents`
  when even the route's interface does not fit (`skipped_varying_storage_interface` would follow;
  unreachable on Vulkan), `skipped_varying_storage_record` above 32 parameters (unreachable after
  the existing `graphics parameter allocation` gate), more than one instance (already
  `skipped_draw_class`), and the existing ABI refusal "stored corners require parameters and the
  vertex prepass".

## Tests

- `draw::host_tests::stored_corners_route_and_modules_for_seventeen_parameters` (CPU): the ln20
  17-parameter shape (212/213 components) takes the route at 128 and 124 and not at 212/213; a
  two-parameter draw takes it only when forced; budgets; the off flag hashes nothing; VS (cached)
  and PS (P1/P2 of the highest record, flat, RECTLIST flat with either provoking corner) modules
  pass `spirv-val` and use Locations 0..2 only; the prepass module and key are identical for both
  routes; a direct VS refuses the route.
- `stored_corners_match_corner_interpolation_and_fault_prefix_bits` (Vulkan, ignored): the
  vertex-prepass fixture set (P1/P2, perspective W, linear, flat with provoking last, indexed
  strip, two fault-prefix draws) and RECTLIST with an interpolated and a flat parameter, either
  provoking corner. The forced route gives the same guest bytes, faults, events, recovery waits and
  fence waits as the corner interface. A mutation that swaps corners 1 and 2 fails it.
- `over_limit_parameters_take_stored_corners_with_the_corner_pixels` (Vulkan, ignored): an
  11-parameter VS/PS (140 components, the 0x8853d6800 / 0x884fcb800 class) is routed without the
  control and renders the pixels of the two-parameter draw it extends.
- Passed on MoltenVK (M5 Pro): both new GPU tests and the related ignored tests
  (`vertex_prepass_matches_direct_*`, `vintrp_*`, `rectlist`, `rectangle_flat_last_*`). Full
  runtime `cargo test --no-fail-fast`: only `vhost::tests::profile_sync_logs_rejections_once` fails
  (known). `opgpu-vulkan` tests pass. The ignored
  `setup_texture_buffer_descriptor_gpu_reports_interp_fault` fails identically on main (fault
  message detail).

Celeste: the r25/r26 capture harness (`ln16b-captures-main.rs`, extended with the prepass and
cached-VS modules of every VS with parameters) writes byte-identical SPIR-V and
`specialization_fields` (including `structural_abi`) on main and on this branch: 76 files, 26
distinct shaders.

## Open points

- Not run on the board or on the title: the ln20 PS programs are not in any captured dump, so
  whether they hit another gate after this one is unknown.
- Cost: every routed draw runs the prepass dispatch, and each `v_interp` reads up to three records
  from memory instead of varyings. Not measured; only the over-limit draws pay it.
