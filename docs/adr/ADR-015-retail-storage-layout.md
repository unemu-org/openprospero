# ADR-015 — Retail-named storage that mini-syscore mounts itself

Status: accepted (owner decisions 2026-10-25)

## Context

The firmware's own process 1, `mini-syscore.elf`, launches SceSysAvControl and SceSysCore and
gives them their socket pair (`docs/research/t2-syscore-av-socket.md`). Before it launches SysCore
it mounts the internal partitions by their retail device names (`docs/research/t2-retail-storage.md`):

- `/dev/da0x4.crypt` on `/system` and `/dev/da0x5.crypt` on `/system_ex` with `fstype "exfatfs"`;
- `/dev/da0x9.crypt` on `/system_data`, `/dev/da0x13.crypt` on `/user`, `/dev/da0x14.crypt` on
  `/eap_user` with `fstype "ufs"` and Sony options (`alloc_policy zone`, `nocrypt`,
  `compressedfile`);
- `/dev/da0x12.crypt` on `/update`, `/dev/da0x0.crypt` and `/dev/da0x1.crypt` on `/preinst` and
  `/preinst2`;
- it checks that `/dev/da0x8` and `/dev/da0x15` exist, checks the UFS clean flag in the
  superblock, and reads byte 0x22 of `/dev/iccnvs4`.

If a mandatory check fails it enters rescue. Until now the S24 harness mounted the trees itself
and started SysAvControl and SysCore directly, which left SysCore without its socket pair.

## Decision

1. **The VM presents retail-named storage and the original mini-syscore mounts it.** The image
   builder produces one backing image per partition, and the Sony jail sees them under their
   retail names. Partition offsets and sizes are ours (ASSUMED) until a read-only retail probe
   measures them.
2. **`.crypt` devices are plain.** We have no keys and do not emulate the crypt layer: a
   `.crypt` name is a plain provider holding the filesystem.
3. **`exfatfs` is an alias for UFS.** The `/system` and `/system_ex` images are UFS images
   holding the firmware trees. Our `nmount` accepts `fstype "exfatfs"` with mini's exact option
   list and mounts the UFS image read-only. No exFAT driver is written. Sony UFS options that
   FreeBSD lacks (`alloc_policy`, `nocrypt`, `compressedfile`, `inhibit_rebuild`, `dry_run`) are
   accepted with documented semantics; none of them changes the on-disk format.
4. **Writable partitions start as a fresh console.** `/system_data`, `/user`, `/eap_user`,
   `/update` and `/preinst2` are clean, empty UFS images plus only the state the firmware itself
   creates on first boot, established from userspace code. No data from the owner's console
   is copied. NVS byte 0x22 is the initialised value.
5. **Direct launch stays available.** S24 keeps `--launch direct` as default until mini-syscore
   boots with this storage; then mini becomes the default.

## Consequences

- One more build artefact set (partition images) and a jail devfs rule set for retail names.
- `getfsstat`/`statfs` report UFS where retail reports exFAT for two mounts. A program that
  checks the filesystem type of `/system` would see the difference; none is known.
- Persistent state that a used console has (users, registry writes, installed applications)
  is absent by design; later stages create it through the original services.

## Re-evaluation

When a firmware component is found that depends on exFAT semantics or on content of the data
partitions that the first boot does not create, or when a retail probe measures sizes that the
builder must follow.

## Amendments

- **2026-10-26, installation identity (op-mol.77, owner decision).** Before mini-syscore starts,
  prison0 mounts `system_data` (`da0x9.crypt`) once, creates `.openprospero/openpsid` (16 random bytes as hex) if it
  does not exist, hands the value to the kernel through the write-once native sysctl
  `kern.sce.openpsid_seed`, and unmounts. The value survives reboots like the rest of the data
  partition; a fresh data partition gives a new identity, as on a fresh console. A corrupt file is an
  error, never a reason to regenerate. Chapter 07 describes the Orbis sysctls that return it.

- **2026-10-26, mini-syscore is the S24 default.** Decision 5 is fulfilled: since op-mol.71/72
  (`b9d044e`) `tests/orbis/syscore_explore.py run` uses `--launch mini` by default; `--launch direct`
  remains for kernel experiments only.

- **2026-10-31, titles as directory installs and a post-setup baseline (owner decisions, T3).**
  - *Titles.* A title reaches the console as the user's own decrypted application tree
    (`eboot.bin`, `sce_module/`, `sce_sys/param.sfo`, `sce_sys/icon0.png`), copied by prison0
    into `/user/app/<TITLE_ID>/` (`da0x13.crypt`) before mini-syscore starts. Nothing else is
    written: the original ShellCore registers the directory itself (DbRecovery runs
    AppInstallAllTitle over `/user/app`, takes the no-`app.pkg` directory branch and promotes the
    title into `app.db` and `/user/appmeta`), and LNC launches it through the non-package path with
    a nullfs `/app0`, as it does for system applications. We write no `app.db` rows, no
    `/user/appmeta` files and nothing under `/system_ex` or `/preinst2`. In S24 the tree comes from
    the harness input (`--title-app`); outside S24 it will come from the ADR-012 intake. PKG, PFS and
    LVD installs are out of scope until a title needs them. This extends decision 4: a title is
    user-supplied content, like on a retail console after installation.
  - *Post-setup baseline.* S24 may keep the writable partitions of a VM run that completed the
    original first boot (setup, user creation, home screen) as a baseline, and start later runs
    from copy-on-write overlays of it. The baseline is produced only by the original first boot in
    the VM, never edited by hand, and carries its own `openpsid`. Runs that need a fresh console
    (first-boot work) still start from empty partitions. Open: DbRecovery does not run again on a
    baseline, so a title must be staged before the baseline is made until the original
    registration trigger for later installs is sourced.

- **2026-10-31, correction: titles go to `/system_ex/app` (owner decision).** READ (SceShellCore
  `LncAppInfo::query`): a title that the original DbRecovery registers from a `/user/app/<ID>`
  directory gets `_contents_location=2`, and every launch of an app.db title with
  `_contents_location >= 2` is refused with 0x80940033 (`m_is_pkg value is false`) before any other
  launch step; the non-package launch path exists only for `/system/vsh/app/<ID>` and
  `/system_ex/app/<ID>`. The title tree is therefore copied by prison0 into `/system_ex/app/<ID>/`
  (the `da0x5.crypt` provider, a snapshot in S24) before mini-syscore starts, and registered and
  launched by the original firmware like the system applications next to it. Our own title bytes
  sit on the firmware partition; the firmware tree itself is unchanged. The `/user/app` sentence of
  the amendment above is superseded; package installs stay deferred.

## Sources

- `docs/research/t2-syscore-av-socket.md` (mini-syscore boot), `docs/research/t2-retail-storage.md`.
- Bead op-mol.72.
