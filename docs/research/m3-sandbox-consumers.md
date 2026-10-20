# M3: sandbox-query consumers, PS4 11.00

2026-10-20. **READ**: local static analysis; no execution or console measurement.
**Answer:** all observed 585 consumers select library roots only. However, 602 is
also a data/resource/IPC namespace input and an implicit sandbox-state query;
585=0 does not suppress those consumers. Empty 602 output needs explicit layout
and recovery policy, even with the title jail decision in [architecture 07](../architecture/07-pliki-urzadzenia.md).

## Sources, census and limits

- Read all **413 plain ELF files** under `~/ps4-abi-store/ps4/firmware/11.00`.
  Recursive directory inspection found only `system/common/lib`: no `system/priv/lib`,
  `system_ex` library tree or other library directory is present in this local corpus.
- Source identity/import evidence: `orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f`
  (the chapter-11 lock), `measured/ps4/images/<filename>/kernel.json#kernel.imports.found`;
  Sysmodule, SystemService and UserService instead use `measured/ps4/<module>/kernel.json`.
  Select NID `xeu-pV8wkKs` (585) or `JGfTMBOdUJo` (public word API, raw 602).
  `measured/ps4/libkernel/core.json#functions.<NID>` supplies exports and sampled callers.
- Independently parsed each ELF's SCE symbols, relocations and PLT; enumerated direct
  calls/tails and checked instruction boundaries with LLVM disassembly. Import counts
  agree with pinned orbdata: **29 word importers, 68 calls + 1 forwarding tail**;
  **one 585 importer, Sysmodule, nine calls**. The core.json sample (38 word sites,
  two 585 sites) is not the complete census. No additional query GOT references found.
- All addresses below are **image-relative virtual offsets**, not file offsets;
  filenames omit `.sprx` only. Every behavioural row is **READ**, including untaken
  branch arms. Policy consequences are inferences, not measured compatibility.
  See also [libkernel initialization](s05-init-libkernel.md) and [602 ABI/policy](m3-sandbox-path.md).
- Coverage is these libraries and statically identifiable references, not absent
  executables/privileged modules, arbitrary runtime symbol resolution, or every
  possible numeric sysctl/authinfo/process-type test. No Sony bytes or code retained.

## 585 and libkernel internals (READ)

| Module | Query call offsets | What the result controls |
|---|---|---|
| libkernel | 585: `0x29a89`, `0x2a031`; word: `0x29a96`, `0x2a03a` | Sysmodule bootstrap and conditional UBSanitizer library path. Zero selects `/system/common/lib`; nonzero substitutes the word. No permission/mount/IPC branch. |
| libkernel_sys | 585: `0x2a5f9`, `0x2aba1`; word: `0x2a606`, `0x2abaa` | Same two path choices. |
| libkernel_web | 585: `0x24fa9`, `0x25551`; word: `0x24fb6`, `0x2555a` | Same two path choices. |
| libSceSysmodule | 585: `0x1eb7`, `0x1f3d`, `0x200e`, `0x203e`, `0x20a6`, `0x20d5`, `0x2256`, `0x2743`, `0x2793` | Library path construction, including debug/Neo variants. Zero uses `system`, or `system_ex` in helper `0x2780`; nonzero uses the word. Table metadata independently selects common/priv/common_ex/priv_ex subdirectories and filenames. |

libkernel's public 585 wrapper `0x16be0` tails to raw stub `0x1c30`;
the word wrapper `0x1a7e0` calls raw 602 at `0x1a816` (stub `0x1df0`).
It returns NULL on error, otherwise a terminated string (possibly empty).
The other raw-602 caller, `0x16bb4`, is the exported `sceKernelRandomizedPath`
wrapper (`p2suRCR4KqE`, entry `0x16bb0`): errno translation only, no local callers.
Corresponding raw-602 calls: sys `0x17724`/`0x1b386`, web `0x1b104`/`0x26bc6`.

## Every word importer and call site (READ)

`W` denotes the returned string. With the current successful empty-word policy,
`/W/common/...` becomes `//common/...` (normally `/common/...`), **not** `/system/common/...`.
NULL and an empty string are observably different; several consumers dereference W
without a NULL check. None of these imports is implicitly gated by 585.

| Module | Word call offsets | Controlled behaviour; consequence of empty W |
|---|---|---|
| libSceAbstractLocal | `0x7143` | Caches W in LocalService; constructs/registers `/W` as a sandbox path marker (`0x7220`–`0x728b`). Empty W leaves `/`. Exported `isSandBoxRandomWord` at `0x7c00` classifies paths by registered markers; `GetSandBoxRandomWord` at `0x7d80` returns the cache. This also affects path classification, not just formatting. |
| libSceAsyncStorageInternal | `0x12df`, `0x3fdb` | Per-user database home `/W/priv/home/<uid>` and enumeration `/W/priv/home`; NULL errors, empty W uses `/priv/home`. |
| libSceAsyncStorageInternal | `0xa9d38` | SQLite temporary directory `/W/sqlite`, stat-checked; empty W requires `/sqlite`, otherwise this candidate is discarded and fallback selection continues. |
| libSceContentSearch | `0x7c48` | Empty/NULL selects `/system_data/common/mms/av_content.db` and recovery mode **1**; nonempty selects the sandbox-relative DB path and mode **2**. Mode 2 builds a structured error report; mode 1 calls local corruption reporting (`0xc5353`, `0xc55ac`). A real control-flow difference beyond prefixing. |
| libSceContentSearch | `0xd917`, `0xda77` | Empty/NULL selects `/system_data/common/mms/av_content.db` or `/system_data/priv/mms/av_content_bg.db`; nonempty prefixes the corresponding common/priv path with `/W`. |
| libSceContentSearch | `0xbdc78` | Same SQLite `/W/sqlite` temporary-directory candidate as AsyncStorage. |
| libSceContentSearch | `0xc5bf3`, `0xc8334` | Nonempty W enables rewriting/normalization of recovery paths containing the sandbox prefix; empty/NULL skips that rewriting. Restore-mode path handling and recovery request data respectively. |
| libSceContentSearch | `0xc6087` | Non-system corruption-report API requires **nonempty** W; empty/NULL returns `0x809c1103` (`0xc611c`–`0xc6142`). Mount aliases cannot fix this gate. |
| libSceContentSearch | `0xc725b`, `0xc767a`, `0xc7962`, `0xc7b4b`, `0xc7d3f`, `0xc9e52` | Recovery request file operations under `/W/priv/mms/dbr.db-err`, plus parent-directory handling. Empty/NULL substitutes `system_data`. |
| libSceDiscMap | `0x2343` | UNIX socket connection to `/W/common_temp/sceDiscMapBitmapInfo` (`0x2367`–`0x23b3`). Empty W requires that endpoint at `/common_temp`; this is IPC, not a library path. |
| libSceDtcpIp | `0x28d8`, `0x2c8d`, `0x3280` | Helper SELF `/W/common/lib/swagner.self` passed to service/process operations. Empty W selects `/common/lib/swagner.self`; 585 is not consulted. |
| libSceFont | `0x151e`, `0x98ab`; forwarding tail `0x4d0` | Nonempty W initializes an encoded font-root cache; empty/NULL leaves the default root. Path builder `0x99d0`/`0x9b16` selects cached/default font prefixes. The tail only forwards the API (no local direct callers found). No font permission switch identified. |
| libSceGameLiveStreaming | `0x3352`, `0x464c` | Common temporary output directory and background-image destination (`/W/common_temp`, `gls_lfps_bg_image`); empty W uses `/common_temp`. Source standby images still use `/download0/sce_gls/standby_screen` independently. |
| libSceHttpCache | `0x1636b`, `0xda838` | First constructs `/W` for path translation alongside the supplied path; second selects the stat-checked `/W/sqlite` temp candidate. Empty W means root `/` and `/sqlite`. |
| libSceLibreSsl | `0xee6a6` | CA trust-list file `/W/common/cert/CA_LIST.cer`; only **NULL** falls back to `/system/common/cert/CA_LIST.cer`. Empty W therefore needs `/common/cert`. This can break certificate loading, not change verification permission. |
| libSceLibreSsl3 | `0x11d24b` | Same NULL-only fallback and empty-word certificate-path consequence as LibreSsl. |
| libSceMusicPlayerService | `0x94e8` | Working files under `/W/common_temp/music_player_service`; empty W uses `/common_temp/music_player_service`. |
| libSceNpGriefReport | `0x10cf` | Shared path helper prefixes report files with `/W`; callers such as `0x247`, `0x34b` use `/common_temp/grief_report`. Empty W requires that writable directory. |
| libSceOrbisCompat | `0x3afc4` | Cached system font paths `/W/common/font/<font>`; empty W needs `/common/font`. |
| libSceOrbisCompatForVideoService | `0x11bb5`, `0x16a31` | Same font paths, plus theme resource `/W/common/lib/theme`; empty W needs `/common/font` and `/common/lib/theme`. |
| libScePlayReady | `0x57c81` | Launch/helper path `/W/common/lib/ScePlayReady.self`; empty W needs `/common/lib`, with process/IPC support independently required. |
| libScePlayReady2 | `0x4ef42` | Same behaviour for `ScePlayReady2.self`. |
| libSceProfileCacheExternal | `0x10e6` | Prepends `/W` to a cache-file path returned by service request `0x3150`, then opens it (`0x1165`). Empty W retains a root-based path; broker must return paths valid in the jail. |
| libScePsm | `0xbee1e` | Duplicates/caches W; exposed through the managed environment string path (`0x13ce5f`–`0x13ce7c`). Empty W remains an empty environment value. |
| libScePsm | `0x147597`, `0x17a256` | ICU break-iterator data `/W/common/text_layout/icu/data/brkitr` and font/font2 resources. Checks W for NULL, not emptiness; empty W requires those `/common` resources. |
| libScePsmKitSystem | `0x304` | Caches W and length; helper `0x220` constructs `/W` + supplied resource path. Empty W yields a root-based resource path. |
| libSceSsl | `0x11f4` | CA list path: NULL **or zero length** selects `/system/common/cert/CA_LIST.cer`; empty W already has a valid fallback. |
| libSceSsl2 | `0x35f0c` | Same empty/NULL fallback as Ssl; unlike LibreSsl/LibreSsl3. |
| libSceSysmodule | `0x8a1`, `0x8af`, `0x8fd`, `0x9ee`, `0x9fc`, `0xa4d` | Generic loader tries `/W/priv/lib` and `/W/common/lib`, then `/system` versions, for `.sprx` and `.prx`. Empty W causes extra root probes but preserves the `/system` fallbacks; NULL skips word probes. |
| libSceSysmodule | `0x1ecd`, `0x1f5a`, `0x201b`, `0x208e`, `0x20b3`, `0x20e2`, `0x226a`, `0x2366`, `0x274c`, `0x279c` | Word arms of the nine 585 path tests above; all skipped with 585=0. |
| libSceSysmodule | `0x36e9` | After `/app0/sce_module/libc.prx` fails, tries `/W/common/lib/libc.sprx`, then `/system/common/lib/libc.sprx`. Empty W preserves the last fallback. |
| libSceSystemService | `0x26bc`, `0x2107e` | Web-app launch SELF `/W/common/lib/webapp.self`; timezone lookup uses `/W/priv/settings_app/timezone.dat.env` for nonempty W, `/system_data/priv/settings_app/timezone.dat.env` for empty W. |
| libSceTtsCoreEnUs | `0x760dd` | Resource formatter prepends `/W`; callers include dictionaries under `/common/text_to_speech/{dic,extdic}` (`0x716e6`). Empty W uses root `/common` resources. |
| libSceTtsCoreJp | `0x12279d` | Same formatter/dictionary behaviour (`0x11dda6`). |
| libSceUserService | `0x3ab3` | Formats `/W/priv/home/<uid>`; empty W requires per-user `/priv/home` inside the jail. |
| libSceVnaInternal | `0x101d` | Opens `/W/common_temp/voice_and_agent/tts_cache/party_tts_lpcm.dat`; empty W requires the root-based shared cache path. |
| libSceWkFontConfig | `0x695` | Caches W/length and prefixes resource paths via `0x5c0`; empty W yields `/` + supplied path. |
| libfontconfig | `0xa7c8` | Builds font root `/W`, used for font resource patterns including `/common/font2` (`0xa914`). Empty W needs root-based font resources. |

## Other sandbox queries and mounts (READ)

No module imports raw `is_in_sandbox` (`WaThXSvAQNc`), raw randomized-path
(`n0ErFZ2hmKs`), `sceKernelRandomizedPath` (`p2suRCR4KqE`) or
`sceKernelSandboxPath` (`ASVb7Y-pR4Y`). The last wrapper is syscall **600**,
at libkernel `0x16b80` → `0x1db0`; no local direct callers (also checked sys/web).
No literal jail/prison/sandbox sysctl name was found. Browser HTML/plugin sandbox
labels do not establish a query of the Orbis filesystem sandbox.
AbstractLocal's cached-marker query and ContentSearch's word-emptiness gates above
are the additional identified sandbox-state queries. No observed 585/602 result
chooses whether to mount `/app0`, `/savedata0`, `/download0` or `/temp0`, or grants
kernel credentials. Those title mounts still need provisioning independently;
this is not a census of all mount/authentication APIs.

## Verdict

- **Safe with 585=0:** libkernel, libkernel_sys, libkernel_web and all nine Sysmodule
  tests, given the required `/system` and `/system_ex` libraries. No observed 585
  permission, IPC or feature toggle needs emulating. Sysmodule's independent word
  probes retain `/system` fallbacks; Ssl/Ssl2 also tolerate empty W for certificates.
- **Explicit handling with empty 602:** provision jail-local `/common` resources
  (including certs, fonts, dictionaries and helper SELFs), writable `/common_temp`,
  `/priv/home`, `/sqlite`, and appropriate `/system_data` views. Configure service
  endpoints/broker-returned paths consistently, especially DiscMap's UNIX socket;
  libraries that only format paths are safe only after this layout exists.
  AbstractLocal's `/` marker needs an explicit path-classification policy in the jail.
- **ContentSearch needs a behavioural decision:** empty W selects local recovery
  mode, skips prefix rewriting and rejects its non-system corruption-report API.
  Provide a compatible recovery/service route or explicitly leave that feature
  unsupported; aliases alone cannot preserve the nonempty-word behaviour.
- **Nothing observed needs a random word or its entropy.** Consumers need consistent
  namespaces, valid strings, and sometimes a nonempty-state distinction. Keep 585=0;
  a successful, terminated empty 602 result is viable only with the explicit handling
  above. Returning NULL globally is unsuitable. This does not justify recreating
  the randomized library alias, nor establish 602's unmeasured kernel ABI details.
