# S32 P1 arm64 tooling (spike only)

This tooling stays on `spike/s32-p1-tooling`. M7a ports it through review.
The default build, image and runner remain amd64. `--arch arm64` selects
`TARGET=arm64 TARGET_ARCH=aarch64`, `OPENPROSPERO_ARM64` and the separate
`$MAKEOBJDIRPREFIX/image-arm64` image directory. Both architectures share
`MAKEOBJDIRPREFIX`; FreeBSD puts their objects in different target subtrees.

`OPENPROSPERO_ARM64` includes `OPENPROSPERO`, so it inherits the existing
architecture-neutral additions, and adds `COMPAT_FREEBSD10`. READ:
stable/15 `sys/arm64/conf/std.arm64:44-48` has compatibility options for
11–14 and omits 10. Arm64 builds and installs no local modules. A nonempty
`LOCAL_MODULES` or `RETAIL_FIRMWARE` for an arm64 image is an error until M7a.
The arm64 image has a native FreeBSD configuration and does not start an
Orbis jail or load `orbis.ko`.

## Supervisor commands

Run from this worktree, serially. These commands build and boot; the worker
has only run host tests. Leave the normal `FREEBSD_SRC`, `MAKEOBJDIRPREFIX`,
pin checks, `SOURCE_DATE_EPOCH` and reproducibility defaults in force.

```sh
# The current shared QEMU checkout already has base-reconnect applied.
# Omit QEMU_EXTRA for a clean pinned checkout without that optional patch.
QEMU_EXTRA=vhost-user-base-reconnect JOBS=4 tools/qemu/build-qemu-aarch64.sh
JOBS=4 tools/build/build.sh --arch arm64 all
JOBS=4 tools/build/mkimage.sh --arch arm64
RESULTS=/private/tmp/s32-arm64-com2.log tools/qemu/run.sh --arch arm64
```

If the shared QEMU source already has the older EnTSO patch from `086a8012`,
the supervisor must replace it before building. The source guard intentionally
rejects that older patch as an unexpected change. Run only for that checkout,
after checking that the reverse check succeeds; other patches remain applied:

```sh
git show 086a8012:tools/qemu/patches/arm64/hvf-tso.patch > /private/tmp/s32-hvf-tso-old.patch
QEMU_SRC=${QEMU_SRC:-$HOME/src/orbkit-dev/qemu-src}
git -C "$QEMU_SRC" apply --reverse --check /private/tmp/s32-hvf-tso-old.patch && \
  git -C "$QEMU_SRC" apply --reverse /private/tmp/s32-hvf-tso-old.patch
# Then run the builder above to apply the corrected patch and rebuild.
```

The build script applies the existing FreeBSD patches just as the amd64
builder does. Worker rules prohibit running it against the shared source;
the supervisor owns that operation. The QEMU builder accepts only the
pinned source plus the requested patches, and refuses other changes before
applying anything. It enables vhost-user and the existing kick-pipe patch,
plus the spike EnTSO patch in `patches/arm64/`. This subdirectory keeps the
unchanged `tools/pins` patch registry valid for the amd64 builder. Switching
between the two builders on the same checkout after EnTSO is applied needs
separate source checkouts or supervisor patch management; the arm64 builder
never silently reverses another patch.

The QEMU default prefix is `~/src/orbkit-dev/qemu-aarch64`. Its bundled
`edk2-aarch64-code.fd` supplies UEFI; `QEMU_EFI` overrides the path. The GPT
image has a 64 MiB FAT32 ESP with `EFI/BOOT/BOOTAA64.EFI`, plus a UFS root.
`makefs -T` fixes timestamps, `volume_id=1` fixes the FAT serial, and `TZ=UTC`
fixes FAT timezone conversion. The existing UFS and GPT reproducibility
arguments and amd64 BIOS layout are unchanged. Raw and, when `qemu-img` is
available, QCOW2 outputs are both named `openprospero` in the selected image
directory. If conversion is unavailable, boot the raw image explicitly:

```sh
IMAGE="${MAKEOBJDIRPREFIX:-$HOME/src/orbkit-dev/obj}/image-arm64/openprospero.raw" \
  tools/qemu/run.sh --arch arm64
```

The runner uses `-M virt,highmem=on -accel hvf -cpu host -smp 8`, a PL011
console, virtio disk and user-mode virtio networking. Images run with
`-snapshot` unless `PERSIST=1`. With `RESULTS`, it adds `virtio-serial-pci`
and a non-console `virtserialport` at port 1, backed by the results file.
`RESULTS_CONTROL` (the S24 dev shell) adds port 2 on its own Unix socket:
QEMU discards guest writes to a virtio serial port while no client is
connected, so results cannot share the socket as they do on amd64 COM2.
FreeBSD's `virtio_console` driver (built into `OPENPROSPERO_ARM64`) exposes
`/dev/ttyV0.1` and `/dev/ttyV0.2`.
Port 0 is reserved by QEMU for `virtconsole`; using port 1 avoids making
results a system console. Without `RESULTS`, only PL011 is configured.
The amd64 COM2 `/dev/cuau1` path is unchanged. The new arm64 results path
has host validation only; record device enumeration and a clean results
capture on the next supervisor boot.
HDA, 9p and vhost-user GPU integration remain M7a/M8a device work; extra
QEMU arguments still pass through. No vhost-user GPU is added by this runner.

## EnTSO and the guest probe (M0.5)

READ: the macOS 27 SDK `Hypervisor.framework/Headers/hv_vcpu_types.h:343-350`
exposes `HV_SYS_REG_ACTLR_EL1` since macOS 15 and documents EnTSO at bit 1.
READ: `hv_vcpu.h:267-288` and Apple's
[setter documentation](https://developer.apple.com/documentation/hypervisor/hv_vcpu_set_sys_reg(_:_:_:))
require the owning vCPU thread. The QEMU patch calls the setter and getter
from that thread for each vCPU, at initialization and register restoration
(including reset/PSCI CPU_ON). Set or readback failure with `tso=on` stops
QEMU. The builder compiles an SDK API probe without creating a VM.
`--disable-pvg` preserves the MEASURED 2026-11-04 workaround for `PGTask_t`
in `hw/display/apple-gfx.m` under the macOS 27 SDK.

```sh
TSO=on RESULTS=/private/tmp/s32-arm64-tso-on-com2.log tools/qemu/run.sh --arch arm64
# After shutting down that VM, repeat with a fresh snapshot:
TSO=off RESULTS=/private/tmp/s32-arm64-tso-off-com2.log tools/qemu/run.sh --arch arm64
```

Unset `TSO` works with stock HVF. An explicit `on` or `off` requires the
patched QEMU property. `off` is the default and leaves the framework's
default weak ordering in place. The patch forwards trapped guest
`MRS ACTLR_EL1` reads to **API readback**, rather than returning the requested
property. Guest writes remain ignored, keeping ordering a host policy.
READ: `patches/arm64/hvf-tso.patch` terminates QEMU with the CPU index and API
error if a trapped ACTLR read fails, for either property value. Returning an
error to the pinned `hvf.c` system-register trap dispatcher would leave the
PC unchanged and repeat the same MRS indefinitely.

Use FreeBSD's existing DDB probe; there is no new guest module, process,
protocol or XI ABI. READ: `sys/arm64/arm64/machdep.c:979-984` implements
`show specialregs` with `READ_SPECIALREG(actlr_el1)`. In the guest as root:

```sh
sysctl debug.kdb.current=ddb
cpuset -l 0 sysctl debug.kdb.enter=1
```

At `db>` enter `show specialregs`, then `continue` (answer any pager prompt).
Expect `actlr_el1` bit 1 set (`0x2`) with `TSO=on`, and clear with `TSO=off`.
Repeat the `cpuset` command for CPUs 1 through 7 to read every vCPU. Pinning
the caller keeps debugger entry on the selected CPU. This is a register
probe, not a memory-ordering proof. MEASURED guest readback, FEAT_AFP exposure,
the ordering litmus set, TSO cost, reset/CPU_ON behavior, SMP/timers and UART
mapping still require the supervisor's VM runs under op-xe1.26.10/M0.5.
Do not enable a translator's fast ordering tier on this tooling's host tests
alone (ADR-018 decision 8).

### Per-CPU startup and reset procedure (supervisor, VM required)

Run the following twice, serially: first with `TSO=on`, then with `TSO=off`
and distinct log names. This allows an in-process reset: the trailing
`-action reboot=reset` overrides the runner's `-no-reboot` (READ: pinned
QEMU `qemu-options.hx:5228-5247`, `system/vl.c:3486-3488`). Enable the existing
PSCI trace event to identify which lifecycle calls actually occurred:

```sh
TSO=on RESULTS=/private/tmp/s32-tso-on-lifecycle-com2.log \
  tools/qemu/run.sh --arch arm64 -action reboot=reset \
  -trace enable=arm_psci_call 2>/private/tmp/s32-tso-on-lifecycle-psci.log
```

In the guest as root, confirm eight active CPUs and enter DDB once per CPU:

```sh
sysctl kern.smp.cpus kern.smp.active
sysctl debug.kdb.current=ddb
for cpu in 0 1 2 3 4 5 6 7; do
    echo "ACTLR probe: CPU $cpu"
    cpuset -l "$cpu" sysctl debug.kdb.enter=1
done
```

At **each** `db>` prompt, run these commands, then let the loop enter the
next CPU. Record the console output; DDB uses COM1, not the COM2 results log.
READ: FreeBSD `sys/kern/subr_pcpu.c:393-414` shows the current CPU when
`show pcpu` has no argument; `show specialregs` reads the executing CPU's
registers (`sys/arm64/arm64/machdep.c:979-984`).

```text
set $lines = 0
show pcpu
show specialregs
continue
```

Require the CPU ID to match the loop label and `(actlr_el1 & 0x2) == 0x2`
for `on`, or `== 0` for `off`, on all eight CPUs. Record the whole ACTLR
value; other bits need not be zero. A missing CPU or wrong bit fails the
run. Check the host PSCI trace for secondary CPU_ON calls rather than
assuming that a scheduler affinity change performs CPU_ON.

After the loop completes, run `shutdown -r now` in the guest. Keep the same
QEMU process running, wait for the guest to boot, and repeat the full
eight-CPU loop and DDB commands. Then switch to the QEMU monitor with
Ctrl-A C, enter `system_reset`, return to the console with Ctrl-A C, wait
for boot, and repeat the loop again. Record the reset source, all eight
CPU IDs and ACTLR values after each reset, and repeat the entire procedure
with `TSO=off`. A new QEMU process only tests initialization, not reset.

**CPU_OFF/CPU_ON scope.** READ: pinned QEMU `target/arm/arm-powerctl.c:49-81`
runs CPU_ON reset work on the target vCPU, while `:236-273` queues CPU_OFF
work; neither path destroys the HVF handle. The host test executes both
callbacks for CPUs 1–7, including repeated off/on and pending register
restoration. It also tests reset restoration on all eight CPUs and fatal
API failures on CPU 7. HVF and scheduling are mocked, so this does not
measure the real framework's behavior.

READ: pinned FreeBSD `sys/arm64/arm64/mp_machdep.c:436-457` uses
`psci_cpu_on` for AP startup, and `sys/dev/psci/psci.h:41` exposes CPU_ON
without a corresponding CPU_OFF wrapper. This image has no runtime PSCI
power-cycle control. `cpuset`, DDB stop/start and reboot do **not** establish
a PSCI CPU_OFF/CPU_ON pair on a selected CPU. Actual repeated CPU_OFF/CPU_ON
under HVF remains an op-xe1.26.10/M0.5 guest-fixture check; use a guest with
a supported CPU power-cycle path and record both calls plus ACTLR readback
on the target CPU after each CPU_ON. Do not call raw CPU_OFF from DDB on
an online FreeBSD CPU. The procedure above covers FreeBSD startup CPU_ON
and reset with per-CPU DDB readback, not runtime CPU hotplug.

## Host validation

```sh
OP_TEST_CONFIG="$HOME/src/orbkit-dev/obj$HOME/src/orbkit-dev/freebsd-src/arm64.aarch64/tmp/legacy/usr/sbin/config" \
OP_TEST_MAKEFS="$HOME/src/orbkit-dev/obj$HOME/src/orbkit-dev/freebsd-src/arm64.aarch64/tmp/legacy/usr/sbin/makefs" \
  python3 -m unittest discover -s tests/tools -p 'test_arm64_tooling.py' -v
for script in tools/build/build.sh tools/build/mkimage.sh tools/qemu/run.sh tools/qemu/build-qemu-aarch64.sh; do
  sh -n "$script" || exit
done
git diff --check
```

The tests execute temporary copies with mocked external commands. They
compare amd64 argv and staged bytes against S32 parent `4d25b48f`, exercise
arm64 options and failure paths, and check the patch in temporary source
copies. `QEMU_SRC` selects the read-only pinned checkout for patch tests;
without it those tests use the normal default and skip if unavailable. On
this Mac, the existing QEMU `compile_commands.json` also permits syntax
checks of both patched C units with `-Werror`, without building QEMU.
The C harness executes the patched ACTLR cases through the pinned
system-register trap dispatcher and its PC advancement epilogue, including
fatal guest-read failure, successful reads and ignored guest writes. Its
lifecycle scenarios execute pinned CPU_ON/CPU_OFF callbacks, the post-reset
dirty callback and the pre-entry flush with mocked HVF APIs. The unrelated
register uploads and CPU reset internals are mocked; the EnTSO upload hook
is extracted from the patched source and both hook locations are checked.
Optional `OP_TEST_CONFIG` checks the real arm64 kernel configuration
in a temporary output directory. `OP_TEST_MAKEFS` checks real FAT image byte equality
despite changed input timestamps, using text fixtures rather than firmware.
