/* GPL-2.0-or-later. Host model for actual carried QEMU KVM function bodies.
 * These mocks model the ioctls, not KVM hardware or TLB completion. */
#include <errno.h>
#include <inttypes.h>
#define KVM_MEM_LOG_DIRTY_PAGES 1
#define KVM_MEM_READONLY 2
#define KVM_MEM_GUEST_MEMFD 4
#define KVM_GET_DIRTY_LOG 1
#define KVM_CLEAR_DIRTY_LOG 2
#define BITS_PER_LONG 64
#define BIT_WORD(x) ((x) / 64)
#define ALIGN(x,y) (((x)+(y)-1)&~((y)-1))
#define DIV_ROUND_UP(x,y) (((x)+(y)-1)/(y))
#define KVM_CLEAR_LOG_SHIFT 6
#define KVM_CLEAR_LOG_ALIGN (4096 << KVM_CLEAR_LOG_SHIFT)
#define KVM_CLEAR_LOG_MASK (-KVM_CLEAR_LOG_ALIGN)
#define trace_kvm_clear_dirty_log(...) ((void)0)
#define error_report_once error_report
struct kvm_dirty_log { unsigned slot; void *dirty_bitmap; };
struct kvm_clear_dirty_log { unsigned slot, num_pages; uint64_t first_page; void *dirty_bitmap; };
typedef struct KVMSlot {
    unsigned slot, as_id, flags;
    int guest_memfd;
    uint64_t start_addr, memory_size, ram_start_offset;
    unsigned long *dirty_bmap;
} KVMSlot;
typedef struct KVMMemoryListener { KVMSlot *slots; int nr_slots_allocated, as_id; } KVMMemoryListener;
typedef struct KVMState {
    KVMMemoryListener memory_listener;
    bool manual_dirty_log_protect;
    int kvm_dirty_ring_size;
    unsigned nr_as;
    struct { KVMMemoryListener *ml; } as[2];
} KVMState;
static KVMState state, *kvm_state = &state;
static uint64_t kernel_bits[4], smm_bits[4], ordinary_bits[4], other_slot_bits[4];
static bool kvm_opgpu_tracking = true;
static unsigned sync_calls, capture_calls;
static uint64_t captured_pages;
static unsigned guest_stores, slot_locks, get_calls, clear_calls;
static int fail_ioctl;
static int race_after_get = -1, race_after_clear = -1;
static bool kvm_readonly_mem_allowed = true, kvm_guest_memfd_supported;
static unsigned memory_region_get_dirty_log_mask(MemoryRegion *mr) { return 0; }
static bool memory_region_is_romd(MemoryRegion *mr) { return false; }
static bool memory_region_has_guest_memfd(MemoryRegion *mr) { return false; }
static void bitmap_clear(unsigned long *b, uint64_t at, uint64_t len)
{ for (uint64_t p=at; p<at+len; p++) b[p/64] &= ~(1ul<<(p%64)); }
static unsigned long *bitmap_new(uint64_t pages) { return calloc((pages+63)/64,8); }
static void bitmap_copy_with_src_offset(unsigned long *dst, const unsigned long *src,
                                         uint64_t start, uint64_t len)
{ for (uint64_t p=0; p<len; p++) if (test_bit(start+p,src)) dst[p/64] |= 1ul<<(p%64); }
static void kvm_slots_lock(void) { assert(!slot_locks); slot_locks++; }
static void kvm_slots_unlock(void) { assert(slot_locks==1); slot_locks--; }
static void kvm_slot_sync_dirty_pages(KVMSlot *slot)
{
    sync_calls++;
    for (unsigned w=0; w<DIV_ROUND_UP(slot->memory_size/4096,64); w++) {
        ordinary_bits[slot->ram_start_offset / (64*4096) + w] |= slot->dirty_bmap[w];
    }
}
static void capture_bitmap(hwaddr gpa, const unsigned long *bmap, uint64_t pages)
{ capture_calls++; captured_pages += pages; s34_cpu_bitmap(gpa, bmap, pages); }
#define s34_cpu_bitmap capture_bitmap
static int kvm_vm_ioctl(KVMState *s, int op, void *arg)
{
    if (fail_ioctl) { return -EIO; }
    if (op == KVM_GET_DIRTY_LOG) {
        struct kvm_dirty_log *d = arg;
        unsigned as = d->slot >> 16;
        uint64_t *bits = as ? smm_bits : ((d->slot & 0xffff) ? other_slot_bits : kernel_bits);
        KVMMemoryListener *ml = s->as[as].ml;
        KVMSlot *mem = NULL;
        for (int i=0; i<ml->nr_slots_allocated; i++) {
            if (ml->slots[i].slot == (d->slot & 0xffff)) { mem = &ml->slots[i]; break; }
        }
        assert(mem);
        size_t bytes = DIV_ROUND_UP(mem->memory_size/4096,64)*8;
        memcpy(d->dirty_bitmap, bits, bytes);
        if (!s->manual_dirty_log_protect) { memset(bits,0,bytes); }
        if (race_after_get >= 0) {
            assert(!paused);
            bits[race_after_get/64] |= 1ul << (race_after_get%64);
            race_after_get = -1;
        }
        get_calls++;
    } else {
        struct kvm_clear_dirty_log *d = arg;
        uint64_t *bits = d->slot >> 16 ? smm_bits : ((d->slot & 0xffff) ? other_slot_bits : kernel_bits);
        for (unsigned p=0; p<d->num_pages; p++) {
            if (test_bit(p, (unsigned long *)d->dirty_bitmap)) {
                unsigned at=d->first_page+p;
                bits[at/64] &= ~(1ul<<(at%64));
            }
        }
        if (race_after_clear >= 0) {
            assert(!paused);
            bits[race_after_clear/64] |= 1ul << (race_after_clear%64);
            race_after_clear = -1;
        }
        clear_calls++;
    }
    return 0;
}
/* Model sysfs/proc failures without depending on the test host's vendor. */
static const char *host_cpuinfo, *host_pml, *host_pml_path;
static unsigned online_reads;
static const char *host_online, *host_online_after;
static gboolean host_file_get_contents(const gchar *path, gchar **out,
                                       gsize *len, GError **err)
{
    const char *value;
    if (!strcmp(path, "/sys/devices/system/cpu/online")) {
        value = online_reads++ ? host_online_after : host_online;
    } else {
        value = !strcmp(path, "/proc/cpuinfo") ? host_cpuinfo :
            (host_pml_path && !strcmp(path, host_pml_path) ? host_pml : NULL);
    }
    if (!value) { return false; }
    *out = g_strdup(value); return true;
}
#define g_file_get_contents host_file_get_contents
/* Exercise the Linux host probe on any model host, including arm64 macOS. */
#define cpu_set_t ModelCPUSet
#undef CPU_SETSIZE
#undef CPU_ZERO
#undef CPU_SET
#undef CPU_ISSET
#undef CPU_EQUAL
#define CPU_SETSIZE 8
typedef struct ModelCPUSet { unsigned bits; } ModelCPUSet;
#define CPU_ZERO(s) ((s)->bits = 0)
#define CPU_SET(c,s) ((s)->bits |= 1u << (c))
#define CPU_ISSET(c,s) (((s)->bits >> (c)) & 1u)
#define CPU_EQUAL(a,b) ((a)->bits == (b)->bits)
#define signature_AMD_ebx 0x68747541u
#define signature_AMD_edx 0x69746e65u
#define signature_AMD_ecx 0x444d4163u
static struct {
    unsigned max, svm, ecx, edx, fail_leaf, queries[4];
    bool amd;
} host_cpus[CPU_SETSIZE];
static ModelCPUSet host_affinity;
static unsigned host_cpu, affinity_sets;
static bool fail_getaffinity, fail_restore;
static int fail_pin_cpu;
static int host_getaffinity(int pid, size_t size, ModelCPUSet *out)
{
    assert(pid == 0 && size == sizeof(*out));
    if (fail_getaffinity) { return -1; }
    *out = host_affinity; return 0;
}
static int host_setaffinity(int pid, size_t size, const ModelCPUSet *in)
{
    assert(pid == 0 && size == sizeof(*in) && in->bits);
    affinity_sets++;
    if (__builtin_popcount(in->bits) > 1) {
        if (fail_restore) { return -1; }
    } else {
        unsigned cpu = __builtin_ctz(in->bits);
        if ((int)cpu == fail_pin_cpu) { return -1; }
        host_cpu = cpu;
    }
    host_affinity = *in; return 0;
}
static int host_cpuid(unsigned leaf, unsigned subleaf,
                      unsigned *a, unsigned *b, unsigned *c, unsigned *d)
{
    assert(!subleaf && host_affinity.bits == (1u << host_cpu));
    unsigned q = leaf == 0 ? 0 : (leaf == 0x80000000 ? 1 : (leaf == 0x80000001 ? 2 : 3));
    host_cpus[host_cpu].queries[q]++;
    if (host_cpus[host_cpu].fail_leaf == leaf) { return 0; }
    *a = *b = *c = *d = 0;
    switch (leaf) {
    case 0:
        *b = host_cpus[host_cpu].amd ? signature_AMD_ebx : 0;
        *c = signature_AMD_ecx; *d = signature_AMD_edx; break;
    case 0x80000000: *a = host_cpus[host_cpu].max; break;
    case 0x80000001: *c = host_cpus[host_cpu].svm; break;
    case 0x8000000a:
        /* An unvalidated leaf must never be queried (zero is not absence). */
        assert(host_cpus[host_cpu].max >= leaf && (host_cpus[host_cpu].svm & 4));
        *c = host_cpus[host_cpu].ecx; *d = host_cpus[host_cpu].edx; break;
    default: assert(false);
    }
    return 1;
}
static void reset_host_probe(void)
{
    memset(host_cpus, 0, sizeof(host_cpus));
    for (unsigned cpu = 0; cpu < CPU_SETSIZE; cpu++) {
        host_cpus[cpu].max = 0x8000000a;
        host_cpus[cpu].svm = 4;
        host_cpus[cpu].amd = true;
        host_cpus[cpu].ecx = 16; /* PML present unless a test proves otherwise. */
        host_cpus[cpu].fail_leaf = UINT32_MAX;
    }
    host_affinity.bits = 3; host_cpu = 0;
    affinity_sets = online_reads = 0;
    fail_getaffinity = fail_restore = false; fail_pin_cpu = -1;
    host_online = host_online_after = "0-1\n";
}
#define sched_getaffinity host_getaffinity
#define sched_setaffinity host_setaffinity
#define __get_cpuid_count host_cpuid
@ONLINE_CPUS@
@SVM_CPU@
@SVM_HOST@
@DETECT@
#undef sched_getaffinity
#undef sched_setaffinity
#undef __get_cpuid_count
#undef cpu_set_t
#undef g_file_get_contents
static const char *classification_reason;
static bool bitmap_complete(void)
{ return kvm_opgpu_bitmap_complete(&state, &classification_reason); }
static void test_kvm_detection(void)
{
    const char *vendors[] = {"GenuineIntel", "AuthenticAMD", "unknown"};
    const char *params[] = {"N\n", "0\n", "Y\n", "1\n", "", "disabled", "N garbage", NULL};
    for (unsigned vendor=0; vendor<3; vendor++) {
        g_autofree char *info = g_strdup_printf("processor : 0\nvendor_id : %s\n", vendors[vendor]);
        host_cpuinfo=info;
        host_pml_path = vendor ? "/sys/module/kvm_amd/parameters/pml" :
                                 "/sys/module/kvm_intel/parameters/pml";
        for (unsigned param=0; param<G_N_ELEMENTS(params); param++) {
            for (unsigned pml=0; pml<2; pml++) {
                for (unsigned ring=0; ring<2; ring++) {
                    reset_host_probe();
                    for (unsigned cpu=0; cpu<CPU_SETSIZE; cpu++) {
                        host_cpus[cpu].ecx = pml ? 16 : 0;
                        host_cpus[cpu].edx = pml ? 0 : 16; /* EDX is irrelevant. */
                    }
                    host_pml=params[param]; state.kvm_dirty_ring_size=ring;
                    bool expected = !ring && (vendor==0 ? param<2 :
                        (vendor==1 && (param<2 || !pml)));
#ifdef S34_TEST_NO_CPUID
                    if (vendor==1) { expected=false; }
#endif
                    assert(bitmap_complete() == expected);
                    assert(host_affinity.bits==3);
                    if (ring || vendor!=1) { assert(!affinity_sets); }
                    if (expected) {
                        assert(strstr(classification_reason, vendor ? "svm pml" : "vmx pml"));
                        if (vendor==1 && param>=2) {
                            assert(!strcmp(classification_reason,
                                "svm pml absent: cpuid 8000000A ecx[4]=0"));
                            assert(host_cpus[0].queries[3] && host_cpus[1].queries[3]);
                        }
                    }
                }
            }
        }
    }
    reset_host_probe(); state.kvm_dirty_ring_size=0; host_pml="N";
    host_cpuinfo=NULL; assert(!bitmap_complete());
    host_cpuinfo="processor : 0\n"; assert(!bitmap_complete());
    host_cpuinfo="vendor_id : GenuineIntel\nvendor_id : AuthenticAMD\n";
    assert(!bitmap_complete());
    host_cpuinfo="vendor_id : GenuineIntel\n"; // mismatched module path
    assert(!bitmap_complete());
#ifndef S34_TEST_NO_CPUID
    host_cpuinfo="vendor_id : AuthenticAMD\nvendor_id : AuthenticAMD\n";
    host_pml_path="/sys/module/kvm_amd/parameters/pml";
    for (unsigned disabled=0; disabled<2; disabled++) {
        host_pml=disabled ? "N" : NULL;
        /* Confirmed SVM with unknown PML can use explicit module-off only. */
        for (unsigned which=0; which<2; which++) {
            reset_host_probe(); host_cpus[0].ecx=host_cpus[1].ecx=0;
            if (which) { host_cpus[1].fail_leaf=0x8000000a; }
            else { host_cpus[1].max=0x80000009; }
            assert(bitmap_complete()==(bool)disabled);
            assert(host_affinity.bits==3);
            assert(host_cpus[1].queries[3]==which);
        }
        /* A bad base probe cannot confirm AMD/SVM, even with pml=N. */
        for (unsigned which=0; which<6; which++) {
            reset_host_probe(); host_cpus[0].ecx=host_cpus[1].ecx=0;
            switch (which) {
            case 0: host_cpus[1].amd=false; break;
            case 1: host_cpus[1].svm=0; break;
            case 2: host_cpus[1].max=0x80000000; break;
            case 3: host_cpus[1].fail_leaf=0; break;
            case 4: host_cpus[1].fail_leaf=0x80000000; break;
            case 5: host_cpus[1].fail_leaf=0x80000001; break;
            }
            assert(!bitmap_complete()); assert(host_affinity.bits==3);
            assert(!host_cpus[1].queries[3]);
        }
        /* Missing/malformed/oversized online lists and affinity failures. */
        const char *bad[] = {NULL,"","0,","0-","-1","0--1","1-0","8","0-8",
                             "0 1","0,garbage","18446744073709551616"};
        for (unsigned i=0; i<G_N_ELEMENTS(bad); i++) {
            reset_host_probe(); host_online=bad[i];
            assert(!bitmap_complete()); assert(!affinity_sets);
        }
        for (unsigned which=0; which<6; which++) {
            reset_host_probe(); host_cpus[0].ecx=host_cpus[1].ecx=0;
            switch (which) {
            case 0: fail_getaffinity=true; break;
            case 1: fail_pin_cpu=0; break;
            case 2: fail_pin_cpu=1; break;
            case 3: fail_restore=true; break;
            case 4: host_online_after="0-2"; break;
            case 5: host_online_after=NULL; break;
            }
            assert(!bitmap_complete());
            if (which!=3) { assert(host_affinity.bits==3); }
        }
    }
    /* Sparse online IDs outside the initial affinity are still probed. */
    reset_host_probe(); host_online=host_online_after="0,2-3\n";
    host_cpus[0].ecx=host_cpus[2].ecx=host_cpus[3].ecx=0; host_pml=NULL;
    assert(bitmap_complete()); assert(host_affinity.bits==3);
    assert(host_cpus[0].queries[3] && !host_cpus[1].queries[3] &&
           host_cpus[2].queries[3] && host_cpus[3].queries[3]);
    /* A later online CPU with PML prevents the CPUID fast path. */
    host_cpus[3].ecx=16; assert(!bitmap_complete()); assert(host_affinity.bits==3);
#endif
    reset_host_probe();
}
@MEM_FLAGS@
@GET@
@CLEAR@
@HARVEST@
#undef s34_cpu_bitmap
static void guest_store(unsigned page)
{
    assert(!paused);
    kernel_bits[page/64] |= 1ul << (page%64);
    guest_stores++;
}
static uint64_t pml_buffer[2];
static void drain_vcpu_pml(void)
{
    assert(paused);
    for (unsigned cpu=0; cpu<2; cpu++) {
        kernel_bits[0] |= pml_buffer[cpu]; pml_buffer[cpu] = 0;
    }
}
static void test_kvm(void)
{
    uint8_t bytes[8192]; RAMBlock anon = {.fd=-1};
    MemoryRegion mr = {.ram_block=&anon,.host=bytes};
    MemoryRegionSection a = {.mr=&mr,.size=sizeof(bytes)};
    unsigned long bitmap;
    KVMSlot slot = {.flags=KVM_MEM_LOG_DIRTY_PAGES, .guest_memfd=-1,
                    .memory_size=sizeof(bytes), .dirty_bmap=&bitmap};
    test_kvm_detection();
    /* Use the actual host admission result to configure real harvest bodies. */
    for (unsigned manual=0; manual<2; manual++) {
        for (unsigned proof=0; proof<3; proof++) {
            reset_tracker(); s34_region(&a,true); reset_host_probe();
            state=(KVMState){.nr_as=1, .as={{&state.memory_listener}},
                .memory_listener={.slots=&slot,.nr_slots_allocated=1},
                .manual_dirty_log_protect=manual};
            host_cpuinfo=proof ? "vendor_id : AuthenticAMD\n" : "vendor_id : GenuineIntel\n";
            host_pml_path=proof ? "/sys/module/kvm_amd/parameters/pml" : "/sys/module/kvm_intel/parameters/pml";
            host_pml=proof==2 ? NULL : "N";
            if (proof==2) { host_cpus[0].ecx=host_cpus[1].ecx=0; }
            collect_cpu=kvm_opgpu_harvest; protect_clean=NULL;
            cpu_rendezvous=!bitmap_complete();
            bool expected_pause=false;
#ifdef S34_TEST_NO_CPUID
            expected_pause=proof!=0;
#endif
            assert(cpu_rendezvous==expected_pause);
            memset(kernel_bits,0,sizeof(kernel_bits)); subs[0]=3;
            harvest(); harvest(); assert(!result[0]);
            unsigned before=barriers;
            guest_store(1); harvest();
            assert(result[0]==2 && shared[9]==expected_pause &&
                   barriers==before+expected_pause && !kernel_bits[0]);
        }
    }
    reset_host_probe();
    for (unsigned manual=0; manual<2; manual++) {
        for (unsigned vendor=0; vendor<2; vendor++) {
            reset_tracker(); s34_region(&a,true);
            state=(KVMState){.nr_as=1, .as={{&state.memory_listener}},
                .memory_listener={.slots=&slot,.nr_slots_allocated=1},
                .manual_dirty_log_protect=manual};
            host_cpuinfo=vendor ? "vendor_id : AuthenticAMD\n" : "vendor_id : GenuineIntel\n";
            host_pml_path=vendor ? "/sys/module/kvm_amd/parameters/pml" : "/sys/module/kvm_intel/parameters/pml";
            host_pml="Y";
            collect_cpu=kvm_opgpu_harvest; protect_clean=NULL;
            cpu_rendezvous=!bitmap_complete();
            memset(kernel_bits,0,sizeof(kernel_bits)); subs[0]=3;
            vcpu_exit_hook=drain_vcpu_pml;
            harvest(); harvest(); assert(!result[0]);
            /* CPU payload+flag handshake is complete but both dirty records
             * still live in different vCPU PML buffers. GET cannot drain them;
             * only the rendezvous exit hook does. Already-armed subscriptions
             * ensure ~armed cannot mask the bug with a false positive. */
            pml_buffer[0]=1; pml_buffer[1]=2;
            assert(!kernel_bits[0]); unsigned before=barriers;
            harvest();
            assert(result[0]==3 && shared[9]==1 && barriers==before+1);
            assert(!pml_buffer[0] && !pml_buffer[1] && !kernel_bits[0]);
            harvest(); assert(!result[0]);
            /* An empty bitmap does not exempt a potentially buffered host. */
            before=barriers; harvest(); assert(barriers==before+1);
        }
    }
    for (unsigned manual=0; manual<2; manual++) {
        reset_tracker(); s34_region(&a,true);
        state = (KVMState){.nr_as=1, .as={{&state.memory_listener}}, .memory_listener={.slots=&slot,.nr_slots_allocated=1},
                           .manual_dirty_log_protect=manual};
        collect_cpu = kvm_opgpu_harvest; protect_clean = NULL; cpu_rendezvous = false;
        memset(kernel_bits,0,sizeof(kernel_bits));
        memset(ordinary_bits,0,sizeof(ordinary_bits)); get_calls=clear_calls=0;
        /* First write predates subscription; the initial harvest must capture it. */
        guest_store(0); subs[0]=1; harvest();
        assert(shared[3]==1 && result[0]==1 && !kernel_bits[0]);
        assert(ordinary_bits[0]==1 && get_calls==1 && clear_calls==manual);
        assert(shared[9]==0 && barriers==0 && slot_locks==0 && !paused);
        /* A competing client collects and consumes its cached copy first. The
         * private accumulator and ordinary bitmap both retain the evidence. */
        guest_store(0); assert(kvm_slot_get_dirty_log(&state,&slot));
        kvm_slot_sync_dirty_pages(&slot); // ordinary GET caller's existing sync
        ordinary_bits[0]=0; // migration/VGA consumed it before log_clear
        unsigned sync_before=sync_calls;
        if (manual) assert(!kvm_log_clear_one_slot(&slot,0,0,sizeof(bytes)));
        assert(!ordinary_bits[0] && sync_calls==sync_before);
        bitmap=0; harvest(); assert(result[0]&1); assert(!ordinary_bits[0]);
        /* First write immediately after re-arm survives to the next ingress. */
        guest_store(0); harvest(); assert(result[0]&1);
        harvest(); assert(result[0]==0); assert(!kernel_bits[0]);
        guest_store(1); subs[0]|=2; harvest(); assert(result[0]&2);
        /* KVM_SET_VAPIC_ADDR sync writes use kvm_write_guest_cached and mark
         * the slot bitmap in the kernel, with no QEMU host-store callback.
         * Model that dirty-log contract separately from guest CPU stores. */
        harvest(); assert(!result[0]);
        kernel_bits[0] |= 2;
        assert(kvm_slot_get_dirty_log(&state,&slot));
        if (manual) assert(!kvm_log_clear_one_slot(&slot,0,0,sizeof(bytes)));
        bitmap=0; harvest(); assert(result[0]==2 && !kernel_bits[0]);
        harvest(); assert(!result[0]);
        /* A vCPU store after GET's snapshot is retained in the next interval,
         * including a different bit in the same word during manual CLEAR. */
        guest_store(0); race_after_get=1;
        harvest(); assert(result[0]==1 && kernel_bits[0]==2);
        harvest(); assert(result[0]==2 && !kernel_bits[0]);
        if (manual) {
            guest_store(0); race_after_clear=0;
            harvest(); assert(result[0]==1 && kernel_bits[0]==1);
            harvest(); assert(result[0]==1 && !kernel_bits[0]);
        }
        assert(!barriers && !paused);
        /* Migration/VGA masks are zero; the slot still owns logging. */
        assert(kvm_mem_flags(&mr)&KVM_MEM_LOG_DIRTY_PAGES);
        kvm_opgpu_tracking=false; assert(!kvm_mem_flags(&mr));
        kvm_opgpu_tracking=true;
        /* Active DMA leases dominate every CPU bitmap/clear result. */
        dma_map(0,4096,true); harvest(); assert(dirty[0]&1);
        dma_map(0,4096,false); harvest(); assert(!(dirty[0]&1));
        fail_ioctl=1; harvest(); assert(shared[3]==0); fail_ioctl=0;
    }
    for (unsigned manual=0; manual<2; manual++) {
        reset_tracker(); s34_region(&a,true); s34_region_as(&a,true,1);
        assert(!unknown[0]); // identity SMM copy remains trackable
        unsigned long smm_bitmap;
        KVMSlot smm_slot = slot; smm_slot.as_id=1; smm_slot.dirty_bmap=&smm_bitmap;
        KVMMemoryListener smm = {.slots=&smm_slot,.nr_slots_allocated=1,.as_id=1};
        state=(KVMState){.nr_as=2,.as={{&state.memory_listener},{&smm}},
            .memory_listener={.slots=&slot,.nr_slots_allocated=1},
            .manual_dirty_log_protect=manual};
        memset(kernel_bits,0,sizeof(kernel_bits)); memset(smm_bits,0,sizeof(smm_bits));
        smm_bits[0]=1; subs[0]=1; collect_cpu=kvm_opgpu_harvest; protect_clean=NULL; cpu_rendezvous=false;
        unsigned before=get_calls, cleared=clear_calls;
        harvest(); assert(shared[3]==1 && result[0]==1 && !smm_bits[0]);
        assert(get_calls==before+2 && clear_calls==cleared+manual);
        before=sync_calls; cleared=clear_calls;
        harvest(); assert(result[0]==0); // no replay of the SMM store
        assert(sync_calls==before && clear_calls==cleared); // empty GET: no sync/CLEAR
    }
    /* Large slot, tiny partial CLEAR: work is bounded by the clear range.
     * Consumed ordinary bits must stay consumed, with tracking on AND off. */
    unsigned long large_bitmap[4];
    KVMSlot large = {.flags=KVM_MEM_LOG_DIRTY_PAGES, .guest_memfd=-1,
                    .memory_size=256*4096, .dirty_bmap=large_bitmap};
    state=(KVMState){.nr_as=1, .as={{&state.memory_listener}}, .memory_listener={.slots=&large,.nr_slots_allocated=1},
                     .manual_dirty_log_protect=true};
    for (unsigned tracking=0; tracking<2; tracking++) {
        kvm_opgpu_tracking=tracking;
        memset(kernel_bits,0,sizeof(kernel_bits));
        memset(ordinary_bits,0,sizeof(ordinary_bits));
        guest_store(65); guest_store(200);
        unsigned before=sync_calls, captures=capture_calls;
        assert(kvm_slot_get_dirty_log(&state,&large));
        assert(sync_calls==before); // GET hook never syncs ordinary consumers
        if (!tracking) assert(capture_calls==captures);
        kvm_slot_sync_dirty_pages(&large); // upstream GET caller
        memset(ordinary_bits,0,sizeof(ordinary_bits)); // upstream consumer
        captures=capture_calls; captured_pages=0; before=sync_calls;
        assert(!kvm_log_clear_one_slot(&large,0,65*4096,4096));
        assert(sync_calls==before && !ordinary_bits[1] && !ordinary_bits[3]);
        assert(capture_calls==captures+tracking && captured_pages==tracking*64);
        assert(!kernel_bits[1] && kernel_bits[3] && !large_bitmap[1] && large_bitmap[3]);
    }
    kvm_opgpu_tracking=true;
    /* Sparse evidence at the end of a large slot: sync and CLEAR only its
     * nonzero 64-page word. Repeat with automatic logging as well. */
    for (unsigned manual=0; manual<2; manual++) {
        reset_tracker(); s34_region(&a,true);
        state=(KVMState){.nr_as=1, .as={{&state.memory_listener}},
            .memory_listener={.slots=&large,.nr_slots_allocated=1},
            .manual_dirty_log_protect=manual};
        memset(kernel_bits,0,sizeof(kernel_bits));
        memset(ordinary_bits,0,sizeof(ordinary_bits));
        kernel_bits[3]=1ul<<8;
        subs[0]=1; // the slot participates even when its dirty bit is elsewhere
        unsigned cleared=clear_calls, synced=sync_calls;
        captured_pages=0;
        assert(kvm_opgpu_harvest());
        assert(ordinary_bits[3]==(manual ? 0 : (1ul<<8)) && !ordinary_bits[0] && !ordinary_bits[1]);
        assert(sync_calls==synced+!manual && clear_calls==cleared);
        assert(captured_pages==256);
        assert(kernel_bits[3]==(manual ? (1ul<<8) : 0));
        cleared=clear_calls; synced=sync_calls;
        assert(kvm_opgpu_harvest());
        assert(clear_calls==cleared && sync_calls==synced);
    }
    /* Manual collection consumes only subscribed pages. Other dirty evidence
     * remains in KVM, and ordinary GET/sync/CLEAR can still consume it once. */
    reset_tracker(); s34_region(&a,true); subs[0]=1;
    state=(KVMState){.nr_as=1,.as={{&state.memory_listener}},
        .memory_listener={.slots=&large,.nr_slots_allocated=1},
        .manual_dirty_log_protect=true};
    collect_cpu=kvm_opgpu_harvest; protect_clean=NULL; cpu_rendezvous=false;
    memset(kernel_bits,0,sizeof(kernel_bits));
    memset(ordinary_bits,0,sizeof(ordinary_bits));
    guest_store(0); guest_store(200);
    harvest(); assert(result[0]==1 && !kernel_bits[0] && kernel_bits[3]);
    assert(shared[17]==2 && shared[18]==1);
    assert(ordinary_bits[0]==1 && !ordinary_bits[3]);
    assert(!large_bitmap[0] && !large_bitmap[3]);
    guest_store(0); // post-rearm write must survive an ordinary stale CLEAR
    assert(!kvm_log_clear_one_slot(&large,0,0,large.memory_size));
    assert(kernel_bits[0]==1 && kernel_bits[3]);
    assert(kvm_slot_get_dirty_log(&state,&large));
    kvm_slot_sync_dirty_pages(&large);
    assert(ordinary_bits[0]==1 && ordinary_bits[3]);
    memset(ordinary_bits,0,sizeof(ordinary_bits));
    assert(!kvm_log_clear_one_slot(&large,0,0,large.memory_size));
    assert(!kernel_bits[0] && !kernel_bits[3]);
    harvest(); assert(result[0]==1 && !ordinary_bits[0] && !ordinary_bits[3]);
    /* Only subscribed slots need private GET; logging stays on for ordinary
     * consumers, and a new subscription admits its slot on the next harvest. */
    reset_tracker(); s34_region(&a,true);
    uint8_t other_bytes[8192];
    MemoryRegion other_mr = mr; other_mr.host=other_bytes; other_mr.ram=256*4096;
    MemoryRegionSection other = {.mr=&other_mr,.size=sizeof(other_bytes),
                                 .offset_within_address_space=256*4096};
    s34_region(&other,true);
    KVMSlot filtered[2] = {slot, slot};
    unsigned long other_bitmap;
    filtered[1].slot=1; filtered[1].start_addr=256*4096;
    filtered[1].dirty_bmap=&other_bitmap;
    state=(KVMState){.nr_as=1,.as={{&state.memory_listener}},
        .memory_listener={.slots=filtered,.nr_slots_allocated=2}};
    collect_cpu=kvm_opgpu_harvest; protect_clean=NULL; cpu_rendezvous=false;
    memset(kernel_bits,0,sizeof(kernel_bits));
    other_slot_bits[0]=1;
    unsigned before=get_calls;
    harvest(); assert(get_calls==before); // no subscriptions
    subs[0]=1;
    harvest(); assert(get_calls==before+1 && result[0]==0);
    assert(other_slot_bits[0]==1); // unqueried evidence stays in KVM
    assert(kvm_slot_get_dirty_log(&state,&filtered[1])); // ordinary consumer
    kvm_slot_sync_dirty_pages(&filtered[1]);
    assert(!other_slot_bits[0] && (ordinary_bits[0]&1));
    before=get_calls;
    subs[4]=1; shared[10]=5;
    harvest(); assert(get_calls==before+2 && result[4]==0 && !unknown[4]);
    assert(kvm_mem_flags(&mr)&KVM_MEM_LOG_DIRTY_PAGES);
    assert(!barriers);
    /* Slot intersection masks include partial edges and clip safely at the
     * aperture even if the supplied extent overflows address arithmetic. */
    reset_tracker(); subs[0]=0x8000000000000001ul; subs[1]=0x102;
    subs[S34_WORDS-1]=1ul<<63;
    for (uint64_t start=0; start<130*4096; start+=997) {
        for (uint64_t size=1; size<100*4096; size+=8093) {
            bool expected=false;
            for (uint64_t page=start/4096; page<DIV_ROUND_UP(start+size,4096); page++) {
                expected |= test_bit(page,subs);
            }
            assert(s34_cpu_slot_needed(start,size)==expected);
        }
    }
    for (unsigned shift=0; shift<64; shift++) {
        for (unsigned pages=1; pages<=128; pages++) {
            unsigned long filtered_bits[2]={UINT64_MAX,UINT64_MAX};
            s34_cpu_filter_bitmap(shift*4096,filtered_bits,pages);
            for (unsigned page=0; page<DIV_ROUND_UP(pages,64)*64; page++) {
                bool expected=page<pages && test_bit(shift+page,subs);
                assert(test_bit(page,filtered_bits)==expected);
            }
        }
    }
    assert(!s34_cpu_slot_needed(0,0));
    assert(!s34_cpu_slot_needed((uint64_t)S34_PAGES*4096,UINT64_MAX));
    assert(s34_cpu_slot_needed((uint64_t)S34_PAGES*4096-1,UINT64_MAX));
    kvm_opgpu_tracking=true;
    state=(KVMState){.nr_as=1, .as={{&state.memory_listener}}, .memory_listener={.slots=&slot,.nr_slots_allocated=1}};
    reset_tracker(); s34_region(&a,true); subs[0]=1;
    collect_cpu=kvm_opgpu_harvest; state.kvm_dirty_ring_size=1;
    harvest(); assert(shared[3]==0); state.kvm_dirty_ring_size=0;
    reset_tracker(); s34_region(&a,true); subs[0]=1; harvest();
    device_changed(NULL,NULL); assert(shared[3]==0);
    reset_tracker(); s34_region(&a,true); subs[0]=1; harvest();
    vm_changed(NULL,false,0); assert(shared[3]==0);
    reset_tracker(); s34_region(&a,true); subs[0]=1; harvest();
    tracker_reset(NULL); assert(shared[3]==0);
    reset_tracker(); s34_region(&a,true); subs[0]=1; harvest();
    int sockets[2]; assert(!socketpair(AF_UNIX,SOCK_STREAM,0,sockets));
    peer=sockets[0]; close(sockets[1]); doorbell(NULL);
    assert(peer==-1 && shared[3]==0);
    printf("KVM actual GET/CLEAR/harvest: %u authored stores; first-write, re-arm, independent clients, leases, failures passed\n",guest_stores);
}
