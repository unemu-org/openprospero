# T3 authinfo audit (op-hdt.56)

2026-11-01. Repository READ and host validation only; no VM, console or
retail kernel inspection.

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

For 607, [M3 §5.2](m3-authinfo.md#52-607-get_self_auth_info--not-implemented)
explicitly leaves the title sandbox namespace explanation open. Its
experiment passes seven literal paths but does not check their visibility
with stat/open or compare the same object inside and outside a sandbox.
All seven A2 replies leave the buffer untouched: four system files,
`/system` and the missing path return ENOENT; `/app0/eboot.bin` returns
EPERM. [The later T2 READ](t2-fs-sandbox-type.md#implemented-scope-and-assumptions)
establishes the pathname ABI from userspace, but labels the title refusal
policy ASSUMED and does not establish retail lookup/permission ordering.
Therefore the reason cannot be established by this READ. Per the task's
fallback, 607 remains unchanged (EPERM for every title path); A2's six
ENOENT cases remain a documented divergence, not passing guest assertions.
