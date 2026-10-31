# ADR-012 — How Sony firmware enters an OpenProspero system

Status: accepted (owner decision 2026-10-21)

## Context

OpenProspero runs original Sony userspace (libkernel, libc, system libraries, SysCore,
ShellCore). The repository never contains Sony binaries (ADR-000), so every user supplies their
own firmware. Until now the tests read a decrypted dump from a local directory
(`OP_PS4_FW`, chapter 12). The kernel's contract, measurements and some reported values (for
example `kern.sdk_version`) are made for PS4 11.00.

## Decision

1. **Input: one archive.** The user supplies a `zip` or `tar.gz` file with the firmware version at
   the top and the console tree below it: `<version>/system/common/lib`,
   `<version>/system/priv/lib`, and `<version>/system_ex/...` when the dump has it. Modules are
   already decrypted, dumped from the user's own console. OpenProspero does not decrypt PUP files
   and contains no keys. There is no separate import tool; the archive path is given to the image
   build and to the tests.
2. **Check against a manifest.** The repository holds a manifest per supported version with file
   names, sizes and SHA-256 hashes only (no Sony bytes). Unpacking compares the archive with it
   and names missing or different files.
3. **Supported versions (owner decision).**
   - **11.00:** supported; the manifest must match.
   - **Below 11.00:** refused with a clear message.
   - **Above 11.00:** accepted with a visible "untested version" warning. Values that depend on
     the version are taken from the dump, not hard-coded. Failures are collected as reports.
4. **Reports, never binaries.** A failure report holds the firmware version, the module list with
   hashes, the failed-syscall trace, the application log and `dmesg`. Users are never asked to send
   firmware dumps or modules; that would distribute Sony binaries. A missing module is dumped by
   the maintainer from their own console of the same version.
5. **Placement.** The unpacked firmware lives on its own disk (a separate image for the VM, a
   partition or dataset on bare metal), not in the OpenProspero system image, and the supervisor
   mounts it read-only as `/system` in the Sony jail (op-gf6.20). The system image stays free of
   Sony binaries and can be published and updated on its own.
6. **Applications** follow the same pattern: the user's own decrypted application as an archive
   with an `app0/` tree, or a PKG, mounted as the title's `/app0`.

## Amendments

- 2026-10-21 (owner decision): **discovery and layout.** At boot (or on request) a script looks on
  the attached block devices (USB stick, extra VM disk, partitions; mounted read-only) for files
  named `ps4fw_<version>.zip` and `ps5fw_<version>.zip` (also `.tar.gz`), checks them as above and
  installs them into the fixed location `/firmwares/<platform>/<version>/` (e.g.
  `/firmwares/ps4/11.00/`). The version in the file name must equal the top directory in the
  archive. Later (not now): `/etc/openprospero.conf` selects the firmware version per title.
- 2026-10-31 (owner decision, T3): **applications as directory installs.** Decision 6 is
  narrowed: the user's decrypted application tree is installed as a directory under
  `/user/app/<TITLE_ID>/` and registered by the original firmware, which mounts it as the title's
  `/app0` with nullfs (ADR-015 amendment 2026-10-31). A PKG mounted as `/app0` is not used; package
  installs (PFS, LVD) are deferred until a title needs them.

## Consequences

- One documented archive format; tests (`OP_PS4_FW`) move from a directory to the archive.
- A manifest for 11.00 is generated from the maintainer's dump (hashes only).
- Version-dependent constants in the personality must be read from the firmware where the
  firmware states them.

## Sources

- [ADR-000](ADR-000-sony-binary-provenance.md) (no Sony binaries in the repository).
- [ADR-010](ADR-010-minimum-moving-parts.md) (no separate import tool).
- [07 Files and devices](../architecture/07-files-devices.md), [12 Tests](../architecture/12-tests.md).

## Amendments

- **2026-10-26, mounting is ADR-015's.** The statement that the supervisor mounts the firmware
  read-only as `/system` is superseded: the firmware trees become the UFS images behind the
  retail-named `/system` and `/system_ex` providers, and the original mini-syscore mounts them
  itself; our `nmount` always mounts firmware partitions read-only (ADR-015, chapter 07). The
  archive intake and manifest check of this ADR are still to be built (op-mol.1).
