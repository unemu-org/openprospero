# ADR-004 — Dynlib contract (accepted: in the kernel)

Status: accepted (dynlib in the kernel; confirmed in S04)

## Context

On Orbis the kernel loads modules: libkernel calls the `dynlib_*` family (e.g. `dynlib_load_prx`, `dynlib_dlsym`). We reproduce this contract exactly. The implementation may live in the kernel (as at Sony) or as a thin syscall delegating to a trusted helper in userspace.

Facts measured on 11.00: `sceKernelDlsym` calls syscall 591 and passes the symbol name, not the NID. `__sys_dynlib_load_prx` is 594, `sceKernelGetProcParam` 598, `get_list2` 659, and `get_info2` 660. The loader calls `DT_INIT`/`DT_FINI` of the executable, and not `module_start` (orbsdk, doc-15 and doc-19). The division of work between kernel and libkernel at Sony therefore has to be settled before the prototype.

## Decision

Dynlib runs in the kernel, as at Sony. The variant with a helper in userspace adds a process, a protocol and a trust boundary for the same contract.

## Consequences

Spike S04 confirms the cost of relocation in the kernel; if the hypothesis fails, plan B is a helper behind the same syscall contract.

Confirmed in S04: libkernel 11.00 contains no relocation code or symbol binding, and its first syscall is 599 (dynlib_process_needed_and_relocate). The prototype of this role in the kernel is about 1,220 lines; we estimate the full contract at 2.8–3.2 thousand.

Exec variant contract (op-mol.6): the kernel maps the runtime before entering userspace and before
599 walks dependencies. The default title profile selects `libkernel.sprx`; listed system profiles
select `libkernel_sys.sprx`. Both provide module `libkernel`, retain handle 8193 and the exec role,
and satisfy the same `DT_NEEDED=libkernel.prx` identity. A selected-image error fails exec without
fallback. Static images keep direct entry. This profile selector is a compatibility assumption;
Sony's precise authinfo/process-type predicate remains unmeasured. Evidence and host/guest checks:
[T2 libkernel_sys](../research/t2-libkernel-sys.md).

## Re-evaluation

If experiments on the console contradict this reading.

## Sources

- [OpenProspero — technical plan v3](https://claude.ai/artifact/9CZeuNhbfPFGKtPjbSVya6), section „Architectural decisions”.
- [04 Loader and dynlib](../architecture/04-loader-dynlib.md).
- Spike S04 (`op-5ry.8`): [s04-dynlib.md](../research/s04-dynlib.md).

## Amendment 2026-10-23 (owner decision, op-mol.42)

Mapping and relocation stay kernel-owned, now including late binding: a provider loaded later is published into objects that were relocated earlier. Which modules exec maps is one documented, evidence-based policy (`runtime/policies/dynlib-eager.def`). It starts from the library set measured on retail with an empty preload (libkernel, libSceLibcInternal, libSceSysmodule). Further rows are added only on `lazy-miss` evidence, each with an explicit scope. No caller exception and no generic DT_NEEDED traversal replaces evidence. Original userspace owns initializer ordering and arguments. Resolver diagnostics use an Orbis-private operation of the existing 601 path and ordinary signal delivery, with no FreeBSD hook. Details: chapter 04, amendment 2026-10-23.
