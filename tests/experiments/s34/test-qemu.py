#!/usr/bin/env python3
"""Compile real patched QEMU tracker/arbiter bodies against a tiny host model."""
import pathlib, subprocess, sys
src = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else '/private/tmp/s34/qemu-src')
out = pathlib.Path('/private/tmp/s34/test-qemu-generated.c')
tracker = (src/'accel/hvf/s34.c').read_text()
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
#include "s34-core.h"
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
#define error_report(...) fprintf(stderr, __VA_ARGS__)
#define ctz64 __builtin_ctzll
#define ctpop64 __builtin_popcountll
#define int128_get64(x) (x)
#define assert_hvf_ok(x) assert((x) == 0)
typedef struct RAMBlock { int fd; uint64_t fd_offset; unsigned flags; } RAMBlock;
typedef struct MemoryRegion { RAMBlock *ram_block; bool readonly, rom_device; uint8_t *host; uint64_t ram; } MemoryRegion;
typedef struct MemoryRegionSection { MemoryRegion *mr; uint64_t offset_within_address_space, size, offset_within_region; } MemoryRegionSection;
typedef struct MemoryListener { int dummy; } MemoryListener;
#define NET_CLIENT_DRIVER_VHOST_USER 1
#define NET_CLIENT_DRIVER_VHOST_VDPA 2
typedef struct NetClientInfo { int type; } NetClientInfo;
typedef struct NetClientState { NetClientInfo *info; struct NetClientState *next; } NetClientState;
static NetClientState *net_clients;
#define QTAILQ_FOREACH(v,h,f) for (v=*(h); v; v=v->next)
typedef struct Object { const char *name; } Object;
static Object objects[4] = {{"vhost-user-test-device"}};
static unsigned object_count = 1;
static Object *object_get_root(void) { return objects; }
static const char *object_get_typename(Object *o) { return o->name; }
static int object_child_foreach_recursive(Object *o, int (*f)(Object *, void *), void *p)
{ for (unsigned i=0; i<object_count; i++) { f(&objects[i], p); } return 0; }

static bool memory_region_is_ram(MemoryRegion *mr) { return true; }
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
static void pause_all_vcpus(void) { assert(!paused); paused = true; barriers++; }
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
    protect_calls = barriers = 0;
    subs = shared + 512; result = subs + S34_WORDS;
    dirty = result + S34_WORDS; slots = g_array_new(false, false, sizeof(Slot));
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
int main(void)
{
    assert(setenv("OPGPU_TRACK_FILE", "/private/tmp/s34/test-only", 1) == 0);
    RAMBlock anon = { .fd = -1 };
    uint8_t host[16384];
    MemoryRegion mr = { .ram_block = &anon, .host = host };
    MemoryRegionSection a = { .mr = &mr, .size = 8192 };
    reset_tracker(); s34_region(&a, true); assert(shared[3] == 2);
    /* Two GPAs mapping the SAME RAMBlock bytes: must reject. */
    MemoryRegionSection b = a; b.offset_within_address_space = 16384;
    s34_region(&b, true); assert(shared[3] == 0);
    /* Two distinct RAMBlocks, different pointers, same file bytes: reject. */
    reset_tracker(); FILE *file = tmpfile(); assert(file);
    RAMBlock fa = {.fd = fileno(file)}, fb = fa;
    MemoryRegion one = {.ram_block=&fa, .host=host};
    MemoryRegion two = {.ram_block=&fb, .host=host+8192};
    a.mr=&one; a.size=4096; b.mr=&two; b.size=4096;
    s34_region(&a,true); s34_region(&b,true); assert(shared[3] == 0);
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
    objects[1].name="vhost-user-test-device"; assert(!writers_ok()); object_count=1;
    /* Region removal/re-add permanently revokes all proof eligibility. */
    s34_region(&a,false); s34_region(&a,true); assert(shared[3]==0);
    fclose(file);
    puts("S34 actual tracker: aliases, DMA/cache, bulk/scalar store-before-notify, queued fault, arbiter passed");
    return 0;
}
'''
# Prototypes before tracker, implementations following tracker.
mutations = r'''
static void *test_memmove(void *dst, const void *buf, size_t len)
{
    memmove(dst, buf, len);
    assert(dma_leases->len == 1);
    harvest(); assert(dirty[0]&1); /* a live lease cannot become clean */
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
out.write_text(prelude + tracker + arbiter + logs + cache_lease + ram_lease + main + mutations)
flags = subprocess.check_output(['pkg-config','--cflags','--libs','glib-2.0'],text=True).split()
subprocess.run(['cc','-Wall','-Wno-unused-parameter','-Wno-unused-function', '-I'+str(src/'accel/hvf'),str(out),'-o','/private/tmp/s34/test-qemu'] + flags,check=True)
subprocess.run(['/private/tmp/s34/test-qemu'],check=True)
