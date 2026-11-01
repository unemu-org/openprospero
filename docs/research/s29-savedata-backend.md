# S29: Save-image kernel boundary, PS4 11.00

**READ:** Spike `S29`, bead `op-hdt.34`; investigation date `2026-11-01`.
**READ:** [S28](s28-savedata-create.md) supplies the preceding ShellCore flow; this note records the newly inspected boundaries.
**READ:** `F` denotes `system/priv/lib/libSceFsInternalForVsh.sprx`; `SC` denotes `system/vsh/SceShellCore.elf`.
**READ:** Sites are module-relative virtual offsets, including call instructions inside helpers.
**READ:** Argument positions below are one-based; sizes are bytes unless stated otherwise.
**READ:** Evidence comes from the permitted userspace modules, compatibility trees, and two contracts.
**READ:** Userspace `libkernel*.sprx` was inspected only to identify syscall numbers.
**READ:** No retail kernel, VM, console, or Beads command was used.
**READ:** This investigation contains static inspection, without runtime measurements.

## Scope and entry points

**READ:** Tables follow ShellCore's regular image-file path, using the converted save key.
**READ:** Failure cleanup is listed separately where it changes the syscall sequence.
**READ:** Tables enumerate explicit kernel imports reached through the inspected filesystem-library helpers.
**READ:** Allocator and diagnostic imports also occur along these paths.
**READ:** Their transitive syscall behavior is UNKNOWN because their bodies are outside the permitted inputs.

| Evidence | Function | F entry | Kernel operations |
|---|---|---|---|
| READ | `sceFsInitCreatePfsSaveDataOpt` | `0x8dd0` | None; initializes caller memory. |
| READ | `sceFsCreatePfsSaveDataImage` | `0x8e20`, helper `0x8ea0` | Open, ioctl, close. |
| READ | `sceFsInitMountSaveDataOpt` | `0x9100` | None; initializes caller memory. |
| READ | `sceFsMountSaveData` | `0x9150`, helper `0x9160` | Header read, stat, statfs, LVD attachment, nmount. |
| READ | `sceFsInitUmountSaveDataOpt` | `0xa110` | None; validates the pointer without initializing fields. |
| READ | `sceFsUmountSaveData` | `0xa150`, helper `0xa1a0` | Statfs, unmount, LVD detachment. |

**READ:** SC `0xb321c` imports the unmount initializer; SC `0xb3258` imports `sceFsUmountSaveData`.
**READ:** These are the imports used by the save-unmount helper at SC `0xb31f0`.
**READ:** Successful initializers return zero; null options return `0x80020016`.

| Evidence | Options | Offset | Size | Initializer value or caller source |
|---|---|---|---|---|
| READ | Create | `0x00` | 4 | `0x8000`; block size. |
| READ | Create | `0x04` | 1 | Zero; no read found on the inspected creation path. |
| READ | Create | `0x05` | 1 | Zero; SC `0xb3688` also sets this field to zero. |
| READ | Mount | `0x00` | 1 | Zero; SC `0xb2f32` replaces it with the caller mode's bit zero. |
| READ | Mount | `0x01` | 7 | Untouched; field meanings UNKNOWN. |
| READ | Mount | `0x08` | 8 | Pointer to `game`; SC `0xb2f6e` selects the budget string. |
| READ | Unmount | UNKNOWN | UNKNOWN | No field access; only pointer validity is checked. |

**READ:** Observed option access extents are six bytes for creation and sixteen bytes for mounting.
**READ:** Their complete declared structure sizes are UNKNOWN from these accesses alone.
**READ:** ShellCore's budget choices are `system`, `game`, and `miniapp`.

## Image allocation and formatting

**READ:** The newly resolved allocation import at SC `0xb28ad` targets F `0x23b30`.
**READ:** It reaches F `0x23a60`, which issues the following request on the existing image descriptor.

| Evidence | Order | F call site | Syscall | Path or descriptor | Request / argument size | Kernel support |
|---|---:|---|---|---|---|---|
| READ | 1 | `0x23afa` | `54`, ioctl | Caller-opened image | `0xc02066a1` / 32 | Native delegation; matching Sony handling absent. |

| Evidence | Allocation argument offset | Size | Source |
|---|---|---|---|
| READ | `0x00` | 8 | Requested image length, allocation argument 2. |
| READ | `0x08` | 8 | Zero. |
| READ | `0x10` | 8 | Sign-extended caller flag word: SC `0xb28aa` passes `0x80`, or `0` when a registry boolean is set (correction 2026-11-01, S24 save1). |
| READ | `0x18` | 8 | `-2`, supplied by F `0x23b35` and stored at F `0x23a94`. |

**READ:** Allocation checks the ioctl return at F `0x23aff`; nonzero enters errno conversion.
**READ:** A nonzero return with zero errno becomes `0x80020016`.
**READ:** Native filesystem behavior for this request is UNKNOWN from the permitted kernel sources.

| Evidence | Order | F call site | Syscall | Device | Request / argument size | Kernel support |
|---|---:|---|---|---|---|---|
| READ | 1 | `0x8ee7` | `5`, open | `/dev/pfsctldev` | Flags `0`; mode `0` | Device absent. |
| READ | 2 | `0x8fe5` | `54`, ioctl | Previous descriptor | `0x8078910f` / 120 | Request handling absent. |
| READ | 3 | `0x8ff0` | `6`, close | Previous descriptor | Successful ioctl path | Implemented. |
| READ | 3, alternate | `0x9076` | `6`, close | Previous descriptor | Failed ioctl path | Implemented. |

**READ:** Creation arguments are options, image path, a scalar, image length, and converted-key pointer.
**READ:** SC `0xb36be` supplies scalar zero and the requested image length.
**READ:** The third scalar's kernel-level meaning is UNKNOWN.
**READ:** F `0x8e20` initializes the 120-byte request before calling F `0x8ea0`.
**READ:** Request `0x8078910f` encodes a 120-byte input argument.

| Evidence | Format argument offset | Size | Source |
|---|---|---|---|
| READ | `0x00` | 8 | Zero. |
| READ | `0x08` | 8 | Creation argument 4: requested image length; F `0x8f08`. |
| READ | `0x10` | 8 | Argument 3 rounded upwards to the options block size; F `0x8f19`. |
| READ | `0x18` | 8 | Zero. |
| READ | `0x20` | 8 | Zero; explicitly set at F `0x8f21`. |
| READ | `0x28` | 8 | Zero. |
| READ | `0x30` | 4 | `0x400`. |
| READ | `0x34` | 4 | Zero. |
| READ | `0x38` | 4 | Options `+0x00`: block size `0x8000`; F `0x8f1d`. |
| READ | `0x3c` | 4 | One. |
| READ | `0x40` | 4 | Three. |
| READ | `0x44` | 4 | One; F `0x8fd7`. |
| READ | `0x48` | 32 | Creation argument 5: converted key; F `0x8f3a`, `0x8fd1`. |
| READ | `0x68` | 1 | One. |
| READ | `0x69` | 1 | Zero. |
| READ | `0x6a` | 1 | One. |
| READ | `0x6b` | 1 | One. |
| READ | `0x6c` | 1 | One. |
| READ | `0x6d` | 1 | Zero. |
| READ | `0x6e` | 1 | Options `+0x05`; zero from ShellCore; F `0x8f2c`. |
| READ | `0x6f` | 1 | Zero. |
| READ | `0x70` | 8 | Creation argument 2: image-path pointer; F `0x8efd`. |

**READ:** For ShellCore, request `+0x10` is zero because creation argument 3 is zero.
**READ:** F `0x8f34` also permits key-pointer sentinel `-2`, substituting 32 zero bytes.
**READ:** ShellCore supplies its converted-key buffer instead.
**READ:** The format helper contains no image write, pwrite, image mapping, or cryptographic-function call.
**READ:** Its formatting operation is the ioctl at F `0x8fe5`.
**INFERRED:** The kernel service performs formatting; this userspace path does not construct PFS headers itself.
**READ:** Exact kernel writes, disk offsets, cryptographic algorithms, and resulting PFS structures are UNKNOWN.

## Mount syscall sequence

**READ:** F `0x9150` supplies internal value five before entering the common mount helper.
**READ:** Mount arguments are options, image path, mountpoint, and converted-key pointer.
**READ:** The ordered sequence below follows successful preconditions and a regular image file.

| Evidence | Order | F call site | Syscall | Path / argument | Request / size | Kernel support |
|---|---:|---|---|---|---|---|
| READ | 1 | `0x95ea`, via `0x91b4` | `5`, open | Image path; flags `0`, mode `0` | — | Partial. |
| READ | 2 | `0x9608` | `475`, pread | Image descriptor; offset `0` | Read length `0x5a0` | Partial. |
| READ | 3 | `0x9693` | `6`, close | Image descriptor | — | Implemented. |
| READ | 4 | `0x9234` | `188`, stat | Image path | Output 120 | Partial. |
| READ | 5 | `0x96f0`, via `0x9259` | `396`, statfs | Image path | Output 472 | Partial. |
| READ | 6 | `0x7b9e`, via `0x9930` | `188`, stat | Image path, inside LVD attachment | Output 120 | Partial. |
| READ | 7 | `0x829a` | `5`, open | `/dev/lvdctl`; flags `2`, mode `0` | — | Device absent. |
| READ | 8 | `0x82cd` | `54`, ioctl | LVD control descriptor | `0xc0286d00` / 40 | Request handling absent. |
| READ | 9 | `0x835a` | `6`, close | LVD control descriptor | Successful attachment | Implemented. |
| READ | 10 | `0xa030` | `378`, nmount | `pfs`; `/dev/lvdN` to caller mountpoint | 20 iovecs / 320 | PFS shape unsupported. |

**READ:** Failed LVD attachment closes its descriptor at F `0x830b`.
**READ:** Failed nmount calls LVD detachment at F `0xa0be`; its syscalls match the detach table below.
**READ:** Failed open, stat, statfs, or pread can terminate the sequence before later operations.
**READ:** No explicit sysctl import is reached along this save mount path.

### Image fields consumed before mounting

**READ:** F `0x960d` accepts any positive pread count; it does not require exactly `0x5a0` bytes.
**READ:** F `0x9612` reads four bytes at image offset `0x20`.
**READ:** F `0x9619` multiplies that value by eight bytes at image offset `0x38`.
**READ:** A nonzero product supplies the LVD image length; zero selects stat's file length at F `0x92b5`.
**READ:** No PFS magic comparison occurs in this header helper.
**READ:** F `0x9705` and `0x970b` select the smaller of backing-filesystem block size and `0x1000`.

| Evidence | Kernel output buffer | Total size | Consumed offset | Size | Meaning / source |
|---|---|---:|---|---:|---|
| READ | Stat | 120 | `0x08` | 2 | Kernel-produced file mode; distinguishes character devices and regular files. |
| READ | Stat | 120 | `0x48` | 8 | Kernel-produced file length; mount fallback. |
| READ | Statfs | 472 | `0x10` | 8 | Kernel-produced filesystem block size. |
| READ | Statfs | 472 | `0x128` | 88 | Kernel-produced mount-source name; consumed during unmount. |

**READ:** These buffers carry kernel output, without caller-supplied field values.
**READ:** Other output fields are not interpreted by the selected helpers; their complete layouts are not reconstructed here.

### LVD attachment argument

**READ:** Request `0xc0286d00` carries a 40-byte input/output envelope and a pointer to one 56-byte descriptor.
**READ:** F `0x7cf7` initializes the envelope; F `0x7d0c` through `0x7e5a` fill its fields.
**READ:** F `0x8358` reads the returned LVD number from envelope `+0x04`.
**READ:** F `0x9958` names the mount source `/dev/lvdN` using that number.

| Evidence | Envelope offset | Size | Source |
|---|---|---|---|
| READ | `0x00` | 4 | Zero. |
| READ | `0x04` | 4 | Zero input; kernel-returned LVD number. |
| READ | `0x08` | 4 | Selected backing block size. |
| READ | `0x0c` | 4 | Same selected backing block size. |
| READ | `0x10` | 2 | `0x14` for writable saves; `0x1c` when mount options `+0x00` is nonzero. |
| READ | `0x12` | 2 | Five, supplied by the `sceFsMountSaveData` wrapper. |
| READ | `0x14` | 4 | One descriptor. |
| READ | `0x18` | 8 | Header-derived length, or stat file length when that product is zero. |
| READ | `0x20` | 8 | Pointer to the descriptor below. |

| Evidence | Descriptor offset | Size | Source |
|---|---|---|---|
| READ, MEASURED | `0x00` | 2 | One for a regular image file, two for a character device, from the stat mode at F `0x7bc1` (correction 2026-11-01; S24 save3 measured 1). |
| READ | `0x02` | 1 | One for the single-path case; F `0x7bfb`. |
| READ | `0x03` | 5 | Zero from allocation. |
| READ | `0x08` | 8 | Mount argument 2: image-path pointer. |
| READ | `0x10` | 8 | Zero image offset. |
| READ | `0x18` | 8 | Selected image length. |
| READ | `0x20` | 8 | Null secondary-path pointer. |
| READ | `0x28` | 8 | Zero. |
| READ | `0x30` | 8 | Zero. |

### PFS nmount argument

**READ:** Each iovec has an eight-byte pointer at `+0x00` and an eight-byte length at `+0x08`.
**READ:** Each option occupies two iovecs, totaling 32 bytes.
**READ:** Pair offsets below are relative to the iovec-array base.
**READ:** String lengths include the terminating NUL.
**READ:** The nmount flags are zero for writable mounting, or one when mount options `+0x00` is nonzero.

| Evidence | Pair offset | Option / name length | Value / value length | F construction sites |
|---|---|---|---|---|
| READ | `0x000` | `fstype` / 7 | `pfs` / 4 | `0x9a50`, `0x9a75` |
| READ | `0x020` | `from` / 5 | `/dev/lvdN` / path length plus one | `0x9a83`, `0x9a97` |
| READ | `0x040` | `fspath` / 7 | Mount argument 3 / path length plus one | `0x9ab9`, `0x9acd` |
| READ | `0x060` | `sigverify` / 10 | `0` / 2 | `0x9af0`, `0x9b04` |
| READ | `0x080` | `ekpfs` / 6 | Converted 32-byte key encoded as 64 hexadecimal characters / 65 | `0x9d74`, `0x9d88` |
| READ | `0x0a0` | `mkeymode` / 9 | `SD` / 3 | `0x9f1a`, `0x9f2b` |
| READ | `0x0c0` | `budgetid` / 9 | Options `+0x08` string / string length plus one | `0x9f5f`, `0x9f6d` |
| READ | `0x0e0` | `playgo` / 7 | `0` / 2 | `0x9f97`, `0x9fb4` |
| READ | `0x100` | `disc` / 5 | `0` / 2 | `0x9fca`, `0x9fe7` |
| READ | `0x120` | `errmsg` / 7 | Writable, initially zeroed userspace buffer / 255 | `0x9ffd`, `0xa022` |

**READ:** F `0x9d05`, `0x9d20`, `0x9d3b`, and `0x9d56` render four consecutive eight-byte key words.
**READ:** Each little-endian word becomes sixteen lowercase hexadecimal digits using `%016lx`.
**READ:** SC `0xb2ee4` supplies its conversion output buffer as mount argument 4 at SC `0xb3157`.
**READ:** Thus `ekpfs` carries the converted SBL result, rather than the 96-byte companion record.
**READ:** Other helper branches name `eekpfs`, `eekc`, `pubkey_ver`, `key_ver`, and `finalized`.
**READ:** The converted-key branch bypasses those additions at F `0x9b25` and `0x9da6`.

## Unmount and detach

**READ:** `sceFsUmountSaveData` arguments are options, mountpoint, fallback LVD number, and an unmount-mode integer.
**READ:** The wrapper validates options, then forwards the remaining arguments to F `0xa1a0`.
**READ:** F `0xa252` checks the statfs source prefix `/dev/lvd`.
**READ:** F `0xa279` parses its decimal suffix; F `0xa28e` selects it when parsing ends at NUL.
**READ:** Otherwise, the supplied fallback number remains available to the helper.
**READ:** A nonzero fourth argument selects unmount flag `0x80000`; zero selects flag zero.

| Evidence | Order | F call site | Syscall | Path / argument | Request / size | Kernel support |
|---|---:|---|---|---|---|---|
| READ | 1 | `0xa1e6` | `396`, statfs | Caller mountpoint | Output 472 | Partial. |
| READ | 2 | `0xa2c7` | `22`, unmount | Caller mountpoint; flags `0` or `0x80000` | — | Partial; nonzero flags rejected. |
| READ | 3 | `0x884a`, via `0xa2d2` | `5`, open | `/dev/lvdctl`; flags `2`, mode `0` | — | Device absent. |
| READ | 4 | `0x8878` | `54`, ioctl | LVD control descriptor | `0xc0286d01` / 40 | Request handling absent. |
| READ | 5 | `0x88b6` | `6`, close | LVD control descriptor | — | Implemented. |

**READ:** Failed unmount skips detachment; successful unmount proceeds to detachment.
**READ:** The same detach helper handles failed PFS nmount cleanup.

| Evidence | Detach argument offset | Size | Source |
|---|---|---|---|
| READ | `0x00` | 4 | Zero. |
| READ | `0x04` | 4 | Selected LVD number; F `0x8873`. |
| READ | `0x08` | 32 | Zero. |

**READ:** The detach caller checks the ioctl return; no returned envelope field is consumed.

## SBL requests and companion record

**READ:** SC `0x8bab5d` opens `/dev/sbl_srv` with flags two and caches its descriptor.
**READ:** Both requests use syscall 54 on that cached descriptor.
**READ:** Both encoded argument sizes are `0x84`, or 132 bytes.

| Evidence | SC ioctl site | Request | Direction | Caller input before ioctl | Output consumed after transport success |
|---|---|---|---|---|---|
| READ | `0x8bacf7` | `0x40845303` | Kernel output | No payload fields initialized. | Record `+0x00`, 96 bytes; result `+0x80`, four bytes. |
| READ | `0x8bac7a` | `0xc0845302` | Input/output | Companion record copied into `+0x00`, 96 bytes. | Converted key `+0x60`, 32 bytes; result `+0x80`, four bytes. |

| Evidence | SBL argument offset | Size | Generate request | Convert request |
|---|---|---|---|---|
| READ | `0x00` | 96 | Kernel-produced record; copied to caller output. | Caller-provided record; copied from the companion or newly generated record. |
| READ | `0x60` | 32 | Not initialized or read by this ShellCore helper. | Not initialized before ioctl; copied to the caller's converted-key buffer afterward. |
| READ | `0x80` | 4 | Not initialized before ioctl; returned as the helper result. | Not initialized before ioctl; returned as the helper result. |

**READ:** SC `0x8bad07`, `0x8bad0f`, and `0x8bad14` load the generated record's three 32-byte portions.
**READ:** SC `0x8bad19` reads the generated request's result at `+0x80`.
**READ:** SC `0x8bac49`, `0x8bac4d`, and `0x8bac52` load the conversion input's three portions.
**READ:** SC `0x8bac8a` loads conversion output `+0x60`; SC `0x8bac8f` reads result `+0x80`.
**READ:** Record and key copies occur after transport success, without separately validating the embedded result inside these helpers.
**READ:** Internal meanings of the record's individual fields are UNKNOWN.
**READ:** Whether the converted value is plaintext key material is UNKNOWN; the mount option names it `ekpfs`.

| Evidence | Check site | Checked value | Behavior |
|---|---|---|---|
| READ | SC `0x8bac47`, `0x8bace7` | Cached descriptor negative | Return `0x800f0413`. |
| READ | SC `0x8bac86`, `0x8bad03` | Ioctl return nonzero | Return `0x800f0405`; skip output copies. |
| READ | SC `0xb333d` | Generate helper result | Negative fails; nonnegative proceeds. |
| READ | SC `0xb352d` | Creation-time conversion result | Only zero proceeds. |
| READ | SC `0xb2ee9` | Mount-time conversion result | Negative fails; nonnegative proceeds. |

**READ:** SC `0xb38d8` passes the original generated record to the companion writer.
**READ:** SC `0xb2c04` writes exactly 96 bytes from that record buffer.
**READ:** The companion contains request offsets `0x00` through `0x5f`, without rearrangement.
**READ:** It excludes conversion output `+0x60` and result `+0x80`.
**READ:** Creation ioctl `0x40845303` therefore does not receive caller user-ID, title-ID, or path fields in its payload.

## Existing kernel surface

**READ:** Support classifications come only from the specified compatibility trees and contracts.

| Evidence | Surface | Existing support and source |
|---|---|---|
| READ | Read `3`, open `5`, stat `188`, statfs `396`, pread `475` | Contracts mark these partial; ordinary filesystem operations already have entries. |
| READ | Write `4`, close `6` | Contracts mark these implemented. |
| READ | Fsync `95`, mkdir `136`, rmdir `137` | Contracts mark these partial. |
| READ | Ioctl `54` | `sce_dmem.c:443` delegates unrelated commands to native ioctl. |
| READ | Image allocation `0xc02066a1` | No matching Sony adapter or contract; native filesystem response UNKNOWN. |
| READ | `/dev/sbl_srv`, both save-key requests | No driver, node definition, or matching device contract found. |
| READ | `/dev/pfsctldev`, `0x8078910f` | No driver, node definition, or matching device contract found. |
| READ | `/dev/lvdctl`, `0xc0286d00`, `0xc0286d01` | No driver, node definition, or matching device contract found. |
| READ | Nmount `378`, type `pfs` | `sce_mount_parse` rejects these extra options; `sce_mount_shape` also excludes PFS. |
| READ | Unmount `22` | `sce_mount.c:873` admits only zero flags and adapter-owned mount identities. |
| READ | Stat / statfs output ABI | `orbis_freebsd_class_layout.h` asserts 120-byte stat and 472-byte statfs layouts. |

**READ:** The syscall contract's partial ioctl status does not establish support for these device requests.
**READ:** No PFS formatting, LVD attachment, or SBL save-key implementation appears in the inspected compatibility trees.

## Facts for the backend decision

**READ:** The save boundary includes `/dev/sbl_srv` requests `0x40845303` and `0xc0845302`, each carrying 132 bytes.
**READ:** Image allocation includes regular-file ioctl `0xc02066a1`, carrying 32 bytes.
**READ:** Formatting includes `/dev/pfsctldev` request `0x8078910f`, carrying 120 bytes.
**READ:** Attachment and detachment include `/dev/lvdctl` requests `0xc0286d00` and `0xc0286d01`, carrying 40-byte envelopes.
**READ:** Attachment includes one pointed-to 56-byte regular-file descriptor and returns the `/dev/lvdN` number.
**READ:** Mounting requires the `pfs` nmount surface and the ten option pairs listed above.
**READ:** Unmounting observes statfs source names and then detaches the corresponding LVD number.
**READ:** Later sandbox exposure uses `nullfs`; S28 records that separate mount surface.
**READ:** Userspace reads image offsets `0x20` and `0x38` before mounting, and can derive length from them.
**INFERRED:** Those reads constrain observable image contents, without proving that complete on-disk PFS support is mandatory.
**READ:** A stronger obstacle making every non-PFS backend impossible is UNKNOWN from these inspected paths.
**READ:** Kernel formatting internals and cryptographic requirements remain UNKNOWN; no backend implementation is selected here.
