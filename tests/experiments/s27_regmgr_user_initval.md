# S27 user-template InitVal probe (op-hdt.10, step 1)

Read-only experiment for PS4 11.00, prepared for the owner to run. No console
execution or measurement is claimed. It calls only original
`sceRegMgrGetIntInitVal` and raw syscall 532/op 7, with length 4. The original
getter is found through `ps4abi_resolve`; if absent, one normal
`sceKernelLoadStartModule` of `/system/common/lib/libSceRegMgr.sprx` is tried,
following `t2_regmgr_initval.c`, then the getter is resolved again. There is
no RegMgr initialization, reset, setter, current-value getter, UserService
call or credential change. The optional user-name/string/binary probes are
omitted: this probe accesses only the twelve requested integer template
values and one nonpersonal control. No names, passcodes, accounts or current
personal records are read.

| Field | Slot 1 | Slot 16 (slot 1 + `0x000f0000`) |
| --- | --- | --- |
| user_id | `0x07800100` | `0x078f0100` |
| login_flag | `0x07800800` | `0x078f0800` |
| user_status | `0x07800f00` | `0x078f0f00` |
| auto-login | `0x07800400` | `0x078f0400` |
| last-login order | `0x07800900` | `0x078f0900` |
| created version | `0x07800e00` | `0x078f0e00` |

Control runs first: `0x02040000`, `SYSTEM_initialize`, integer, length 4,
initial `0x00000000`, `source = "measured"` in
[`runtime/policies/regmgr.toml`](../../runtime/policies/regmgr.toml), from
the owner's 2026-10-23 original-getter console survey. Its current value is
never requested. Raw framing and prototypes reuse
[`t2_regmgr_initval.c`](t2_regmgr_initval.c); see the ordinary wrapper table
and original-library/raw comparison in
[`t2-regmgr.md`](../../docs/research/t2-regmgr.md).

The motivation is the missing fresh/unallocated user-slot fact in
[`s27-home.md`](../../docs/research/s27-home.md). The copy at base `d68afbc`
has no home6 section. Metadata establishes the user_id type/size/stride;
it does not establish a default, an allocated user or a login. Even a
successful InitVal read does not establish a current record or that a
fresh install writes those bytes. In particular, the recurring
`0x01100001` answer must be recorded without treating it as a user ID or
silently substituting zero/-1. Caller privilege and firmware may affect
the answers; label payload-host and ordinary-title runs separately.

## Build and owner run

Use the Bash build commands in [host/README.md](host/README.md), with an
isolated output directory such as `OBJ=/private/tmp/s27-regmgr-user/host`.
The existing CMake glob includes this source automatically; no host change
or metadata generation is needed. Build the directory stage; prepare console
packages separately with the kit outside this repository (ADR-016).

For the owner only, select the experiment with:

```bash
EXP=s27_regmgr_user_initval
printf '%s\n' "$EXP" > "$OBJ/opexp.cfg"
```

Then follow the host's owner installation/running/collection instructions
with this `EXP` and the newly built PKG. Install the rebuilt title, launch
it in a fresh process, collect `/data/opexp.log` before the next valid
launch and close the title using the PS button. The agent does not deploy,
connect to or run anything on the console. Keep captures outside the
repository; no `.expected` file is invented by this task.

Local validation: the host compiles/links with `-Wall -Wextra -Werror` and
creates `eboot.bin`; PKG creation fails in the SDK's AppleCrypto signing
step (`The add-in load operation has failed`). Rebuilding with
`PS4_BUILD_PKG=OFF` succeeds. The freestanding payload also compiles/links
with the runtime's flags: entry 0, no relocations, zero writable data.
Artifacts and build logs are under `/private/tmp/s27-regmgr-user/`.

## Exact records and interpretation

All lines below have the literal `<118>` prefix and a final LF. Angle
brackets in field values below denote placeholders, not literal output.
`id`, `sentinel`, library `rc`, raw `result` and `value` are eight lowercase
hex digits without `0x`; remaining numeric fields are decimal.

```text
<118>sce.reguser scope InitVal-only int ids 13 passes 2 raw_op 7 len 4
<118>sce.reguser resolve int_initval <0|1> errno_accessor <0|1>
<118>sce.reguser_begin path library id <id> pass <1|2> sentinel <sentinel>
<118>sce.reguser path library id <id> pass <1|2> sentinel <sentinel> attempted 1 rc <rc> errno <errno> value <value> changed <0|1> before_ok <0|1> after_ok <0|1>
<118>sce.reguser_begin path raw id <id> pass <1|2> sentinel <sentinel> op 7 len 4
<118>sce.reguser path raw id <id> pass <1|2> sentinel <sentinel> op 7 len 4 rax <rax> cf <0|1> errno <errno> result <result> value <value> changed <0|1> before_ok <0|1> after_ok <0|1> result_before_ok <0|1> result_after_ok <0|1>
<118>sce.reguser complete ids 13 library_records 26 raw_records 26
```

If the getter cannot be resolved, each library return line instead has
this exact shape, without a preceding library `reguser_begin`:

```text
<118>sce.reguser path library id <id> pass <1|2> sentinel <sentinel> attempted 0 rc na errno na value <sentinel> changed 0 before_ok 1 after_ok 1
```

When loading is attempted, these lines precede `resolve` (or the single
`load unavailable` line if the loader cannot be resolved):

```text
<118>sce.reguser load begin module libSceRegMgr.sprx
<118>sce.reguser load rc <rc> start_result <start_result>
<118>sce.reguser load unavailable
```

The runtime additionally prints its usual begin/stamp/resolver/end lines.
There are 52 `path` return records on a complete run, including unresolved
library skips: for each ID, library then raw for pass 1, then library then
raw for pass 2. IDs follow the control and table order above, all slot-1
fields before slot-16 fields. Pass 1 starts the value at `a5a5a5a5`, pass 2
at `5a5a5a5a`. Each four-byte output has an immediately adjacent 16-byte
`c3` prefix guard and 16-byte `3c` suffix guard. Raw result words have
their own identical guards and start at `13579bdf` / `2468ace0` by pass.

Library errno is cleared through libkernel `__error` immediately before
the getter and captured immediately after it; `-1` means unavailable.
Zero errno alone says nothing about the library's RegMgr result, which is
`rc`. Raw `rax` and `cf` are recorded separately from the four-byte
RegMgr `result`: raw errno is `rax` if carry is set, otherwise 0. Library
internal carry/result channels are not observed. Values are printed even
on error to expose unchanged/partially changed sentinels; they are not
valid defaults merely because they are printed. `changed` compares only
against that call's starting sentinel. Accept a candidate returned value
only after both sentinels, successful return channels and every relevant
guard have been checked; compare library and raw independently.

A begin record without its return, or missing final `complete` / runtime
`run.end`, is partial evidence. Guard failure invalidates that call's
value. A successful read does not decide whether an answer is a genuine
default or a missing-initial-value marker, and authorizes no policy or
kernel change. No kernel changes are part of this step.
