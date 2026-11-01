# T3 authinfo audit (op-hdt.56)

2026-11-01. Repository READ, owner-supplied MEASURED retail results and host
validation; no VM, console or retail kernel inspection by this worker.

The authinfo guest group now stages our synthetic `authinfo.c` at all eleven
S27 daemon paths already in the policy: NPXS21000, 21002, 21003, 21004,
21006, 21007, 21010, 21016, 21019 and 21020 `eboot.bin`, plus NPXS21002's
`webrtc_daemon.self`. These are under **`/system/vsh/app`**, as established
by [S27's path mapping](s27-home.md#measured-first-boot-daemon-authinfo-complete-retail-rerun),
rather than `/system_ex/app`. Independent guest constants assert every
recorded 587 word (including the zero tail), successful 610 type 2, and
all nine appinfo words from `s27_authinfo_daemons.expected`.

Appinfo is launcher state, not an exec-profile field
([launch appId](t2-appinfo-id.md)). Our listed SysCore launcher installs
the record on itself, then execs each staged daemon; the daemon reads it
without writing it. This checks preservation across exec, not firmware
launch orchestration. The runner requires every daemon's status, identity
marker, completed contract and appinfo assertion. Host tests compare with
the raw retail record and reject a change in any asserted word or type.

The S27 user helpers absent from the profile table are
`orbis-jsc-compiler.` (pid 60), `SecureWebProcess.se` (59) and
`SecureUIProcess.sel` (58). Their 587/610/appinfo values are recorded, but
appinfo identifies NPXS20001, not their exact executable filenames or
backing paths. No path is invented. ShellUI itself already has its own
measured profile. SceSpkService, SceAudit and the kernel/thread entries
have failed 610 queries and no executable path; they cannot supply a
complete daemon exec profile. Existing service profiles skipped by the
S27 source are covered by their separate T2 records. No policy is added.

## 607 title lookup order: retail result and implementation

**MEASURED:** the new [title record](../../tests/experiments/t3_auth607_order.expected)
and its [source](../../tests/experiments/t3_auth607_order.c) supersede the
earlier fallback. TMPS10054, retail firmware 11.008.001, independently opens
each path read-only before calling 607. All six replies leave the entire
`0x88`-byte output and both guards untouched.

| Path | Title's open | 607 |
|---|---|---|
| `/app0/eboot.bin` | success | EPERM (1) |
| `/app0/sce_sys/param.sfo` | ENOENT (2) | ENOENT (2) |
| `/app0` | success, directory | EINVAL (22) |
| `/dev/null` | success, device | EINVAL (22) |
| `/system/common/lib/libkernel.sprx` | ENOENT (2) | ENOENT (2) |
| `/nonexistent` | ENOENT (2) | ENOENT (2) |

**Decision / READ:** `sce_authinfo.c` now resolves the supplied path using
the caller's native `namei` namespace, rejects a non-regular vnode with
EINVAL, then refuses a title's regular file with EPERM. A title never
reaches file access/header reads, policy selection or output copy. System
processes retain their existing access, image-magic and file-policy behavior.
The existing system guest checks remain in place; the title-only missing
path check now expects ENOENT.

**ASSUMED boundary:** the samples establish this order, not every possible
namei error or permission case. Native lookup errors and symlink handling
remain the adapter policy. The VM's own title sandbox decides visibility;
607 does not hide named paths itself. In particular, a visible regular
`/app0/sce_sys/param.sfo` returns **EPERM**, while an absent one returns
**ENOENT**. The host test executes production 607 with a visible regular
param.sfo and verifies EPERM, untouched output and no file read. This is
the source-derived VM answer, not a VM measurement. A VM EPERM where retail
returned ENOENT would be a sandbox-content difference, provided the VM's
own open succeeds; ENOENT from 607 despite that visibility would be a 607
difference. The same reasoning applies to a visible regular system library.

**Guest coverage:** the gate's title steps now run `t3_auth607_order` as
the experiment-host title. Its semantic oracle requires all six open and
607 rows, successful closes, exact errors, carry/raw errno, unchanged
output and guards. It derives the param.sfo and system-library expectations
from that title's actual open results and retains every row in
`runs/title-t3_auth607_order/opexp.log`. No guest was executed in this task,
so actual VM visibility/result for param.sfo remains **unmeasured**.

## Local validation

| Exact command | Result |
|---|---|
| `python3 -m unittest discover -s tests/orbis -p test_sce_authinfo.py` | 20 passed, 0 failed, 0 skipped |
| `python3 -m unittest discover -s tests/orbis -p test_title.py` | 23 passed, 0 failed, 0 skipped |
| `python3 -m unittest discover -s tests/orbis -p '*fs_sandbox*.py'` | 2 passed, 0 failed, 0 skipped; guest image compiled |

Shared contracts/module/whitespace checks are recorded in
[the dynlib note](t3-dynlib-audit.md#requested-local-validation). No `bd`,
commit, VM or console commands were run.
