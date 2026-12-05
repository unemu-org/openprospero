#!/usr/bin/env python3
"""Compile real patched QEMU tracker/arbiter bodies against a tiny host model."""
import pathlib, subprocess, sys
src = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else '/private/tmp/s34/qemu-src')
import tempfile
work = tempfile.TemporaryDirectory(prefix='opgpu-tracker-test-')
out = pathlib.Path(work.name) / 'test.c'
tracker = (src/'system/opgpu-write-tracker.c').read_text()
tracker = '\n'.join(l for l in tracker.splitlines() if not l.startswith('#include'))
hvf = (src/'accel/hvf/hvf-all.c').read_text()
arbiter = hvf[hvf.index('static void do_hv_vm_protect'):hvf.index('static void hvf_set_phys_mem')]
logs = hvf[hvf.index('static void hvf_log_start'):hvf.index('static void hvf_region_add')]
physmem = (src/'system/physmem.c').read_text()
cache_lease = physmem[physmem.index('static void s34_cache_lease'):physmem.index('int64_t address_space_cache_init')]
ram_lease = physmem[physmem.index('static void s34_ram_write_lease'):physmem.index('static MemTxResult flatview_write_continue_step')]
bulk = physmem[physmem.index('        s34_ram_write_lease(mr, mr_addr, *l, true);'):]
bulk = bulk[:bulk.index('        return MEMTX_OK;')]
scalar_source = (src/'system/memory_ldst.c.inc').read_text()
scalar = scalar_source[scalar_source.index('        s34_ram_write_lease(mr, addr1, size, true);'):]
scalar = scalar[:scalar.index('        r = MEMTX_OK;')]
rom = physmem[physmem.index('MemTxResult address_space_write_rom'):]
assert rom.index('s34_ram_write_lease(mr, addr1, l, true);') < rom.index('memcpy(ram_ptr, buf, l);') < rom.index('s34_ram_write_lease(mr, addr1, l, false);')
assert 's34_cache_lease(cache, true);' in physmem[physmem.index('int64_t address_space_cache_init'):physmem.index('void address_space_cache_invalidate')]
assert 's34_cache_lease(cache, false);' in physmem[physmem.index('void address_space_cache_destroy'):physmem.index('static inline MemoryRegion *address_space_translate_cached')]

prelude = r'''
#include <assert.h>
#include <stdint.h>
#include <inttypes.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <glib.h>
#include "opgpu-write-tracker-core.h"
#define test_bit(p,b) (((b)[(p)/64] >> ((p)%64)) & 1)
typedef uint64_t hwaddr;
typedef uint64_t ram_addr_t;
typedef unsigned MemOp;
typedef int hv_return_t;
typedef int hv_memory_flags_t;
#define HV_MEMORY_READ 1
#define HV_MEMORY_EXEC 2
#define HV_MEMORY_WRITE 4
#define RAM_PREALLOC 1
#define trace_hvf_vm_protect(...) ((void)0)
#define error_report(...) do { fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); } while (0)
#define ctz64 __builtin_ctzll
#define ctpop64 __builtin_popcountll
#define int128_get64(x) (x)
#define assert_hvf_ok(x) assert((x) == 0)
typedef struct RAMBlock { int fd; uint64_t fd_offset; unsigned flags; } RAMBlock;
typedef struct MemoryRegion { RAMBlock *ram_block; bool readonly, rom_device; uint8_t *host; uint64_t ram; const char *name; bool non_ram; } MemoryRegion;
typedef struct MemoryRegionSection { MemoryRegion *mr; uint64_t offset_within_address_space, size, offset_within_region; bool readonly; } MemoryRegionSection;
typedef struct MemoryListener { int dummy; } MemoryListener;
typedef struct DeviceState { const char *id; } DeviceState;
typedef int RunState;
typedef struct DeviceListener {
    void (*realize)(struct DeviceListener *, DeviceState *);
    void (*unrealize)(struct DeviceListener *, DeviceState *);
} DeviceListener;
static void device_listener_register(DeviceListener *d) {}
static void qemu_add_vm_change_state_handler(void (*f)(void *, bool, RunState), void *p) {}
static void qemu_register_reset(void (*f)(void *), void *p) {}
#define NET_CLIENT_DRIVER_TAP 3
#define DIV_ROUND_UP(x,y) (((x)+(y)-1)/(y))
#define NET_CLIENT_DRIVER_VHOST_USER 1
#define NET_CLIENT_DRIVER_VHOST_VDPA 2
#define NET_CLIENT_DRIVER_USER 4
#define NET_CLIENT_DRIVER_NIC 5
static const char *NetClientDriver_str(int type)
{ return type == NET_CLIENT_DRIVER_TAP ? "tap" : (type == NET_CLIENT_DRIVER_VHOST_USER ? "vhost-user" : "vhost-vdpa"); }
typedef struct NetClientState NetClientState;
typedef struct NetClientInfo { int type; void *(*get_vhost_net)(NetClientState *); } NetClientInfo;
struct NetClientState { NetClientInfo *info; NetClientState *next; const char *name; };
static NetClientState *net_clients;
#define QTAILQ_FOREACH(v,h,f) for (v=*(h); v; v=v->next)
typedef struct Object { const char *name; bool non_device; DeviceState device; const char *path; } Object;
#define DEVICE(o) (&(o)->device)
#define TYPE_DEVICE "device"
#define TYPE_CPU "cpu"
static void *object_dynamic_cast(Object *o, const char *type)
{ return !strcmp(type, TYPE_CPU) ? (!strcmp(o->name,"test-cpu") ? o : NULL) : (o->non_device ? NULL : o); }
static Object objects[256] = {{.name="vhost-user-test-device"}};
static unsigned object_count = 1, object_walks;
static Object *object_get_root(void) { return objects; }
static const char *object_get_typename(Object *o) { return o->name; }
static char *object_get_canonical_path(Object *o)
{ return g_strdup(o->path ? o->path : "/machine/peripheral/test"); }
static void *external_net(NetClientState *nc) { return (void *)(uintptr_t)1; }
static int object_child_foreach_recursive(Object *o, int (*f)(Object *, void *), void *p)
{ object_walks++; for (unsigned i=0; i<object_count; i++) { f(&objects[i], p); } return 0; }

static bool memory_region_is_ram(MemoryRegion *mr) { return !mr->non_ram; }
static const char *memory_region_name(MemoryRegion *mr) { return mr->name ? mr->name : "test-ram"; }
static void *memory_region_get_ram_ptr(MemoryRegion *mr) { return mr->host; }
static uint64_t memory_region_get_ram_addr(MemoryRegion *mr) { return mr->ram; }
static int qemu_ram_get_fd(RAMBlock *r) { return r->fd; }
static uint64_t qemu_ram_get_fd_offset(RAMBlock *r) { return r->fd_offset; }
static uintptr_t qemu_real_host_page_size(void) { return 4096; }
static intptr_t qemu_real_host_page_mask(void) { return -4096; }
typedef GMutex QemuMutex;
#define qemu_mutex_init g_mutex_init
static void test_lease_lock(QemuMutex *mutex);
#define qemu_mutex_lock test_lease_lock
#define qemu_mutex_unlock g_mutex_unlock
static void (*s34_dma_map_hook)(ram_addr_t, ram_addr_t, bool);
static bool paused, queue_store, queue_dma, late_dma;
static void (*vcpu_exit_hook)(void);
static unsigned protect_calls, barriers;
typedef struct MemoryRegionCache {
    void *ptr; bool is_write; uint64_t xlat, len;
    MemoryRegionSection mrs;
} MemoryRegionCache;
static uint8_t perms[512];
static uint8_t *test_ram;
static void (*s34_host_write_hook)(ram_addr_t, ram_addr_t);
static void s34_host_write(ram_addr_t, ram_addr_t);
static bool s34_fault(hwaddr);
static void hvf_protect_clean_range(hwaddr, size_t);
static void pause_all_vcpus(void) { assert(!paused); paused = true; barriers++; if (vcpu_exit_hook) { vcpu_exit_hook(); } }
static void resume_all_vcpus(void) { assert(paused); paused = false; }
static void qemu_set_fd_handler(int fd, void (*a)(void *), void (*b)(void *), void *c) {}
static hv_return_t hv_vm_protect(hwaddr start, size_t size, hv_memory_flags_t flags)
{
    protect_calls++;
    for (uint64_t at = start; at < start + size; at += 4096) { perms[at/4096] = flags; }
    /* Concurrent device writes between protect and clear are counted now. CPU
     * first-write exits must remain queued behind the ingress rendezvous. */
    if (paused && queue_dma) { s34_host_write(0, 4096); queue_dma = false; }
    if (paused && queue_store) { assert(!(flags & HV_MEMORY_WRITE)); }
    return 0;
}
'''
# Remove static from forward declarations matching production definitions.
prelude = prelude.replace('static void s34_host_write(', 'void s34_host_write(').replace('static bool s34_fault(', 'bool s34_fault(').replace('static void hvf_protect_clean_range(', 'void hvf_protect_clean_range(')
main = r'''
static void test_lease_lock(QemuMutex *mutex)
{
    g_mutex_lock(mutex);
    if (late_dma) { late_dma = false; s34_host_write(0,4096); }
}
static void reset_tracker(void)
{
    if (slots) { g_array_free(slots, true); g_array_free(dma_leases, true); free(shared); }
    dma_leases = g_array_new(false, false, sizeof(DmaLease));
    qemu_mutex_init(&dma_mutex);
    shared = calloc(1, S34_SIZE); granule = 4096;
    shared[3] = 2; shared[10] = 1;
    memset(armed, 0, sizeof(armed));
    memset(unknown, 0, sizeof(unknown));
    protect_calls = barriers = 0;
    subs = shared + 512; result = subs + S34_WORDS;
    dirty = result + S34_WORDS; slots = g_array_new(false, false, sizeof(Slot));
    protect_clean = hvf_protect_clean_range; collect_cpu = NULL;
    cpu_rendezvous = true; vcpu_exit_hook = NULL;
    started = false; paused = false; queue_store = queue_dma = false;
    s34_dma_map_hook = dma_map;
    memset(perms, 7, sizeof(perms));
}
static void harvest(void)
{
    int sockets[2]; uint8_t byte = 1;
    assert(socketpair(AF_UNIX, SOCK_STREAM, 0, sockets) == 0);
    peer = sockets[0]; assert(write(sockets[1], &byte, 1) == 1);
    doorbell(NULL); assert(read(sockets[1], &byte, 1) == 1);
    assert(!paused); close(sockets[0]); close(sockets[1]); peer = -1;
}
static void test_bulk_write(MemoryRegion *, hwaddr, uint8_t *, const void *, hwaddr *);
static void test_scalar_write(MemoryRegion *, hwaddr, unsigned, uint64_t);
static void test_kvm(void);
static void test_q35(void);
static void test_board(void);
static void test_vapic(void);
int main(void)
{
    assert(setenv("OPGPU_TRACK_FILE", "/private/tmp/s34/test-only", 1) == 0);
    RAMBlock anon = { .fd = -1 };
    uint8_t host[16384];
    MemoryRegion mr = { .ram_block = &anon, .host = host };
    MemoryRegionSection a = { .mr = &mr, .size = 8192 };
    reset_tracker(); s34_region(&a, true); assert(shared[3] == 2);
    /* Two GPAs for the same bytes poison BOTH views, not unrelated RAM. */
    MemoryRegionSection b = a; b.offset_within_address_space = 16384;
    s34_region(&b, true); assert(shared[3] == 2 && unknown[0] == 0x33);
    /* Distinct RAMBlocks/pointers with the same file bytes are aliases too. */
    reset_tracker(); FILE *file = tmpfile(); assert(file);
    RAMBlock fa = {.fd = fileno(file)}, fb = fa;
    MemoryRegion one = {.ram_block=&fa, .host=host};
    MemoryRegion two = {.ram_block=&fb, .host=host+8192};
    a.mr=&one; a.size=4096; b.mr=&two; b.size=4096;
    s34_region(&a,true); s34_region(&b,true); assert(shared[3] == 2 && unknown[0] == 0x11);
    reset_tracker(); fb.fd_offset=4096;
    s34_region(&a,true); s34_region(&b,true); assert(shared[3] == 2);
    /* Clean private page survives ordinary log start, stop and clear. */
    reset_tracker(); a.mr=&mr; a.size=8192; s34_region(&a,true);
    subs[0]=3; dirty[0]=1; queue_store=true; queue_dma=true;
    harvest(); assert(shared[3]==1 && result[0]==1 && dirty[0]==0);
    assert(!(perms[0]&HV_MEMORY_WRITE) && !(perms[1]&HV_MEMORY_WRITE));
    hvf_log_start(NULL,&a,0,1); hvf_log_stop(NULL,&a,1,0);
    assert(!(perms[0]&HV_MEMORY_WRITE));
    /* Simulated CPU store was queued BETWEEN protect and clear. Service the
     * fault only AFTER the barrier, then retry the store with W permission. */
    assert(queue_store && s34_fault(0)); queue_store=false;
    hvf_unprotect_dirty_range(0,4096); assert(perms[0]&HV_MEMORY_WRITE);
    assert(dirty[0]==1);
    hvf_log_clear(NULL,&a); assert(!(perms[0]&HV_MEMORY_WRITE));
    assert(s34_fault(0)); hvf_unprotect_dirty_range(0,4096);
    harvest(); assert(result[0]==1 && dirty[0]==0);
    hvf_log_stop(NULL,&a,1,0); assert(!(perms[0]&HV_MEMORY_WRITE));
    /* An empty harvest changes no permissions and needs no vCPU barrier. */
    unsigned old_protect = protect_calls, old_barriers = barriers;
    harvest(); assert(protect_calls == old_protect && barriers == old_barriers);
    assert(shared[8] == 0 && shared[9] == 0);
    // A write arriving after the empty scan stays live for the next harvest.
    late_dma = true; harvest();
    assert(shared[9] == 0 && result[0] == 0 && (dirty[0]&1));
    harvest(); assert((result[0]&1) && !(dirty[0]&1));
    assert(s34_fault(0)); hvf_unprotect_dirty_range(0,4096);
    harvest(); assert(shared[8] == 1 && shared[9] == 1);
    assert(!(perms[0]&HV_MEMORY_WRITE) && !(perms[1]&HV_MEMORY_WRITE));
    /* Cached writable device pointer: store already visible, invalidation
     * callback deliberately delayed. Persistent lease must remain unknown. */
    MemoryRegionCache cache = {.ptr=host, .is_write=true, .len=4096, .mrs=a};
    s34_cache_lease(&cache, true);
    host[0] = 42; // virtio's store before cache_invalidate
    harvest(); assert(dirty[0]&1);
    harvest(); assert(dirty[0]&1);
    s34_cache_lease(&cache, false);
    harvest(); assert(!(dirty[0]&1) && (result[0]&1));
    // Read-only cached mappings never create a writer lease.
    cache.is_write=false; s34_cache_lease(&cache, true);
    assert(dma_leases->len==0);
    /* Actual ordinary RAM mutation bodies, with a harvest injected immediately
     * after the visible store and before invalidate_and_set_dirty(). */
    uint32_t value = 0x12345678; hwaddr length = sizeof(value); test_ram = host;
    test_bulk_write(&mr, 0, host, &value, &length);
    assert(dma_leases->len == 0 && (dirty[0]&1));
    harvest(); assert((result[0]&1) && !(dirty[0]&1));
    test_scalar_write(&mr, 0, sizeof(value), value + 1);
    assert(dma_leases->len == 0 && (dirty[0]&1));
    harvest(); assert((result[0]&1) && !(dirty[0]&1));
    /* A persistent writable DMA map cannot become clean across a harvest. */
    dma_map(0,4096,true); harvest(); assert(dirty[0]&1);
    harvest(); assert(dirty[0]&1);
    dma_map(0,4096,false); harvest(); assert(!(dirty[0]&1));
    /* External vhost devices and a second opgpu writer are rejected. */
    objects[1].name="vhost-user-blk"; object_count=2; assert(!writers_ok());
    const char *unsupported[] = {"cryptodev-vhost-user", "virtio-crypto-device",
        "virtio-crypto-pci", "vhost-user-fs-device", "vhost-user-snd-pci",
        "virtio-external-future-device", "vhost-user-test-device-pci-unknown",
        "vfio-pci", "ivshmem-plain", "virtio-balloon-device"};
    for (unsigned i=0; i<G_N_ELEMENTS(unsupported); i++) {
        objects[1].name=unsupported[i]; assert(!writers_ok());
    }
    objects[1].name="test-cpu"; assert(writers_ok());
    objects[1].name="virtio-blk-device"; assert(writers_ok());
    objects[1].name="virtio-net-device"; assert(writers_ok());
    NetClientInfo tap = {.type=NET_CLIENT_DRIVER_TAP};
    NetClientState net = {.info=&tap, .name="tap0"}; net_clients=&net;
    assert(writers_ok()); // TAP without vhost is an ordinary QEMU writer
    tap.get_vhost_net=external_net; assert(!writers_ok()); net_clients=NULL;
    objects[1].name="cryptodev-vhost-user"; objects[1].non_device=true;
    objects[2].name="virtio-crypto-device"; object_count=3; assert(!writers_ok());
    objects[1].non_device=false; object_count=2;
    objects[1].name="vhost-user-test-device"; assert(!writers_ok()); object_count=1;
    /* Region removal/re-add permanently revokes all proof eligibility. */
    s34_region(&a,false); s34_region(&a,true); assert(shared[3]==0);
    test_kvm();
    /* KVM bitmap ingestion must preserve shifted word edges, clip padding,
     * and exclude unsubscribed bits. Compare every bit with a scalar oracle. */
    for (unsigned base=0; base<130; base++) {
        for (unsigned pages=1; pages<=130; pages+=31) {
            reset_tracker();
            unsigned long input[3]={UINT64_C(0x8910aadaf00f9967),~0ul,~0ul};
            for (unsigned w=0; w<5; w++) { subs[w]=UINT64_C(0xfafabdfadffffffe); }
            s34_cpu_bitmap(base*4096,input,pages);
            for (unsigned p=0; p<320; p++) {
                bool expected=p>=base && p<base+pages && test_bit(p-base,input) && test_bit(p,subs);
                assert(!!test_bit(p,dirty)==expected);
            }
        }
    }
    reset_tracker(); s34_region(&a,true); subs[0]=1;
    unsigned walked=object_walks;
    harvest(); assert(object_walks==walked+1);
    harvest(); assert(object_walks==walked+1); // qualified QOM tree is immutable
    device_changed(NULL,NULL); assert(shared[3]==0);
    test_q35();
    test_board();
    test_vapic();
    fclose(file);
    puts("S34 actual tracker: aliases, DMA/cache, bulk/scalar store-before-notify, queued fault, arbiter passed");
    return 0;
}
'''
# Prototypes before tracker, implementations following tracker.
mutations = r'''
static uint64_t store_harvested;
static void *test_memmove(void *dst, const void *buf, size_t len)
{
    memmove(dst, buf, len);
    assert(dma_leases->len == 1);
    harvest(); /* every granule of the visible store must remain live */
    store_harvested |= result[0];
    for (size_t p=((uint8_t *)dst-test_ram)/4096;
         p<=((uint8_t *)dst-test_ram+len-1)/4096; p++) {
        assert(dirty[p/64] & (UINT64_C(1)<<(p%64)));
    }
    return dst;
}
static void invalidate_and_set_dirty(MemoryRegion *mr, hwaddr addr, hwaddr len)
{ s34_host_write(memory_region_get_ram_addr(mr) + addr, len); }
static void *qemu_map_ram_ptr(RAMBlock *unused, hwaddr addr)
{ return test_ram + addr; }
static void stm_p(void *dst, MemOp size, uint64_t val)
{ test_memmove(dst, &val, size); }
'''
mutations += 'static void test_bulk_write(MemoryRegion *mr, hwaddr mr_addr, uint8_t *ram_ptr, const void *buf, hwaddr *l) {\n#undef memmove\n#define memmove test_memmove\n' + bulk + '\n#undef memmove\n}\n'
mutations += 'static void test_scalar_write(MemoryRegion *mr, hwaddr addr1, unsigned size, uint64_t val) { MemOp mop = size;\n' + scalar + '\n}\n'
def body(text, signature):
    start = text.index(signature)
    opening = text.index('{', start)
    depth = 1
    at = opening + 1
    while depth:
        depth += (text[at] == '{') - (text[at] == '}')
        at += 1
    return text[start:at]
kvm = (src / 'accel/kvm/kvm-all.c').read_text()
model = pathlib.Path(__file__).with_name('write-tracker-kvm-model.c').read_text()
for marker, signature in [('@ONLINE_CPUS@', 'static bool kvm_opgpu_online_cpus('),
                           ('@SVM_CPU@', 'static bool kvm_opgpu_svm_cpu('),
                           ('@SVM_HOST@', 'static bool kvm_opgpu_svm_host('),
                           ('@DETECT@', 'static bool kvm_opgpu_bitmap_complete('),
                           ('@MEM_FLAGS@', 'static int kvm_mem_flags('),
                           ('@GET@', 'static bool kvm_slot_get_dirty_log('),
                           ('@CLEAR@', 'static int kvm_log_clear_one_slot('),
                           ('@HARVEST@', 'static bool kvm_opgpu_harvest(')]:
    function = body(kvm, signature)
    # Run Linux/x86 affinity/CPUID bodies against mocks even on arm64 macOS;
    # a second build below exercises the unsupported-host fallback as well.
    function = function.replace(
        '#if defined(CONFIG_CPUID_H) && (defined(__i386__) || defined(__x86_64__))',
        '#ifndef S34_TEST_NO_CPUID')
    model = model.replace(marker, function)
vapic = (src / 'hw/i386/vapic.c').read_text()
vapic_model = pathlib.Path(__file__).with_name('write-tracker-vapic-model.c').read_text()
for marker, source, signature in [
        ('@AS_RW@', physmem, 'MemTxResult address_space_rw('),
        ('@DEBUG_RW@', physmem, 'int cpu_memory_rw_debug('),
        ('@PHYSICAL_WRITE@', physmem, 'void physical_memory_write('),
        ('@WRITE_ROM_STATE@', vapic, 'static void write_guest_rom_state('),
        ('@PATCH_BYTE@', vapic, 'static void patch_byte('),
        ('@PATCH_CALL@', vapic, 'static void patch_call(')]:
    vapic_model = vapic_model.replace(marker, body(source, signature))
for marker, typename in [('@HANDLERS@', 'VAPICHandlers'), ('@GUEST_ROM@', 'GuestROMState')]:
    start = vapic.index('typedef struct ' + typename + ' {')
    tail = '} QEMU_PACKED ' + typename + ';'
    end = vapic.index(tail, start) + len(tail)
    vapic_model = vapic_model.replace(marker, vapic[start:end])
assert '@' not in vapic_model
out.write_text(prelude + tracker + arbiter + logs + cache_lease + ram_lease + main + mutations + model + pathlib.Path(__file__).with_name('write-tracker-q35-model.c').read_text() + pathlib.Path(__file__).with_name('write-tracker-board-model.c').read_text() + vapic_model)
flags = subprocess.check_output(['pkg-config','--cflags','--libs','glib-2.0'],text=True).split()
subprocess.run(['cc','-Wall','-Wno-unused-parameter','-Wno-unused-function', '-I'+str(src/'system'),str(out),'-o',str(out.with_suffix(''))] + flags,check=True)
run = subprocess.run([str(out.with_suffix(''))], text=True, capture_output=True)
print(run.stdout, end='')
sys.stderr.write(run.stderr)
run.check_returncode()
for fragment in ['alias-unknown row=', 'as=1 mr=smram-low', 'mr=smram-high',
                 'gpa=0xfeda0000', 'file_off=0xa0000', 'conflicting-GPA row=',
                 'mr=conflict', 'writable=0',
                 'unaccounted RAM writer type=vfio-pci id=board-vfio',
                 'path=/machine/peripheral/board-vfio',
                 'second opgpu RAM writer type=vhost-user-test-device id=second-opgpu',
                 'external network RAM writer type=tap id=tap0',
                 'S34 alias exclusion via=host as=0 gpa=0xa0000 size=0x20000',
                 'other_gpa=0xfeda0000 other_size=0x20000']:
    assert fragment in run.stderr, fragment

subprocess.run(['cc','-Wall','-Wno-unused-parameter','-Wno-unused-function',
                '-DS34_TEST_NO_CPUID', '-I'+str(src/'system'), str(out),
                '-o',str(out.with_suffix(''))] + flags,check=True)
fallback = subprocess.run([str(out.with_suffix(''))], text=True, capture_output=True)
if fallback.returncode:
    print(fallback.stdout, end='')
    sys.stderr.write(fallback.stderr)
fallback.check_returncode()
print('S34 KVM host detection: CPUID/affinity matrix and unsupported-host fallback passed')
