# S37 guest clock and disconnected keyboard

2026-12-07, op-1y2.49, `perf/s37-guest-clock`. Implementation awaiting board
verification. No CPUID, FreeBSD source, QEMU, patch, pin or architecture edits.
Only original Sony userspace was inspected; no Sony kernel was read.

## Clock

The supplied host diagnosis identifies HPET reads at MMIO 0xfed000f0 as
55–77k userspace exits/s. The amd64 image is shared with Mac TCG, whose
per-vCPU TSCs cannot be assumed synchronous. The pinned CPU profile must stay
unchanged because it also describes the translator reference environment.

Use the stock FreeBSD Lua loader's `product_vars` facility, implemented in
`stand/lua/config.lua:config.readConf`, with `smbios.system.product` from
`stand/libsa/smbios.c`. The amd64 KVM dev/gate launchers pass SMBIOS product
`OpenProspero-KVM-TSC`. Only that product's loader directory sets
`kern.timecounter.invariant_tsc=1` and `kern.timecounter.smp_tsc=1`. The normal
image loader configuration contains neither tunable. TCG and arm64 launchers
do not pass the marker; the shared CPU profile remains untouched.

FreeBSD `sys/x86/x86/tsc.c:test_tsc` still runs its synchronization test.
`tools/build/guest-clock.sh` runs in prison0 before jail startup. On the marked
host it requires invariant/synchronous TSC and a nonnegative-quality TSC
candidate, then selects the actual registered name (`TSC` or `TSC-low`) via
the native sysctl. This avoids assuming a counter name from the host frequency.
On unmarked hosts it only reports the active counter. Every successful
invocation logs `op-clock: product=... timecounter=...` on COM1. A failure
reports an error and does not force an unsafe counter. It does not prevent
FreeBSD rc from continuing to start other services.

## IME

The existing device is `/dev/hid`, exposed by the jail's devfs rules. The
standalone 11.00 Keyboard library opens it read-only in `sceKeyboardInit`
at relative +0x1f2. `sceKeyboardOpen` reaches registration ioctl 0x800c4802
at +0x47e with three words `{0xffffffff, 1, 0}`. Our handler previously
accepted only the Pad tuple `{0xffffffff, 3, 0}`, returning EINVAL for the
Keyboard tuple. Thus the source-supported failure is logical registration
after the file open, not a missing `/dev/keyboard` node. Existing logs alone
do not prove which call failed in the running ShellUI; correlate on the board.
The older T2 HID inventory listed the neighboring unregister literal as the
open command; the actual registration command is computed before the call.

Evidence checked byte-for-byte against orbdata at the contract pin
`f35563c2bf5ff4bf8baf0e474a01c445674bab7f`:

- `measured/ps4/libSceKeyboard/kernel.json`: `/dev/hid` open and the register,
  unregister and read ioctl identities.
- `measured/ps4/hardware/libSceKeyboard.json` and its linked hardware runs:
  positive public Keyboard handles and neutral public state without a key
  held. These establish public success, not physical keyboard absence or the
  raw detached ioctl reply.
- Supplied 11.00 userspace, read +0x451..+0x47e and +0xa30..+0xb05:
  registration tuple and the 32-byte read outer structure. No binary bytes or
  disassembly are included here. `sceMbusAddHandleByUserId` follows successful
  registration; this continuation still needs board verification.

The implementation admits selector 1 logical registrations with existing
fd/image/jail ownership and bounded allocation. It returns zero samples and
copies a zero u32 device key through the Keyboard read's nested pointer. The
original library constructs neutral public state. This raw disconnected
reply is an **ASSUMED headless policy**, not a measured retail raw contract.
No physical keyboard is advertised. Registration families are retained and
checked on unregister, Pad reads and physical Pad bind. The shared
controller-info ioctl 0x8010480e also serves `sceKeyboardGetConnection`
(userspace +0x10bf). An owned live Keyboard handle returns CF0 subsystem
status 0x803b0003, which the wrapper maps to disconnected, without copying
Pad metadata through its nested pointer. This is the same **ASSUMED headless
policy**, independent of Pad presence; stale and foreign handles still fail.
No IME messages are filtered: the public retail success evidence gives no
basis to classify this retry storm as normal retail behavior.

## Serial transport

`sys/dev/uart/uart_dev_ns8250.c:ns8250_bus_transmit` loops over bytes, writing
REG_DATA once per byte even with the FIFO enabled. QEMU's ISA serial device
registers ordinary port I/O handlers, without coalesced PIO. Host chardev
buffering or disabling FIFO workarounds cannot combine those guest writes.

The existing arm64 results transport uses stock `virtio_console` with
`virtserialport`; that is the existing mechanism for bulk guest output.
Moving amd64 COM2/control to it needs kernel module/device enablement, QEMU
result-port setup and the gate/dev guest scripts to agree on ttyV0.1 and
control routing. The central QEMU launcher is outside this task's writable
scope, so no transport conversion is included. COM1 remains useful for
firmware, kernel, panic and DDB output.

## Proposed architecture amendment and verification

For chapter 13, supervisor review: document that the shared amd64 image uses
stock loader product selection for KVM TSC tunables, with synchronization
checks and boot reporting before Sony startup. This changes neither the
shared CPU profile nor the TCG clock policy. Architecture files are unchanged.

macOS production-handler tests cover independent Keyboard registrations,
empty reads, disconnected connection queries with and without a Pad, nested
copy faults, bounds, family isolation, fd/image/jail isolation, unregister and
image detach. Clock tests execute the production rc function
with host facts substituted, and stage both image architectures using the
existing image-tool mocks.

Board verification is outstanding: SSH from the sandbox fails with
`Operation not permitted`. No new boot line or post-change exit-rate
measurement exists. The requested private handoff contains the baseline,
remaining checks and exact access failure; no performance improvement is
claimed from host-only tests.
