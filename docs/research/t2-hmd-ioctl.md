# HMD menu-settings getter (op-mol.84)

2026-10-26. **MEASURED** denotes the supervisor's retail experiment or local
validation; **READ** denotes userspace caller analysis or our source;
**ASSUMED** denotes implementation policy beyond the measurement. No retail
Sony kernel was read. Firmware bytes and disassembly are not included here.

## Evidence and scope

**MEASURED, retail:** commit `86f3ba8`,
[t2_hmd_ioctl_readonly.expected](../../tests/experiments/t2_hmd_ioctl_readonly.expected),
records a supervisor-run query in the payload's own process with PS VR
disconnected. `/dev/hmd_cmd` opens O_RDWR; `GET_MENU_SETTING` **0x8008a018**
returns **0** and writes the caller-owned 16-byte record through its supplied
pointer. The pointer slot and both sets of guards remain unchanged. The
supervisor approved disclosure of these menu settings as non-identifying:

```text
40 24 19 14 00 00 00 00 00 00 20 00 00 00 00 00
```

These are the owner's console's **current settings**. The factory default,
behavior with a connected headset, individual field meanings, persistence,
and retail error behavior for invalid pointers remain unmeasured.

**READ, userspace:** the [probe protocol and offset evidence](../../tests/experiments/t2_hmd_ioctl_readonly.md#offset-evidence)
trace libSceHmd's standalone getter at **+0x2970**, ioctl **+0x29af**, and
SysAvControl's ioctl at **+0x13750**. The eight input bytes contain a pointer
to a separate 16-byte menu record. FreeBSD's `IOC_IN` bit **0x80000000**
means the **pointer slot is input**; it does not prohibit a nested output.
GET is distinct from the subsequent 16-byte inline menu setter. These
callers and SCE symbol/PLT relocations were examined without retail kernel
access; the full module identities and orbdata pin are in the probe protocol.

**READ, target transport:** `sys_orbis_ioctl` in
[sce_dmem.c](../../kernel/sys/compat/sce/sce_dmem.c) delegates this command
to native `sys_ioctl`, which supplies the driver with the copied-in
eight-byte argument. The HMD driver extracts its `uint64_t` pointer using
`memcpy`, allowing an unaligned kernel argument buffer, then uses `copyout`
for exactly **16 bytes**. It does not attempt another userspace `copyin`
of the already-copied kernel argument, and it does not write the outer slot.
This follows the nested-output pattern in
[sce_av.c](../../kernel/sys/compat/sce/sce_av.c).

## Implemented contract and policy

**READ, target:** [sce_hmd.c](../../kernel/sys/compat/sce/sce_hmd.c) admits
only the complete command **0x8008a018 on hmd_cmd**, after the existing
Orbis-personality check. All openers read one immutable kernel-held record.
No per-descriptor menu state, allocation, successful-read diagnostic, or
lock around faultable `copyout` is added. Caller edits to the copied record
cannot affect later queries or other openers. The existing descriptor/module
reference lifecycle protects driver text and record storage during use.

**ASSUMED, owner-authorized boot default:** the kernel record is initialized
to the measured current settings above for each boot/module load and shared
by all openers. This is explicitly **not a measured factory default** or
a claim that all retail consoles return these bytes. The record remains
immutable while setters are unsupported; there is no registry backing or
cross-boot menu persistence.

**READ, errors:** inaccessible nested destinations return the `copyout`
error, normally **EFAULT**. Outer-pointer faults are handled by native ioctl
copyin before driver dispatch. These are normal target memory-access
semantics, **not retail error-code measurements**. As with native copyout,
an output spanning an inaccessible boundary can be partially written before
EFAULT; no transactional-output guarantee is made. Such errors never change
the kernel's record. The personality check precedes interpretation of the
argument, including for inherited native descriptors.

**ASSUMED, owner decision pending for setters:** **0x8010a019**
(`SET_MENU_SETTING`), **0x8001a029** (`SetCrashReportCommand`, one input byte)
and **0x8008a02e** (opaque boolean control with an eight-byte inline input)
continue to return **ENOTTY**. The last command's exact effect is unknown.
No setter is made successful by the getter implementation. Wrong-node
GETs, altered direction/size variants, and other unsupported commands also
retain ENOTTY and bounded per-node diagnostics. Wrong-node/invalid-command
results are target policy, not new retail measurements. The disconnected
status mapping and stream behavior are unchanged.

[devices.toml](../../contracts/orbis/devices.toml) records the getter's
input direction, pointer-slot size, nested output, measured provenance,
assumed shared default and remaining control refusals. Device status stays
`partial`.

## Validation

**READ, host coverage:** [test_hmd.py](../../tests/orbis/test_hmd.py)
executes the production driver under ASan/UBSan with checked device,
descriptor, VM and copyout doubles. The menu oracle is parsed directly from
the supervisor's retail record. Coverage includes exact 16-byte delivery,
unchanged outer pointer and surrounding canaries, an unaligned input slot,
the same source record across independent openers and Orbis processes,
caller-copy mutation, inaccessible/read-only/short nested output ranges,
native and Prospero rejection before argument interpretation, wrong-node
GETs, changed direction/size variants, and all three refused controls.
Existing rollback, shared status mapping and descriptor/map lifetime cases
remain covered. A short-range double models partial delivery plus EFAULT;
it is not a substitute for guest VM fault handling.

**READ, guest coverage:** the existing Orbis image
[hmd.c](../../tests/orbis/images/hmd.c) now checks GET through an eight-byte
pointer slot, all 16 default bytes, guards and unchanged input, independent
opens, EFAULT for NULL/invalid nested pointers and an invalid outer pointer,
and ENOTTY for all three controls and GET on other nodes. A later GET checks
that refused controls did not change the record. The existing `hmd` group
in `tests/orbis/run.py` discovers these named checks from the image source;
no new test group or build mechanism is needed. The host test cross-builds
this Orbis image and its native admission companion with the pinned LLVM.

**MEASURED, local validation:**

- `PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tests/orbis python3 -m unittest -v test_hmd`:
  **2 tests pass**, including ASan/UBSan production-handler execution and
  cross-compilation of both guest images.
- `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis -p 'test_*.py'`:
  **732 tests run, 8 skips, no failures**, exit 0.
- `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tools/contracts -p 'test_*.py'`:
  **117 tests pass**.
- `PYTHONDONTWRITEBYTECODE=1 python3 tools/contracts/contracts.py check`:
  **pass**, 365 syscalls / 39 structs, unchanged source pins.
- `git diff --check` and research-note local link validation: **pass**.

Host-suite logs are `/private/tmp/op84-hmd-ioctl/host-tests.log` and
`/private/tmp/op84-hmd-ioctl/contract-tests.log`. Guest checks are compiled
but **not VM-executed by this worker**. The supervisor runs the full
kernel/VM gate; this worker did not contact a console or execute a VM.

## Proposed chapter 07 amendment (supervisor applies)

> **Amendment 2026-10-26 (op-mol.84, `docs/research/t2-hmd-ioctl.md`):**
> The disconnected HMD contract now supports GET_MENU_SETTING 0x8008a018
> on `/dev/hmd_cmd`. Its IOC_IN argument is an eight-byte caller pointer;
> the driver copies 16 menu-setting bytes to the pointed-to caller buffer,
> with normal copyout EFAULT handling. The supervisor's disconnected retail
> probe measured success and the owner's current settings. One immutable
> kernel record, shared by every opener, uses those settings as an
> **ASSUMED boot default**, not a measured factory default. There is no
> menu persistence or setter support: SET_MENU_SETTING 0x8010a019,
> crash-report control 0x8001a029 and opaque boolean control 0x8008a02e
> remain ENOTTY pending the owner's decision. Other HMD ioctls remain
> unsupported; the status mapping and admission contract are unchanged.

This proposed text supersedes the earlier chapter-07 statement that every
HMD ioctl returns ENOTTY. No architecture or ADR file was edited here.
