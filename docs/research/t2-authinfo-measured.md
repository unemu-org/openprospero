# T2: measured system-service authinfo

Task `op-mol.33`. Retail PS4 11.00, read from the GoldHEN host with
`tests/experiments/t2_authinfo_services.c`; results in
[`t2_authinfo_services.expected`](../../tests/experiments/t2_authinfo_services.expected).

The 587 output consists of native x86-64 u64 values, already printed as numbers:
authid at +0x00, caps[0..3] at +0x08/+0x10/+0x18/+0x20, attrs[0..3] at
+0x28/+0x30/+0x38/+0x40. The eight words at +0x48..+0x80 are zero.
This mapping agrees with [M3 §5.1](m3-authinfo.md#51-587-get_authinfopid-info),
`struct sce_authinfo` and its generated offset/size assertions in
`kernel/sys/compat/sce/sce_authinfo_layout.h`. The experiment prints `info[i]` at
`i * 8`; no byte reversal or SELF-header interpretation is involved.

All nine identities below are **MEASURED**. Common caps are
`[0x40001c0000000000, 0x800000000000ff00, 0, 0]`; ShellCore instead has
caps[1] = `0x900000000000ff00`. Common attrs are
`[0x4000400080000000, 0x8000000000000000, 0x0800000000000000, 0xf0000000ffff4000]`;
SceSysAvControl and mini-syscore instead have attrs[2] = `0x0010000000000000`.

| Executable (fixture name) | PID | authid | Fixture lines (587, words, 610) | ptype |
|---|---:|---|---|---|
| SceSysCore.elf | 38 | `0x3800000000000007` | 115–133 | 2, measured |
| SceShellCore | 41 | `0x3800000000000010` | 58–76 | 2, measured |
| fs_cleaner.elf | 54 | `0x380000000000001d` | 39–57 | 2, measured |
| SceVdecProxy.elf | 55 | `0x3800000000000003` | 20–38 | 2, measured |
| SceVencProxy.elf | 56 | `0x3800000000000004` | 1–19 | 2, measured |
| orbis_audiod.elf | 39 | `0x3800000000000005` | 96–114 | 2, measured |
| GnmCompositor.elf | 40 | `0x3800000000000009` | 77–95 | 2, measured |
| SceSysAvControl.elf | 36 | `0x380000000000001f` | 134–152 | 2, measured |
| mini-syscore.elf | 1 | `0x3800000000000022` | 153–171 | 2, retained assumption |

Each policy `fixture:` source names the exact 587/610 summary records. The loader
checks successful 587, every offset exactly once, all identity words and the zero
tail; successful 610 must equal ptype. Unlike M3, this experiment does not print
the canary beyond +0x88, so it does not establish the write boundary. Contract
generation preserves the values in the kernel table. Host execution of production
`sce_authinfo.c` checks all nine identities against independent numeric expectations,
including ShellCore's distinct caps and the two distinct attrs arrays, and verifies
that an unknown child resets to the title profile.

All nine have caps[0] bit 62 set. This supplies the previously absent caller bit
implicated in SysCore's rejection of ShellCore's App2 call; the causal diagnosis
and its resolution still need the S24 re-run.

Remaining unknowns: mini-syscore's 610 says `rc 2 failed 1` (an error, not ptype 2),
so its existing ptype stays explicitly assumed. Syscall 612 was not measured;
`proc_type_flags = 0x20` remains the existing VM compatibility choice for every
entry ([T2 flags](t2-proc-type-flags.md)). Fixture notes name these assumptions
separately, with their exact field values and reasons. The measurement identifies
processes by name/PID, not executable vnode path; the existing policy paths,
including SceShellCore.elf for `SceShellCore`, remain compatibility choices.
GoldHEN-host access does not establish access rules for an unprivileged caller or
guarantee identities unaffected by GoldHEN. Bit meanings beyond the existing read
evidence, other firmware/processes, 607 and system IDPS access remain unmeasured.

## S24 re-run (supervisor, 2026-10-22)

Runs r36–r39 used an integration branch (this branch plus t2/av-devices, t2/evf-named,
t2/mbus and t2/ipmi-step2, SceSysAvControl started first with `--pre`).

- r36 and r38: with the measured identities ShellCore gets past the App2 call and
  reaches its network set-up; its pre-10.x `OSIOCAIFADDR_IN6` ioctl then hit an upstream
  FreeBSD overflow and the guest kernel panicked. Fixed by a local FreeBSD patch
  (op-ddb.3, `tools/build/patches/in6-oaliasreq.patch`); not caused by this branch.
- r39 (`~/src/orbkit-dev/obj/s24/runs/r39-in6`): **MEASURED**, SysCore accepts
  ShellCore's App2 synchronous method (transport and result zero), the step that failed
  in r34 with assumed zero caps ([r34 diagnosis](t2-diag-r34.md)). ShellCore then aborts
  later, after the IPv6 loopback configuration gets EPERM in the shared host network
  stack ([r39 diagnosis](t2-diag-r39.md)); next step op-mol.34 (VNET for the jail).
