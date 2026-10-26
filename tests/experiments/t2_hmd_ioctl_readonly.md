# HMD ioctl read-only probe (op-mol.84)

2026-10-26. **Build only; not sent or run.** The owner runs the payload in
its own process with **PS VR disconnected**. That is a physical prerequisite,
not something this probe detects or changes. No retail ioctl result is known.

## Caller classification and admission

**READ** below means PS4 11.00 decrypted **userspace** and local orbdata;
**INFERRED** identifies the caller's intended kernel contract. No retail
kernel was read. Addresses are module-relative offsets, subtracting the
SysAvControl image's 0x400000 link base where applicable. The S24 counts
and existing ENOTTY replies are recorded in
[the heartbeat note](../../docs/research/t2-shellui-heartbeat.md#actual-hmd-ioctls-and-the-remaining-boundary).
The existing [initializer probe](t2_hmd_readonly.md) and its
[retail record](t2_hmd_readonly.expected) establish disconnected opens and
status mapping only; they establish no ioctl response.

All four commands have FreeBSD **IOC_IN (0x80000000)**: the encoded number
of bytes is copied **into** the kernel. None has automatic outer-argument
IOC_OUT copyout. A pointer inside that input can nevertheless designate
caller memory for a separate kernel write.

| Command / S24 caller | Exact argument supplied by userspace | Caller-memory output contract | Device/console state and probe decision |
| --- | --- | --- | --- |
| **0x8008a018**, SysAvControl, 82 calls, `GET_MENU_SETTING` | Eight inline bytes containing a 64-bit pointer to the caller's **16-byte menu record**. The ioctl's third argument points to the pointer slot, not directly to the record. | **INFERRED nested kernel write**, up to the caller's 16-byte record. Standalone getters pass an uninitialized record and consume it after success. No outer copyout. | Read of current menu settings, with no supplied setting value or follow-on control needed by standalone getters. **Admit this command alone.** |
| **0x8010a019**, SysAvControl, 82 calls, `SET_MENU_SETTING` | **16 inline value bytes**, copied from the GET record after editing settings. These bytes are not a nested output pointer. | No output consumed and no caller-memory write requested by the observed contract. Kernel internals are uninspected. | Menu-state setter. **Exclude**, even when values appear unchanged or the headset is disconnected. |
| **0x8001a029**, SysCore, one call | **One inline input byte**, low byte of the API argument. SysCore supplies **3** to `sceHmdInternalSetCrashReportCommand`. | No output consumed, no output pointer, no outer copyout. | Crash-report control command; exact device/persistent effects are unestablished. **Exclude as a control/setter**, never treat 3 as a query selector. |
| **0x8008a02e**, ShellUI, one trace call | **Eight inline input bytes**. libSceHmd initializes only the **first byte** from its scalar API argument; the other seven are unspecified stack contents. This is **not a pointer**, despite the encoded size of eight. ShellUI supplies 0 or 1 at its call sites. | No output consumed, no output pointer, no outer copyout. | Opaque boolean HMD control, export NID `sWZSZB-mnw4`; no verified descriptive name. Exact state affected/persistence unknown. **Exclude**: toggled input with no read result cannot establish a pure read. |

This is evidence for the **userspace read/control distinction**, not an audit
of hidden driver effects, a guarantee against hardware polling inside a getter,
or a retail measurement of success, length or error behavior. No meaning is
invented for opaque control 0x2e. Disconnection alone does not make any setter
read-only. Unknown control commands remain outside the allowlist.

### Offset evidence

- **SysAvControl +0x13731..+0x13775**, ioctl **+0x13750**: input slot points
  to a separate local result record. **+0x13775..+0x1380a** consumes that
  record, edits menu fields, copies **16 bytes** inline, and issues SET at
  **+0x1380a**. Failure labels at **+0x13767 / +0x13821** distinguish GET
  and SET. A failure log and continuation do not establish a valid reply.
- **libSceHmd +0x2350..+0x239f**, ioctl **+0x237c**: low-level GET passes
  its pointer argument through an eight-byte stack slot. SET at
  **+0x22f0..+0x233f**, ioctl **+0x2320**, passes two incoming eight-byte
  values inline. Standalone getters **+0x2970..+0x29eb** (ioctl
  **+0x29af**) and **+0x2ab0..+0x2b29** (ioctl **+0x2aef**) provide
  uninitialized local 16-byte records and extract bits 6 and 7 of byte 0
  after success, with **no SET**. This independently supports admitting GET
  on its own. Read-modify-write at **+0x2770..+0x281f**, GET **+0x27b6**,
  SET **+0x27fa**, preserves all 16 record bytes except the selected field;
  the four-byte tail is included. Thus eight is the pointer-slot size,
  not the output-record size.
- **libSceHmd +0x1c8d0** exports NID `0z2qLqedQH0`, named
  `sceHmdInternalSetCrashReportCommand` by pinned ps4libdoc. It forwards
  to **+0x35d0..+0x361d**, ioctl **+0x35fa**, with one inline byte.
  **SysCore +0xf34c / +0xf351** supplies 3 and calls that import.
- **libSceHmd +0x3250..+0x329d**, ioctl **+0x327a**: export
  `sWZSZB-mnw4` stores a scalar byte at the start of an eight-byte input
  slot. **ShellUI +0xa21ce / +0xa21da** supplies 0 during initialization;
  **+0xa888c / +0xa888e** supplies 0 and **+0xa8928 / +0xa892d** supplies
  1 on alternate control paths. These are static call sites, not a claim
  that all three executed in S24. The helper **libSceHmd +0x2c70..+0x2ce9**
  can retry control requests; the probe calls syscall 54 directly and never
  enters that helper or any HMD initializer.

Names/call provenance were checked against
`orbdata@f35563c2bf5ff4bf8baf0e474a01c445674bab7f` from
[orbdata.lock](../../contracts/orbdata.lock),
`measured/ps4/images/libSceHmd.sprx/kernel.json`, and
`external/ps4libdoc/system/common/lib/libSceHmd.sprx.json` plus
`external/ps4libdoc/known-names.json`. The census is navigation evidence;
the supplemental userspace reads above establish the pointed-to layout.
SCE symbol/PLT relocations identify the SysCore and ShellUI imports.
Local LLVM reads and scratch analysis stay under `/private/tmp/op84-hmd-ioctl`;
no Sony bytes or disassembly are included in git.

Decrypted userspace source SHA-256 identities:

| Module | SHA-256 |
| --- | --- |
| `system/common/lib/libSceHmd.sprx` | `c5005afcb8bddeaa6de23cd581eabe080087bb45b36c8a9dc89cf6af227f0e71` |
| `SceSysAvControl.elf` | `dd1e02351792434628c537adc49219a2b921df9f7e40b493d5142ef4dfb98ef7` |
| `system/sys/SceSysCore.elf` | `ffac14a98532f5c51fd0cfa04f0f572b6dc9308ac5b0751382497dd2a804d9cb` |
| `system_ex/app/NPXS20001/eboot.bin` (ShellUI) | `21fad72ab3a2abde74d5da704977b560d4fe15179e74d03f2d5468bb7ba755f4` |

## Owner-run protocol

1. With PS VR physically disconnected, run this payload once in its own
   process using the existing harness. It borrows no service descriptor.
2. Initialize a **16-byte stack result to zero**, with **32-byte 0xa5
   canaries immediately before and after**. Initialize a separate guarded,
   aligned eight-byte stack argument slot to that result's address. Both
   guards are also 32 bytes; compile-time assertions enforce adjacency.
3. Attempt one `open("/dev/hmd_cmd", O_RDWR, 0)` (syscall 5). Report fd or
   -1, errno and carry. On failure, issue no ioctl and end without a close.
4. On success, attempt **exactly one** syscall 54 with command
   **0x8008a018** and the address of the **pointer slot**. Report entry,
   return value (-1 on failure), errno and carry. No library call, retry,
   EINTR retry, polling, setter, extra command or invalid-pointer case.
5. Check every guard byte and that the input pointer slot is unchanged.
   Report booleans only, never addresses or potentially overwritten guard
   values. Inspect the original result array, never follow a returned pointer.
   Report each of its 16 offsets with **zero/nonzero only**, even on error:
   no raw values, strings, serials, identifiers, hashes or checksums. Record
   whether the ioctl succeeded beside each byte. Zero initialization means
   unchanged zero bytes cannot establish that the kernel wrote them; error
   buffers are observations, not valid replies. Do not infer that unknown
   fields are safe for disclosure from this small result size or menu label.
6. Wipe the result through volatile stores and clear the pointer slot. Attempt
   one close (syscall 6) of the acquired fd; record rc/errno/carry and end.
   Never retry an ambiguous close. Guard corruption is an invalid-buffer
   observation, with `buffers-ok 0`; there are no further ioctls in any case.

Canaries **detect** nearby overwrites; they are not protected pages and cannot
contain arbitrary kernel misbehavior or stop an oversized write. There is no
signal handler or in-process fault recovery. A blocking call, process fault,
watchdog termination, or entry without its matching return/end is an
**incomplete run**, with no inferred reply or resource cleanup. The source
declares the existing experiment-host 60-second budget; an external runner's
timeout is separate. Retain incomplete logs. A failed close yields
`cleanup-ok 0`, not a claim that the descriptor was released.

Opening read-write follows the measured admission mode; it does not authorize
any device write. Other services may already own descriptors; EBUSY, EPERM,
ENOTTY and other failures are results, not instructions to stop services or
change credentials. A getter can serialize with concurrent service activity;
this probe does not claim interference-free execution or an atomic snapshot.
There are no other device opens, mappings, fd read/write, service operations,
credential changes, console connections or kernel-memory reads in the experiment.

## Build-only handoff

Use the unchanged release harness, runtime and pinned LLVM. The temporary
root contains symlinks to its existing `pins.toml`, `abi-core/runtime`, and
this source under `hardware/experiments/`; no harness input is edited.

```sh
PS4ABI=/Users/mikolajmikolajczyk/src/orbis-ports/ps4-abi-console-run/target/release/ps4-abi
"$PS4ABI" run t2_hmd_ioctl_readonly --no-send \
  --root /private/tmp/op84-hmd-ioctl/root \
  --out /private/tmp/op84-hmd-ioctl/build
```

**MEASURED, local build only:** harness exit **0**; relocation and writable-data
checks pass. An independent LLVM section/relocation inspection confirms
**zero .data bytes and no relocations**. A freestanding FreeBSD-target C11
syntax check with `-Wall -Wextra -Werror` passes. No console payload execution
or contact occurred. The temporary root is not a git checkout, so its harness
stamp is `commit unknown`; identify this build by the hash:

- Payload: `/private/tmp/op84-hmd-ioctl/build/t2_hmd_ioctl_readonly.elf`
- Size: **11,648 bytes**
- SHA-256: **`a73e9e695885f55e0c4e72d150440e33fb01bc50ca34654d6ac579d26c2f8927`**

No `.expected` retail record is fabricated. The target
[HMD implementation](../../kernel/sys/compat/sce/sce_hmd.c) and
[device contract](../../contracts/orbis/devices.toml) remain at their
current explicitly unsupported ioctl boundary pending owner measurement.

## Retail record (2026-10-26, supervisor run, PS VR disconnected)

The supervisor changed the probe to print the 16 returned bytes (a menu-settings record, not an
identifier) before the run. **MEASURED** (`t2_hmd_ioctl_readonly.expected`): `/dev/hmd_cmd` opens;
GET_MENU_SETTING `0x8008a018` succeeds (rc 0) and writes the caller's record through the pointer;
guards and the pointer slot are unchanged. Record: `40 24 19 14 00 00 00 00 00 00 20 00 00 00 00 00`.
These are the current settings of the owner's console, which may differ from a factory default.
