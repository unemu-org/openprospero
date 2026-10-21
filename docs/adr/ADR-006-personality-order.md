# ADR-006 — Personality order (accepted variant A)

Status: accepted (variant A)

## Context

For Orbis there are OrbAtlas data, orbsdk, a console harness and all the existing GPU knowledge (GNM). The mechanism is shared (sysentvec, exec, dynlib), but not the module format: PS5 7.00 modules do not have `PT_SCE_DYNLIBDATA` and use different DT tags (M4.0).

## Decision

Orbis is the first personality in M1–M3, and Prospero comes in from M4.

Rejected variant B: Prospero from the start. For PS5 7.00 there is no syscall table or material on AGC, and the decision „GNM before AGC” requires a working Orbis.

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
