# ADR-008 — unemups4, oracles and sigprobe (accepted)

Status: accepted

Date: 2026-10-17 (decision after S04 and S11)

## Context

unemups4 is a PS4 HLE emulator in Rust under the GPL-3.0-only license. All the code has one author (the owner of this project), so the license of selected crates can be changed. It replaces libkernel entirely and does not model syscalls by number, so it is not a specification of the Orbis kernel and does not settle ADR-004.

Proposed roles:

- **Loader oracle in M2.** unemups4 and OpenProspero load the same module, and the test compares relocations, resolved symbols, TLS and the order of initialization. After the license change to BSD, the loader code may also go into the in-kernel variant of ADR-004.
- **Base of the host GPU backend in M5.** The PM4 decoder and shadow registers (`crates/gnm`), tiling (`core/tiling.rs`), the GCN→SPIR-V interpreter and recompiler (`crates/gcn`) and the Vulkan backend (`crates/gpu`). These crates move to BSD (ADR-007).
- **GPU reference truth.** PM4 dumps from the console (`tools/ps4-gnm-scrape`) and the GCN interpreter as the oracle of correctness.
- **oracles and sigprobe (MIT).** Pinned primary sources (FreeBSD 9 `syscalls.master`, Mesa/AMD, specifications) and recovery of libkernel contracts.

To be settled before acceptance: the interception point. unemups4 intercepts the HLE `sceGnmSubmit*`, while in OpenProspero the original libSceGnmDriver goes through an ioctl on the GPU device, which unemups4 does not model.

## Decision

Decision (2026-10-17, after S04 and S11): accepted. The GPU runtime is built from unemups4 code (PM4 decoder, tiling, GCN → SPIR-V, Vulkan backend), but the code is **ported** into `graphics/` in OpenProspero under the BSD license, piece by piece, and **every ported fragment goes through review**: unemups4 was written with an older model and is not treated as checked code.

The refactoring from S11 (address translation, faithful fence labels, rendering without a window, narrow memory interface) takes place during porting.

## Consequences

The role of loader oracle is secondary: our own script turned out to be a better oracle (S04).

The license change covers only our own code; data files from external sources (e.g. `data/wiki_syscalls.txt`, `data/ps5_names.txt`) keep the license of their source.

The clean-room rule of unemups4 is stricter than the methodology of ADR-005. Code may therefore flow from unemups4 to OpenProspero, but changes in the other direction require a check of origin.

## Re-evaluation

If review shows that a ported fragment costs more than writing it from scratch.

## Amendments

- 2026-10-18: interception point settled: the ioctl `/dev/gc` in the `gc` driver and the messages of the `opgpu` protocol, not HLE `sceGnmSubmit*` (S01, [chapter 09](../architecture/09-graphics.md)).

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
- [09 Graphics](../architecture/09-graphics.md), [Architecture README](../architecture/README.md)
  (code quality in the repository).
- Spike S04 (`op-5ry.8`): [s04-dynlib.md](../research/s04-dynlib.md).
- Spike S11 (`op-5ry.15`): [s11-gpu-runtime.md](../research/s11-gpu-runtime.md).
- [ADR-004](ADR-004-dynlib-contract.md), [ADR-005](ADR-005-sony-component-register.md),
  [ADR-007](ADR-007-bsd-licenses.md).
