# Orbis test results outside the console (op-57b)

Update op-zt3: commands together with frames are now packed into the image and run by short
`f3 <nr>` calls in the same shell. The nonce is substituted once at session start; frames, dmesg
slices and panic detection remain as described below.
[Measurements and test selection](gate-speed.md).

## Problem

`tests/orbis/run.py` runs the test programs in a QEMU machine and, until now, read their results
from the serial console (COM1). The kernel (`printf`, `log()` without a `/dev/klog` reader) and
syslogd (copies `kern.warning` through `/dev/console`) also write to the same console. These writes
land in the middle of program lines, so whole `ok   …` lines stop matching and the gates fail at
random. Evidence: `obj/check/20261020-031924/orbis/console.log` lines 4432–4442,
`obj/check/20261020-075351/orbis/console.log` line 4455, `obj/check/20261020-081153/orbis.log`.

## Why console exclusivity was rejected

Three previous rounds on this branch (ce52ef8, d6b59af, e98c287) tried to silence everyone else
writing to the console: `kern.consmute=1`, killing the syslogd process group, DDB scripts unmuting
the console, recovery after a failure, and reading diagnostics from dmesg. Each independent review
found another hole, because the console by design has many writers:

- after syslogd is stopped, `syslog(3)` with `LOG_CONS` writes directly to `/dev/console`
  (`lib/libc/gen/syslog.c:317`), so every program that logs ends up back on the console;
- SIGKILL does not prove that processes writing to a tty have finished (writes in flight, forked children);
- a silenced console also hides what must be visible: startup messages, DDB, part of a panic;
- the mechanism (DDB, muting, restoring) was larger than the test itself (ADR-010).

Conclusion: do not fight the console; move the results to a channel that has one writing process.

## Design

1. **Second serial port.** `tools/qemu/run.sh` with `RESULTS=<file>` adds
   `-serial mon:stdio -chardev file,id=results,path=<file> -serial chardev:results`: COM2,
   in the guest `uart1`, `/dev/cuau1`. The kernel console stays on COM1: `boot/loader.conf` has only
   `console="comconsole"` (port 0x3F8), the `uart.0` hint has the console flag, and `/etc/ttys` starts
   getty on `ttyu1` only `onifconsole`. At the start of the session the test checks this with a
   separate check: `kern.console` does not contain `ttyu1`, and `fstat` shows that only `script`
   holds the port.
2. **Test session on a pty.** After logging in on the console, the runner types
   `script -q /dev/null -sh > /dev/cuau1`. `script(1)` gives the login shell a pty as its controlling
   terminal and copies everything from the pty to COM2; it is the only writer to that port. Programs
   still have a terminal on stdout (line buffering as before, no duplication of the stdio buffer
   after `fork`), and `uprintf` from `imgact_sce` lands on the pty, so it also goes to the results
   channel. The shell is started as `-sh` (a link in `/tmp/f3-session` on `PATH`), like the getty
   shell, because one check matches its message `-sh: ./syscalls: Exec format error`. The first
   command of the session is `set +o emacs +o vi; stty -echo` (in this order: disabling libedit
   restores the remembered terminal state together with echo), so the typed commands do not come
   back on the channel.
3. **Console for writing only.** The runner still types commands on the console (script passes them
   to the pty; the console tty is in raw mode during this time). It waits for the result and the
   step markers on the channel, not on the console; in the meantime it only drains the console into
   `console.log`. Before accepting each result (also one already waiting in the buffer), it drains the
   console to the end and rejects the result if `panic: ` or `Fatal trap ` appears anywhere in the
   line: `vpanic()` in stable/15 does not start on a new line, and writes to `/dev/console` bypass
   `cnputs_mtx`, so the panic text can be appended to an unfinished line. After `poweroff` the runner
   watches the console until QEMU exits (`-no-reboot`; at most 120 s, then an error and `kill`),
   because FreeBSD prints the uptime before the `shutdown_post_sync`/`shutdown_final` handlers
   (`kern_shutdown.c`), and only then looks for a panic. The console stays fully alive.
   *Deviation from the supervisor's design* ("console for step markers"): a step-end marker on the
   console would need a second writer to the console on the test side, while on the channel the
   markers and the result come from one process in the right order, so the host does not have to wait
   for port COM2 to catch up with the console.
4. **Frames.** For each session the host draws a 16-character nonce (`secrets.token_hex(8)`). Each step
   is `printf '\n%s\n' F3-<nonce>-STEP-n-BEGIN; <command>; printf '\n%s\n' F3-<nonce>-STEP-n-END`.
   The host takes the result only from between these two lines; a missing end is a timeout and a
   session failure. The nonce protects against accidental collision: the output of a test program
   (e.g. a line `…-END` in a fixed format) does not end the frame early and does not hide later `FAIL`
   lines or the status. It is not a secret (the session start line is echoed before `stty -echo`, and
   the kernel boundaries are visible in dmesg), and it is not meant to defend against a malicious
   guest: the test programs are our code. Any line with this session's marker inside a frame is an
   error; the only exceptions are the dmesg separator and the kernel boundaries of its own step
   `kernel=True`, whose layout `kernel_slice` checks.
5. **Kernel messages of a step.** Steps whose checks read kernel lines (klog from 601, `sce:` from
   `log()`) have `kernel=True`: before and after the command they write the boundaries
   `F3-<nonce>-KERNEL-n-BEGIN`/`-END` to `/dev/console`, which `kern.log_console_output` (default 1)
   writes into msgbuf. In the same frame `dmesg -a` saves one snapshot of msgbuf (`dmesg-rc` must be 0);
   in the whole snapshot each boundary must occur exactly once (`dmesg-begins`, `dmesg-ends`;
   counted before the cut, because `sed` ends the range at the first END and would hide a second one),
   then `sed` cuts the range, and a second read counts the start boundary again (`dmesg-recheck` must be 1).
   msgbuf overwrites from the oldest bytes, so when the start is still present after the first read,
   nothing after it was lost during the read either (`subr_msgbuf.c` silently skips overwritten bytes).
   A missing, duplicated or lost boundary ends the session with an error before any check sees an empty
   slice, so the absence check (bad magic) cannot pass from an empty read. The lines `[pid comm] …` from
   the slice feed `run.klog` and the S04 oracle (the timestamp is the moment the host received the
   frame, not the moment of emission).
6. **Whole kernel records.** FreeBSD buffers `printf`/`log()` in `PRINTF_BUFR_SIZE` bytes on the stack
   and hands the buffer to msgbuf after `PRINTF_BUFR_SIZE - 2` characters (`putbuf` in `subr_prf.c`);
   each piece is a separate write under a lock, and another write (a syslogd copy through
   `/dev/console`, another processor) can get in between the pieces. `GENERIC` has 128, and the checked
   refusal "wrong module identity" is 131 characters (PID 1234). `kernel/conf/OPENPROSPERO` therefore
   sets `PRINTF_BUFR_SIZE=256` (`nooptions` + `options`; a configuration change, not a code change): a
   record of up to 253 characters goes to msgbuf in one write. The host rejects a step whose slice has a
   line that is not a syslogd copy and has 254 characters or more, because only such a line could have
   been cut (the first piece is exactly 254 characters, or it is glued to a foreign write into a longer
   line). This way no checked record can be cut silently: it is either whole or the step fails. Syslogd
   copies (`KERNEL_PREFIX`) are skipped by this rule: cutting them can only spoil the match of the copy,
   and the kernel record they copy is in the slice separately and whole. Cost: 128 bytes more stack in the
   kernel `printf` paths. A host test makes sure that the constant in `run.py` equals the value in the
   configuration.

All checks have the same patterns and expected markers as before the change. In the refusal steps
`dmesg | tail -n 80` is replaced by the step slice, which is narrower (only the lines from the time of
the step). Host tests (`tests/orbis/test_run.py`) check frames, console noise (including a cut line as
in op-57b), a missing frame end, panic, the kernel slice and every way the run can fail.

## What was removed

`kern.consmute`, stopping/killing syslogd, DDB scripts `kdb.enter.*` with unmuting,
`failure_diagnostics` (recovery and dmesg dump after a failure), restoring dmesg at the end and
unmuting before `poweroff`. QEMU shutdown was kept but time-limited (write to stdin without blocking,
`C-a x`, then `kill`), because it is useful independently of op-57b.

## Risks

- **Long kernel lines.** A line 601 or a diagnostic longer than 253 characters ends the step with an
  error (point 6), even when nothing cut it. Today the longest lines are about 131 characters.
- **`docs/architecture/02-kernel.md`** lists the explicit `OPENPROSPERO` options; the new option
  `PRINTF_BUFR_SIZE` is not there yet (the chapter belongs to the supervisor).
- **Background writes.** A process started in the background during one step writes to the session
  pty, so a late write lands in the frame of another step. The dtrace stderr therefore goes to
  `/tmp/dt.err`; the other background processes (`spin`) write nothing. A new test with a background
  process must redirect its output.
- **Boundaries in msgbuf through the console.** They depend on `kern.log_console_output=1` (the default).
  When someone turns it off, `kernel=True` steps fail (no boundaries), they do not pass.
- **Order relative to the kernel.** Kernel lines and step stdout lie in the frame in separate parts;
  no check compares their relative order.
- **Panic.** Detected by `panic: ` or `Fatal trap ` anywhere on the console (no test prints these words
  to the console). A panic whose text reaches the console only after the step result has been accepted
  will be noticed at the next step or after `poweroff`; another failure (a hang) ends with a step
  timeout as before.
