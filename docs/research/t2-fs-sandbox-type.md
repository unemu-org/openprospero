# T2: file sandbox type for ShellCore application launch

**READ** means supplied 11.00 userspace/repository instructions or data;
**MEASURED** means an identified console fixture or OpenProspero run;
**ASSUMED** means compatibility policy without a matching retail measurement.
The query now succeeds, but **NPXS20001's exact retail sandbox byte is not
established**. Its current zero answer is ASSUMED. The read-only console
probe below is the remaining measurement step, not an experiment the agent ran.

## Failure and kernel-facing ABI

**MEASURED OpenProspero:** S24 `obj/s24/runs/r53-devact/terminal.txt:169`
reports `sceSblACMgrGetFsSandboxType(/system_ex/app/NPXS20001/eboot.bin)`
failing with `0x8002004e`. The first relevant sequence is
`trace.txt:5669–5671`: ShellCore pid 1057 opens `/dev/devact`, then
hits `nosys 607`, errno 78. ShellCore translates this **ENOSYS** to an
SCE errno. This is not an ACMgr ioctl or another devact operation. The
trace's zero arguments for nosys do not establish NULL inputs: the
unimplemented entry has no argument decoding.

**READ:** the private wrapper is statically linked into
`system/vsh/SceShellCore.elf`, +0x6825e0..+0x682658. Scanning the supplied
11.00 ELF/SPRX SCE dynamic symbol tables finds no import/export for
`sceSblACMgrGetFsSandboxType`, NID `hh2LVuC5DFo`. A source name in a
diagnostic does not identify a library exporter. ShellCore SHA-256:
`5f8e606dbfe034cc3f4bc3a8da77ddabb50476e0304bc3251b8dc6b7efdf4a4b`.
Addresses are ELF virtual offsets; code file offsets add 0x4000. Reproduce
with `tests/orbis/dynlib_oracle.py` Image/nid, SCE JMPREL decoding and
llvm-objdump's address ranges. No Sony code listings or bytes are added here.

In our own words: the wrapper preserves the pathname in rdi, clears a
0x88-byte stack object, puts its address in rsi and calls PLT +0xe21440.
That PLT's GOT +0x13de800 has JMPREL symbol `p2xgfB-30g8`, the raw
`get_self_auth_info` export. Libkernel exports it at +0x1e90,
libkernel_sys at +0x2900 and libkernel_web at +0x2b980. The libkernel_sys
stub loads **607** and uses normal carry/errno handling. On libc result
-1 the wrapper returns -1; otherwise it returns the **unsigned byte** at
output +0x38. There is no request selector, size word, separate sandbox
output pointer or inline pathname.

| ABI element | Layout | Evidence |
|---|---|---|
| rdi | pointer to terminated pathname | READ wrapper and its callers |
| rsi | pointer to 0x88-byte output authinfo | READ clearing and call |
| +0x00 | u64 authid | existing authinfo contract |
| +0x08 | four u64 caps | existing authinfo contract |
| +0x28 | four u64 attrs | existing authinfo contract |
| +0x38 | low byte of attrs[2], sandbox type | READ +0x682636 |
| +0x48..+0x87 | reserved tail | zero policy, as for 587 |
| syscall result | 0 success; carry/errno on failure | READ error stub; ASSUMED handler success convention |

## ShellCore's subsequent branches

**READ:** initializeMountRoot calls the wrapper at +0x31ef60, just after
the development-expiry predicate. A negative result takes the diagnostic
and errno-translation path at +0x31f549..75. A successful result is retained
as the type; this is not a Boolean test.

| Type | Resulting branch |
|---|---|
| 0 or 1 | +0x31f2f6 includes the marked root-table mounts `/usb1`..`/usb7`, `/disc`, `/sce_sbx`, `/mnt`; +0x31f8bf chooses `/system_data/nobackup/temp/sqlite/system` as the nullfs source for the randomized-word `/sqlite` destination |
| 2..255 | skips those marked root-table entries and uses `/system_data/nobackup/temp/sqlite/other` for that sqlite destination |
| 0 | two other launch sites, +0x3001d4 and +0x300f62, normalize it to 1 before further type dispatch |
| 5..10 | after normalization, those launch sites enter the additional launch/mount helper +0x3256e0; other successful types bypass that helper at this point |
| -1 | aborts through errno; never treated as a sandbox type |

The root-table test uses its flag byte at entry +8. Both sqlite branches
also mount the becore temporary directory afterwards. Devfs and other
root setup have independent gates; they are not evidence for enum names.
The additional helper is a separate path, not proof of public enum names
or of valid retail assignments for every byte.

For NPXS20001 a byte in the 0/1 class follows the system sqlite and extra
mount path; raw 0 normalizes to 1 at the other launch sites. **ASSUMED
current answer: 0**, from the existing default profile's attrs[2].
**MEASURED related evidence:** all nine listed service profiles have low
byte zero in the existing fixtures/policy, and the ordinary title's 587
fixture also has attrs[2] zero. These are process observations for other
executables, not a 607 observation for NPXS20001. Its decrypted ELF has no
authenticated SELF authinfo, and it has no policy entry. Neither its exact
retail byte nor equivalence of its file/runtime profiles follows from
those observations. Do not claim that every system application must get
zero or add a per-path NPXS20001 override without evidence.

## Implemented scope and assumptions

**READ implementation:** only the Orbis table wires 607. A listed Sony
caller (the existing non-title identity boundary, including ShellCore)
may query a file. The handler copies the path, uses namei in the caller's
namespace, requires a regular vnode with read access, and reads four magic
bytes under its lock. Directories/devices fail EINVAL; non-ELF/non-SELF or
short headers fail ENOEXEC; lookup/access/read/copy errors are preserved.
No device is opened, and no file is written. Magic is a compatibility
filter, not full image validation or authentication, and grants no authority.

The referenced **target** vnode uses the same prison-root-relative policy
lookup as exec. Symlinks resolve to their target, and chroot cannot rename
the prison-relative policy identity. Replies use the target profile,
never caller authinfo, ptype or budget. The existing logged fallback to
the title profile on an unresolved vnode path cannot elevate an identity.
Vnode/process references and locks are released before copyout. Exactly
0x88 initialized bytes are copied; no credentials or process identity change.

**ASSUMED:** exec profiles describe files too, with their existing default
for unlisted images, and ELF representations are admitted alongside SELF
magic. NPXS20001 therefore gets the default authinfo and byte zero, not
invented system caps/authid. No policy values or per-path sandbox table
are added. The full default reply for that app is unmeasured even though
the default originated in a measured title-process fixture.

**ASSUMED refusal policy:** title callers fail EPERM with untouched output.
This does not reproduce every retail title error: the original fixture
gets ENOENT for system paths and EPERM for app0. Native/other personalities
cannot use the handler; native 607 remains ENOSYS. Every handler error,
including copyout faults, uses the shared rate-limited logger with 607 and
errno. No additional ACMgr operations are implemented. Ordinary FreeBSD
copyout may partially modify a partly mapped destination before EFAULT;
there is no transactional output guarantee for that case.

The historical 607/ENOSYS conclusions in m3-authinfo.md are superseded by
this READ ABI and scoped implementation; its retail title measurements
remain valid.

## Read-only retail probe (not run)

`tests/experiments/t2_fs_sandbox_type_readonly.c` issues exactly
`607("/system_ex/app/NPXS20001/eboot.bin", reply[0x88])`. It records
result/carry, all reply words, guards on both sides, and unsigned byte
+0x38 **only on success**. It never mounts, launches, attaches, patches,
changes credentials or writes console state. It calls no guessed private
function address. A failed query's poison byte must not be interpreted as
a sandbox type; payload-host permission may differ from ShellCore's.
The agent compiled/linked it but did **not** run it. A successful retail
reply can confirm or replace the current type assumption; its other
fields need their own evidence before changing the full app profile.

## Validation

**MEASURED OpenProspero**, scratch `/private/tmp/op-fs-sandbox`:

- `python3 -m unittest discover -s tests/orbis`: 578 tests pass, five
  skips. Two subsequently added tests in `test_fs_sandbox_type.py` pass
  separately (guest/console probe compilation and runnable contract selection).
  Production-handler tests check a nonzero target byte, different
  caller/target policies, default, exact reply/guards, faults, access/read
  failures, short/unknown magic, isolation, error logs and reference release.
- `python3 -m unittest discover -s tools/contracts`: 112 pass. The stale
  assertion that 607 remains an ENOSYS probe was updated.
- All 42 personality units compile/link with real kernel options into the
  scratch module. FreeBSD source/build trees are read-only inputs.
- `python3 tools/contracts/contracts.py check`: pass, 365 syscalls,
  34 structs. `git diff --check`: pass.
- A private staging copy received the fresh module, current devfs rules,
  rebuilt Sony/native authinfo probes, new file probe and current packed
  dispatch plan. Focused command:

  ```sh
  IMAGE=/private/tmp/op-fs-sandbox/openprospero.raw \
  QEMU=/private/tmp/op-fs-sandbox/qemu-offline.py PERSIST=1 TMPDIR=/private/tmp \
  python3 tests/orbis/run.py --out /private/tmp/op-fs-sandbox/run \
    --no-build --no-image --only fs_sandbox_type --only authinfo
  ```

  **14/14 checks pass**, exit **5** as expected for a partial run (3/219
  named live checks, not a full merge gate). QEMU had network backends and
  devices removed and `-nic none` added. The guest uses synthetic fixtures
  at service/app paths, not original ShellCore. It checks system/title
  callers, output guards, symlinks, errors, chroot/jail and native isolation.
  Clean shutdown, uptime 32s. Logs: `host-tests.log`, `probe-tests.log`,
  `contract-tests.log`, `module-build.log`, `vm-run.log`, `run/results.log`
  and `run/console.log`. Scratch disk images and staging were deleted;
  logs and module remain. Normal images/build output were not changed.

## S24 re-run — supervisor to fill

No S24 re-run was performed by the agent. Record the run directory, pid
1057's 607 result, consumed byte, selected mounts and next launch boundary
here. Separately record a successful retail probe before calling the
chosen byte retail-equivalent.

## Proposed chapter text

“ShellCore's private sceSblACMgrGetFsSandboxType passes a pathname and
0x88-byte output to get_self_auth_info (607), then returns unsigned byte
+0x38, attrs[2]'s low byte. Root setup separates types 0/1 from larger
types for extra mounts and system versus other sqlite storage. Other
launch sites normalize zero to one and send types 5..10 to an additional
launch/mount helper. OpenProspero admits this read-only query for listed
Sony processes and uses the same target-vnode identity policy as exec.
Unlisted images use the default profile, an explicit assumption currently
giving NPXS20001 zero; its retail file-authinfo byte remains unmeasured.
This synthetic metadata grants no FreeBSD privilege and does not
authenticate SELF files. Unsupported callers and inputs fail with logged
errors. See t2-fs-sandbox-type.md and its read-only console probe.”

## Retail probe result (2026-10-24)

**MEASURED-CONSOLE**: the supervisor ran `t2_fs_sandbox_type_readonly` on the owner's
PS4 11.00, from a GoldHEN payload host. Syscall 607 for `/system_ex/app/NPXS20001/eboot.bin`
succeeded (rc 0, guards intact), and all 0x88 reply bytes were zero. The sandbox type at
+0x38 is therefore **0**, which matches the value implemented here. Every other reply field
was also zero for this caller. Whether ShellCore, as a privileged system process, gets
non-zero authinfo fields stays OPEN, because the payload host's permissions do not
establish ShellCore's.
