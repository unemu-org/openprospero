/* SPDX-License-Identifier: BSD-2-Clause
 * VM/transport doubles for production bounded pin/publication code. */
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <sys/queue.h>
typedef unsigned int u_int;
struct object { unsigned refs; };
struct page { unsigned holds; uint64_t pa; };
typedef struct object *vm_object_t;
typedef struct page *vm_page_t;
typedef uint64_t vm_offset_t, vm_ooffset_t;
typedef unsigned vm_prot_t;
struct vm_map { void *pmap; };
typedef struct vm_map *vm_map_t;
/* PROFILES */
/* STRUCTURE */
struct sce_mmap_attr {
    TAILQ_ENTRY(sce_mmap_attr) link;
    uint64_t start, end;
    enum { SCE_MMAP_OTHER, SCE_MMAP_DIRECT, SCE_MMAP_FLEXIBLE, SCE_MMAP_RESERVATION, SCE_MMAP_POOL } kind;
    unsigned gpu_prot;
    bool committed;
};
struct sce_aspace {
    int lock;
    TAILQ_HEAD(, sce_mmap_attr) mmap_attrs;
    struct gc_export *gpu_exports;
    const struct sce_mem_profile *mem;
};
struct sce_proc { struct sce_aspace *aspace; uint32_t gpu_context; uint64_t gpu_epoch;unsigned gpu_retired; };
struct vmspace { struct vm_map vm_map; };
struct proc { struct vmspace *p_vmspace; struct sce_proc *state; };
struct ucred {unsigned identity;};
struct thread { struct proc *td_proc; struct ucred *td_ucred; };
static struct sce_proc *sce_proc_get(struct proc *p) { return p->state; }
#define M_GC_EXEC 0
#define M_WAITOK 0
#define M_ZERO 0
#define PAGE_SIZE 4096
#define VM_PROT_READ 1
#define VM_PROT_WRITE 2
#define VM_PROT_ALL 7
#define VMFS_ANY_SPACE 0
#define KERN_SUCCESS 0
#define MIN(a,b) ((a)<(b)?(a):(b))
#define MAX(a,b) ((a)>(b)?(a):(b))
#define atop(x) ((x)/PAGE_SIZE)
#define VM_PAGE_TO_PHYS(p) ((p)->pa)
#define SDT_PROBE3(a,b,c,d,e,f,g) ((void)0)
#define __packed __attribute__((packed))
#define OPGPU_MAP_BATCH 2
static unsigned held_exports, held_pages, faults, removals, wire_maps;
static unsigned cpu_protection = 3, fault_protection;
static bool fault_error;
static vm_map_t expected_map;
static struct ucred *expected_cred;
/* The VM double holds only page metadata, never GiB of host data. Repeated
 * physical aliases deliberately retain the production virtual-page charge. */
static struct { unsigned v_page_count; } vm_cnt = { (8ULL << 30) / PAGE_SIZE };
static bool large_export;
static uint64_t export_start, export_end;
static struct object object;
static struct page pages[16];
static struct vm_map kernel;
static vm_map_t kernel_map = &kernel;
static void vm_object_reference(vm_object_t o) { o->refs++; }
static void vm_object_deallocate(vm_object_t o) { assert(o->refs);o->refs--; }
static void vm_page_unhold_pages(vm_page_t *p, unsigned n) {
    for (unsigned i=0;i<n;i++) { assert(p[i]->holds);p[i]->holds--; }
}
static int gc_object(vm_map_t map, struct ucred *cred, uint64_t va, uint64_t *end, bool write,
    vm_object_t *out, vm_ooffset_t *offset, uint32_t *cpu) {
    (void)end;(void)write;
    if(expected_map)assert(map==expected_map&&cred==expected_cred);
    *out=&object;vm_object_reference(*out);*offset=va;*cpu=cpu_protection;return 0;
}
static int vm_map_find(vm_map_t map, vm_object_t o, uint64_t offset,
    uint64_t *alias, uint64_t size, int a, int b, unsigned prot, unsigned max, int c) {
    (void)map;(void)o;(void)size;(void)a;(void)b;(void)max;(void)c;
    *alias=offset;fault_protection=prot;return 0;
}
static int vm_fault_quick_hold_pages(vm_map_t map, uint64_t alias, uint64_t size,
    unsigned prot, vm_page_t *out, unsigned n) {
    (void)map;(void)prot;assert(size==(uint64_t)n*PAGE_SIZE);faults++;
    if(fault_error)return -1;
    for(unsigned i=0;i<n;i++) {
        unsigned at=(alias/PAGE_SIZE+i)%16;
        pages[at].pa=(0x100+at*2)*PAGE_SIZE;pages[at].holds++;out[i]=&pages[at];
    }
    return (int)n;
}
static void vm_map_remove(vm_map_t m, uint64_t a, uint64_t b) {
    (void)m;(void)a;(void)b;vm_object_deallocate(&object);
}
static void pmap_remove(void *p, uint64_t a, uint64_t b) {
    (void)p;assert(a>=0x10000&&b<=0x20000);removals++;
}
static uint32_t orbis_dce_label_map(struct sce_proc *sp,uint64_t va,uint64_t size) {
    (void)sp;(void)va;(void)size;return 0;
}
#define atomic_load_acq_int(p) (*(p))
#define atomic_fetchadd_int(p,n) __atomic_fetch_add(p,n,__ATOMIC_SEQ_CST)
static void sx_xlock(int *p) {assert(!*p);*p=1;}
static void sx_xunlock(int *p) {assert(*p);*p=0;}
#define atomic_add_int(p,n) (*(p)+=(n))
#define atomic_subtract_int(p,n) (*(p)-=(n))
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) free(p)
/* PIN */
struct opgpu_header { uint32_t magic; uint16_t version,type; uint32_t len,seq; };
struct opgpu_transfer { void *frame; size_t size; uint64_t epoch; uint32_t ctx,count; bool published; };
static int opgpu_transfer(struct opgpu_transfer *x) {
    /* All physical spans must be within the requested surface, never the heap. */
    assert(x->size==52 && x->count<=OPGPU_MAP_BATCH);
    for(unsigned i=0;i<x->count;i++) {
        const unsigned char *body=(const unsigned char *)x->frame+i*x->size;
        uint64_t va,size,offset;uint32_t attr;
        memcpy(&va,body+20,8);memcpy(&size,body+28,8);
        memcpy(&attr,body+36,4);memcpy(&offset,body+44,8);
        assert(size==PAGE_SIZE);
        if(large_export) assert(va>=export_start&&va+size<=export_end);
        else assert(va>=0x12000&&va+size<=0x15000);
        assert((attr&0x10)&&!(attr&0x20)&&offset==pages[(va/PAGE_SIZE)%16].pa);
        wire_maps++;
    }
    x->published=true;
    return 0;
}
/* Pin/publication tests never refuse capacity. Exercise the real retry body. */
#define hz 100
#define pause(n,t) assert(!"unexpected capacity wait")
/* CREDIT */
/* PUBLISH */
static void release(struct sce_aspace *sa) {
    gc_unpin(sa->gpu_exports);sa->gpu_exports=NULL;
    assert(!held_exports&&!held_pages&&!object.refs);
    for(unsigned i=0;i<16;i++)assert(!pages[i].holds);
}
static void budget_checks(void) {
    struct sce_aspace sa={.mem=&sce_mem_title};TAILQ_INIT(&sa.mmap_attrs);
    struct sce_proc sp={&sa,7,1,0};struct vmspace vm={0};struct proc p={&vm,&sp};struct thread td={.td_proc=&p};
    struct sce_mmap_attr direct={.start=0x200000000ULL,.kind=SCE_MMAP_DIRECT,.gpu_prot=0x10};
    TAILQ_INSERT_TAIL(&sa.mmap_attrs,&direct,link);
    cpu_protection=VM_PROT_READ;large_export=true;export_start=direct.start;

    /* Eight GiB guest: >1 GiB pins and publishes, then reuses its cache. */
    direct.end=export_end=direct.start+(1ULL<<30)+PAGE_SIZE;
    assert(!gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX));
    assert(sa.gpu_exports->count==atop((1ULL<<30)+PAGE_SIZE));
    assert(!gc_publish(&sp));
    unsigned prior_faults=faults, prior_maps=wire_maps;
    assert(!gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX)&&faults==prior_faults);
    assert(!gc_publish(&sp)&&wire_maps==prior_maps);

    /* Grow a cached extent to the exact guard. Cached plus new pages count;
     * a further page fails before faulting, even though it fits the profile. */
    direct.end=export_end=direct.start+(4ULL<<30);
    assert(!gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX));
    assert(sa.gpu_exports->next&&held_exports==2);
    prior_faults=faults;direct.end+=PAGE_SIZE;
    assert(gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX)==E2BIG&&faults==prior_faults);
    direct.end-=PAGE_SIZE;
    /* The current guard is checked even for an entirely cached snapshot. */
    vm_cnt.v_page_count=(2ULL<<30)/PAGE_SIZE;
    assert(gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX)==E2BIG&&faults==prior_faults);
    release(&sa);

    /* Small guest: guard wins over the title's 5056 MiB profile. */
    direct.end=export_end=direct.start+(1ULL<<30);
    assert(!gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX));
    prior_faults=faults;direct.end+=PAGE_SIZE;
    assert(gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX)==E2BIG&&faults==prior_faults);
    release(&sa);

    /* With enough physical memory, both profiles admit their exact sums.
     * The direct+flexible sum, rather than either budget alone, is enforced. */
    vm_cnt.v_page_count=(16ULL<<30)/PAGE_SIZE;
    const struct sce_mem_profile *profiles[]={&sce_mem_title,&sce_mem_service};
    const uint64_t budgets[]={5056ULL<<20,1536ULL<<20};
    for(unsigned i=0;i<2;i++) {
        sa.mem=profiles[i];direct.end=export_end=direct.start+budgets[i];
        assert(!gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX));
        assert(sa.gpu_exports->count==atop(budgets[i]));
        prior_faults=faults;direct.end+=PAGE_SIZE;
        assert(gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX)==E2BIG&&faults==prior_faults);
        release(&sa);
        /* A single oversized new extent also fails without holding pages. */
        assert(gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX)==E2BIG&&faults==prior_faults);
        assert(!sa.gpu_exports&&!held_exports&&!object.refs);
    }
    puts("title >1 GiB publication, cached accounting, profile and physical guard limits PASS");
}
/* Production async pin path discovers new attributes, preserves GPU rights,
 * and faults the retained owner VM with its credentials, without a thread. */
static void post_ioctl_mapping_checks(void) {
    struct sce_aspace sa={.mem=&sce_mem_service};TAILQ_INIT(&sa.mmap_attrs);
    struct sce_proc sp={&sa,7,1,0};struct vmspace vm={0};
    struct ucred cred={.identity=7};
    struct proc p={&vm,&sp};struct thread td={&p,&cred};
    struct sce_mmap_attr ring={.start=0x12000,.end=0x13000,
        .kind=SCE_MMAP_FLEXIBLE,.gpu_prot=0x10};
    TAILQ_INSERT_TAIL(&sa.mmap_attrs,&ring,link);
    cpu_protection=3;expected_map=&vm.vm_map;expected_cred=&cred;
    assert(!gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX));
    assert(held_exports==1);unsigned before=faults;
    /* The original ioctl has returned; a new GPU buffer and a CPU-only
     * allocation are mapped before the direct doorbell store. */
    struct sce_mmap_attr output={.start=0x13000,.end=0x14000,
        .kind=SCE_MMAP_FLEXIBLE,.gpu_prot=0x20};
    struct sce_mmap_attr cpu_only={.start=0x14000,.end=0x15000,
        .kind=SCE_MMAP_FLEXIBLE};
    TAILQ_INSERT_TAIL(&sa.mmap_attrs,&output,link);
    TAILQ_INSERT_TAIL(&sa.mmap_attrs,&cpu_only,link);
    assert(!gc_pin_vm(&sp,&vm,&cred,&sa.gpu_exports,0,UINT64_MAX));
    assert(held_exports==2&&faults==before+1);
    assert(sa.gpu_exports->va==output.start&&sa.gpu_exports->attr==0x23);
    assert(fault_protection==(VM_PROT_READ|VM_PROT_WRITE));
    assert(!gc_pin_vm(&sp,&vm,&cred,&sa.gpu_exports,0,UINT64_MAX));
    assert(held_exports==2&&faults==before+1); /* cached, no duplicate charge */
    release(&sa);expected_map=NULL;expected_cred=NULL;
    puts("async pin discovers post-ioctl GPU mappings in retained owner VM PASS");
}
int main(void) {
    struct sce_aspace sa={.mem=&sce_mem_service};TAILQ_INIT(&sa.mmap_attrs);
    struct sce_proc sp={&sa,7,1,0};struct vmspace vm={0};struct proc p={&vm,&sp};struct thread td={.td_proc=&p};
    struct sce_mmap_attr direct={.start=0x10000,.end=0x100000,.kind=SCE_MMAP_DIRECT};
    TAILQ_INSERT_TAIL(&sa.mmap_attrs,&direct,link);
    assert(!gc_pin(&td,&sa.gpu_exports,0x12000,0x14000));
    assert(held_exports==1&&object.refs==1&&faults==1&&removals==1);
    assert(fault_protection==3&&sa.gpu_exports->size==0x2000&&sa.gpu_exports->va==0x12000);
    assert(!gc_publish(&sp)&&wire_maps==2);
    assert(!gc_pin(&td,&sa.gpu_exports,0x12000,0x14000)&&faults==1);
    assert(!gc_publish(&sp)&&wire_maps==2); /* cached MAP, no refault or resend */
    assert(!gc_pin(&td,&sa.gpu_exports,0,UINT64_MAX)&&faults==1); /* no GPU rights => no heap export */
    release(&sa);
    /* Another context can exhaust the global budget before this context's
     * profile cap. Failed reservation returns its entire charge. */
    held_pages=vm_cnt.v_page_count/2-1;unsigned charge=held_pages,prior_faults=faults;
    assert(gc_pin(&td,&sa.gpu_exports,0x12000,0x14000)==E2BIG);
    assert(held_pages==charge&&faults==prior_faults&&!sa.gpu_exports&&!object.refs);
    held_pages=0;
    direct.kind=SCE_MMAP_FLEXIBLE;direct.end=0x13000;
    struct sce_mmap_attr flexible={.start=0x13000,.end=0x20000,.kind=SCE_MMAP_FLEXIBLE};
    TAILQ_INSERT_TAIL(&sa.mmap_attrs,&flexible,link);
    assert(!gc_pin(&td,&sa.gpu_exports,0x12000,0x15000)&&held_exports==2);
    assert(!gc_publish(&sp)&&wire_maps==5);release(&sa);
    flexible.start=0x14000;
    assert(gc_pin(&td,&sa.gpu_exports,0x12000,0x15000)==EFAULT);release(&sa);
    flexible.start=0x13000;cpu_protection=0;
    assert(gc_pin(&td,&sa.gpu_exports,0x12000,0x15000)==EACCES);release(&sa);
    /* Existing GPU-read surfaces keep their CPU-PROT_NONE contract. */
    direct.gpu_prot=0x10;
    assert(!gc_pin(&td,&sa.gpu_exports,0x12000,0x13000));
    assert(fault_protection==VM_PROT_READ);release(&sa);direct.gpu_prot=0;
    cpu_protection=3;fault_error=true;
    assert(gc_pin(&td,&sa.gpu_exports,0x12000,0x15000)==EFAULT);release(&sa);fault_error=false;
    direct.kind=SCE_MMAP_OTHER;
    assert(gc_pin(&td,&sa.gpu_exports,0x12000,0x13000)==EFAULT);release(&sa);
    direct.kind=SCE_MMAP_DIRECT;direct.end=0x10000ULL+(1536ULL<<20)+PAGE_SIZE;
    assert(gc_pin(&td,&sa.gpu_exports,direct.start,direct.end)==E2BIG);release(&sa);
    puts("bounded CPU direct/flexible pins, COW fault rights, MAP cache and failure ownership PASS");
    budget_checks();
    post_ioctl_mapping_checks();
}
