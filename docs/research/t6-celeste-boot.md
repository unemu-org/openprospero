# T6: Celeste boot investigation

Initial research 2026-11-02; console record and implementation follow-up
2026-11-03. Task context: `op-q8o.6`, blocker 1; branch `t6/celeste-pcl`.
The initial investigation was read-only. The follow-up implements the two
NonSys reads and measured title numeric denial, with light host validation.
No VM runs, commits, or Beads operations were performed by this agent.

Evidence labels:

- **READ**: inspected original decrypted PS4 11.00 userspace, permitted SFO
  metadata, or repository source. Addresses below are image virtual addresses
  before runtime relocation, not file offsets or live process addresses.
- **MEASURED**: an existing capture or previously recorded console measurement;
  this investigation made no new console/VM measurement.
- **ASSUMED**: an inference, proposed compatibility policy, or unresolved claim.

Only `CUSA11302/sce_sys/param.sfo` was opened from the owner's Celeste dump.
No retail Sony kernel was read or analysed. No Sony binary, bytes, or
disassembly are included in this note.

Blocker 2 research was added on 2026-11-03 after the owner reported that
blocker 1 passes with the new `orbis.ko`. That follow-up is read-only and
proposes no implemented trophy workaround.

## Blocker 1: parental control check

### Finding

**READ + MEASURED:** the immediate blocker is the VM's unsupported **NonSys
integer lookup**, not an absent numeric parental default. ShellCore's
`sceNpPapcCalculateCompoundGamePcl` implementation first reads token
`0x17ac623a5b4a4093`, selector 0, using `sceRegMgrNonSysGetInt`. Before this
change the VM returned `0x800d0203` for every valid NonSys integer request. ShellCore
propagates that error, substitutes compound level **1**, and rejects Celeste's
`PARENTAL_LEVEL=4`. Both authored homebrew SFOs omit `PARENTAL_LEVEL` and can
avoid this failure without a working compound calculation.

**MEASURED:** the owner's title probe returned 0 and 9 through the two NonSys
tokens, while numeric current and initial getters were denied with EPERM.
**ASSUMED, implemented:** the VM resolves the tokens against existing typed
currents `papc_all_ok=0`, `game=9`, and denies the two numeric getters to titles.
The aliases and shared storage remain assumptions: the title cannot compare
the numeric values. Setting `papc_all_ok=1`, removing Celeste's SFO field, or
returning success for arbitrary tokens would conceal the missing contract.

### MEASURED: owner's title console record (2026-11-03 follow-up)

Source: [t6_papc_regmgr.expected](../../tests/experiments/t6_papc_regmgr.expected),
from the owner's run of [t6_papc_regmgr.c](../../tests/experiments/t6_papc_regmgr.c).
The record includes both `run.begin` and `run.end`, title **TMPS10054**, firmware
**11.008.001 / 0x11008001**, and process type **0** from `610(-1)`, carry clear.
The checked-in stamp normalizes the commit to `{commit}`. The already-loaded
`libSceRegMgr.sprx` was handle 39; all three requested getters resolved by name.

| Original getter / input | MEASURED result |
| --- | --- |
| `GetInt(0x03800a00)` and `GetIntInitVal(0x03800a00)`, before and after | Every rc `0x80020001`, saved libkernel errno **1 / EPERM**, guards intact, four-byte sentinel untouched; no valid value. |
| `GetInt(0x03800100)` and `GetIntInitVal(0x03800100)`, before and after | Same denial, intact guards and untouched output; no valid value. |
| `NonSysGetInt(0x17ac623a5b4a4093, 0)` | rc **0**, errno **0**, value **0**, guards intact. |
| `NonSysGetInt(0x6b9c6df7f846f043, 0)` | rc **0**, errno **0**, value **9**, guards intact. |

All ten calls completed with `guard_error=0`. Both comparison records have
`all_ok=0` and stability/equality **-1**: they establish neither numeric/token
equality nor numeric-current stability. Denial is not a numeric value of zero.
The probe made no setter, reset, raw RegMgr, identity-change or wholesale read.

**ASSUMED:** token `17ac…` aliases numeric `0x03800a00`, token `6b9c…` aliases
`0x03800100`, and both views share storage. The userspace reader/writer roles
below and the pre-existing defaults support this implementation choice; the
new title record does not measure those relationships. The exact retail
permission predicate, system-context values on this run, mutability coherence,
and first-boot provisioning origin also remain unmeasured. Earlier numeric
surveys used a different process context and do not override this title denial.

### Reproducible sources

**READ:** all firmware images came from
`~/ps4-abi-store/ps4/firmware/11.00/`. Abbreviations in this note:

| Name | Relative image | SHA-256 |
| --- | --- | --- |
| C | `system/vsh/SceShellCore.elf` | `5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b` |
| G | `system/common/lib/libSceRegMgr.sprx` | `ef1b035c17eb031df91f96d4b84ccf95ac8bb8acde6b44d96885e2fcc3f6d298` |
| P | `system/common/lib/Sce.Vsh.Np.Papc.dll.sprx` | `0d87155329d6bf57f3ce781d06706cc03676d01f0f7ee6a1e8a3d0f34df417f2` |
| R | `system/common/lib/Sce.Vsh.Registry.dll.sprx` | `36a4528fdec0649a7be20d6c96187fc31296b716e58f52b75c1e29bb49654e0e` |
| I | `system_ex/app/NPXS20001/eboot.bin` (ShellUI native) | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |
| A | `system_ex/app/NPXS20001/psm/Application/app.exe.sprx` (ShellUI managed/AOT) | `ee0ca655725205d7f4bd401f18e40557de8a43c7bec96d42a417a192815e1c9c` |

Original images were parsed/disassembled read-only. Managed method names were
joined to AOT method-address tables using the existing metadata reader in
`tests/experiments/host/regmgr_keys.py`; ELF dynamic symbols, relocations and
native call targets were inspected independently. Research helpers remained
outside the repository under `/private/tmp`.

**MEASURED (existing VM capture):** private
`/Volumes/Dane/orbkit-dev/private/celeste1-terminal.txt:2483–2498` records
`CUSA11302`, `category=gd`, BIG_APP, one logged-in user, the compound calculation
returning `800d0203`, source lines 280, 287 and 2942 in `process_check.cpp`, and
LNC returning `0x80a4000e`. The logged `pc=0` does not suppress the reached
parental check. No new runtime trace was taken here.

### Which module implements the calculation

**READ:** the native function named by that log is **statically linked into
ShellCore**, C+`0xddad70`; its launch callers make direct calls there. It is
not a named `sceNpPapcCalculateCompoundGamePcl` dynamic export of
`libSceNpCommon.sprx` or a standalone native Papc library in this firmware.

There is a **managed facade**, P's
`Sce.Vsh.Np.Papc.NpPapc.sceNpPapcCalculateCompoundGamePcl`, with its AOT body
at P+`0x110`. It calls a managed internal-call wrapper. ShellUI's internal-call
registration pairs the `_sceNpPapcCalculateCompoundGamePcl` name at
I+`0x8f76fb` with native implementation I+`0x374740`; the registration pair is
at I+`0xb14930/0xb14938`. That implementation follows the same compound
calculation as ShellCore. This distinction matters for a future probe: a C
payload cannot assume that loading P supplies a native export resolvable by
that public-looking name.

### Calculation and registry dependencies

**READ:** C+`0xddad70` accepts an output pointer, rejects NULL with
`0x8055b605`, calls C+`0xddd7c0`, and publishes the first word of the calculated
record only after success. C+`0xddd7c0` invokes the compound worker
C+`0xddd3e0`. The game-specific vtable at C+`0x13db0d8` selects the merge
helper C+`0xddd7e0` and per-user getter C+`0xddd810`.

The worker initializes game level to **0**. It reads the global override,
then enumerates up to four logged-in users through C+`0x5e2fd0`. It checks
each user's eligibility through C+`0xdde370`, obtains a game restriction for
eligible users, and merges the **smallest nonzero** level. An ineligible
user contributes zero; no effective restriction leaves zero. A nonzero
global override returns success with zero before user enumeration. Negative
errors from the reached helpers propagate.

| Evidence | Reached dependency | Call site / behaviour |
| --- | --- | --- |
| READ | `sceRegMgrNonSysGetInt(0x17ac623a5b4a4093, 0, out)` | C+`0xdde1e0`: token at `0xdde1f7`, call `0xdde217`; a negative result propagates through `0xddd449` to `0xddadb5`. A nonzero returned value disables the effective restriction. This is the first registry read, even with no logged-in users. |
| READ | UserService's cached per-user game level | C+`0xddd839` → `0xdded90` → `0x5d9c10`. The latter selects UserService field `0x839` through `0x5d1b80`; it is not a new numeric RegMgr ID. |
| READ | `sceRegMgrNonSysGetInt(0x6b9c6df7f846f043, 0, out)` | Only when the successful per-user getter returns `-1`: C+`0xddd845–0xddd853` → `0xdde6a0`, token at `0xdde6b7`, call `0xdde6d0`. Supplies the device game level. |
| ASSUMED | First token aliases `0x03800a00`, `SECURITY_PARENTAL_papc_all_ok` | Its boolean role matches the numeric emergency-switch writer at C+`0xdde610` / I+`0x3781a0`. No direct token-to-ID table was found in inspected userspace. |
| ASSUMED | Second token aliases `0x03800100`, `SECURITY_PARENTAL_game` | Its device-game fallback role matches the numeric game writer C+`0xdde8b0` / I+`0x378440` and template initialization C+`0x5f1df8`. Requires the paired read measurement below. |

**READ:** account eligibility is separate from the game threshold. The helpers
at C+`0xdde110` and `0xdde370` use NP Manager account type, offline-account and
subaccount predicates. C+`0x5ce050` excludes the user-ID class whose upper
nibble is `3`. Do not force every account to be eligible or synthesize a
different user to repair the registry lookup.

**READ:** this game calculation has no direct `sceRegMgrGetStr` or binary
getter, and reads no SFO itself. The adjacent Papc code contains numeric
getters for BD/DVD/browser/VR, for example C+`0xdde725`, `0xdde73d`,
`0xdde795`, `0xdde7e5`, `0xdde835`; those belong to other vtables and are
not dependencies of the game merge. Likewise `USER_01_16_PARENTAL_game_age_limit`
(`0x07805c07` for slot 1) is a separate age-level setting, not this function's
SFO threshold or a replacement for either NonSys token.

**READ:** G+`0x14a0` exports `sceRegMgrNonSysGetInt`. At G+`0x14c5–0x14eb`
it builds a 16-byte packet: u64 token at +0, u32 selector at +8, u32 integer
output at +12; it calls syscall 532, operation `0x19`, numeric ID 0. It copies
the integer to the caller only if transport and result-word status both
succeed (G+`0x150d–0x1517`). A VM result-word error therefore reaches Papc
without supplying a valid integer.

The formal error name is `SCE_REGMGR_ERROR_PRM_REGID`, as recorded from
R+`0x32ba7` in [t2-regmgr.md](t2-regmgr.md#owners-read-only-console-results).
**READ:** in this VM it means an **unmapped identifier/token**, despite the
numeric key existing. Calling it “entry not found” must not imply that retail
has the same absence/access/error policy for every caller.

### SFO comparison and the two homebrew success paths

**READ:** only these metadata files were opened:

- Celeste: `/Volumes/Dane/PS4/CUSA11302/sce_sys/param.sfo`.
- Menu: private `s28-svc-r7/runs/svc7/iso/title-apps/TMPS10070/sce_sys/param.sfo`.
- Loop: private `dev1/runs/loop-dev/iso/title-apps/TMPS10071/sce_sys/param.sfo`.

The latter paths are under `/Volumes/Dane/orbkit-dev/private/`. The integer
fields have SFO format `0x0404`; `CATEGORY` has format `0x0204`.

| Field | Celeste / CUSA11302 | Menu / TMPS10070 | Loop / TMPS10071 |
| --- | --- | --- | --- |
| `CATEGORY` | `gd` | `gd` | `gd` |
| `APP_TYPE` | 1 | 1 | 1 |
| `PARENTAL_LEVEL` | **4** | **absent** | **absent** |
| `ATTRIBUTE` | `0x00800020` | 0 | 0 |
| `SYSTEM_VER` | `0x06508000` | 0 | 0 |

**READ:** the SFO-based no-package path matching the capture's source line
**2942** is C+`0x3c854c–0x3c8686`:

1. It reads `SYSTEM_VER` separately, then `PARENTAL_LEVEL` into an integer
   initialized to zero (C+`0x3c854c–0x3c8568`). A negative metadata-get result
   exits this helper with success before calculating a compound level.
   The SFO integer getter C+`0xb20d80` returns `0x80bd0005` when it cannot
   find the field (C+`0xb20ebd–0xb20eed`). An absent homebrew field therefore
   **skips** this calculation on this path.
2. For Celeste the field exists, so C+`0x3c858e` calls C+`0xddad70`.
3. On calculation failure it logs source line 280 and substitutes **1**
   (C+`0x3c85a9–0x3c85cc`). Zero compound level allows launch; otherwise the
   level must be at least the title's `PARENTAL_LEVEL` (C+`0x3c8630–0x3c863a`).
4. `1 < 4` logs source line 287, then **2942** (C+`0x3c866e`), and returns
   `0x80a4000e` at C+`0x3c8686`. This reproduces the captured sequence.

**READ:** a database-based launch path reads `PARENTAL_LEVEL` from AppInfo,
retaining **0** when no integer field is present (C+`0x3c1cf2–0x3c1d29`),
then calculates unconditionally at C+`0x3c26aa`. On failure it substitutes
1 and compares against the metadata level at C+`0x3c26df–0x3c270c`. Here a
homebrew level of 0 **passes**, even if the calculation logs the same error.
Another database path uses C+`0x3c8096–0x3c80c6` and `0x3c83a6`.

**ASSUMED:** the owner's successful homebrew runs used one of these inspected
paths; no new trace was taken to assign each run to a particular call site.
Both paths explain success without assuming that TMPS title IDs receive a
special exemption. `CATEGORY=gd`, `APP_TYPE=1`, BIG_APP classification and the
logged `pc=0` do not explain the difference. No causal claim is made for the
other differing SFO fields.

### VM implementation before the 2026-11-03 change

**READ:** `kernel/sys/compat/sce/sce_regmgr.c`:

- `regmgr_nonsys_int()` validates the output packet, distinguishes the all-ones
  invalid hash, and then always returns `SCE_REGMGR_PRM_REGID`. No integer token
  aliases a numeric key. The `0x19` dispatch logs “unmapped integer token”.
- `regmgr_nonsys_str()` implements one separate alias only: NP environment
  token `0x6b976df7f847ea43`, selector 0, to numeric string key `0x19800000`.
  It provides a precedent for sharing the numeric typed reader, not evidence
  that parental integer aliases have already been measured.
- `regmgr_read()` finds numeric keys in generated policy and returns current
  or initial bytes, consulting persistent overrides for mutable keys. Missing
  IDs and unavailable currents remain explicit errors.
- `regmgr_prepare()` refuses setters for keys without an overlay offset.
  Merely having a numeric default does not make a key mutable.

**READ + MEASURED (existing survey provenance):**
`runtime/policies/regmgr.toml`, compiled by `tools/contracts/regmgr.py` into
`sce_regmgr_policy.h`, contains:

| Numeric key | Current on a fresh VM / InitVal | Provenance and limitation |
| --- | --- | --- |
| `0x03800100`, `SECURITY_PARENTAL_game` | 9 / 9 | Initial getter value recorded by the 2026-10-23 original-library wide survey. Reusing InitVal as a fresh current is the existing policy, not a measurement of pre-setup retail state. |
| `0x03800a00`, `SECURITY_PARENTAL_papc_all_ok` | 0 / 0 | Same provenance and fresh-current limitation. |
| `0x07805c07 + slot_index * 0x10000`, `USER_01_16_PARENTAL_game_age_limit` | 21 / 21 before an override | InitVal measured in `s27_regmgr_user_template.expected#seq=219`; its current provenance is explicitly assumed in policy. There are 16 registry slots, not account-ID-indexed keys. |

**READ:** the two system keys have `SCE_REGMGR_NO_OVERLAY`, so their original
numeric setters currently return NOTSUPPORTED. The USER template is mutable
and persistent. [s28-regmgr-persist.md](s28-regmgr-persist.md) describes the
existing per-Sony-jail store: USER fields and seven admitted settings, two
bounded generations under `/system_data/settings`. That persistence work does
not implement either parental NonSys token or make the two system keys writable.

**READ:** `tests/orbis/test_sce_regmgr.py::test_other_integer_tokens_do_not_map_to_numeric_keys`
preserves errors for seven **different** startup tokens and the all-ones
control. Neither parental token is among those seven. The old raw-token
measurements in [t2-regmgr.md](t2-regmgr.md) cannot establish their values or
mapping; the NP string investigation also demonstrates why original library
calls are preferable to a guessed raw packet. Existing numeric getter tests
cannot demonstrate that Papc's NonSys lookup works.

**READ, issue context from repository references:** `op-mol.40` concerned typed
writes, coherent users and evidence-backed state; see
[t2-diag-r61.md](t2-diag-r61.md). `op-hdt.22` is referenced by architecture
chapter 07's 2026-10-31 registry amendment as the proper-path follow-up to the
assumed persistence format. Neither reference proves a parental token mapping
or a first-boot provisioning value. No live Beads record was opened or updated,
honouring the request for no Beads operations; live descriptions/statuses are
not independently asserted here.

### Userspace writers, defaults, and first boot

**READ:** these are real userspace writers, not hypothetical kernel defaults:

| Writer | Evidence |
| --- | --- |
| Device game level | I+`0x378440` passes its supplied integer to `sceRegMgrSetInt(0x03800100, value)`. C+`0xdde8b0` has the equivalent setter. |
| Emergency/all-OK switch | I+`0x3781a0` normalizes its boolean argument and calls `sceRegMgrSetInt(0x03800a00, value)`; C+`0xdde610` is equivalent. |
| Papc device-setting entry | I's internal-call registration at `0xb149b0/0xb149b8` binds `_sceNpPapcSetDeviceParentalControlRegistry` to `0x374d80`; its game branch at `0x374db6` reaches `0x378440`, followed by Papc recalculation at `0x374ea7`. |
| Emergency-setting entry | I+`0xb149c0/0xb149c8` binds `_sceNpPapcSetEmergencySwitchRegistry` to `0x374ed0`, which reaches `0x3781a0` and requests recalculation. |
| Cached initial user game level | C+`0x5ef280` loads the user template. Its tail reads numeric device game key `0x03800100` at `0x5f1dfc/0x5f1e01`, using literal **9** if that read fails (`0x5f1e08`). This initializes cached field +`0x660`; it is a read/fallback, not a SetInt creating that system key. |

**READ:** ShellUI's parental settings include
`ParentalControlHandler::updateDefaultPapcValue` (A+`0x4af900`) and the
all-OK confirmation callback (A+`0x4b4470`). These provide settings UI context;
the native writers above are the firm key/type anchors. “Default” in the
method name does not establish a factory provisioning sequence.

**READ:** InitialSetup `Plugin::Start` (A+`0xe97080`), `Plugin::Stop`
(A+`0x379920`) and `PageComplete::OnPress` (A+`0xe99e10`) were inspected.
They do not expose a direct write of either parental key. Calls through
frameworks/indirect dispatch mean this is **not** an exhaustive proof that
first boot never writes them. The existing setup/persistence research proves
that setup completion and user currents are written; it does not identify a
first-boot writer for these two system parental keys.

**MEASURED (prior console survey):** both numeric keys have successful,
non-marker InitVals, 9 and 0. **READ:** userspace also ships the game fallback
9 and setters accepting supplied values. **ASSUMED / unresolved:** the keys
exist before interactive setup, and the two NonSys views share those numeric
currents. Neither a successful InitVal read after setup nor a shipped fallback
proves whether retail installed a database default, performed an earlier
initialization write, or wrote it during setup. Do not describe any one of
those mechanisms as measured. A registry read failure can occur even after
successful setup because the VM rejects the token before consulting the store.

### Targeted read-only console probe design (steps 1 to 3 now recorded above)

**ASSUMED, proposed experiment:** use the owner's existing experiment host and
the **original** loaded `libSceRegMgr` exports. Do not resolve the calculation
as a native export from P, read a registry database wholesale, or inject
setters/reset/control operations. Keep the allowed values limited to these
two nonpersonal parental settings; record user-dependent outputs only if the
owner later authorizes that separate extension.

1. Resolve `sceRegMgrGetInt`, `sceRegMgrGetIntInitVal`, and
   `sceRegMgrNonSysGetInt` from G. Use guarded four-byte output objects,
   reset sentinels before each call, clear/save errno and retain each rc.
   A failed getter's sentinel is not a registry value. Record firmware,
   image/build identity and actual host process class without changing identity.
2. Read numeric current and InitVal for `0x03800a00` and `0x03800100`, and
   original NonSys current for each corresponding candidate token, selector
   **0**. Keep both tokens as u64; the numeric syscall ID is not the token's
   low word. No raw syscall reconstruction is necessary for this comparison.
3. Repeat the numeric reads after the token reads to detect a changing
   snapshot. Report equality only when all compared calls succeed. Stable
   `token(17ac…)=numeric(03800a00)=0` and
   `token(6b9c…)=numeric(03800100)=9` supports the proposed baseline and alias
   pairs in that console state. One equal snapshot supports an alias; it
   does not prove universal access policy or shared mutable storage.
4. Stronger alias evidence can use owner-selected, already-existing different
   settings states or passive observation of ordinary Settings UI changes.
   The probe remains read-only; it neither changes nor restores settings.
   Correlated numeric/token changes distinguish a shared current from an
   accidental equal default. If ordinary-host NonSys calls fail, retain that
   result and use an owner-authorized observation of the original ShellUI or
   ShellCore caller; do not spoof a privileged process to obtain success.
5. To resolve first-boot origin, passively observe original userspace syscall
   532 calls during an independently planned fresh-install/setup session:
   timestamp, module-relative caller PC, operation, numeric ID or token,
   selector, transport status, result status, and only these integer values.
   Take paired reads before InitialSetup, after setup, and after first login.
   Successful pre-setup reads establish availability before interactive setup.
   Attributing creation to a setup writer additionally requires a successful
   observed SetInt/reset/category operation and its caller. An earlier writer
   must not be mislabelled as a shipped database default. No reset of the
   owner's existing console is part of this design, and no kernel inspection
   is required.

The failed seven-startup-token raw probe is not a negative measurement of
these original-library parental calls. The experiment must preserve access
errors, distinguish rc from transport success, stop on guard damage, and make
no generalization from inaccessible or failed reads.

### Original proposal (2026-11-02; broader mutable-state work deferred)

**ASSUMED, design proposal; no implementation in this task:**

1. Add an exact, firmware-scoped NonSys integer resolver for the two proven
   token/selector pairs. If the paired observations confirm the candidates,
   resolve `0x17ac623a5b4a4093/0` to `0x03800a00` and
   `0x6b9c6df7f846f043/0` to `0x03800100`. Reuse the numeric typed **current**
   reader and its errors/persistence domain; do not maintain parallel token
   values. Unknown tokens/selectors, invalid hashes and malformed packets
   retain explicit errors. If measurements contradict the aliases, model the
   observed view/access contract rather than forcing numeric equality.
2. For a fresh ordinary baseline, retain numeric all-OK **0** and device game
   level **9**, with the provenance distinctions above. They already exist;
   the missing work is access through the NonSys view. All-OK 1 would globally
   disable restrictions. The calculation may legitimately return 0 or a
   qualifying user's level; do not hard-code a compound result of 9 or force
   it to match Celeste's 4.
3. Support the demonstrated numeric setters and coherent readback for these
   settings through the existing per-jail mutable registry mechanism, subject
   to the measured access contract. Preserve InitVals separately. Expanding
   the mutable policy/layout requires an explicit migration decision for the
   existing versioned persistent records; adding offsets must not silently
   invalidate the owner's provisioned users. The existing 216-field USER
   template needs no extra invented parental field or fabricated account.
4. Once code work is authorized, test original-wrapper packet semantics,
   each confirmed alias, numeric-to-token current coherence, errors without
   output modification, user/jail isolation, and persistence migration. Keep
   tests for the unrelated seven startup tokens. A launch regression should
   cover absent, 0, and 4 SFO levels, genuine restrictive levels, the all-OK
   switch, and multiple eligible users. Then an owner/supervisor VM run can
   check that the specific compound error disappears and original LNC moves
   beyond this check. Passing blocker 1 does not establish that Celeste boots
   or predict its next missing contract.

### Validation of the initial research change (2026-11-02)

**READ:** cross-checked the captured source line 2942 against
C+`0x3c866e`, both token call sites against G's wrapper and the VM's `0x19`
handler, SFO absence against both launch variants, registry names against R's
metadata, and default/current provenance against the generated policy and
prior survey notes. Only this research note was added. Documentation-only
validation used `git diff --check`; no tests, builds, VM/console runs, Beads
commands, commits, architecture edits, or ADR edits were performed.

### 2026-11-03 implementation and scope

**READ:** `sce_regmgr.c::regmgr_nonsys_int()` now accepts exactly the two
measured tokens with selector 0 and numeric syscall ID 0. It validates the
original wrapper's 16-byte packet and calls the existing typed current reader
for the ASSUMED numeric alias. Only the four-byte output at packet offset 12
is copied back; token and selector remain untouched. Unknown tokens/selectors
and nonzero numeric IDs return PRM_REGID; the existing all-ones invalid-hash
case returns PRM_HASH. NULL, size and memory faults retain explicit errors.
Supported reads no longer emit an unsupported-token diagnostic.

**READ + MEASURED:** numeric operations 2/7 for exactly `0x03800a00` and
`0x03800100` now return native **EPERM** to a title without modifying the value
or result word. This is checked at the numeric syscall boundary; it does not
deny the separately measured NonSys view. Other keys and operations retain
their existing policy.

**ASSUMED:** numeric access is admitted only for `!sp->title && sp->ptype == 2`,
using the existing process profile under its shared lock, matching other
system-only APIs. This is a compatibility boundary, not a measured retail
capability-bit test. **READ:** `runtime/policies/authinfo.toml` already gives
`/system/vsh/SceShellCore.elf` ptype 2, from
`t2_authinfo_services.expected#SceShellCore pid 41 610`; `sce_authinfo_exec()`
sets `title=false` for that listed profile. ShellCore therefore retains its
numeric game read at C+`0x5f1e01` and its other inspected parental reads. The
default title profile is ptype 0. No path profile, authinfo capability, user,
or registry default was changed. Admission for other unmeasured process
classes is not inferred from this title record.

No setter admission, overlay size, persistent schema or backing-store format
changed. The two aliases reuse existing currents instead of keeping token-only
values; that storage relationship remains explicitly ASSUMED. The wider
mutable-setting and migration work in the original proposal is deferred.
No Celeste launch success is claimed without a subsequent authorized VM run.

**READ (validation design):** the host suite executes production handlers with
bounded user-memory and identity doubles. Modeled original-wrapper calls
test native EPERM versus the result-word error channel, copying NonSys output
only after success. A temporary synthetic policy changes currents to **1/6**
while keeping InitVals **0/9**, proving that token reads use typed currents
rather than literal measured answers or InitVals. Other cases cover both
tokens, unknown tokens, selectors, packet/header guards, size/copy faults,
title/system numeric access and untouched output on rejection.

The RegMgr guest group now checks a ptype-0 title's NonSys values and numeric
EPERM without changing its identity; the optional original-library title gate
has matching expectations. System numeric access is covered by host identity
tests. Guest assertions were prepared, not run.

**MEASURED (HOST), 2026-11-03:** `python3 tests/orbis/test_sce_regmgr.py`
passed **43 tests**; `python3 tools/contracts/test_regmgr.py` passed **6**;
`python3 tools/contracts/test_contracts.py` passed **83** (the latter emitted
subprocess/file ResourceWarnings, with no test failures). Both changed guest
C sources passed freestanding x86-64 FreeBSD syntax checks with
`-Wall -Wextra -Werror`; `sh -n tests/orbis/regmgr_guest.sh` and
`git diff --check` passed. No kernel build, VM run, `tools/check.sh`, console
run, Beads operation, architecture/ADR edit, or commit was performed.

## Blocker 2: trophy install

### Finding and observed failure

**READ:** `0x805516f9` means
**`SCE_NP_TROPHY_ERROR_NPCOMMSIGN_NOT_FOUND`**. This is a missing NP
communication-signature object, not the name of a TRP decryption error.
The error name/value association is in the managed Field/Constant metadata
of `system/common/lib/Sce.Vsh.Np.Common.dll.sprx` (the constant at image
VA `0x62aa8`). The reached native implementation is linked into **ShellCore**,
not an RPC made by ShellCore through the public `libSceNpTrophy` client.

**MEASURED (owner's existing VM capture):** private
`/Volumes/Dane/orbkit-dev/private/celeste2-terminal.txt:2367–2415` records
`CUSA11302`, `gd`, BIG_APP, `ns=1`, one logged-in user, and the failure cascade:
`sceNpTrophyVshPromote` at source line 4504, `trophyInstall` at 4664,
`prepareBigMiniAppLaunch` at 4869, then `mountApp0Dir`, `initializeApp0Dir`
and LNC `launchApp`, all with `0x805516f9`. The owner separately reports
that the parental check now passes. This investigation made no new run.

**READ + ASSUMED attribution:** the static call path explains this result
without a refused decryption ioctl: the loose-file promoter supplies no
communication signature, while the VM deliberately reports a genuine CEX
product identity. ShellCore explicitly rejects that combination. The capture
does not contain an instruction trace identifying the precise return PC;
the attribution follows the original control flow and current VM source.

### Additional reproducible userspace sources

All addresses use the same unrelocated image-VA convention as blocker 1;
**C** continues to mean the ShellCore image/hash listed above. Additional
images under `~/ps4-abi-store/ps4/firmware/11.00/`:

| Name | Relative image | SHA-256 |
| --- | --- | --- |
| T | `system/common/lib/libSceNpTrophy.sprx` | `adc2f8e2e844b481174a8455fd11909d0f452d4bfa150a1c103070879ea14413` |
| N | `system/common/lib/Sce.Vsh.Np.Common.dll.sprx` | `9f716e30a013e056b8ff4957d31d28a2b26fd0b983d6f3a12d7932c9f04c2bc7` |
| K | `system/common/lib/libkernel_sys.sprx` | `34aa4adaeaa38dea94369d1b110cae069ded4b8749d3080f8850942a743e40d5` |

Only userspace call flow, symbols, metadata and relocations were inspected.
No key was extracted, used or derived; no TRP, ESFM, `npbind.dat` or
`nptitle.dat` from Celeste was opened. In particular, the contents and actual
encryption state of Celeste's trophy archive remain uninspected.

### ShellCore's promotion path and the exact local rejection

**READ:** the launch site C+`0x3e0152` directly calls C+`0x722d40`, the
`sceNpTrophyVshPromote` wrapper. Its arguments include promotion type **4**,
mode **0**, the launch title ID, and the constructed source path ending in
`/sce_sys` (C+`0x3e0044–0x3e0053`). C+`0x3e0159` branches on a negative
result to C+`0x3e01e2`; C+`0x3e01f0` supplies source line **4504** and
C+`0x3e01ff` selects the exact error text in the capture. Handle cleanup
does not turn that result into success; C+`0x3e0230` supplies source line
**4664** for the next error.

The relevant chain is:

| Stage | READ implementation and consequence |
| --- | --- |
| Validate promotion | C+`0x722d70` checks service initialization, handle, promotion type, mode and a nine-character title ID. C+`0x722e27` checks the explicit `NPXS29996/NPXS29997` exemption in C+`0x745740`. `TMPS10071` and `CUSA11302` are not exempt IDs. |
| Open source | C+`0x722a72` calls `StoragePromoter::OpenForPromote`, C+`0x7254a0`. Type 4 takes C+`0x72551b`, selecting source kind **2** at C+`0x725550`. C+`0x817950`, through C+`0x817abc`, constructs the filesystem source at C+`0x868af0` and opens it at C+`0x868be0`. Source kind 1 instead constructs the package source at C+`0x869920`. |
| Enumerate | C+`0x8180f0` merges source entries; the filesystem source's `InitEntries`, C+`0x868d60`, enumerates the `trophy` subdirectory and accepts `trophyNN.trp` filenames. Its name checks are at C+`0x868ca0` and C+`0x868f11` onward. Thus the usual entry is `sce_sys/trophy/trophy00.trp`; the reader is not restricted to slot 00. |
| Open an entry | `PromoteEntry`, C+`0x725860`, calls C+`0x818680` at C+`0x7258de`. Its file-open worker C+`0x818760` opens the filesystem entry at C+`0x818884`, obtains bind information at C+`0x8188b8/0x81890b`, then calls C+`0x745d00` at C+`0x818939`. It propagates that failure at C+`0x818940`. |
| Require a signature on CEX | C+`0x745d00` calls C+`0x7456e0`, which calls the imported `sceKernelIsGenuineCEX`. If true and the communication-signature pointer at object offset `0x18` is NULL, C+`0x745d5c` returns **`0x805516f9`**. The communication-ID pointer is at offset `0x10`; the constructor C+`0x745b30` initializes both pointers to NULL. |

There are later checks of the same communication-info contract:
C+`0x819278` during promotion-info construction and C+`0x725d48` in
`PromoteFile`. The related helper C+`0x745d80` also has the missing-signature
return at C+`0x745e54`. The first entry-open check already suffices to explain
the capture, before parsing or decrypting its configuration.

### TRP, npbind and nptitle are different inputs

**READ:** the filesystem source does **not** read the title's `npbind.dat`
or `nptitle.dat` to supply this signature. Its vtable at C+`0x13b6170`
selects C+`0x8693c0` and C+`0x8693d0` for the two bind-data methods
(slots `0x48/0x50`); both return success without supplying an object.
C+`0x817cb0` and C+`0x818a10` combine the optional base/patch bind data.
With none supplied, C+`0x81be20` constructs a default `BindInfo`;
`VerifyTrophyCommInfo` at C+`0x81b950` takes its no-bind branch at
C+`0x81b9c2`, leaving both metadata pointers NULL at C+`0x81b9d2`.
C+`0x81bab0` transfers those pointers into the communication-info object.
This reaches the CEX rejection above. Adding a loose `npbind.dat` beside
the SFO would not make these no-op source methods consume it.

**READ:** the package source is different. Its vtable at C+`0x13b62a8`
selects C+`0x86b210` and C+`0x86b380`; these read package metadata entries
into the NP-title and NP-bind parsers (C+`0x832d70`, C+`0x82fae0`).
`BindInfo` uses the title/bind objects to verify the communication binding
and supply the communication ID/signature, C+`0x81b993–0x81b9dc`.
These signatures are metadata, not a key that should be invented by the VM.

There are also general NP metadata readers outside that filesystem source:
the NP-bind helpers name `npbind.dat` relative to a supplied directory at
C+`0x82f8c7`, `/system_data/priv/appmeta/%s/npbind.dat` at C+`0x82f7cc`,
and `%s/app0/sce_sys/npbind.dat` at C+`0x82f925`. The NP-title reader has
corresponding path strings at C+`0xfdbf83/0xfdbfac/0xfdbfb8`.
Their existence is not evidence that type-4 promotion reads these files.
No conclusion about whether Celeste's copies exist or are valid is drawn
from this research.

### Crypto boundaries: input ESFM versus VM-created trophy storage

**READ:** the TRP container has an ordinary reader, C+`0x743e20`, which
reads the header and entry table at C+`0x743f20/0x744200`, converts their
integer fields, and checks bounds. There is no whole-TRP decryption request
in this reader. Configuration entries can be plaintext **SFM** or encrypted
**ESFM**: the filename classifier C+`0x7ef550` recognizes `TROPCONF.SFM`,
`TROPCONF.ESFM` and localized `TROP…` variants. The configuration opener
C+`0x742770` selects the encrypted-entry implementation for encrypted input;
the plaintext implementation at C+`0x742610` asserts that its input is not
encrypted.

**READ:** encrypted-entry initialization C+`0x742df0` selects a built-in
key according to the encrypted-entry header and console classification.
It calls encrypted-stream initialization at C+`0x7527a0` → C+`0x7523c0`;
that code combines the communication ID with the supplied key using local
AES code. Reads use C+`0x7525f0` → C+`0x82eec0` → C+`0xcf8c50`;
the corresponding encryption helper is C+`0xcf8a20`. The block routines
include AES instructions at C+`0xcf8650/0xcf8690`. This is userspace AES,
not an `npdrm`, SBL or generic crypto-device ioctl. No secret value or
key-derivation recipe is recorded here.

**Policy consequence:** that ESFM path depends on a Sony-provided built-in
key, not just the public title/communication ID. Allowing the original
userspace to execute that decryption is still using a Sony key. It conflicts
with [ADR-016 decision 1](../adr/ADR-016-save-and-package-images.md).
There is no ciphertext-to-plaintext device boundary in this path where the
VM could instead use its own key. **ASSUMED:** commercial Celeste trophies
may contain ESFM; neither the capture nor this permitted inspection proves
that this particular archive does. The present error occurs earlier and
does not establish any attempted ESFM decryption.

**READ, separate later boundary:** trophy storage also has a `sealedkey`
sidecar, named by C+`0x7353a0/0x735870`. The storage creation worker
C+`0x819850` can call C+`0x8bab90` at C+`0x819967` to generate a **96-byte**
record with `/dev/sbl_srv` ioctl **`0x40845301`**, a **132-byte** envelope
(C+`0x8babc0/0x8babc7`). Reading a record at C+`0x819460` calls
C+`0x8bac20`, which uses **`0xc0845302`** at C+`0x8bac61/0x8bac7a` to
obtain a **32-byte** key; the status word is at envelope offset `0x80`.
The device is opened at C+`0x8bab4f`. The image branch calls
`sceFsCreatePfsTrophyDataImage` at C+`0x819938`. These are storage operations,
not a mechanism for decrypting title ESFM. Their full filesystem/image
contract has not been established by this bounded trace.

**READ (VM):** `sce_sbl_srv.c/.h` implements save generation **`0x40845303`**,
conversion **`0xc0845302`** for its tagged VM records, and the two authorized
keystone checks. Trophy generation **`0x40845301`** is currently unsupported
and would return **ENOTTY**; conversion refuses foreign records. This is a
concrete possible later gap, not the cause of `NPCOMMSIGN_NOT_FOUND`.
`sce_npdrm.c` answers only its empty-license query and explicitly refuses
other requests; none was identified on the failing path. Extending either
device to pretend to decrypt ESFM would answer a call that this reader
does not make.

### Identity, registry, users and IPC

**READ (current VM identity):** `sce_sysctl.c` supplies a deliberately
synthetic `machdep.idps`, with product code **`0x0183`** and other bytes zero;
its comment explicitly labels the retail selection **ASSUMED**. No console
IDPS was copied. K+`0x1c800`, `sceKernelIsGenuineCEX`, reads this sysctl at
K+`0x1c833` and returns true for product codes **`0x0183 <= code < 0x0192`**
(K+`0x1c83c–0x1c85a`). C+`0x7456e0` uses that predicate. Thus an existing
VM assumption triggers this userspace signature requirement. This is an
identity mismatch for unsigned loose-file promotion, not evidence that
`sysctl` itself returned the wrong errno or packet size.

**READ:** no RegMgr lookup or NP-account-ID test supplies the missing
signature on the inspected type-4 prefix. Its immediate requirements are
initialized Trophy service state (C+`0x7223f0`), valid arguments, readable
source entries, bind information if required by the chosen console mode,
and a successful identity query. `runtime/policies/regmgr.toml` contains
`NP_trophy_debug` (`0x198d0000`), but no reached read/branch was established
that would let this setting replace the signature requirement. There is
no evidence for a registry-seeding fix or for fabricating a PSN account.

User state matters later: C+`0x723200` enumerates NP user IDs at
C+`0x72323f`, after entry promotion in the C+`0x722a00` worker. Storage path
construction uses `User::GetUserId`, C+`0x734cb0`, and the user-home helper
C+`0x5cdfb0` (`/user/home/%08x`). Network storage has separate online-ID/HTTP
accessors, C+`0x723a80/0x723b00`. This does not prove that every later user,
account or registry dependency works; it establishes that an online account
does not explain this particular local return.

**READ:** the public/system Trophy library T is an IPC client. T+`0xcb40`
initializes `SceNpTrophyIpc`, names it at T+`0xcb97`, initializes/registers
`ServiceIpmiClient` at T+`0xcc2a/0xcc41`, and connects at T+`0xcc57`.
Its dynamic exports do not include the VSH promote function. ShellCore
hosts the service: C+`0x73b330` constructs the matching server configuration
and calls its initializer at C+`0x73b39b`; C+`0x814cc0` constructs the
Trophy IPC session manager. Existing measurements in
[t2-diag-r41.md](t2-diag-r41.md#the-new-abort-an-existing-server-an-accepted-connection-an-unsupported-call-mode)
also show ShellCore publishing that actual server, KID 40. No separate
trophy daemon is required to explain this launch path. The captured
`NetSyncMgr started` line is consistent with service initialization, but is
not a measurement of every later IPC method.

**MEASURED (capture limits):** the nearby failures concern power/clock
ioctls (`80020019`), CPU-frequency sysctl (`80020002`) and SysCore's missing
SPK file/device. The terminal capture has no matched `npdrm`, `sbl_srv` or
crypto refusal identifying a trophy operation at this failure. These
unrelated diagnostics must not be assigned as its cause. Absence from this
terminal capture does not prove absence from a separate kernel trace.

### Why the loop title passes

**READ:** the staged loop title inspected was
`/Volumes/Dane/orbkit-dev/private/dev1/runs/loop-dev/iso/title-apps/TMPS10071`.
Its SFO SHA-256 is
`4989ce5f4faf8437480009abd3a9351f6638565c4f704f1ae470e87e70d13dcf`.
It has `TITLE_ID=TMPS10071`, `CATEGORY=gd`, `APP_TYPE=1`, `ATTRIBUTE=0`,
`SYSTEM_VER=0`; `PARENTAL_LEVEL` is absent. Its `sce_sys` contains exactly
`icon0.png`, `keystone`, `param.sfo`: no `trophy` directory, `npbind.dat`
or `nptitle.dat`. Only filenames and its SFO were read, not title code.
The authored SFO/import expectations in `tests/titles/loop_title/verify.py`
agree. Celeste's permitted SFO comparison remains in blocker 1 above.

**READ:** for an absent trophy directory, the filesystem source's existence/
directory check at C+`0x868e3f–0x868e63` reaches the successful zero-entry
exit at C+`0x86903f/0x869060`. C+`0x722a83–0x722a90` then bypasses the
per-entry loop and returns success through C+`0x722b8a`. This is a pass
through the promotion machinery without a trophy entry, not a special
homebrew-ID exemption and not a consequence of `PARENTAL_LEVEL` being
absent. Conversely, existing entry-open/promotion errors are propagated;
the observed launch does not fall back to running without trophies after
an arbitrary installation error. Lack of loose `npbind` alone cannot
explain success: that source supplies no bind data for either title.

### Faithful options within the owner's key policy

**READ constraint:** ADR-016 does not authorize general signature bypasses
or Sony-key decryption. Its keystone decision is specific to that boundary.
There is no evidenced one-line crypto-device answer that repairs the current
local signature failure while preserving the current CEX/filesystem inputs.

1. **Preserve the explicit failure for this unsupported combination.**
   This matches the original CEX missing-signature branch and avoids using
   Sony keys. Improve attribution in a future diagnostic, rather than make
   an unrelated syscall succeed. This is the faithful default until a
   supported input/policy is selected.
2. **Use the original no-trophy-input behavior, with an explicit VM policy.**
   A generic trophy-disabled filesystem view could expose no `sce_sys/trophy`
   source entries to promotion. The original zero-entry branch above then
   needs no signature or ESFM decryption. **ASSUMED proposal:** this must be
   an explicit, observable VM feature policy, not a per-Celeste fabricated
   success, deletion of the owner's files, or a claim that retail ignores
   failed installation. Access failures with entries present are not the
   same contract as an absent directory. Trophy APIs would still need
   honest unavailable/not-installed behavior. Nothing was changed here.
3. **Support openly supplied plaintext trophy inputs in a coherent mode.**
   The original non-CEX branch admits absent communication signatures, and
   the original reader accepts plaintext SFM. **ASSUMED proposal:** a
   coherent VM development identity plus developer-provided, unencrypted
   trophy metadata could use that path without a Sony secret. Changing
   `machdep.idps` affects many predicates and needs a separate identity
   review; merely changing its product code does not establish that Celeste
   boots and does not authorize later ESFM decryption. Adding `npbind.dat`
   to the loose directory alone is ineffective. A metadata-bearing package
   source is another original route, but needs valid supplied metadata and
   policy-compliant plaintext/public-input content throughout; it is not
   a workaround for encrypted ESFM.
4. **For later VM-created storage, implement only the measured boundary.**
   The `0x40845301` generation / `0xc0845302` conversion shape offers a
   possible VM-local key/record implementation, analogous to saves, with
   unknown/foreign records refused. **ASSUMED proposal:** explicitly extend
   the storage policy and validate this envelope before implementation;
   ADR-016 currently lists only save generation and the keystone exceptions.
   Such a change would store VM-created trophy data without Sony keys; it
   would fix neither the current signature gate nor input ESFM decryption.

If Celeste supplies only Sony-key-encrypted trophy configuration, processing
that configuration is outside the owner's rule, including when done by
original ShellCore code. A public communication ID is not sufficient
permission or key material. No key extraction, alternate-key trial, content
decryption, binary patch, daemon replacement or kernel implementation is
proposed as a hidden prerequisite.

**Unresolved, explicitly ASSUMED:** this capture's exact return PC, the
uninspected Celeste trophy filenames/header/encryption state, and the
behavior after passing the first signature gate. A later owner-authorized
passive syscall trace could check the identity read and which source files
are opened, without copying file contents or invoking promotion as a new
probe. It must stop before any prohibited content-decryption experiment.

**Validation/scope:** only this note changed for blocker 2. References were
cross-checked against decrypted userspace and repository source; filename
inspection was limited to the homebrew stage and Celeste inspection remained
SFO-only. `git diff --check` passed. No tests/builds, VM/console runs,
`tools/check.sh`, Beads operations, commits, kernel changes, architecture
edits or ADR edits were performed for this investigation.

### Owner decision (2026-11-03)

The owner chose option 2: **the VM runs titles without trophies.** Trophy
data in a title's `sce_sys/trophy` is not offered to promotion, so original
ShellCore takes its zero-entry branch; nothing is decrypted, no signature is
fabricated and the owner's dump is not changed. Options 3 and 4 stay open as
later work for titles with openly supplied plaintext trophy data. The
mechanism, its scope and how trophy APIs then answer are recorded in an
ADR-016 amendment before the implementation merges.

### Mechanism questions for the trophy-free VM (2026-11-03)

**READ sources:** C/T/N/K retain their definitions above; **U** below is
`system/common/lib/libSceNpCommon.sprx`; **AI** is `system/common/lib/libSceAppInstUtil.sprx`.
All addresses are image VAs. This follow-up inspected decrypted userspace only.

**Q1 — prefix and mount ordering (READ).** The prefix is the launch's source
`Application::m_info.m_app0_dir` string (Application object +`0x60`), passed at
C+`0x31ec60/0x31ec76` into `mountApp0Dir`, then as debugger-launch argument 3
at C+`0x318b54/0x318b7d`; C+`0x3dee16` preserves it in `r12`.
C+`0x3e0039–0x3e0053` copies that string and appends `/sce_sys`. It is the
source directory, not the sandbox root or a newly constructed `/app0` path;
it can be an installed/host/data directory, depending on launch input.
**ASSUMED:** its exact Celeste spelling is not established by this capture.
The destination is separately built from `m_root_dir + "/" + "app0"`
(C+`0x3deeb7–0x3def41`). In the nullfs branch C+`0x3dfb8b` calls the mount
helper C+`0x3d6ae0`, whose `nmount` is C+`0x3d6d0a`, **before** promotion
at C+`0x3e0152`. Both are inside the still-running `mountApp0Dir`; its later
error does not mean the mount request had not happened. Filtering only the
destination spelling would therefore miss the promotion's source spelling.

**Q2 — exact directory outcomes (READ).** C+`0x868e3f` calls U+`0xa250`
(`LocalFile::Exists`), which calls **`sceKernelStat`** at U+`0xa2bd`;
only `0x80020002`/ENOENT becomes success with `exists=false` (U+`0xa2eb`).
For a directory, C+`0x868e81` calls U+`0x8f30`: **`sceKernelOpen(path,
0x20000, 0)`**, then **`sceKernelFstat`** (U+`0x8f89/0x8f9d`). Enumeration
U+`0x9020` uses **`sceKernelGetdents`** at U+`0x9060`; EOF sets `hasEntry=false`
and rc 0 at U+`0x90d1–0x90d6`. Cleanup uses `sceKernelClose`, U+`0x8e80`.

| Case | Exact C exit and result |
| --- | --- |
| (a) Absent / stat ENOENT | `0x868e56` → `0x86903f` → `0x869060`: mark initialized, zero entries, rc **0**. No directory open. |
| (b) Empty directory | getdents EOF → `0x868ee5` → `0x8690a2` → `0x86903f/0x869060`: rc **0**. |
| (c) Only `.` and `..`, read-only | Skip at `0x868ef3/0x868f0c`, next entry at `0x868ed1`, then (b). No write/create request; rc **0**. |
| (d) Regular file | stat says exists but not directory → `0x868e63` → `0x86903f/0x869060`: rc **0**, no open. |
| (e) Open/getdents EACCES or EPERM | `0x868e88/0x868eaa/0x868ed8` → `0x86903c`, preserve negative rc, cleanup, return at `0x86908d`: **`0x8002000d` / `0x80020001`**. Stat denial instead uses `0x868e46` → `0x869037`. No successful-initialization flag. |

**Q3 — title API result (READ, conditional on earlier prerequisites).**
`CreateContext` T+`0x12a0` sends sync method **`0x90000`** via T+`0x8ed0`.
C's dispatch C+`0x751536` → `0x73bf60` → `0x809470` constructs a game context
through C+`0x7387e0/0x811b80/0x7efce0`; this checks identity/user/login and
allocates state, **not installed trophy configuration**. Thus absence alone
does not fail create: it can return **0** with a valid context.
`RegisterContext` T+`0x28f0` runs setup/promotion then registration through
async methods **`0x90026/0x90027`**, **`0x90024/0x90025`** (T+`0xa0c0/0xa150`,
`0x9fc0/0xa050`). Setup C+`0x80cd40` calls binding C+`0x7f0190`, then runtime
promotion C+`0x7228b0`; registration C+`0x80d070` calls C+`0x7245b0`, whose
installed-title-conf open at C+`0x72469f` reaches C+`0x72ce20`.
Missing installed `TROPHY.TRP` takes C+`0x72cede` → `0x72cf5f`: **`0x80551626`,
`SCE_NP_TROPHY_ERROR_TITLE_CONF_NOT_INSTALLED`** (N Constant at `0x5df19`).
The client retrieves the server result, e.g. T+`0xa09d`, without substituting
success. **ASSUMED:** Celeste reaches that branch; missing/invalid NP identity
can fail earlier (T+`0x2a34`: `INVALID_NP_TITLE_ID`, `0x80551620`), and absent
binding/signature can fail at C+`0x7f05b8` → `0x81bb20/0x745d80` with
`NPCOMMSIGN_NOT_FOUND`. Zero-entry promotion alone guarantees no single API
result. These are original API branches, not a prediction of game behavior.

**Q4 — other readers and consistency (READ).** Yes: after launch promotion,
`trophyCheck` C+`0x3e019e` → `0x3edd60` probes `/hostapp/app/sce_sys/trophy`
on its app-home branch (C+`0x3eddf3`) and runs recovery checks. Title registration
also retries type-4 filesystem promotion at C+`0x7229cd`, using
`sceLncServiceGetApp0DirPath` C+`0x32f1c0` plus `/sce_sys` (C+`0x72290c/0x722928`).
That getter copies the recorded `m_info.m_app0_dir` for debugger/app-home/CDLG
launches (C+`0x3068c1–0x306999`); it does **not** universally return the sandbox
mount destination. Child-sandbox construction separately nullfs-mounts the
recorded directory as `/app0` (C+`0x3278e2–0x32790e`), without enumerating trophies.
AI's title-directory registration is an IPC forwarder (AI+`0x3130` → `0x5c90`
→ `0x3a0`, method `0x20001`); no additional trophy-source read was identified
in the checked installer/appdb launch prefix. **ASSUMED limitation:** this is
not proof about every install job or title file access. The proven repeated
source reads already rule out destination-only masking; the owner policy
requires a consistent empty/absent trophy view through source and nullfs aliases,
including registration retries. Existing installed trophy data is a separate
state: hiding input entries does not remove it. No mechanism was implemented.

### Result on Legion (2026-11-03)

**MEASURED:** with the RegMgr fix and the trophy policy, the dev loop logs
`dev-trophy-policy CUSA11302 sce_sys/trophy hidden (ADR-016)`. `trophyInstall`,
`mountApp0Dir` and `prepareBigMiniAppLaunch` no longer fail; SysCore reaches
`createApp CUSA11302`, `processSpawn` with `rootPath = /mnt/sandbox/CUSA11302_000`,
`elfPath = /app0/eboot.bin`, a new pid and `Ready to exec`. The next failure is
the exec itself (blocker 3). Private log: `/root/op/celeste3/runs/celeste3/terminal.txt`
on the Legion runner.

## Blocker 3: exec of eboot.bin

### Execute bit through p9fs

**MEASURED:** the first spawn failed with `processSpawn() error: 0x8002000d`
(EACCES). The runner's private copy of the dump had `eboot.bin` mode `0444`
(the dump was written `0644`), and p9fs with `security_model=none` passes host
modes through, so the exec permission check fails. After `chmod a+x` on the
private copy (the owner's original on `/Volumes/Dane` is unchanged) the spawn
reached the loader. This is a runner input problem, not a retail behaviour;
the dev loop now refuses such a tree on the host with a clear message.

### SDK trailer after the SELF

**MEASURED (SELF/ELF headers and the trailer bytes of the owner's dump; no
segment content decoded):** the
second spawn failed with `0x80020008` (ENOEXEC); the kernel logged
`dynlib: refused SELF: SELF file size mismatch`. Celeste's `eboot.bin` is a
SELF with version 0, mode 1, endian 1, attributes `0x12`, key type `0x101`,
flags `0x22` and 10 entries, none with the encrypted bit. Its header
`file_size` is `0x284d58c`; the last entry's data ends exactly there; the file
is 188 bytes longer. `sce_module/libc.prx` has 10 extra bytes and
`sce_module/libSceFios2.prx` 17. The extra bytes are a list of records: one
length byte, an ASCII name ending in `:` (`crt1:`, `crti:`, `crtbegin:`,
`libScePosix_stub_weak:`, `libc_stub_weak:`, ...), then four bytes
(`06 50 80 01` in every record seen). **READ (ELF program headers):** the
trailer is the data of the `PT_SCE_LIBVERSION` segment (`0x6fffff01`), which
has no SELF entry: its `p_filesz` is `0xbc`, `0xa` and `0x11` in the three
files, exactly the trailer lengths. Titles built by our kit have no such
segment. **ASSUMED:** whether Sony's SELF maker or the dump tool placed the
segment data after the SELF is not established; the loader does not depend
on it. The loader required `file_size` to equal the file size, which is
stricter than the files that run on a console. The fix accepts a SELF whose
declared `file_size` does not exceed the file and bounds every later read to
the declared size, so the trailer is never read or mapped.

### PT_SCE_COMMENT provider

**MEASURED (headers):** with the trailer accepted, the loader logged
`SELF provider does not match PHDR size/type`. Celeste's SELF data entries
name PHDRs 0 (`PT_LOAD`), 1 (`PT_SCE_RELRO`), 2 (`PT_LOAD`), 8
(`PT_SCE_DYNLIBDATA`) and 9 (`0x6fffff00`, `PT_SCE_COMMENT`, `0x5c` bytes);
`libc.prx` also has a `PT_SCE_COMMENT` entry (`0x58`), `libSceFios2.prx` has
none. The loader admitted providers only for LOAD, RELRO and DYNLIBDATA. The
fix also admits a `PT_SCE_COMMENT` provider with the same checks, does not
require one, and never maps or reads its data. `PT_SCE_LIBVERSION` has no
provider in any file, so it is exempt from the coverage check that every
other PHDR with file data needs (otherwise `uncovered SELF PHDR`); a provider
for it stays refused: no file shows that shape. Code review found the
coverage case before the next run.

**Open:** SysCore logs `failed to get version of /system_ex/app/CUSA11302/eboot.bin,
...ignored` before the spawn; whether that version query reads this trailer is
not established, and SysCore ignores the failure.

### Result after blocker 3 (2026-11-03)

**MEASURED (Legion run celeste5):** LNC `launchApp(CUSA11302)` returns app id
`0x60001107`; SysCore creates pid `0xe29` with the default title profile, the
kernel logs `dynlib: eager by data import: Launcher needs libc`, ShellCore
switches focus to `CUSA11302`, and after about two seconds SysCore receives
`NOTE_EXIT` for the title. No signal exit is logged and the title wrote no
debug text. The exit status and the title's last syscalls are not captured
yet; the dev loop gets a bounded DTrace observer for this (blocker 4).

## Blocker 4: thread priority range

**READ scope:** decrypted PS4 11.00 userspace under `~/ps4-abi-store/ps4/firmware/11.00/system/common/lib/`.
K = `libkernel.sprx`, S = `libkernel_sys.sprx`, W = `libkernel_web.sprx`;
addresses are module-relative ELF virtual addresses. No retail kernel or Celeste binary was inspected.

**MEASURED (VM, owner capture):** `/Volumes/Dane/orbkit-dev/private/celeste6/observer2.txt:2081-2088`
records pid 6558 querying min(1) = **0**, max(1) = **31**, errno 0, then fd 1:
`reset_priority: pthread_attr_setschedparam failed, error: "Operation not supported" (45)`.
At lines 2089/2103/2105 it records a GP fault at `0x80025ae24` (owner identifies
the libkernel mapping), signal 10 (SIGBUS), and `exit1 rval 0 signal 10`.
This run establishes a signal exit. The trace does not record the setter's
argument; a midpoint of the observed interval is 15, and any value in 0..31
is outside the library's accepted interval.

**READ — public entries (export NIDs matched to public function names):**

| Function | K | S | W |
|---|---|---|---|
| `pthread_attr_setschedparam` | `0x3cc0` | `0x4830` | `0x23850` |
| `scePthreadAttrSetschedparam` | `0x143c0` | `0x14f30` | `0x110c0` |
| `pthread_attr_init` | `0x3bc0` | `0x4730` | `0x1d560` |
| `scePthreadAttrInit` | `0x134a0` | `0x14010` | `0x15990` |
| `pthread_attr_getschedparam` | `0x3ac0` | `0x4630` | `0x21360` |
| `scePthreadAttrGetschedparam` | `0x14340` | `0x14eb0` | `0x25a80` |
| `pthread_attr_getschedpolicy` | `0x3ae0` | `0x4650` | `0x289e0` |
| `scePthreadAttrGetschedpolicy` | `0x14360` | `0x14ed0` | `0x1db70` |
| `sched_get_priority_max` (332) | `0x1310` | `0x1760` | `0x2bc50` |
| `sched_get_priority_min` (333) | `0x1330` | `0x1780` | `0x2c220` |

**READ — Q1:** all three setters have the same checks. K+`0x3cc0-0x3cd0`
returns EINVAL (22) when the attribute pointer or its handle is NULL.
After that, **every ENOTSUP (45) path** is: NULL param (K+`0x3cd2-0x3cda`),
policy other than **1/FIFO or 3/RR** (`0x3cdc-0x3ce7`), signed priority below
the table minimum (`0x3cf9-0x3cfc`) or above its maximum (`0x3cfe-0x3d02`).
Both supported policies accept **256..767 inclusive**; success stores the
priority at attribute +8 (`0x3d04-0x3d09`). Rejection leaves it unchanged.
Policies 0, 2, 4 and all others accept no priority through this setter.
The table at **K/S/W+`0x58280`** contains min/max/default triples:
FIFO **256/767/700**, OTHER **768/959/900**, RR **256/767/700**.
The OTHER row is library-only: the attribute setter rejects that policy first,
and the measured kernel queries also reject it (retail result below).
There is no syscall or min/max call in this path. The SCE wrappers in the
table call the POSIX setter and map nonzero rc to `0x80020000 + rc`, hence
**`SCE_KERNEL_ERROR_ENOTSUP = 0x8002002d`**; POSIX returns 45 directly.

**READ — Q2:** init allocates 64 process-local bytes and copies the default
attribute at **K/S/W+`0x582a8`**, whose policy/+0, inheritsched/+4 and
priority/+8 are **1, 4, 700**. The getters above read +0/+8 directly.
The min/max exports are pure 332/333 stubs: no policy or result translation;
CF errors go through errno/-1 (K/S+`0x570`, W+`0x2b470`).
K+`0x141b0` (`scePthreadGetprio`) and `0x14210` (`scePthreadGetschedparam`)
use K+`0x80e0`: locked cached pthread policy/+0x90 and priority/+0x98
(copies at `0x8181/0x818b`, self path `0x8220/0x822a`), not a fresh 466 query.

**READ — Q3, repository evidence:**
`docs/research/t2-thr-new.md:57-65`: 455 uses 0x68-byte `thr_param`, explicit
`rtp` only when inheritsched != 4; K+`0x8d20` passes priority unchanged,
FIFO -> type 10, RR -> type 2; +`0x8d50` is the 466 lookup conversion.
Its `:213-215` and `:318` EINVAL boundary claims are **incorrect** for these
attribute setters: this READ establishes ENOTSUP instead; older note unchanged.
`tests/experiments/s06_edge.expected:27` measures raw 466 function 99 ->
RAX 22/CF 1, but supplies no successful priority range or default measurement.
`docs/research/s06-syscalls-orbis.md:300-301` measures 332/333 arity, not values.
`contracts/orbis/syscalls.toml:1344-1363` now classifies 332/333 as implemented
adapters with MEASURED evidence; `tests/orbis/images/freebsd_state.c:139-151`
asserts FIFO/RR max 767/min 256 and EINVAL for policies 0, 2, 4 and 999.
Contracts `:1722-1730` / `:1817-1825` describe the existing 455/466 adapter:
Sony 256..767 recorded, execution as timeshare; initial FIFO/700 is ASSUMED.
`docs/research/t2-ajm-boot.md:291-303` also records **MEASURED-VM** policy-2
min 0/max 167 and explicitly labels the initial live-thread default ASSUMED.

### MEASURED retail result (2026-11-03)

`tests/experiments/t6_sched_priority.expected:5-17`, title TMPS10054 (610 type 0):
both 333/332 accept **1/FIFO and 3/RR**, returning **min 256/max 767**, CF 0;
**0, 2/OTHER, 4 and 999** return **CF 1, errno 22 (EINVAL)** for both.
Lines 25-35 confirm default attribute **FIFO/700**, midpoint **511** accepted
and read back, guards intact. The earlier OTHER 768..959 syscall assumption
was wrong: that row is library-only. Orbis returns the measured FIFO/RR bounds
and EINVAL for every other policy; native queries, scheduling and 455/466 are unchanged.

**Remaining scope:** Celeste's precise midpoint/rounding is not READ, and this
attribute probe does not establish the initial live thread's priority.
`tests/experiments/t6_sched_priority.c`: twelve raw queries (0..4/999), RAX/CF,
derived errno/linked slot, guarded attribute getters, one local midpoint setter/readback/destruction.
No live priority change/thread creation; prefix `sce.t6_sched_priority`, title/process-type
stamp, 10-second host budget; `.expected` is the **MEASURED** record.

**MEASURED, T5 only:** trace `:750-792` opens `/dev/gc` as fd 8; ioctls
`0xc004811f`, `0xc00c8110`, `0xc0848119`, `0xc008811b`, `0xc010810b` return
ENOTTY (25), followed by fd 2 text `sce::Gnm::Initialize Error: Get CU Mask Fails (0)`.
Execution continues to the priority failure; non-fatal so far. Not investigated.

## Blocker 5: CommonDialog initialize

**READ scope:** decrypted PS4 11.00 `system/common/lib/` only for Sony code;
C = `libSceCommonDialog.sprx`, K = `libkernel.sprx`, S = `libSceSystemService.sprx`.
Addresses below are module-relative. No retail kernel, Celeste eboot or
`scePlayStation4.prx` code was inspected; game interop is named from the trace only.

**MEASURED-VM, progress:** `/Volumes/Dane/orbkit-dev/private/celeste7/observer2.txt`
pid **4776**, main tid **100698**, reaches `UserIO.Open Read` (:2466), two
`ERROR: Couldn't open keyboard: 0x80BC0004` messages (:2699/:2815), and
`UserIO.Close` (:3191). The owner reports `SaveDataResult.ErrorNotFound`;
this specific capture instead contains **`SaveDataResult.Ok`** (:3165), no
`ErrorNotFound`, then ENOENT for `/savedata0/settings.celeste` (:3180-3187).
At :3693-3708, handle 30 resolves `_ZN6System12CommonDialog10InitializeEv`
to `0x802f125a0`; SIGSEGV follows: address **0x28**, trap 12, error **0x4**,
RIP **0x8010edc90**, user stack that frame and eboot caller `0x1eada33`,
then `exit1 rval 0 signal 11`. Handle 28's base is **0x8010ec000** (:1923).

**READ — Q1, fault identity:** export **`sceCommonDialogInitialize`**, NID
**`uoUpLGNkygk`**, is C+**0xf20**, size 0x61. C+**0x1c90** is a private
leaf helper, not inside any exported symbol's extent. Initialize loads the
pointer at C+**0x8068** into RDI (+0xf35), calls that helper (+0xf3c),
and the helper reads its argument's 32-bit field +0x28. Thus the measured
address 0x28 establishes **RDI == NULL** and, on this READ path, a NULL
module global at runtime **0x8010f4068**. This global holds a mapped named
shared-memory work area; it is not TLS or a missing function import.
Its +0x28 field is the compiled SDK version (C+0x1c0c-0x1c0f).

**READ — Q2, writer and initialization:** DT_INIT exists with value **0**;
the relocated constructor slot C+**0x8040** names C+**0x1190**. C+0x0-0x64
invokes constructors before the optional module_start callback. Constructor
C+0x11b6-0x11c7 gets the self app id, calls C+**0x1ab0** with create=true,
and stores its return at C+0x8068. It subsequently initializes the mutex
named `SceCommonDialogMgr` (C+0x1243-0x1257, string +0x23b0).
Self-app-id lookup C+0x12a0 calls `sceLncUtilGetAppStatus` (S+0x5a10,
+0x6560 -> +0xcaa0, IPMI method **0x30013**). The mapping helper formats
`/%08xCdlgShWk` (C+0x1ad0-0x1af6), queries the compiled SDK (K+0x1a920),
and for SDK >= **0x03500000** adds **0x200000** to O_RDWR|O_CREAT (0x202)
at C+0x1b17-0x1b43. `shm_open` (K+0x1750) forwards raw syscall **482**.
Success proceeds through ftruncate(fd,0x1000), mmap(NULL,0x1000,3,MAP_SHARED,
fd,0), SDK-field initialization, optional RegMgr token 0x32ab6083911038b2,
and close (C+0x1b4c-0x1c54). Open failure returns NULL (+0x1b48/+0x1b6b).

**MEASURED-VM — init did run:** :1922-1948 shows 594 load, 649(28,**8**),
608(28,1), then dlsym `BaOKcng8g88` -> ESRCH. This is libkernel's normal
optional module_start lookup (K+0x2c03b-0x2c064); it still calls DT_INIT
with callback NULL at K+0x2c113-0x2c119. There is no 649(28,1) call here;
608 supplies init. Constructor effects then prove execution: IPMI 0x320
returns 0, **482("/60004207CdlgShWk",0x200202,0666) -> EINVAL** (:1937-1941),
clock/RegMgr transport calls return 0, and the named mutex is created (:1948).
The constructor's token 0x1867623ad98d3b92 (C+0x11d3-0x1223) controls a
separate flag with a fallback; it does not supply or repair the work pointer.
The work-area ftruncate/mmap and its SDK write never happen after that error.
SystemService's earlier IPMI connects, event opens and `/SceShellCoreUtil`
shm mapping succeeded (:1798-1852); the fault is not evidence of a lost init.

**READ, VM boundary — Q3 (before the adapter):** Orbis slot 482 forwarded COMPAT12
(`kernel/sys/compat/orbis/orbis_sysent.c:552`). FreeBSD's
`sys/kern/uipc_shm.c:1181-1183` rejects 0x200000 before namespace lookup;
native `sys/sys/fcntl.h:134` calls that bit O_VERIFY, not an accepted shm flag.

**MEASURED retail result (2026-11-03):** PS4 11.00 title TMPS10054,
[`t6_shm_flag.expected`](../../tests/experiments/t6_shm_flag.expected):
probe-owned create/reopen with 0x202 and 0x200202 succeed identically;
F_GETFL is 2 (the bit is not retained), st_mode is 0x81b6, st_size is
0 then 4096, and st_dev is 0. ftruncate(0x1000), MAP_SHARED mmap and
munmap succeed. Missing-name 0x200000/0x200002 return ENOENT; existing-name
O_EXCL|O_CREAT|0x200000 returns EEXIST. F_GETFD returns EINVAL in all four
successful-fd cases; recorded only, with no fcntl change. The bit's meaning
remains unknown, with no observable effect in these measured cases; last-close
namespace lifetime was not measured. **Implementation (op-q8o.10):** Orbis 482
clears only 0x200000 and delegates to the same COMPAT12 path, preserving
other flag checks/errors, native callers and the existing 16-KiB ftruncate
handling. Later dialog-service needs remain untested; fixing this boundary
is not proof that dialogs will work.

## Blocker 6: NonSys RegMgr tokens at trophy CreateContext

**READ scope:** PS4 11.00 decrypted userspace under
`~/ps4-abi-store/ps4/firmware/11.00/`: `system/vsh/SceShellCore.elf`
(**C**, blocker 1's hash), `system/common/lib/libSceRegMgr.sprx` (**G**),
and the libraries named below. Addresses are unrelocated image VAs; `.sprx`
is omitted in the table. No retail kernel, Celeste code or trophy data read;
research scripts/disassembly stayed outside the repository under `/private/tmp`.

**MEASURED-VM:** private `celeste8/observer3.txt` under
`/Volumes/Dane/orbkit-dev/private/`, title pid 5307: graphics initialize/clear
are resolved at :4280/:4652; trophy CreateContext at :5200. At **3577 ms**,
ShellCore pid **1940** reads token **0x12356328ecf5617b**, op **0x19**, ID 0,
status **0x800d0203**, syscall errno 0 (:5216); `SceNpTrophyIpc` finishes with
transport error 0 and the same server result (:5217), then the title syscall
succeeds (:5218). This is the VM's unmapped-token PRM_REGID, not ENOENT.
The title's ten refused tokens appear at :54/:218/:225/:232/:289/:367/
:1982/:1992/:2086/:4372 (language repeats at :4138). Exit 1 is at :5992;
the displayed final exception is the error logger's missing `/app/error_log.txt`
(:5424-5500), so it does not independently identify the original exception.

**READ, packets/selectors:** G+0x14a0, specifically +0x14c5..0x14eb, packs
`{u64 token, u32 selector, u32 output}` (16 bytes), syscall 532/op 0x19/ID 0;
+0x150d..0x1517 copies output only on zero status. Sysmodule+0x66c0 and
LibcInternal+0xd3840 have equivalent private wrappers. The inspected token
readers pass selector **0**, including SystemService's common call +0x43c8.
The observer records token bytes only, not packet +8; selector 0 is READ,
not independently MEASURED from these captures. No additional selector found.

**READ, Q1 — reached readers and their error branches:**

| Token | Reader: token-load / getter-call VA | Key or use; failure behavior |
| --- | --- | --- |
| `0x0c82671adf0eeb34` | libSceLibcInternal +0x2ebf0 / +0x2ec00 | Optional heap initialization branch +0x2ec48 requires successful positive value or an independent preexisting flag. Failure cannot enable it through this getter; name/ID OPEN. |
| `0x1ac46343411b3f40` | libSceSysmodule +0xe19 / +0xe29 | Alternative numeric read +0xe0d: `0x7802c000`, `DEVENV_TOOL_sce_module_dbg`; bits 0/1 set private flags, failure sets neither. |
| `0x503f69bde385a6ac` | libSceSysmodule +0xe73 / +0xe83 | Alternative +0xe67: `0x78020500`, `DEVENV_TOOL_preload_chk_off`; flag true only for rc 0/value 1. |
| `0x2d946f62aef8f878` | libSceSysmodule +0xebf / +0xecf | Alternative +0xeb3: `0x78020b00`, `DEVENV_TOOL_disable_sce_module_ver_chk`; flag true only for rc 0/value 1. |
| `0x68436eecf1cfd447` | libSceLibcInternal +0x2e655 / +0x2e66c | Heap-state field +0xc becomes rc 0/value 1; failure makes it 0. Name/ID OPEN. |
| `0x1be26343c3d71f40` | libkernel +0x2a17e / +0x2a18f | Memory carve-out selector (0x280/0x800/0x1400); failure takes no-extra-reservation path +0x2a247. Name/ID OPEN. |
| `0x32ab6083911038b2` | libSceCommonDialog +0x1874 / +0x188b; +0x1c14 / +0x1c31 | Work-area field +0x2c override; failure retains zeroed field. Name/ID OPEN. |
| `0x1867623ad98d3b92` | libSceCommonDialog +0x11d3 / +0x1219 | Constructor presets global +0x808d to 1; only rc 0/value 0 clears it (+0x1223). Failure retains 1. Name/ID OPEN. |
| `0x12356328ecf5617b` | C+0x8b3865 / +0x8b387c | System language, range 0..30; negative rc propagates unchanged, no fallback. Numeric candidate `0x02020000`, `SYSTEM_language` (see limits below). |
| `0x29b56169422aa3dd` | libSceVideoOut +0xbbd / +0xbce | Private flag at base +0x480 becomes 1 only for rc 0/value 1; failure skips it. Name/ID OPEN. |

**READ, other users of these tokens:** `1be26343...` also occurs in
libkernel_sys +0x2acee/+0x2acff, libkernel_web +0x2569e/+0x256af (same fallback),
Sysmodule +0x1fd9/+0x1fe9 (failure skips optional library path), and VrTracker
+0xbc40d/+0xbc41d (preset 0 retained, false). `32ab6083...` also occurs in
libSceCdlgUtilServer +0x2324/+0x233b and +0x26c4/+0x26e1 (same field/default).
Language also occurs in libSceSystemService +0x4185/+0x43c8 (param ID 1,
error becomes default 1 before SDK compatibility remapping), libSceNpWebApi
+0x5d5a/+0x5d6b and libSceNpWebApi2 +0xdd92/+0xdda3 (negative rc propagated),
libSceOrbisCompat +0x3bc80/+0x3bc9e (default empty locale), and
libScePosixForWebKit +0x270e/+0x2728 (default NULL). OrbisCompat's locale table
+0x172384 maps 0/1/18/30 to ja-JP/en-US/en-GB/uk-UA, establishing language use.

**READ / ASSUMED mapping limit:** the four named numeric keys already have
`[[key]]` entries in `runtime/policies/regmgr.toml` (language initial 0x12;
the three DEVENV entries use markers). Sysmodule's alternate numeric branches
identify intended settings; they do not prove a universal token/ID alias.
The language numeric alias remains **ASSUMED** from the named key/locale
consumers and matching retail value 18. No token table/hash crosswalk was found in
these inspected userspace paths; the other six names/IDs remain OPEN.

**READ, Q2:** T=`libSceNpTrophy.sprx`, +0x12a0 CreateContext sends method 0x90000.
C's dispatch +0x751548 calls +0x73bf60 -> +0x809470 -> +0x7387e0 ->
+0x811b80 -> +0x7efce0; +0x7efdc5 calls language helper +0x8b3850.
Helper +0x8b3883 returns negative getter rc unchanged; only successful values
0..30 are stored (others give 0x80551600). Context fields +0x7c/+0x80 receive
that language on success. Failure is preserved through +0x7efdef/+0x811c39/
+0x73887c/+0x8095ad..0x809645/+0x73bfd8; dispatch +0x751728 passes it as
the reply status. Thus an optional/defaulting read in other modules becomes
a mandatory language dependency here, before trophy registration or rendering.

**MEASURED retail result (2026-11-03):** title TMPS10054, PS4 11.00,
[`t6_nonsys_tokens.expected`](../../tests/experiments/t6_nonsys_tokens.expected):
selector 0 language token `0x12356328ecf5617b` returns rc 0, value **18 (0x12)**;
the other nine return **PRM_REGID (0x800d0203)**, errno 0, output unchanged;
all guards intact. Probe Q3 used only the loaded G's NonSys integer getter.
**Implementation (op-q8o.12):** the **ASSUMED** alias reads the typed current
of `0x02020000` (`SYSTEM_language`, initial 0x12) for every caller, including
ShellCore, without new numeric-access restrictions. Other tokens/selectors
retain errors. Matching one value is corroboration, not proof of a universal alias.

## Blocker 7: trophy registration after the owner's install decision

**Scope / owner decision (2026-11-03):** this supersedes blocker 2's trophy-free
policy: install the title's own files at console locations; original ShellCore
may process its trophy data using its built-in implementation. No keys added or
extracted, no decryption by us. **READ:** same 11.00 C/T/AI images as above.
No retail kernel or Celeste npbind/nptitle/TRP contents read; userspace only.
**MEASURED (owner report, celeste9):** CreateContext succeeds (0x20001/0x20002);
async setup result method **0x90027** is **0x805516f9**
(NPCOMMSIGN_NOT_FOUND), then exit 1. Trophies remain hidden by the dev-deploy
`/var/empty` overmount. **MEASURED (tracer):** private `celeste9/observer4.txt`
records the title's async get block at :9201 (`method 0x90027`, raw first word
`0xa4800090027`) and the retrieved server result `0x805516f9` at :9202, then
`exit1 rval 1` at :10902. The return PC inside ShellCore is not traced.

**Q1, READ — runtime binding is separate from source promotion.** T+0x28f0
uses setup methods 0x90026/0x90027 before registration 0x90024/0x90025.
C+0x80cd40 builds the caller's NP title ID/secret at +0x80ce4e/+0x80ce64,
then calls **+0x7f0190** at +0x80ce75. SetupBindInfo uses context title/service
label (+0x58/+0x68), creates fallback NP-title metadata (+0x7f0337 ->
+0x8331e0), and asks **+0x82eff0** for the application's binding table.
That calls **+0x82f970** (+0x82f02f), selecting by application launch class:
classes **0/1** format `/system_data/priv/appmeta/<title-ID>/npbind.dat`
(+0x82fa02, title ID from +0x751e70); **2/3 return success with no path**
(+0x82f9ab..+0x82f9b1 -> +0x82fa39). +0x3e8780 supplies the class from
Application+0x33c0 (+0x3f893a); debugger/app-home mounting assigns class 3 for
`/hostapp/app` or `/data/app`, class 2 for its other source paths
(+0x3dfed6..+0x3dff16, stored +0x3dfff5).

**READ:** +0x82f530 treats absent/non-file binding as success/no table
(+0x82f5ad..+0x82f5d9); an existing file is opened +0x82f5f6, parsed through
+0x82f2a0/+0x82fb80, materialized +0x8300a0 (placeholder also gives no table,
+0x82f640). Appmeta formatter: +0x82f790 (+0x82f7cc); sandbox formatter
`%s/app0/sce_sys/npbind.dat`: +0x82f8f0 (+0x82f925), **not a fallback here**. NP-title readers separately name appmeta
`nptitle.dat` (+0x832789) and sandbox `sce_sys/nptitle.dat` (+0x8328de).
The title's sceNpSetNpTitleId data supplies metadata/secret for binding;
it does not itself supply the trophy communication signature. +0x7f04d2 ->
+0x81bd30 combines metadata and optional bind table; +0x7f059f -> +0x81be20
selects the service-label entry, verified by +0x81b950. With no bind entry,
+0x81b9d2 clears communication-ID/signature pointers. **+0x7f05b8 ->
+0x81bb20 -> +0x745d80** then rejects a NULL signature on genuine CEX
(+0x745dc7/+0x745dcc -> **+0x745e54: 0x805516f9**); +0x7f05bf/+0x7f064c
and +0x80ce98 preserve the error before runtime promotion. **ASSUMED current
attribution:** the dev launch takes class 2/3's no-bind branch; a return-PC
trace was not supplied. Merely copying appmeta cannot repair that launch class.

**Q2, READ — installed state and promotion.** +0x736240 builds
`/user/trophy/conf/<communication-ID>/`; +0x734ae0/+0x8b2af0 derive that
component from the trophy title object. Registration +0x80d070 -> +0x7245b0
opens **TROPHY.TRP** (+0x72469f/+0x72ce94); absence returns **0x80551626**
(+0x72cede/+0x72cf5f), distinct from today's signature failure. Configuration
also has `trpstat.dat` (+0x736190). Per-user paths (+0x7357c0/+0x735870) are
`/user/home/%08x/trophy/data/<communication-ID>/{trophy.img,sealedkey}`;
shared `.../trophy/data/sce_trop/` state has separate helpers +0x735360/+0x7353a0.
Original promotion +0x722a00/+0x725860/+0x725d48 installs configuration, then
+0x723200/+0x72323f enumerates users. Source types **1/2 select package kind 1**,
**3/4 filesystem kind 2** (+0x725507..+0x725550). The package source obtains
NP-title/bind entries **0x402/0x403** (+0x86b278/+0x86b3e8 -> +0x86a8c0),
parses them (+0x832d70/+0x82fae0); filesystem bind getters +0x8693c0/+0x8693d0
return no objects. Thus loose type-4 promotion of an actual entry still fails
CEX signature checking (+0x818939 -> +0x745d00 -> **+0x745d5c**), even if
appmeta exists. Zero entries succeed without installing configuration.
Launch mounting calls `sceNpTrophyVshPromote` **type 4** (+0x3e0152 ->
+0x722d40). RegisterContext also retries type 4 (+0x7229cd), but only for
class **2** (+0x7228f5); classes 0/1 therefore require previously installed
configuration. Package promotion is a binding-capable original mechanism;
its install-time caller/IPC was **not established** in this bounded read.

**Q3, READ / ASSUMED install requirements, not a validated recipe:** expose
only the title's own original `sce_sys` files, removing the trophy overmount;
retain `trophy/trophy00.trp` at that source. For internal installed metadata,
place the title's `npbind.dat`, `nptitle.dat`, `param.sfo` under
`/system_data/priv/appmeta/<title-ID>/` with those exact basenames. Runtime
binding specifically needs npbind; nptitle/param are install metadata, not
substitutes. +0x1313d0 classifies optional `param.json`; a full sce_sys copy
is not established as necessary here. Do not use
`*.encrypted`, `entry_keys`, `image_key`, `license.dat`, or invent binding data.
Original **sceAppInstUtilAppInstallTitleDir**, AI+0x3130 -> +0x5c90 -> +0x3a0,
sends **0x20001** to `SceAppInst` (AI+0x7dd8); ShellCore's
`AppInstallTitleDirMain` +0xea780 has a no-app.pkg loose branch (+0xea85e),
explicitly copies nptitle to appmeta (+0xea9a4..+0xea9d8 -> +0x130d40),
and promotes app metadata. Its copier requests directories/files **0777**
(+0x130ddf/+0x130e22; effective mode subject to umask), not measured retail
modes. npbind copying and a trophy-install call are not proven on this branch.
**sceAppInstUtilAppInstallPkg**, AI+0x3110/+0x300, sends **0x20000**; it needs
package input, not merely a directory of files. No callable original entry
accepting loose TRP plus bind data was established. Consequently appmeta copy,
an installed launch class, and original configuration promotion are necessary
separate steps; **a complete loose-title route remains OPEN**, without
fabricating configuration/per-user storage.

**READ, later storage needs:** +0x819850 generates a 96-byte sealed record via
`/dev/sbl_srv` **0x40845301** (+0x819967 -> +0x8bab90/+0x8babc7), in a
132-byte envelope; read +0x819460 uses **0xc0845302** (+0x8bac20/+0x8bac7a),
producing 32 bytes, status at +0x80. The absent-record
branch writes sealedkey with mode **0770** (+0x81998d); the existing-record
branch initializes PFS options (+0x81990e), then calls
**sceFsCreatePfsTrophyDataImage** (+0x819938): writable user storage and trophy
PFS create/mount support required. sealedkey is storage state, not NP signature
or title TRP decryption input. No new run or code change; diff check passed.

### Result with the VM trophy library (2026-11-03, ADR-017)

**MEASURED (Legion runs celeste11, dev observer; private
`/Volumes/Dane/orbkit-dev/private/celeste11/observer*.txt`):** the title loads
`/<word>/common/lib/libSceNpTrophy.sprx` as our module (handle 35, a 64 KiB
mapping instead of Sony's 192 KiB) and makes no `SceNpTrophyIpc` requests.
Celeste prints `CELESTE : 1.3.0.0`, `BEGIN LOAD`, `GFX LOAD: 26186ms`,
`MTN LOAD: 9540ms` and `GAME DISPLAYED (in 36833ms)`, and issues draw calls
through `scePlayStation4.prx` (`DrawIndexedPrimitives`) in no-draw mode. The
next failure is FMOD initialization (`FMOD Failed: ERR_INTERNAL` in
`Celeste.Audio.Init`), recorded as Blocker 8 (op-q8o.24).
