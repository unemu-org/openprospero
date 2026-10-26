# HMD initializer read-only probe (op-mol.77)

**Not run or sent.** Owner approved this retail probe category on 2026-10-26.
The supervisor runs it in the payload's own process with **PS VR disconnected**.
The probe records that requirement; it does not detect or change the physical
connection. No retail result or expected page contents are invented here.

## Scope and order

The source follows the device admission/mapping portion of the userspace
`libSceHmd` initializer at +0xbf0, as READ in the heartbeat investigation.
It deliberately does not call the initializer itself, since that would also
perform operations beyond this approved sequence.

1. Open `/dev/hmd_cmd` with `O_RDWR` (2), mode argument 0.
2. While that descriptor is held, attempt **one** additional `hmd_cmd` open
   with the same flags. Record its result and close it immediately on success.
   A failed duplicate open is an exclusivity observation, not a retry trigger;
   continue with the original descriptor held.
3. Open `/dev/hmd_snsr`, `/dev/hmd_3da`, then `/dev/hmd_dist`, each `O_RDWR`.
   After any failed **primary** open, skip all remaining opens and the mapping,
   and clean up only descriptors this probe actually acquired.
4. Only after all four primary opens succeed, call `mmap(NULL, 0x4000,
   PROT_READ, MAP_SHARED, hmd_dist_fd, 0)`.
5. If mapping succeeds, copy its 4096 aligned 32-bit words once into an owned
   16 KiB stack buffer. Print nonzero offsets and values subject to redaction
   below; report zero/nonzero/redacted counts. This pass is bounded and is not
   an atomic snapshot or a measurement of stability over time.
6. Attempt `munmap` once, then close the primary descriptors in reverse order:
   hmd_dist, hmd_3da, hmd_snsr, hmd_cmd. After a mapping failure, close the
   acquired descriptors without attempting to unmap an invalid address.

Every operation has an entry and return record. Opens report the returned fd
or -1 and the captured errno/carry. Mmap reports the returned virtual address
or MAP_FAILED and errno/carry. Cleanup reports return status and errno/carry.
The raw syscall numbers are 5/6 (open/close), 477 (mmap), 73 (munmap), as used
by the existing Orbis ABI research. The mapping flags/length/offset come from
the userspace initializer READ, not a claimed retail measurement by this probe.

There are **no ioctls**, descriptor reads/writes, additional devices, setters,
service calls, credentials changes, signal handlers, polling or retries.
The experiment does not open console logs or other files. The existing
harness provides its ordinary evidence output. Source state is on the stack;
there are no pointer tables or non-const static objects.

## Page output and redaction

The owner identifies this as an HMD connection/status page, not console identity
storage. Nevertheless its complete field layout is unmeasured. To avoid printing
possible serial/identifier material, the probe conservatively redacts a nonzero
word when either:

- its value exceeds `0xffff` (large unknown numeric words could be identifiers);
- it overlaps at least two printable ASCII or UTF-16LE characters, including
  sequences crossing a word boundary.

Redacted words report **offset, nonzero 1, value-redacted 1**, without their
value, bytes, text, hash or any transformed identifier. This deliberately
also hides some legitimate large flags/counters and text labels. Small numeric
words which do not meet the text test report offset and the 32-bit value.
The connection query previously READ uses offset +4; it receives the same
redaction policy rather than a special exception. Omitted offsets were zero
in this single copied sample. The copied page is wiped after reporting.

## Interference, failure and cleanup limits

ShellUI on retail may already hold these devices. `EBUSY`, `EPERM`, `ENOENT`,
mapping failures and other errors are **results**, not requests to stop another
process, change credentials or retry. A primary open refused because of another
holder may prevent reaching the duplicate-open case or status page. Even a
successful same-process duplicate is not a cross-process exclusivity test.
Opening a device may itself have driver side effects; disconnected PS VR and
read-only mapping do not prove otherwise. No existing descriptor is borrowed,
and no descriptor belonging to the harness or ShellUI is closed.

A duplicate close failure stops the remaining primary sequence and triggers
cleanup of the primary descriptors, without retrying that ambiguous close.
Any failed cleanup is recorded with `cleanup-ok 0`; it does not establish
resource release. A fault, blocking call, watchdog termination or entry without
its matching return/end is an incomplete run, with no inferred success or
cleanup. The source declares a 60-second experiment-host budget; the payload
runner's external timeout is separate. No in-process recovery is installed for
a mapping fault. The supervisor retains incomplete logs as evidence.

## Build only and handoff

Built with the existing **release ps4-abi harness**, its unchanged runtime and
pinned LLVM, using `run --no-send`. The temporary root supplies symlinks to
the harness's existing `pins.toml` and runtime and to this source; it changes
none of those inputs. Artifacts are outside the repository. No kernel build,
Orbis test or VM was started while the supervisor's gate was running.

```sh
PS4ABI=/Users/mikolajmikolajczyk/src/orbis-ports/ps4-abi-console-run/target/release/ps4-abi
"$PS4ABI" run t2_hmd_readonly --no-send \
  --root /private/tmp/op77-hmd-readonly/root \
  --out /private/tmp/op77-hmd-readonly/build
```

**MEASURED, build only:** harness exit 0; its relocation and writable-data
checks pass. The temporary root is not a git checkout, so the harness stamp
is `commit unknown`; the artifact hash below identifies this exact build.

- Payload: `/private/tmp/op77-hmd-readonly/build/t2_hmd_readonly.elf`
- Size: **12,712 bytes**
- SHA-256: **`a75d70c2e8f80ed9cb596619cebad8cf286776c877b9b6993fbc645206dac98a`**

No upload, `record`, console connection or payload execution was performed.
The supervisor alone runs it and records the retail result.

## Retail record (2026-10-26, supervisor run, PS VR disconnected)

`t2_hmd_readonly.expected`. **MEASURED** in the GoldHEN payload host process:
all four devices open read-write; a second open of `/dev/hmd_cmd` while the
first is held also succeeds (not exclusive); `mmap` of 0x4000 bytes,
PROT_READ, MAP_SHARED, offset 0 from `/dev/hmd_dist` succeeds. The page is
zero except six words: 0x17c = 1, 0x19c = 0xffff, and four words above
0xffff that the probe redacts (0x198, 0x1a4, 0x1a8, 0x1ac). The connection
word at offset 4 is 0. Unmap and all closes succeed.
