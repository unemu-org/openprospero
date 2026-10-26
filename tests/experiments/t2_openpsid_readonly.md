# OpenPSID read-only probe design (op-mol.77)

**Selections 0–2 were run by the supervisor; see Retail record below.**
Selection 3 is designed and compiled, **not run**. This is a supervisor-selectable
experiment, not a boot step or permission to deploy. It uses syscall 202 and its own guarded output buffers;
it never mutates a sysctl, opens a device, accesses a service or reads a kernel.

The default build only resolves `machdep.openpsid` and
`machdep.openpsid_for_sys` and requests their sizes with NULL output. It
records numeric OID metadata, return/carry, lengths and guard status.
Numeric OIDs are metadata, not console identifiers.

Separate opt-in builds select public value reads (`T2_OPENPSID_VALUES=1`)
or system value reads (`=2`). Each uses capacities 0, 1, 15, 16, 17, 32 and
16 in its own 32-byte guarded buffer. Outputs contain no identifier bytes,
hashes or UUIDs: only status, length, guard/bounds preservation and equality
of successful 16-byte reads within this one process. These observations
cannot establish cross-boot, cross-title or cross-jail identity scope.

The public and system privilege behavior is unknown. Run each selection in
a fresh own experiment process in the supervisor's chosen context, without
changing its credentials or accessing existing system processes. An entry
without its return/end is a partial observation (including a possible
SIGSYS), not success. No signal rescue, privilege escalation, setter,
arbitrary-pointer case, or automatic retry is included.

The experiment host discovers a file defining `ps4abi_main` after rebuild;
see [the host instructions](host/README.md). No expected retail output is
invented. The first useful record establishes OID resolution, size
and caller-context admission. The owner's subsequent synthetic installation
identity policy is recorded below; no real console identity enters the repository.

## Retail record (2026-10-26, owner-approved run)

Run by the supervisor on a retail PS4 11.00 (firmware 11.008.001) through
`ps4-abi run`, in the GoldHEN payload host process. Three runs: the default
build (`t2_openpsid_readonly`), then private builds with
`T2_OPENPSID_VALUES` 1 and 2 (the same source with the define prepended).
Output: `t2_openpsid_readonly.expected` (timestamps stripped; no identifier
bytes are printed by the probe).

**MEASURED:**

- Both names resolve: `machdep.openpsid` is OID 7.1076 and
  `machdep.openpsid_for_sys` is OID 7.1075 (name2oid returns 8 bytes).
- A size query with a NULL buffer succeeds with length 16 for both.
- Value reads with capacity 0, 1 or 15 fail with ENOMEM (12), carry set.
  The returned length stays equal to the capacity passed in; bytes past
  the capacity and both guards are unchanged.
- Capacity 16, 17 or 32 succeeds with length 16 and leaves the bytes past 16
  unchanged. Repeated reads in one process return the same 16 bytes.
- The first successful value read in each run returned only after a long
  delay in the captured log (about 19 s for `machdep.openpsid`, about 30 s
  for `machdep.openpsid_for_sys`); later reads were immediate. These are
  receive timestamps of the debug log, not an in-process measurement.

**Limits:** the payload runs in a GoldHEN-escalated host process, so this
does not measure the privilege gate a title or ShellUI meets. The run did not
compare the two names' values with each other.

## Cross-name comparison (selection 3, not run)

Build with `T2_OPENPSID_VALUES=3`. After the existing metadata queries,
read OIDs 7.1076 and 7.1075 into separate guarded 16-byte stack buffers in
the same process. Report only return/carry/length, guard preservation and
`equal` (0/1; -1 means comparison unavailable). No identifiers, hashes,
pointers, files, setters, non-const statics or pointer tables are used.
The existing return/error records remain useful if one read fails or a
privilege failure terminates the process. Do not infer inequality from -1.

**OWNER policy, 2026-10-26:** OpenProspero generates a random synthetic
OpenPSID once on first boot, stores it on persistent data and retains it
across boots. It never uses a real console value. **ASSUMED:** the public
and system names currently return that same installation value; this is
not established by the three retail runs above. Title/ShellUI privilege
gates remain unmeasured; the implementation adds no gate to these reads.

**MEASURED (fourth run, `T2_OPENPSID_VALUES` 3, same day):** in one process
both names return 16 bytes and the two values are equal (`equal 1`); no
long first-read delay was seen in this run. Same limit as above: the
process is GoldHEN-escalated, so title or ShellUI privilege is not measured.
