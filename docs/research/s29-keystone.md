# S29: Title keystone, PS4 11.00

**READ:** Investigation date: 2026-11-01.
**READ:** `SC` denotes `system/vsh/SceShellCore.elf`; `SD` denotes `system/common/lib/libSceSaveData.sprx`.
**READ:** `K` denotes userspace `system/common/lib/libkernel.sprx`.
**READ:** Executable sites are module-relative virtual offsets, excluding the module load address.
**READ:** Sources include those modules, the specified compatibility trees, contracts, and the two S28 research notes.
**READ:** No retail kernel, package-generation tool, keystone payload, VM, console, or Beads command was inspected or executed.
**READ:** Runtime observations below are attributed to S28; this investigation performed static inspection only.

## Decision evidence

**READ:** Initial loading checks the read count, without authenticating the title keystone in that loader.
**READ:** Later existing-save verification submits keystone content to `/dev/sbl_srv`.
**READ:** Its requests are `0xc0a84b01` and `0xc0a84b02`, each with a 168-byte argument.
**READ:** The inspected kernel has neither request implementation.
**INFERRED:** Successful initialization with a 96-byte file does not establish successful authenticated save reuse.
**INFERRED:** Secret-free SaveData support for an own title remains UNKNOWN from these inputs.

## 1. Opening, reading, session timing, and missing-file errors

**READ:** SC `0xc76f0` obtains the application's sandbox path through the call at `0xc7719`.
**READ:** SC `0xc772a` selects `/app0/sce_sys/keystone`; SC `0xc7832` calls the loader at `0xc7600`.
**READ:** SC `0xc7633` allocates 96 bytes; SC `0xc765d` requests a 96-byte read through `0x2b670`.
**READ:** SC `0x2b6bb` calls the file-open helper; SC `0x2b6d6` dispatches reading.
**READ:** The resulting kernel-import call sites are SC `0x8c51e5` for open and `0x8c5297` for read.
**READ:** Open uses flags zero; reading requests 96 bytes.
**READ:** K `0x275a` issues syscall 5; K `0x27da` issues syscall 3.

**READ:** SC `0x95a0f` calls session setup `0x9bfd0`, which loads the title keystone at `0x9c00d`.
**READ:** SC `0x9bff8` skips that load when the session already holds a keystone buffer.
**READ:** The loader also returns success for an already populated buffer at SC `0xc760d`.
**READ:** A failed cold-session load exits through SC `0x9c014`, before the subsequent session setup work.
**READ:** The server handler reaches this setup through SC `0x592d8`.
**READ:** SC `0xa61e5` provides another loading call during application setup `0xa6030`.
**INFERRED:** The cold-session requirement precedes ordinary save mounting; it is not solely an image-mount requirement.

| Evidence | SC check / error site | Condition | Internal result |
|---|---|---|---|
| READ | `0xc7638` / `0xc76af` | Allocation returns null. | `0x809f8003` |
| READ | `0xc7662` / `0xc76e4` | File helper returns a negative result, including failed open. | `0x809f805e` |
| READ | `0xc7667` / `0xc767c` | Nonnegative read count differs from 96. | `0x809f805d` |

**READ:** The open error is sign-extended at SC `0x2b6c0`, before the loader tests its sign.
**INFERRED:** An ENOENT open follows the negative-result branch and produces internal `0x809f805e` at SC `0xc76e4`.
**READ:** SC `0x95a16` propagates failed session setup through `0x95a83`; the handler preserves the negative result.

**MEASURED, S28:** Missing-title-keystone opens returned ENOENT in svc2 and svc3.
**MEASURED, S28:** Those notes attribute public `0x809f000b` to Initialize3, before Mount2.
**MEASURED, S28:** Svc5 opened `/mnt/sandbox/TMPS10070_000/app0/sce_sys/keystone`; Initialize3 then succeeded.
**MEASURED, S28:** Svc5 Mount2 returned `0x809f0008`, following server result `0x809f8022`.

**READ:** SD `0x27834` invokes initialization error translation at `0x13870`.
**READ:** Its `0x138d2` comparison selects the `0x809f805e` mapping through `0x1396d` and `0x13979`.
**READ:** The selected mapping at SD `0x34f10` produces public `0x809f000f`.
**READ:** Mount2's mapping at SD `0x35480` also maps `0x809f805e` to `0x809f000f`.
**READ:** SD `0x27f73` separately contains a public `0x809f000b` return in Mount2's pre-dispatch error handling.
**INFERRED:** A direct missing-file-to-`0x809f000b` translation is refuted by these inspected mappings.
**INFERRED:** The exact producer of the earlier observed `0x809f000b` remains UNKNOWN.

## 2. Content checks and their failures

**READ:** The initial loader performs no file-length stat, EOF check, header comparison, hash comparison, or MAC comparison.
**READ:** Its size condition is the returned read count at SC `0xc7667`.
**INFERRED:** This does not establish an exact total file length of 96 bytes.
**INFERRED:** A larger regular file can satisfy this loader by returning its first 96 bytes.

**READ:** Existing-save verifier SC `0xb83b0` constructs the save's `sce_sys/keystone` path and reads it at `0xb8513`.
**READ:** This is the keystone inside the mounted save, rather than another opening of the title path.
**READ:** SC `0xb851d` requires a returned count of 96.
**READ:** The verifier requires the title-keystone pointer; its null check is SC `0xb83cf`.

| Evidence | SC site | Failed condition | Internal result |
|---|---|---|---|
| READ | `0xb8495` | Required title-keystone pointer is null. | `0x809f805e` |
| READ | `0xb8575` | Save-keystone open/read returns a negative result. | `0x809f805e` |
| READ | `0xb857c` | Save-keystone read count differs from 96. | `0x809f805d` |
| READ | `0xb8530`, `0xb8541`, `0xb854e` | Metadata selector 2 or 3 reports nonzero. | `0x809f8054` |
| READ | `0xb85e9`, `0xb8605` | Two-input SBL verification returns negative. | `0x809f805c` |
| READ | `0xb8611`, `0xb8655` | Single-keystone SBL verification returns negative. | `0x809f805d` |
| READ | `0xb8627`, `0xb8630` | Full 96-byte comparison with the title keystone differs. | `0x809f805d` |

**READ:** SC `0xb85e4` selects the two-input branch when its optional second argument is nonnull.
**READ:** That branch supplies the saved keystone and a separate 64-byte caller input to SC `0x8baf40`.
**READ:** The alternative branch supplies the saved keystone and selector one to SC `0x8bae90`.
**READ:** After that alternative succeeds, SC `0xb8627` compares the saved and title keystones across all 96 bytes.
**READ:** The optional 64-byte input's cryptographic meaning is UNKNOWN.

| Evidence | SC verification call | SC ioctl site | Device | Request | Argument size |
|---|---|---|---|---|---|
| READ | `0xb8611` | `0x8baf02` | `/dev/sbl_srv` | `0xc0a84b01` | 168 |
| READ | `0xb85e9` | `0x8bafb3` | `/dev/sbl_srv` | `0xc0a84b02` | 168 |

**READ:** SC `0x8bab5d` opens `/dev/sbl_srv` read/write and caches the descriptor used by both wrappers.
**READ:** K `0x97a` issues their ioctl syscall, number 54.
**READ:** Missing cached descriptors return `0x800f0413` at SC `0x8baf15` and `0x8bafc6`.
**READ:** Failed ioctl transport returns `0x800f0405` at SC `0x8baf09` and `0x8bafba`.
**READ:** Successful transport returns the request's embedded status, read at SC `0x8baf10` or `0x8bafc1`.
**READ:** The caller then applies the negative-result conversions listed above.

**READ:** These userspace wrappers copy inputs and issue ioctls; they contain no local MAC or hash verification.
**READ:** SBL's size, header, MAC, hash, secret, and key-derivation checks are UNKNOWN.
**READ:** Individual SBL validation failure codes are UNKNOWN; only transport failures and caller conversions were established.
**READ:** No embedded-secret check was established in the inspected userspace path.

## 3. Content use after loading

**READ:** Session setup retains the allocated title-keystone buffer, as demonstrated by the cache check at SC `0x9bff8`.
**READ:** New-save metadata handling calls SC `0xb8340` at `0x6c421`.
**READ:** SC `0xb8364` requests writing 96 bytes from the supplied title-keystone buffer into the save's `sce_sys/keystone`.
**READ:** A null source or negative write result returns `0x809f805e` in this writer.
**READ:** This writer contains no cryptographic validation call.

**READ:** Existing-save paths call the verifier at SC `0x6c760` and `0x6ca00`.
**READ:** Another call is SC `0x76a25`; its complete operation classification is UNKNOWN here.
**READ:** The verifier uses the content for SBL verification and, on the single-keystone branch, full equality with the title.
**INFERRED:** Different title-version keystones fail that equality branch.
**READ:** An explicit title-version comparison in this verifier was not found.
**READ:** Storage of keystone content in `savedata.db` is UNKNOWN; the established content write targets the save's keystone file.

**READ:** Save-image key generation has a separate source: SC `0xb3338` calls the generator issuing ioctl `0x40845303` at `0x8bacf7`.
**READ:** That request uses a 132-byte argument and receives no title-keystone input in the inspected wrapper.
**READ:** SC `0xb3528` converts the generated record through ioctl `0xc0845302` at `0x8bac7a`, also using 132 bytes.
**READ:** SC `0xb36be` passes the conversion output to `sceFsCreatePfsSaveDataImage`.
**READ:** These inspected image-key calls do not derive their input from the loaded title-keystone buffer.
**READ:** Whether either keystone-verification ioctl internally derives a key is UNKNOWN.

## 4. Paths without a keystone

**READ:** The two established read-skipping conditions are populated caches at SC `0x9bff8` and `0xc760d`.
**INFERRED:** Those conditions reuse previously supplied content; they do not establish keystone-free cold initialization.
**READ:** Application setup tests classification value four at SC `0xa60bb`; other values branch away at `0xa60c4`.
**READ:** That branch skips application preloading, while cold-session setup retains its independent load at `0x9c00d`.
**READ:** The classification value's complete title-category meaning is UNKNOWN here.
**READ:** Application setup reads `ATTRIBUTE2` at SC `0xa6232`, after the keystone load at `0xa61e5`.
**INFERRED:** That later attribute check cannot prevent the earlier load on this path.
**READ:** The inspected loader has no registry, debug-setting, or param.sfo exemption check.
**READ:** The existing-save verifier rejects a null title-keystone pointer at SC `0xb83cf`.
**READ:** A supported title attribute, category, registry value, or debug setting enabling keystone-free SaveData remains UNKNOWN.

## 5. Existing kernel support

**READ:** Support was checked only within `kernel/sys/compat/sce`, `kernel/sys/compat/orbis`, and `contracts/orbis/*.toml`.

| Evidence | Operation | Existing support |
|---|---|---|
| READ | Open 5, read 3, write 4, close 6 | Native handlers appear in `orbis_sysent.c`, lines 73–76. |
| READ | Ordinary filesystem contracts | Open/read are partial; write/close are implemented in `contracts/orbis/syscalls.toml`. |
| READ | Session transport 622 | Partial, through `sce_ipmi.c`; S28 reports successful svc5 initialization transport. |
| READ | Memory caching and 96-byte comparison | Userspace operations; no keystone-specific kernel operation. |
| READ | Ioctl 54 | `sys_orbis_ioctl` delegates unrelated requests to native ioctl in `sce_dmem.c`, line 459. |
| READ | `/dev/sbl_srv`, `0xc0a84b01`, `0xc0a84b02` | No driver, node definition, or matching contract found. |
| READ | Save-key requests `0x40845303`, `0xc0845302` | No implementation or matching contract found. |

**INFERRED:** Ordinary file support covers keystone loading and copying, subject to the existing filesystem restrictions.
**INFERRED:** Generic ioctl delegation does not implement the missing SBL verification service.
**READ:** Retail SBL internals remain UNKNOWN; no replacement validation, bypass, or secret-generation procedure was developed.

## Retail measurement (2026-11-01)

**MEASURED, retail 11.00** (owner's console, the kit title with OpenProspero's own keystone;
private klog under `/Volumes/Dane/orbkit-dev/private/console-2026-11-01/opmenu-retail1`): the
first launch created the save (Mount2 CREATE returned 0). On the next launch the existing save's
PFS image mounted (`[PFS] mount ... finished 0`), was unmounted again, and libSceSaveData
reported `ExecResult 0x809f805d`, public `0x809f000f`. The title and save keystones are the same
bytes, so this is the single-keystone SBL verification refusing our keystone, the branch at
SC `0xb8611`/`0xb8655` above. The VM accepts it by design (ADR-016 decision 8): a save of a
title built with our keystone reopens in the VM and not on a console.
