# T2 — sibling files sharing a module identity

**MEASURED / existing S24 r62:** `~/src/orbkit-dev/obj/s24/runs/r62/console.log:1765`
records PID 1399 (`eboot.bin`): `unsupported unresolved-data: eboot:
PDD7gmqbnKE#V#R relocation type 1`.

**READ / firmware analysis:** [r61 E4](t2-diag-r61.md#e4--what-will-fail-next-static-requirements-versus-reached-failures)
identifies eleven `R_X86_64_64` imports at image-relative
`0xb14858..0xb148f8`, stride `0x10`: library 21 (`libSceNpSns`), module 17
(`libSceNpManager`). Both original files declare the latter module identity;
only the SNS sibling exports the requested library. Eboot declares
`libSceNpSns.prx` in its independent needed-filename table.

**READ / implementation:** a loaded provider now suppresses discovery only
when it exports the requested library. A present library with a missing NID
keeps its existing behavior. DATA discovery uses the existing bounded filename
and metadata-preview search, skipping loaded paths; a reused runtime alias
cannot create a discovery loop or retain an extra reference. Exhausted files
reach relocation's `unresolved-data` refusal. Candidate permission/format errors
remain errors. Function-only imports retain lazy PLT behavior. The eager-policy
table, handle allocation and module-list publication are unchanged; there is
no SNS name exception.

**SYNTHETIC / regression:** two own modules declare `sibling`, export separate
libraries, and serve one importer with absolute pointers and JUMP_SLOT calls to
both. One provider is already loaded before importer discovery. Checks cover
successful calls, distinct handles, DATA unload guards and cleanup. A renamed,
truly absent import library must log `unresolved-data`, return ENOENT and roll
back the new objects without changing the existing module list. Host harnesses
execute the production resolver and filename walk; finished-ELF checks verify
the fixture identities, libraries and relocation types.

**MEASURED / validation:** 612 Orbis host tests pass (six optional fixture
skips); all 99 generated-fixture dynlib host checks and 117 contract unit tests
pass. The old resolver fails the new sibling regression. Contracts check:
365 syscalls, 34 structs OK; `git diff --check` passes. All Orbis module sources
cross-compile/link against existing generated FreeBSD headers without writing
that tree. Module SHA-256:
`b4773fa9d0d3bf397090a703959d243e758c49ea00f290f6acdc8fe06e996640`.

Focused VM `tests/orbis/run.py --no-build --no-image --only dynlib`:
**66/66 PASS**, partial exit 5. Both success markers, ENOENT rollback and the
negative R64 diagnostic appear in `vm/results.log`. Scratch recipes and logs
are under `/private/tmp/op-npsns/`. Preparation installed the module and own
fixtures on a private overlay before a fresh boot; the shared base stayed
read-only. Both scratch images (overlay and transport UFS) were deleted after
shutdown. This is a focused regression run, not the full merge gate.

## Full-gate diagnostic follow-up

**MEASURED / supervisor gate, 35a0240:**
`~/src/orbkit-dev/obj/check/20261025-012745/orbis.log` reports 273/275:
both loader behavior checks pass, but the sibling diagnostic and the later
whole-dmesg text-relocation count fail. Its console shows nine diagnostics from
`unresolved_test`, then the absent-DATA diagnostic from `needed_test`; the
sibling message is suppressed. Earlier authinfo refusals similarly precede
the missing text-relocation message.

**READ / cause and correction:** `sce_unsupported` shares a ten-per-second
limiter across callers. The ENOENT discovery fallback adds a legitimate
absent-DATA diagnostic to that budget; loader return values and rollback are
correct. The runner now waits one second before each diagnostic producer and
checks the text refusal in that command's bounded kernel slice, requiring
`dynlib_test` as the emitter. The sibling check similarly requires
`needed_test`. Host regressions still reject missing or unrelated messages.
No production loader or logging policy changes are needed.

**MEASURED / follow-up validation:** all 612 host tests pass (six optional
fixture skips); contracts check and `git diff --check` pass. Focused VM
`--only hardening` (including its dynlib dependency) passes **77/77**, partial
exit 5. A scratch wrapper sends 64 unsupported mdbg calls immediately before
each diagnostic producer to exhaust the shared budget; both required kernel
messages still appear after the waits. Recipes, results and logs are retained
under `/private/tmp/op-npsns-gate/`; both scratch images were deleted after
shutdown. The full merge gate has not been rerun by this worker.

## S24 re-run (r63, 2026-10-25)

Run `obj/s24/runs/r63`, image from branch commit 35a0240. MEASURED: ShellUI (pids 1080, 1215, 1401)
maps `libSceNpSns.sprx` next to `libSceNpManager.sprx`, and the r62 refusal of `PDD7gmqbnKE#V#R`
no longer appears. ShellUI now runs its dependency initializers. It stops at
`dynlib lazy-miss libSceNet libSceNet Nlev7Lg8k3A` (`sceNetInit`), called from libSceNpUtility's
initializer before Sysmodule's preload, and gets SIGBUS. That is the next task.
