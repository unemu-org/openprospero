# ADR-007 — Licenses (accepted: BSD)

Status: accepted (BSD)

## Decision

The kernel keeps the FreeBSD BSD license. Our own userspace components (services, GPU runtime, tools) are also under BSD, consistent with the base. Code taken over from unemups4 receives a BSD license from its author.

## Consequences

The dependency audit applies to all components.

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
- [09 Graphics](../architecture/09-graphics.md).
- [ADR-008](ADR-008-unemups4-oracles-sigprobe.md).
