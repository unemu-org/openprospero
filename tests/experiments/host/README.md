# PS4 experiment host

Console packages are built with the kit outside this repository (ADR-016).

Implementation of `op-5ry.55`, according to the [S54 project](../../../docs/research/s54-experiment-host.md).
An ordinary game application links the unchanged `tests/experiments/*.c`. Each file gets its own
`-Dps4abi_main=exp_<name>_main`; CMake generates a sorted table `exp_table.c` in the build
directory. The table comes from the files `tests/experiments/*.c` that define `ps4abi_main`;
a new `.c` file gets into it after a rebuild.
The only function of an experiment with external visibility may be `ps4abi_main`; helpers must be
`static`. The `ps4-abi run` path and its sources stay unchanged.

The identifiers are fixed: `TITLE_ID=TMPS10054`, `CONTENT_LABEL=OPEXPHOST0000000`, the title
"OpenProspero experiments". The application does not open VideoOut and renders nothing.

## Building

Commands from the root of OpenProspero, in the **bash** shell. Local checkouts of the kit,
`orbis-compat` and `ps4-abi-console-run`, the OpenOrbis SDK and the tools indicated by `--check` are required.
No data needs to be fetched from the console. The kit must not be modified.

```bash
export ORBIS_KIT_DIR="$HOME/src/orbis-ports/orbis-porting-kit"
export ORBIS_COMPAT_DIR="$HOME/src/orbis-ports/orbis-compat"
export OO_PS4_TOOLCHAIN="${OO_PS4_TOOLCHAIN:-$HOME/.local/opt/openorbis}"
export PS4ABI_CONSOLE_RUN="${PS4ABI_CONSOLE_RUN:-$HOME/src/orbis-ports/ps4-abi-console-run}"
"$ORBIS_KIT_DIR/scripts/orbis-new.sh" --check
source "$ORBIS_KIT_DIR/scripts/ps4/orbis-env.sh"

OBJ="$HOME/src/orbkit-dev/obj/exp-host"
cmake -S tests/experiments/host -B "$OBJ" \
    -DCMAKE_TOOLCHAIN_FILE="$ORBIS_CMAKE_TOOLCHAIN" \
    -DPS4ABI_CONSOLE_RUN="$PS4ABI_CONSOLE_RUN"
cmake --build "$OBJ"

find "$OBJ/pkg-stage" -type f -print
wc -c "$OBJ/eboot.bin"
shasum -a 256 "$OBJ/eboot.bin"
```

`PS4ABI_CONSOLE_RUN` can also be given only through the environment; by default it is
`~/src/orbis-ports/ps4-abi-console-run`, as in `tests/orbis/build.py`. CMake compiles directly
from there `abi-core/runtime/ps4abi_nid.c` and `ps4abi_text.c`, using the unchanged `ps4abi.h`.
It does not copy the runtime, does not compile `ps4abi.c` and does not use `payload.ld`.

The build uses the kit's toolchain, `orbis_compat_verify()`, `ps4_create_eboot()` and
a stage-only metadata recipe, with `-Wall -Wextra -Werror`. The host's own runtime uses libc and libkernel;
the toolchain adds the mandatory `orbis-compat` overlay. The optional `liborbis-runtime.a`, `ps4-app`
and Mesa are not needed. The results are `$OBJ/exp_host` (ELF), `$OBJ/exp_host.oelf`, `$OBJ/eboot.bin`
and `$OBJ/pkg-stage` with eboot, SFO, icon and the two SDK modules.
CMake forces `PS4_BUILD_PKG` OFF under ADR-016 and refuses to configure
inside the repository. No ELF, SELF, PKG or SDK module ends up in the repository.

The stamp has the form `stamp    commit <ps4abi>+op<openprospero>   package IV0000-TMPS10054_00-OPEXPHOST0000000.pkg   title TMPS10054`.
Both fields contain the shortened HEAD of the corresponding repositories. Each independently gets `-dirty`:
`<ps4abi>` for changes in `abi-core/runtime`, `<openprospero>` for changes in `tests/experiments`
(including the host, headers, documentation, tests and `.expected` files, also new files).
Because the application contains all experiments, the stamp applies to the whole image. Each
`cmake --build` checks the HEAD and the file state of both checkouts; a changed stamp updates the header
and rebuilds the host. It does not require a manual reconfiguration. The commit field remains a single
token; the stamp and record parsers in `abi-core` keep it whole as `harness.commit`.

## Configuration and behaviour

`/data/opexp.cfg` contains exactly one significant line: the full name from the table below, without `.c`.
Empty lines and comments starting with `#` in the first column are skipped; comments have no
length limit. The name is at most 64 bytes. LF, CRLF and a last line without LF are accepted.
Spaces are not trimmed, letter case matters, comments after the name are not supported.

A missing file, a read error, an empty file, an unknown name, a second name (also an identical one), a name longer
than 64 bytes or a NUL byte mean: a reason and the full list of available names, **without `run.begin` and without
calling the experiment**. There is no default experiment. The whole file is checked before the start.
An invalid configuration gives diagnostics only in the console log; it does not open or zero
`/data/opexp.log`, so the previous run remains to be collected. NUL is an error also in a comment.

Each runtime line goes through `sceKernelDebugOutText(0, line)` to the console log and, without buffering,
to `/data/opexp.log`, with the same prefix `<118>` and exactly one final LF. Lines are at most
1023 bytes together with LF; text that is too long is truncated with the marker ` [cut]` before the LF.
The file is zeroed at each start with a valid configuration (one experiment per run),
opened with `O_APPEND`; usually there is one `write` per line, with handling of EINTR and short
writes. The host tries to move the descriptor with `fcntl(F_DUPFD, n)`, in turn for
`n = 100, 50, 25, 12, 6` (as long as the minimum is greater than the original fd). After success it closes
the original fd before entering the experiment and prints `host: /data/opexp.log on fd N`.
If all attempts fail, it keeps the fd obtained from `open` and prints
`host: /data/opexp.log stays on fd N (F_DUPFD errno E)`; the experiment still runs.
Both notes go only to the console log, before `run.begin`. Protecting the log from being closed
on low fds therefore depends on a successful duplication; experiments must not close descriptors they do not own within the same process, especially the host's log fd.
**PS4 11.00 measurement, 2026-10-19, two runs of the title:** each call of
`fcntl(F_DUPFD, n)` returned `EINVAL`, also for the lower minimums. This is the observed behaviour of the
game process, which requires leaving the log on the original fd.
It must be collected before the next valid start. A failure to open the file blocks the experiment
and gives the reason in the console log. A write error gives there a diagnostic of an incomplete copy; if it occurs before
entry into the experiment, the experiment will not be called. A failure of the medium during the experiment
may leave only the record in the console log.

The selected run has `run.begin`, a note about `sceKernelDebugOutText`, the build and firmware stamp,
the experiment lines and `run.end`, if the function returns without an explicit mark of an incomplete run
and without a log write error (a partial copy of the file is an incomplete run, without `run.end`).
The source may declare a total run budget with the comment `exp-host budget-us N`; CMake writes
it into the experiment table. The marker must be
exactly one and have the form ` * exp-host budget-us N` with a positive N; otherwise the CMake configuration
ends with an error, and a change of the marker regenerates the table. Right after the cfg is accepted, before
opening the log and before resolving symbols, the host starts one thread without I/O (linked
`pthread_create`, `clock_gettime`, `usleep`, `_exit`), which after N µs calls `_exit(1)`. It covers
every write, join, checkpoint, `run.end`, `fsync` and `close`. It withdraws only after
the evidence is finalised; then the title waits, as before, for closing with the PS button, so a successful
run does not end with `_exit` by SIGSYS. If the thread cannot be started, the experiment does not start
and the log is not opened. Experiments without the marker work as before.
S22 additionally has an internal watchdog of the main thread: after the limit is exceeded it writes the operation to the buffer,
and a separate thread tries to write the log without fsync. After 100 000 µs the watchdog ends the process
with `_exit` regardless of the write progress, without `run.end` and without cleaning up the library. Sub-cases
of composites have separate limits and a log checkpoint; the cfg parser still accepts one name. The note about `sceKernelDebugOutText` gives the
address of the symbol used, linked from libkernel. The symbols requested by `ps4abi_resolve` and
`ps4abi_call`, and the function reading the firmware, are resolved by name through
`sceKernelGetModuleList` and `sceKernelDlsym` on the real module handles. An unresolved
function does not get `run.call`. The formatting is provided by the original `ps4abi_text.c`.

After the final note the host appends `run.end` only to the file, performs `fsync` on the log (retrying EINTR)
and checks `close`; errors of both operations are reported only in the console log. `run.end` goes to the klog
only once the write, `fsync` and `close` have succeeded; each error means no `run.end`. It finalises the file in the same way after an error
of the write before entry into the experiment. A title built with `PS4ABI_RUN_END_KLOG_ONLY` (the S27 pad probe) never writes `run.end` to its file; klog is its only receipt. After the run or after rejecting the configuration it waits in `sleep(1)` for the title to be closed
with the PS button. This is a deliberate update of the S54 assumption about `return` from `main`: the current
`scripts/orbis-new.sh` of the kit describes SIGSYS in `_exit` and error CE-34878-0 after such a return.
An experiment ended by a signal or hung will not print `run.end`; a second experiment never
starts in the same process.

## Installation, running and collection — commands for the owner

The commands below are only prepared. The agent does not run `deploy.sh`, `logs.sh`, `record`
or any connection, port check or upload to the console. The owner runs them by hand.
The first measurement: `hello601`, then `m1_privileged`, `s01_gc_probe`, `s03_equeue_gpu`, and finally
`s01_gc_submit` (it actually sends packets to the GPU; description of the conditions in the source and S54).

```bash
KIT="$HOME/src/orbis-ports/orbis-porting-kit"
OBJ="$HOME/src/orbkit-dev/obj/exp-host"
EXP=hello601
# Package prepared separately with the external kit.
PKG=/private/tmp/console-packages/IV0000-TMPS10054_00-OPEXPHOST0000000.pkg
printf '%s\n' "$EXP" > "$OBJ/opexp.cfg"

# 1. Owner sends the PKG and configuration.
"$KIT/scripts/ps4/deploy.sh" --pkg "$PKG" --name opexp \
    --also "$OBJ/opexp.cfg:/data/opexp.cfg"

# 2. Owner installs /data/pkg/opexp-YYYYMMDD.pkg from the console menu.
#    A new PKG under the same TITLE_ID requires reinstallation.

# 3. Optionally: the owner enables the record BEFORE launching the application.
#    The working directory stays outside the ps4-abi-console-run checkout and the repository.
SCRATCH="$OBJ/record"
ps4-abi record "$EXP" --binary "$OBJ/eboot.bin" \
    --source "tests/experiments/$EXP.c" --root "$SCRATCH" \
    --hardware "$SCRATCH/hardware" --captures "$SCRATCH/captures"

# 4. Owner launches “OpenProspero experiments” from the console menu.
#    the record ends after run.end; after the run the owner closes the title with the PS button.

# 5. After the run the owner collects /data/opexp.log (also without an earlier record).
PS4_LOG_DIR="$OBJ/logs" "$KIT/scripts/ps4/logs.sh" opexp

# Alternatively, the live console log: start it before launching the application,
# in a separate terminal. It also covers errors before main().
PS4_LOG_DIR="$OBJ/logs" "$KIT/scripts/ps4/logs.sh" klog
```

When only the name of the experiment changes, the PKG does not need to be built or installed again:

```bash
EXP=m1_privileged
printf '%s\n' "$EXP" > "$OBJ/opexp.cfg"
"$KIT/scripts/ps4/deploy.sh" --also "$OBJ/opexp.cfg:/data/opexp.cfg"
# Then repeat steps 3–5; start the title in a new process.
```

`logs.sh opexp` filters names containing `opexp` and downloads the `.log` files, so it handles this name
without the `orbis-` prefix. `PS4_LOG_DIR` directs the captures outside the repository and the kit.
Reading `abi-core/src/record.rs` confirms that `--binary` is only read to compute the SHA256;
there is no format validation of the flat payload, so `eboot.bin` is acceptable. `record` itself
does not send the binary, but it connects to the console log, so the owner alone runs it too.

Results from the game process will be separate `tests/experiments/<name>.app.expected` files, with `{commit}` as
in the existing results. This task does not create them; the current `.expected` files remain the results of payloads.
The first measurement must confirm the output channels, firmware, behaviour after `run.end` and the permissions of
an ordinary game process; local tests do not replace these measurements.

## Experiments in the table

The list matches the current `.c` files; at run time the authoritative list is the one printed by
the installed PKG after rejecting the configuration.

| Name | Scope |
|---|---|
| `dynlib_dlsym_forms` | Forms of name and NID in `dynlib_dlsym` |
| `dynlib_list` | List of modules, segments, TLS and module information |
| `dynlib_loadstart` | Module loading, relocations and reference counters |
| `hello601` | Check of the log channel and NID computation |
| `m1_clocks` | Clock identifiers, resolution and timer creation |
| `m1_info_ex_size` | Size of the data written by `dynlib_get_info_ex` |
| `m1_privileged` | Results of privileged calls in the game process |
| `m2_s07_file_offset` | Granularity of file offsets when mapping |
| `m2_s07_mincore` | `mincore` vector, values and page step |
| `m2_s07_mprotect_part` | Protection of a fragment of a 16 KiB page through `mprotect` |
| `m2_s07_mprotect_top` | `mprotect` above the upper bound of the user map |
| `m2_s07_stack` | Stack map of the current thread and candidate for the main stack |
| `pages16k` | Granularity of `mmap`, `munmap` and `mprotect` |
| `pages16k_unmap` | Read after a partial `munmap`; deliberate SIGSEGV, possibly no `run.end` |
| `s01_dce_probe` | DCE device interface |
| `s01_gc_probe` | Opening `/dev/gc` and controlled ioctl attempts |
| `s01_gc_submit` | Submit from direct memory, NOP packets and the GPU label |
| `s02_budget` | Process memory budget |
| `s02_dmem` | Allocation and mapping of direct memory |
| `s03_equeue_gpu` | equeue graphics events, vblank and flip |
| `s03_equeue_user` | User events and equeue timers |
| `s05_init_values` | Process initialisation values, procparam and SDK version |
| `s06_edge` | Edge cases of system calls |
| `s06_umtx_ctx` | `_umtx_op` and the context format from `getcontext` |
| `t1_mxcsr` | MXCSR and x87 control word at entry, in threads and around `strtod` (op-5ry.35) |
| `t1_sonylib` | Deterministic results of libSceRtc and libSceLibcInternal (T1 differential) |

## Local check without a console

S22 experiments (`op-5ry.58`): [cfg, order and interpretation](../s22_ipmi.README.md).
The `s22_ipmi*` family measures 622 and only the read of `GetAppStatus` in SceLncService;
`s22_evf*` / `s22_sema*` measure their own flags and semaphores. Separate `.c` files are
registered automatically by the existing CMake glob; they do not change the cfg format.
Error attempts have their own cfg and are run at the end; before a risky call
a line stays in the log, even when the process dies instead of returning errno.

```bash
python3 tests/experiments/host/test_host.py
python3 tests/experiments/host/test_s22.py
```

The test compiles the real host code, the formatter, NID and `hello601` with local libkernel stubs
and inputs/outputs. It checks the rejection of configurations, the 64-byte limit, CRLF, markers and stamp,
resolution through rare module handles, no `run.call` on error, identity of the file with the log,
preservation of the previous log on an invalid configuration and zeroing on a valid one, long lines,
fd protection after successful duplication, successive duplication minimums and leaving the original fd
after `EINVAL` in all attempts. Both variants also check read, write errors
(also after entry into the experiment), fsync and close errors (including EINTR and a short write). It does not
connect to the network and does not execute raw experiment syscalls. It requires Python 3.8+ and clang; on Apple
Silicon it compiles the x86_64 test and uses Rosetta, just like the SDK tools of the kit.

The test `test_s22.py` uses only local stubs of 622, public EVF/sema and threads.
It checks composites, tag uniqueness, canary, registration and join errors, EINTR behaviour
after EAGAIN, and the watchdog exit after blocking 201/320. It does not execute PS4 syscalls.

## In the VM gate

`tests/orbis/run.py` group `title` (`op-gf6.31`) runs this app in the VM, in the jail `sony`, once
per experiment of `EXPERIMENTS` in `tests/orbis/title_guest.py` (`hello601`, `t1_sonylib`, `t1_mxcsr`), and
compares each `/data/opexp.log` with `tests/experiments/<name>.app.expected`. While that console
record is missing, the log check is a SKIP (`console record missing`) and the VM's log stays in
`<out>/runs/title-<name>/opexp.log`. It takes
the app from `OP_TITLE_APP` (a `pkg-stage` directory) or builds it with the commands above into
`<out>/title-host` when `ORBIS_KIT_DIR` is set, and the firmware modules from `OP_PS4_FW`. Inputs,
oracle and SKIP policy: chapter 12, "The title check (T1)".

The same title traversal also runs `t4_dmem_ctx`, `t4_dmem_alloc`,
`t4_dmem_alias`, `t4_vq_bytes`, `t4_flex_charge` and `t4_flex_refund`, each in
its own host process. CMake already includes these sources in the generated
experiment table. Their oracle uses `tests/experiments/<name>.expected` and
`tests/orbis/t4_memory_guest.py`; its named masks and known divergences are
documented in `docs/research/m3-dmem-design.md`, "S8 VM retail oracle
(2026-11-02)". Each run keeps `retail-oracle.txt` beside the unmodified log.
Use a host app rebuilt from this checkout when supplying `OP_TITLE_APP`.
