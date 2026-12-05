# Shared opgpu guest-write tracker (op-1y2.25)

`opgpu-write-tracker.patch` is carried against **QEMU v11.1.4**, the Linux
`QEMU_KVM_TAG` in `tools/pins`. Existing files were read from that upstream tag,
not inferred from the Mac v11.1.2 checkout. This Linux directory is new; it keeps
QEMU patches with `tools/qemu/patches`, outside the FreeBSD hook register.
`../../build-qemu-kvm.sh` makes an isolated KVM-only x86_64-softmmu build. No
production launcher, pin or default changes. Linux/KVM/GPU qualification is still
required; a passing host model is not a hardware result.

The patch extracts the S34 transport, physical topology validation, writable
pointer leases, scalar/bulk/ROM stores and HVF protection arbiter into
`system/opgpu-write-tracker.c`. It includes the ARM HVF source hooks, so both CPU
sources feed the same ledger. Do not layer the old S34 patch on top. The Mac
source builder remains unchanged; a Mac patch rebase/build is separate work.

KVM uses its existing slot bitmap logger, with independent slot-level logging
ownership: `kvm_mem_flags` retains `KVM_MEM_LOG_DIRTY_PAGES` while a tracker is
configured, irrespective of migration/VGA masks. No migration dirty-memory bit
is borrowed and no new `DIRTY_MEMORY_*` client is added. Every successful GET feeds only the private accumulator; ordinary GET callers
keep their existing single synchronization. CLEAR captures only its aligned
clear bitmap into the private accumulator and never republishes already consumed
ordinary bits. The tracker-owned harvest synchronizes consumed bits once for
ordinary consumers. With tracking unset, a cached disabled flag skips all added
bitmap work; partial CLEAR never scans the full slot. The private collector
checks slots in every KVM address space (including SMM), issuing GET only for
slots intersecting subscriptions. Logging stays enabled on unqueried slots and
ordinary GET/CLEAR hooks remain independent. Both sides of remapped physical
aliases remain unknown, so a skipped slot cannot hide a writer to a certified
range. A newly subscribed slot participates in the next collection; its new
subscriptions are conservatively dirty until their first harvest.

With manual logging, GET does not consume kernel evidence: the collector masks
its returned bitmap to subscriptions, synchronizes exactly the bits it will
consume, then manually clears/re-protects those bits. Unsubscribed dirty pages
stay dirty in KVM until an ordinary consumer clears them or they are subscribed.
Filtering the slot's cached bitmap also prevents a later ordinary CLEAR from
using stale selected bits to erase a write after private re-arm. This avoids
repeated dirty faults across unrelated guest working memory. Automatic GET
consumes the whole slot, so that path still synchronizes all returned evidence.
The collector bounds synchronization/CLEAR to the nonzero word envelope;
an empty selected bitmap needs neither synchronization nor CLEAR. CPU bitmap
ingestion and host range dirty marking operate a word at a time, including
partial edges. KVM defaults to a vCPU rendezvous before GET: all KVM_RUN
calls must return so exit handlers have drained buffered PML records. A kick
alone does not wait for that drain; GET/CLEAR re-protection and TLB completion
cannot certify a dirty bit that has not reached the bitmap. At initialization,
`kvm_opgpu_bitmap_complete` first checks host `/proc/cpuinfo` vendor IDs;
missing/unreadable data and conflicting/unknown vendors retain rendezvous.
Intel's rule is unchanged: only an explicit `N` or `0` in
`/sys/module/kvm_intel/parameters/pml` permits no-pause harvesting.
On confirmed AMD/SVM, either of these independent proofs permits no-pause:

- `/sys/module/kvm_amd/parameters/pml` is explicitly `N` or `0`.
- Native host `CPUID(0x8000000A, 0)` in the QEMU process reports **ECX bit 4
  clear** on every online CPU. The probe checks the AMD vendor signature,
  extended-leaf range and `CPUID(0x80000001, 0).ECX[2]` (SVM) first. It never
  queries leaf `0x8000000A` unless max extended leaf is at least that value.

The AMD probe reads `/sys/devices/system/cpu/online`, saves the startup thread's
`sched_getaffinity` mask, and uses `sched_setaffinity` to query each online CPU,
including CPUs outside that original mask. It always attempts to restore the
original affinity and rechecks the online set. Read/pin/restore failures,
unconfirmed AMD/SVM or a changed online set retain rendezvous. CPU IDs beyond
`CPU_SETSIZE` and cpusets preventing a full scan also retain rendezvous. A short
extended range or failed PML-leaf query cannot prove hardware absence; explicit
module-off can still qualify an otherwise confirmed AMD/SVM host. A missing,
unreadable, malformed or enabled AMD parameter alone grants no admission, but
does not invalidate a successful CPUID absence proof. Unsupported host/compiler
CPUID support falls back to rendezvous. No guest CPUID or
`KVM_GET_SUPPORTED_CPUID` result participates.

**Session CPU assumption:** the online CPU configuration and CPUID exposure must
remain stable while the VM runs. All online CPUs are checked, so initial vCPU
pinning need not match QEMU's startup affinity. CPU hotplug after qualification
requires a fresh VM/probe; newly introduced CPUs must not inherit an old proof.
The read-only module parameters remain stable while the VM holds the module
loaded. The decision is logged once at accelerator initialization, for example
`S34 harvest mode: no-pause (svm pml absent: cpuid 8000000A ecx[4]=0)`;
header word 9 (`s34_vcpu_barrier`) reports the actual per-harvest rendezvous.
Dirty rings and guest_memfd remain refused.

Linux [v6.12 SVM](https://github.com/torvalds/linux/blob/v6.12/arch/x86/kvm/svm/svm.c)
has no PML buffer or `cpu_dirty_log_size` implementation: ordinary AMD NPT dirty
logging records write faults directly in the bitmap. SVM PML arrived in
[Linux 7.4-rc1, commit 0d7fbc059f33](https://github.com/torvalds/linux/commit/0d7fbc059f33527caadf1f0387d3eea61962c402).
The [v7.4-rc5 SVM implementation](https://github.com/torvalds/linux/blob/v7.4-rc5/arch/x86/kvm/svm/svm.c)
exports the read-only `pml` parameter and gates it on NPT and `X86_FEATURE_PML`;
only effective PML enables the per-vCPU dirty-log buffer. The
[scattered CPUID mapping](https://github.com/torvalds/linux/blob/v7.4-rc5/arch/x86/kernel/cpu/scattered.c)
uses leaf `0x8000000A` **ECX[4]**. EDX[4] is TSC scaling, not PML.
The [feature definition](https://github.com/torvalds/linux/blob/v7.4-rc5/arch/x86/include/asm/cpufeatures.h)
has no display name, so `/proc/cpuinfo` has no PML flag: its absence is never a
hardware absence proof. Intel's internal `enable_pml` is exported as `pml` too.
Linux [v6.12 x86 synchronization](https://github.com/torvalds/linux/blob/v6.12/arch/x86/kvm/x86.c)
only kicks the vCPUs; newer SVM drains its PML buffer in the exit handler.

[AMD publication 69208, revision 1.00](https://docs.amd.com/api/khub/documents/bSG~MCDnO9H2gPucB8UbFQ/content)
documents SVM PML on some Zen 6 products. The BC-250's Zen 2 hardware is expected
to qualify through host ECX[4]=0 even on older kernels without `kvm_amd.pml`.
No vendor/family whitelist grants admission: record the actual startup decision
and host probe/parameter evidence on the next board run. A live-board CPUID
measurement and Linux build remain outstanding.

After buffered records are drained (or PML is disabled/absent),
automatic GET or manual CLEAR performs kernel re-protection and remote TLB
flushing. Racing stores to returned dirty pages are covered by that result;
stores after re-arm remain dirty for the next interval. BQL and the slot lock
retain topology stability. HVF retains its permission-change rendezvous.

QEMU software writers retain physical leases from before a store/pointer grant
through dirty notification and retirement. Every harvest re-marks active leases.
The supported external writer is the one opgpu backend. An exact concrete-device
allowlist admits accounted QEMU devices and the accelerator CPU source; unknown
frontends fail closed, including vhost-user crypto, filesystem, sound and future
external backends. Non-device backend objects need a frontend to DMA. Other
vhost/VFIO, ivshmem, balloon/memory devices and uninspectable RAM fail
qualification. Adding a device requires accounting for its writers before
extending the allowlist; an unlisted in-process device also falls back to unknown.
Each refused device prints its concrete type, explicit ID (or `<anonymous>`),
and canonical QOM path. A second opgpu writer is also named. Network refusals
print the backend type and ID; ordinary user-net and TAP without vhost remain
accounted, while kernel vhost-net, vhost-user and vDPA remain refused.
Device changes, VM stop/reset, post-harvest RAM changes and peer loss permanently
revoke the session. A transient hotplug writer cannot vanish between censuses.
Each new VM needs a fresh file/socket path in a private directory. No writable
mapping of its RAM may be handed to an unaccounted external process.

The BC-250 command line also uses **in-process virtio-9p**, which is distinct
from an external vhost-user filesystem backend. Both its PCI wrapper and virtio
child are accounted. The writer census includes q35's ISA DMA, PS/2, UART and
SPD EEPROM children, optional ICH9 USB controllers, and standard ARM `virt`
devices. The relevant QEMU v11.1.4 write paths are:

| Device family | Guest-RAM write accounting |
|---|---|
| Virtio block, network, 9p, serial and RNG, through PCI or MMIO | `virtqueue_map_desc` / `virtqueue_map_iovec` map writable `in_sg` with `dma_memory_map`; unmap on push/detach retires the pointer lease. Writable queue caches retain cache leases. 9p reply marshalling and asynchronous file reads use those same mapped IOVs. |
| ISA DMA (`i8257`, including floppy transfers) | `physical_memory_write` reaches the leased address-space bulk-store path. |
| AHCI/IDE | `dma_buf_write`, DMA block I/O maps and PCI DMA status/FIS stores reach address-space stores or mapped-pointer leases. |
| Intel HDA | `pci_dma_rw` and `stl_le_pci_dma` cover input samples, response ring and position updates; `hda-output` itself has no independent guest-RAM mapping. |
| ICH9 UHCI/EHCI | `pci_dma_write` / `dma_memory_write` cover descriptors/status; mapped payloads retain pointer leases. |
| q35 host/LPC/SMBus, timers, IRQ chips, UART/PS2/SPD, bridges | Register, interrupt and device-local state; no independent arbitrary guest-RAM writer. `fw_cfg` DMA uses address-space scalar/bulk stores. VGA writes only device-local VRAM under BQL and dirty notification. |
| ARM UART/RTC/GPIO, flash, GED and PCI host | Register/interrupt or device-local state; no arbitrary guest-RAM DMA. Emulated GIC/ITS LPI table mutations use `address_space_write` / scalar stores. HVF's GIC keeps pending state opaque rather than saving it into guest RAM. |

The audited upstream entry points are
[virtio queues](https://github.com/qemu/qemu/blob/v11.1.4/hw/virtio/virtio.c),
[9p transport](https://github.com/qemu/qemu/blob/v11.1.4/hw/9pfs/virtio-9p-device.c),
[q35 construction](https://github.com/qemu/qemu/blob/v11.1.4/hw/i386/pc_q35.c),
[ISA DMA](https://github.com/qemu/qemu/blob/v11.1.4/hw/dma/i8257.c),
[AHCI](https://github.com/qemu/qemu/blob/v11.1.4/hw/ide/ahci.c),
[HDA](https://github.com/qemu/qemu/blob/v11.1.4/hw/audio/intel-hda.c),
[EHCI](https://github.com/qemu/qemu/blob/v11.1.4/hw/usb/hcd-ehci.c), and
[UHCI](https://github.com/qemu/qemu/blob/v11.1.4/hw/usb/hcd-uhci.c).

### Board round 3: i8042, kvmvapic and the complete q35 census

The BC-250 check-3 log at source HEAD `e9644109` refused concrete types
`i8042` (`/machine/unattached/device[19]`) and `kvmvapic`
(`/machine/unattached/device[1]`). These are now exact allowlist entries with
source comments. The earlier model incorrectly used `isa-i8042` and omitted
`kvmvapic`. The alias exclusions at a0000/feda0000 and e0000/fffe0000 are
partial unknown ranges, not writer refusals.

This audit uses QEMU **v11.1.4**, tag commit
`d82d183997549b1c62836a19621dad1cb48fbaf5`, matching the build script's release
selection. Source files were fetched through the GitHub connector, as in the
previous rounds; the local configured v11.1.2 checkout supplies syntax-check
headers only. No firmware or guest kernel inspection is involved.

**i8042 does not write guest RAM.** In
[pckbd.c](https://github.com/qemu/qemu/blob/v11.1.4/hw/input/pckbd.c),
`kbd_write_command`, `kbd_write_data`, `kbd_queue` and `outport_write` update
controller/PS2 queues and registers, assert IRQs, change A20 or request reset.
There is no guest address, DMA mapping or RAM store. The concrete ISA type is
`"i8042"`, defined by
[TYPE_I8042](https://github.com/qemu/qemu/blob/v11.1.4/include/hw/input/i8042.h).
A20 changes CPU address interpretation; resulting CPU writes belong to the KVM
source. Reset still revokes the tracking session through its existing handler.

**kvmvapic writes guest RAM and is already accounted.** Its presence does not
mean that the Windows-specific optimization has activated. Admission does not
depend on the guest OS, CPUID hiding KVM, or the optimization staying inactive.
Every host writer in
[vapic.c](https://github.com/qemu/qemu/blob/v11.1.4/hw/i386/vapic.c) is covered:

| Write sites | Route and accounting |
|---|---|
| `write_guest_rom_state` (also called by `update_guest_rom_state`), relocation fixups in `update_rom_mapping` | `physical_memory_write` |
| `vapic_enable`, `do_vapic_enable`, `vapic_vm_state_change` resume zeroing | `physical_memory_write` |
| `patch_hypercalls` | `physical_memory_write`; the scanned ROM buffer is a separate `g_malloc` allocation |
| `patch_byte`, `patch_call`, immediate store in `do_patch_instruction` | `cpu_memory_rw_debug(..., is_write=1)` |
| `vapic_map_rom_writable` | Its `memory_region_get_ram_ptr` pointer is only **read** for the ROM size. It installs an identity RAM alias; it performs no direct pointer store. Existing topology/lifecycle rules still apply. |

In [system/physmem.c](https://github.com/qemu/qemu/blob/v11.1.4/system/physmem.c),
`physical_memory_write` calls `address_space_write`; `cpu_memory_rw_debug`
translates each virtual page and calls `address_space_rw`, which dispatches
writes to `address_space_write`. Both reach `flatview_write_continue_step`.
The carried patch leases the physical RAM range **before** its `memmove`,
keeps it live through `invalidate_and_set_dirty`, and retires it afterwards.
`physical_memory_set_dirty_range` also publishes host dirty evidence even with
no ordinary dirty-log consumer. No extra vapic store hook is necessary.
The emulated APIC's `apic_sync_vapic` uses `address_space_write_rom`, whose
RAM/ROM stores also have leases in this patch.

There is a separate **kernel** writer:
[kvm_apic_vapic_base_update](https://github.com/qemu/qemu/blob/v11.1.4/hw/i386/kvm/apic.c)
passes the GPA to `KVM_SET_VAPIC_ADDR`. Kernel synchronization does not call
QEMU's address-space functions. Linux's
[kvm_lapic_sync_to_vapic](https://github.com/torvalds/linux/blob/v6.12/arch/x86/kvm/lapic.c)
uses `kvm_write_guest_cached`; its
[cached-write implementation](https://github.com/torvalds/linux/blob/v6.12/virt/kvm/kvm_main.c)
copies to guest RAM then calls `mark_page_dirty_in_slot` (the uncached fallback
also marks dirty). This is ordinary KVM slot dirty evidence, captured by the
existing private GET/CLEAR hooks and harvested through the KVM ioctl contract.
Guest execution of the option ROM is covered by the same accelerator source.
Dirty rings remain refused. Linux v6.12 is a cited implementation of that
kernel path, not a claim about the board's unreported host kernel revision.

No `-global kvm-apic.vapic=false` change is required. If a separate diagnostic
run disables it, the shared amd64 launch command is in `tools/qemu/run.sh`.
`tests/orbis/syscore_explore.py::vm_command` appends ISO/storage/backend extras;
`tests/orbis/syscore_dev.py::qemu_args` adds the readonly 9p share.
`tools/dev_remote.py::up_args` selects the dev inputs. This round edits none
of those harnesses.

The table below lists all explicit devices and source-derived default/child
devices for `board-qemu-cmdline3.txt` (`pc-q35-11.1`, KVM, 8 CPUs, 8 GiB,
no `-nodefaults`). Counts follow
[pc_q35_init](https://github.com/qemu/qemu/blob/v11.1.4/hw/i386/pc_q35.c),
[PC initialization](https://github.com/qemu/qemu/blob/v11.1.4/hw/i386/pc.c),
[LPC initialization](https://github.com/qemu/qemu/blob/v11.1.4/hw/isa/lpc_ich9.c)
and [vl.c defaults](https://github.com/qemu/qemu/blob/v11.1.4/system/vl.c).
The two refusal identities above were observed; the supplied command line is
not a full QOM dump. Build-dependent defaults are identified explicitly rather
than claiming their presence was measured on the board.

| Concrete device type | Count / origin | RAM-write classification |
|---|---|---|
| `EPYC-Rome-v1-x86_64-cpu` | 8, `-smp 8` | Guest CPU and KVM architectural/paravirtual writes: private KVM slot logs across normal/SMM address spaces. |
| `kvm-apic` | 8, CPU child | IRQ state in kernel; enabled vAPIC guest-memory sync is slot-dirty logged as above. |
| `kvmvapic` | 1 shared helper, observed | Physical/debug writes plus kernel sync, accounted as above. |
| `kvmclock` | 1 | QEMU reads guest clock data and controls clock ioctls; kernel clock-page publication belongs to KVM dirty logging. |
| `q35-pcihost`, `mch` | 1 each | Host bridge/PAM/SMRAM mapping and register state; no independent guest-RAM store. Aliases are handled by topology qualification. |
| `ICH9-LPC` | 1 | ACPI/APM/reset/IRQ registers and local state; DMA lives in its `i8257` children. |
| `ICH9-SMB` | 1 | SMBus commands/registers; SMBus data is passed to child callbacks, not guest-RAM DMA. |
| `smbus-eeprom` | 8 | Device-local SPD bytes only. |
| `ich9-ahci` | 1 built-in even with all disks on virtio | PCI DMA descriptor/FIS/status writes and mapped block-I/O buffers: bulk/scalar hooks and pointer leases. |
| `ide-cd` | 1 empty default CD-ROM on AHCI | Default IDE index 2 from `configure_blockdev`; PIO local buffers or AHCI's accounted DMA paths. All CLI drives use `if=none`, so they do not suppress this default. |
| `i8257` | 2, ISA DMA controllers | `physical_memory_write` bulk hook. |
| `kvm-i8259` | 2 | In-kernel PIC interrupt state, no independent RAM DMA. |
| `kvm-ioapic` | 1 | In-kernel interrupt routing, no independent RAM DMA. |
| `kvm-pit` | 1 with in-kernel PIT; otherwise allowed `i8254` | Timer/IRQ state, no RAM DMA. |
| `hpet` | 1 when built | Timer/IRQ/MSI state, no arbitrary RAM DMA. |
| `mc146818rtc` | 1, LPC child | CMOS/device-local state and IRQs. |
| `isa-pcspk` | 1 | Speaker/PIT state, no RAM DMA. |
| `i8042` | 1, observed | No RAM writes; controller/PS2/IRQ/A20/reset only. |
| `ps2-kbd`, `ps2-mouse` | 1 each, i8042 children | Device-local queues and IRQs only. |
| `port92` | 1 | A20/reset only, no RAM DMA. |
| `vmport`, `vmmouse` | 1 each if built with vmport/vmmouse support | Port I/O, CPU register results, local queues and i8042 mouse events; no direct RAM writer. |
| `isa-serial`, `serial` | 2 each, COM1/COM2 wrappers and children | UART FIFOs/registers and IRQs only; chardev data does not DMA. |
| `isa-parallel` | 1 if built | `-nographic` selects a null backend; local port/register/IRQ state, no RAM DMA. |
| `fw_cfg_io` | 1 | DMA data/descriptor stores use address-space bulk/scalar hooks; ordinary port reads do not write RAM. |
| `VGA` | 1 default std VGA, including with `-nographic` | Device VRAM stores/dirty notification; guest system-RAM accesses remain CPU sourced. Option ROM bytes are locally unknown. |
| `virtio-blk-pci`, `virtio-blk-device` | 12 each: root, config ISO, retail0..9 | Writable `in_sg` mappings, queue metadata and status use pointer/cache leases. Backing-file readonly status does not remove reply writes. |
| `virtio-net-pci`, `virtio-net-device` | 1 each | User-net RX/control/queue writes through the same virtqueue leases; no vhost instance. |
| `intel-hda`, `hda-output` | 1 each | HDA PCI DMA sample/response-ring/position writes are hooked; output codec owns no separate RAM mapping. Silent audio still allows controller writes. |
| `vhost-user-test-device-pci`, `vhost-user-test-device` | 1 each | Sole opgpu exception; external writer accounting is supplied by backend host guards and GPU publication leases. A second frontend is refused. |
| `virtio-9p-pci`, `virtio-9p-device` | 1 each | In-process replies/readv retain writable virtqueue leases across coroutines; readonly fsdev still writes guest reply buffers. |

There is no default floppy on this q35 machine (`no_floppy=1`), no extra IDE
hard disk, no default e1000e alongside the explicit NIC, and no USB controller
without `-usb` / `-machine usb=on`. The separately tested optional set remains
`isa-fdc`/`floppy` (ISA DMA), `ich9-usb-ehci1` and `ich9-usb-uhci1/2/3`
(DMA stores/mappings). Buses, MemoryRegions, `memory-backend-memfd`, fsdev,
block nodes, chardevs, the monitor, audiodev and user-net backend are not extra
QOM devices. User-net cannot access RAM independently of its virtio frontend.
No other source-derived device in this command line needs a new admission.

The board model includes every type above, using `test-cpu` to model the CPU
class check, plus the optional controller set separately. The vapic model
compiles actual upstream physical/debug entry points and leaf writers with the
patched RAM store; injected harvests before dirty notification require live
leases, including a call operand split across two pages. The KVM model tests
kernel-only vAPIC dirty evidence in automatic/manual modes, including an
ordinary log consumer before private harvest. These remain host models, not
live KVM, firmware execution or a board QOM capture.
The Python model's source argument now also needs the untouched upstream
`hw/i386/vapic.c`, present in a full pinned checkout.

## Private shared ABI

`OPGPU_TRACK_FILE` opts QEMU into creating a mode-0600 exclusive bitmap file and
`<file>.sock`. Without it QEMU behaves normally. The backend additionally needs
`OPGPU_WRITE_TRACKING=check` or `on`; default/off never connects. Missing or
incompatible transport returns unknown generations, including stock QEMU.
An incompatible/failing session is not retried; restart QEMU and the backend.

Little-endian aligned u64 words; file size `4096 + 3 * (2^22 / 64) * 8`.
Header words: 0 magic `0x533334545241434c`, 1 actual host granule (4096 on BC-250,
16384 on Mac HVF), 2 capacity `2^22`, 3 status (2 initial, 1 qualified, 0 revoked),
4 monotonically advancing harvest epoch, 5 QEMU harvest microseconds, 6 dirty
count, 7 HVF faults, 8 rearmed granules, 9 rendezvous flag, 10 backend subscription
word watermark, **11 ABI revision 1**, 16 topology row count (at most 64).
Optional diagnostic words 12..15 report pause/resume, CPU collection, bitmap/DMA,
and census microseconds for the last harvest. Optional words 17/18 report
manual-GET dirty granules before subscription filtering and selected granules
re-protected. They are exported as `s34_manual_dirty_granules` and
`s34_manual_rearmed_granules` in harvest and per-submit profile lines. These
counts are zero on automatic logging and HVF. Older revision-1 sources leave
these words zero; no proof depends on them.
Rows start at word 64, six words each: GPA, length, file device, inode, file
offset, inspectable-file flag. Backend queries cross-check every physical byte
against both this table and their own retained file identities. Only the system
address space is exported; internal topology includes all registered KVM address
spaces. Identity mappings (same GPA and physical bytes), including PAM/SMM
copies, do not revoke qualification. Remapped host/file aliases poison every
intersecting granule in both views: their live-dirty bits are permanent and never
rearmed or consumed, so those bytes cannot authorize a generation. Readonly/ROM
RAM sections also remain unknown. The rest of RAM stays trackable. Backend file
aliases independently deny generations for both intersecting ranges and disable
aggregate revision/history proofs so no aggregate shortcut can skip alias bytes.

Topology diagnostics print affected rows with address space, MR name, GPA, size,
host pointer, RAM offset, file identity/offset and writability. Conflicting GPA
mappings, unaligned/out-of-capacity ranges and table overflow still revoke the
whole session. Post-harvest topology mutation remains a permanent session revoke.
Guest virtual aliases of one GPA still share a token. The aperture is 16 GiB with
4 KiB pages; this uses the existing ABI revision 1 live bitmap, with no wire
layout change.
`alias-unknown row=...` describes the complete participating mapping, not the
excluded length. Separate `S34 alias exclusion` lines give the two exact GPA
granule ranges. A duplicated 2 GiB identity row in system and SMM address spaces
excludes zero pages; the remap from `0xfeda0000` to RAM offset `0xa0000` excludes
only those 128 KiB ranges in both views (64 granules total at 4 KiB).

The subscription, harvested-result and live-dirty bitmaps start at byte 4096.
Backend subscription publication precedes a request byte 1; QEMU replies with 1
only after harvesting. The backend requires a qualified status and exactly one
new epoch. Every new subscription is unknown until harvested. KVM CPU writes
become dirty at collection, while QEMU host/DMA and HVF faults also set live bits.
The runtime starts a new freshness interval at submit ingress, after guest-visible
memory publications, and after successful WAIT_REG_MEM. Admitted PM4 writers
are WRITE_DATA, RELEASE_MEM/EVENT_WRITE_EOP data via `label()`, nonzero DMA_DATA
to memory (copy/fill/fixed-address), and DUMP_CONST_RAM. All mark a pending
handoff after successful publication. Zero-byte DMA and READ_TAGS publish no
memory. COPY_DATA, ATOMIC_MEM, ATOMIC_GDS and EVENT_WRITE_EOS are strict faults
before any store; sampling EVENT_WRITE is also refused. WRITE_CONST_RAM changes
only internal CE RAM. Draw attachment/HTILE writebacks complete through the
existing publication/ownership path. No new PM4 writer opcode is admitted by
this change. Boundaries coalesce without
collecting; the first subsequent generation/revision/history query that can
benefit from a CPU proof harvests once, including inside the same submit. GPU-only
ACQUIRE_MEM, SURFACE_SYNC, PFP_SYNC_ME, label-free EOP and CE/DE counter ordering
preserve the current CPU interval and any pending handoff. Their GPU publication,
fences and cache ordering still run. A real release or completed memory wait
between draws continues to require another harvest; there is no per-frame cap.
GPU-owned/abandoned and aliased ranges cannot be certified by that collection,
so their queries retain the pending interval for a later eligible consumer. This covers ordered CPU handoffs
while retaining lazy collection. It is not an immutable GPU-read lease.

Backend tokens share one monotone clock. Host writes account before/after their
store under the ledger mutex. Direct GPU publications hold destination leases
until observed completion, before guest release publication; abandoned completion
leaves ranges unknown. RAM table replacement/reset/disconnect revokes all proofs.
Revision/history queries are also unknown while new subscriptions, live dirty
bits or GPU writers remain. Change history and check snapshots are bounded.

Check mode compares same-token candidate ranges against exact current bytes,
reports `s34_missed_write`/`s34_racing_difference`, and always returns unknown to
cache consumers. Imports are disabled for the byte oracle while its source is
viable (pending/qualified). A missing or permanently revoked source has no proof
to check: the runtime restores ordinary off-mode import capabilities, clears the
oracle, and bypasses tracking hooks. This transition cannot reconnect or resurrect
old generations. Viable check mode does not exercise direct imported GPU
publication. KVM has no live CPU dirty feed between
harvests: a reported difference can be a permitted concurrent CPU race. Require
zero diagnostics in synchronized qualification tests; investigate live differences
rather than declaring every one an ordered-store defect. On mode has no payload
byte scans in `generation`; existing cache refresh paths still read cold/changed/
unknown data.

## Performance diagnostics

The backend stores versions, subscription coverage and overlapping GPU ownership
as coalesced physical ranges. Writes update intersecting runs, and completion
removes ownership immediately. Completed unsubscribed memory retains no runs.
A clean CPU result scans subscribed bitmap words, not every subscribed page;
only dirty runs update versions. Initial subscriptions from the same harvest
share one clock event. History holds at most 65,536 range events and queries
seek directly to the consumer's revision. Range queries inspect current version
runs and live bitmap words; they do not rebuild page/version maps or walk
completion history. Sparse writes can fragment current version runs.

QEMU exports the immutable topology and walks the device census once. Device
lifecycle events still revoke the session; independently attachable network
backends remain checked on each harvest. KVM skips the HVF protection-decision
scan; it skips the vCPU rendezvous only with the PML-off/absence proofs above.
Subscribed-slot GETs cover every address
space; required CPU handoff boundaries are preserved.

With `OPGPU_PROFILE_SYNC=1`, each draw-batch line includes `s34_harvests`,
`s34_total_us`, `s34_query_us`, `s34_lease_us`, `s34_host_us`, `s34_metadata_us`,
`s34_ingress_us`, `s34_live_words`, `s34_result_words`, `s34_completed_granules`,
and `s34_version_runs`. Query/metadata costs include harvests; do not add
`s34_socket_ledger_us` again. The QEMU stage totals `s34_pause_us`,
`s34_collect_us`, `s34_bitmap_us`, and `s34_census_us` locate remaining source
costs. Sum submit costs across every context belonging to the same whole frame.
This measures tracker call time, including lock waits, excluding diagnostic
printing and time spent doing stores while a host guard is held. Asynchronous
I/O writer work on other threads is not assigned to a draw-batch frame. The older
per-harvest `s34_gpu_completion_granules` now reports a delta since its previous
log, not a process-lifetime count; `s34_pending_gpu_granules` remains a gauge.

CPU-only microbenchmarks (synthetic workloads, not KVM or GPU measurements):

```sh
RUSTC_WRAPPER= cargo test --release --offline --manifest-path graphics/transport/vhost/Cargo.toml tracker_ -- --ignored --nocapture --test-threads=1
```

The ledger benchmark covers 128 texture/index query pairs and six 11,040-granule
leases per simulated frame. The socket benchmark adds four real doorbell
roundtrips, clean result bitmap processing, file identity checks and live-word
queries. Its authored peer performs no KVM collection or vCPU rendezvous.

## Validation

After applying to a pristine source tree:

```sh
python3 tests/qemu/test-write-tracker.py /path/to/patched/qemu
cargo test --offline --manifest-path graphics/transport/vhost/Cargo.toml
cargo test --offline --manifest-path graphics/runtime/Cargo.toml
```

The C model compiles the actual common tracker/HVF arbiter, host scalar/bulk
store bodies and KVM flag/GET/CLEAR/harvest functions with mocked ioctls. It tests
initial writes, re-arm, competing consumers, consumed ordinary bits with tracking
on/off, bounded partial CLEAR, external frontend rejection, DMA/cache leases,
aliases, topology revocation and failures. The q35 FlatView model includes 8 GiB
RAM split below/above 4 GiB, identity PAM/SMM sections, a VGA MMIO hole, both SMRAM
views, readonly slices, both registration orders and row diagnostics. KVM models
also collect SMM-only writes in automatic/manual logging modes. These do not
emulate real KVM memory ordering/TLBs. Detection cases cover both vendors,
enabled/disabled/missing/malformed parameters, missing/mixed vendor data and
dirty rings. Host CPUID/affinity mocks exercise absent/present SVM PML, ECX
versus EDX, extended-leaf bounds, SVM/vendor validation, per-leaf failures,
mixed/sparse online CPUs outside the original affinity, malformed/oversized
online sets, hotplug and affinity read/pin/restore failures. The same suite
also compiles/runs the unsupported-CPUID fallback. Actual admission decisions
configure automatic/manual harvests for explicit PML-off and AMD hardware
absence; each checks dirty evidence and the reported barrier. A two-vCPU
buffered-PML model verifies that already-armed clean subscriptions become dirty only after rendezvous drains both exit buffers,
including empty GETs and automatic/manual logging. Additional cases inject CPU stores after
GET and after manual CLEAR on qualified no-pause hosts, require new subscriptions to
admit previously skipped slots, and preserve ordinary evidence for unqueried
pages in a collected slot.
The board model retains the supplied CLI's 12 virtio disks, user-net, HDA, opgpu
and 9p plus q35 children, and checks standard ARM `virt` devices. It models the
observed 2/6 GiB RAM split in both address spaces, checks every unknown bit,
keeps normal RAM reusable across harvests and tests a 9p-style pointer lifetime.
The original board topology log contains boot transitions, not a final FlatView
snapshot. The model does not claim to reconstruct every final firmware/PAM row.
The transport regression preserves PING/error/replayed reply destination
selection for overlapping RAM rows even with tracking off.
Runtime tests use socket pairs (no listening socket permission needed), actual
file-backed GuestRam/RamBacking and the texture cache; they require warm on-mode
ID reuse with no additional byte comparisons, lazy mid-submit CPU handoffs,
alias invalidation, GPU leases,
stock-source fallback, deliberate check-oracle failure detection, and import
restoration after missing/startup-revoked/later-revoked/disconnected check sources. The
`tracker-test-source` Cargo feature is activated by runtime dev-dependencies only;
ordinary backend builds have no source-injection API.

Upstream references: [QEMU v11.1.4 KVM source](https://github.com/qemu/qemu/blob/v11.1.4/accel/kvm/kvm-all.c),
[KVM API logging contract](https://www.kernel.org/doc/html/latest/virt/kvm/api.html).

Performance round 2 live cadence diagnostics append `received_us`, `dispatch_us` and
`queue_us` to submit/flip lines. The receive timestamp is when the worker copies
the request from the virtqueue; dispatch precedes command validation/execution.
Together with `t_us`/`execute_us`, these separate backend queueing from time
outside command execution. They do not measure guest-side scheduling or vCPU
stall time before the request reaches the virtqueue.
