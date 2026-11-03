# ADR-017 — Titles use a VM trophy library

Status: accepted 2026-11-03 (owner decision; a recorded shortcut, see decision 9)

## Context

- **Where Celeste stops.** `sceNpTrophyCreateContext` succeeds, then the setup step of
  `sceNpTrophyRegisterContext` (method `0x90027`) returns `0x805516f9`
  (`SCE_NP_TROPHY_ERROR_NPCOMMSIGN_NOT_FOUND`) and the title exits with 1 (MEASURED,
  `docs/research/t6-celeste-boot.md`, Blocker 7).
- **Why.** On the VM's genuine-CEX identity, original ShellCore needs the title's NP
  communication signature. It takes the bind data only from an installed package title
  (appmeta, launch class 0/1) or from a package source. A title launched from loose files is a
  debugger launch class (2/3) with no bind data (READ, Blocker 7). The VM cannot install a
  package: ShellCore checks the package header in userspace and, on genuine CEX, accepts only
  packages signed by Sony; the key-free branch needs a development identity (READ,
  `docs/research/s31-vm-identity.md`).
- **The owner's choice (2026-11-03).** A development identity is too risky for now (titles may
  behave differently on a kit or load libraries that retail firmware does not have). Titles get
  our own trophy library instead, as shadPS4 does in its keyless mode (shadPS4 never runs Sony's
  libSceNpTrophy or ShellCore; it reads the title's `npbind.dat` without checking a signature).
- **How a title reaches the library.** Celeste's `scePlayStation4.prx` is its only module that
  imports libSceNpTrophy (7 functions). The title loads it at runtime through Sysmodule entry
  `0xad`: Sysmodule builds `/<word>/common/lib/libSceNpTrophy.sprx` and calls 594; that entry has
  no `/app0/sce_module` fallback (READ libSceSysmodule; MEASURED in the dev-loop trace). The
  library's init connects to ShellCore's `SceNpTrophyIpc`.
- **System processes use the same file.** ShellCore (12 imports) and ShellUI (NPXS20001, 67
  imports) load the same `libSceNpTrophy.sprx` (READ import tables). They must keep the original.
- **Loader facts.** An import binds when the object's module name, an export library of that name
  and the NID match; versions are not compared (`docs/architecture/04-loader-dynlib.md`).
  `sce_load_candidate` (`kernel/sys/compat/sce/sce_dynlib_sys.c`) is the one place where 594, eager
  loads and DATA-provider discovery open a file. Exec already picks one of two libkernel files per
  authinfo profile.

## Decision

1. **Titles use the VM trophy library.** A process with the default (title) authinfo profile that
   loads Sony's libSceNpTrophy gets our own implementation. Every listed system profile, including
   ShellCore and ShellUI, keeps the original file. The firmware file under `/system` is never
   changed.
2. **Mechanism: image substitution in the loader, at one point.** One row in
   `runtime/policies/dynlib-substitute.def` (module `libSceNpTrophy`, file name
   `libSceNpTrophy.sprx`, replacement path, scope title, evidence), in the style of
   `dynlib-eager.def`. In `sce_load_candidate`, after the normal lookup of the requested path, the
   replacement is used only when the caller is a title, the basename matches and the requested file
   really declares module `libSceNpTrophy`. The title flag is snapshotted where the sandbox word is
   snapshotted today (before the aspace lock in 594; under the `sp->lock` already held at exec) and
   passed down like the word; the requested vnode is released before the replacement is opened.
   The object keeps the **requested path**, so 593/608 report `libSceNpTrophy.sprx` and a second
   load reuses it; the object carries a `vmlib` flag that diagnostics print. The replacement vnode
   is resolved once in prison0 (the `/dev/mdctl` precedent in `sce_lvd.c`) and its module identity
   is checked. If it is missing or wrong, a title's load fails closed with `ENOEXEC` and a log line;
   there is no fallback to Sony's client. Each substitution logs one line per process.
   This is an explicit exception to chapter 07 ("no path translation layer") and chapter 04 ("we do
   not load modules from the repository"): paths, stat and reads still show Sony's file; only the
   image the loader maps for one module identity in title processes differs.
3. **Why this mechanism (ADR-010).** It adds one policy row, one small kernel function and one built
   module; no process, protocol or file format. Rejected: our file in the title's sandbox view (no
   stock, race-free mechanism; the view exists per launch under a random word), replacing the
   firmware file (changes ShellCore and ShellUI, fails the ADR-012 manifest), Sysmodule's
   `/app0/sce_module` path (entry `0xad` has none), answering `SceNpTrophyIpc` in the kernel (a
   reimplementation of a Sony service protocol), and a fabricated NP signature (ADR-016 decision 1).
4. **API.** The module exports the 16 title-facing functions (names and NIDs referenced from
   orbdata ps4libdoc, not retyped) and nothing else; System*, Int*, Config* and the unnamed exports
   stay unexported, so a title that needs one shows a `lazy-miss libSceNpTrophy` line. Argument
   checks follow the retail client exactly (READ addresses in
   `docs/research/t6-vm-trophy-library.md`). Behaviour after the checks:
   - Context and handle ids are positive, never -1 and never reused while the module stays loaded
     (an unload drops every context and handle with the module's tables).
   - A context has a `registered` bit in process memory: RegisterContext succeeds once (then
     ALREADY_REGISTERED); Unlock, GetTrophyUnlockState and Get*Info before registration return
     NOT_REGISTERED.
   - UnlockTrophy succeeds with `*platinumId = -1`; unlocks are not remembered.
   - GetTrophyUnlockState returns zero flags and count 0 (shadPS4's keyless answer).
   - Get*Info return a zero-filled record (size field kept, requested id echoed).
   - Icon calls return ICON_FILE_NOT_FOUND and write nothing.
   - ShowTrophyList and CaptureScreenshot return 0 and do nothing.
   Error values come from Sony's own error constants (READ). Each function and structure gets a
   contract record (chapter 11).
5. **Nothing is stored.** No file, no IPC, no TRP/ESFM/`npbind.dat`/`nptitle.dat` access. The only
   state is the in-process context and handle table. The module has no imports and no
   `DT_NEEDED`; `DT_INIT` returns 0 and `DT_FINI` exists; it survives unload and reload.
6. **Keys.** No Sony key material is used or needed; nothing is decrypted or fabricated; the
   module holds no Sony code or data (NIDs are hashes of public names). ADR-016 decision 1 is
   unchanged.
7. **The module.** Source in `runtime/vmlib/libSceNpTrophy/` (BSD-2-Clause, ADR-007), built with the
   pinned orbsdk through the existing `tests/orbis/build.py` dynlib recipe and staged into the image
   through `IMAGE_EXTRA` (no new build path). Identity: module `libSceNpTrophy` v1.1, export library
   `libSceNpTrophy` v1, module parameters as READ from the 11.00 file, zero fingerprint.
8. **Launch-time trophy install is outside this ADR.** ShellCore's own type-4 promotion at launch
   does not involve the title's library. The two harnesses avoid it today: the dev loop's
   `/var/empty` overmount (test tooling) and `--title-app` staging, which copies no trophy
   directory. Package promotion is re-examined in op-q8o.3.
9. **A recorded shortcut.** The faithful route is a package install with a development identity
   (op-q8o.3, S31 op-q8o.15): the original libSceNpTrophy then talks to original ShellCore with
   installed configuration. A proper-path bead retires this ADR when that route runs Celeste.

## Consequences

- Titles never earn trophies; unlock state is always zero; in-game trophy lists are empty; icon
  queries fail. Where retail would return TROPHY_ALREADY_UNLOCKED, TITLE_CONF_NOT_INSTALLED or
  INVALID_NP_TITLE_ID, titles see success.
- Through 593/608 a title sees our segment layout, init/fini and a zero fingerprint; it has no
  `SceNpTrophy*` named objects. The console identity stays genuine CEX, and a title that opens the
  file reads Sony's bytes.
- Unlisted firmware apps also have the title profile. The gate and the dev-loop runner fail on a
  substitution line for any process other than the launched title; a firmware hit is fixed with a
  listed authinfo row, never by widening the exports.
- The jail root is a read-write view, so a jailed root process could rewrite the module file;
  accepted (security is not a goal, P4 under op-c1b).

## Re-evaluation

A `lazy-miss … libSceNpTrophy` line for a title; a title whose behaviour depends on unlock state,
counts, info or icons (for example a fault right after GetTrophyUnlockState); a firmware process
in the substitution log; a library other than libSceNpTrophy opening `SceNpTrophyIpc` from a title;
the package and development-identity route launching Celeste (then this ADR is superseded).

## Sources

- `docs/research/t6-celeste-boot.md` (Blockers 2, 7), `docs/research/s31-vm-identity.md`,
  `docs/research/t6-vm-trophy-library.md` (per-function checks, loader requirements).
- `docs/architecture/04-loader-dynlib.md`, `07-files-devices.md`, `11-contracts.md`; ADR-010,
  ADR-012, ADR-016.
- shadPS4 commit `97b8ee470750913771412bb797e66602af3a464d` (`src/core/libraries/np/np_trophy.cpp`,
  `src/emulator.cpp`; external GPL code, read, not copied).
- orbdata ps4libdoc `libSceNpTrophy.sprx.json`.
- Beads op-q8o.14, op-q8o.3, op-q8o.15.
