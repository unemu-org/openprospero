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
struct object { unsigned refs; };
struct page { unsigned holds; uint64_t pa; };
typedef struct object *vm_object_t;
typedef struct page *vm_page_t;
typedef uint64_t vm_offset_t, vm_ooffset_t;
typedef unsigned vm_prot_t;
struct vm_map { void *pmap; };
typedef struct vm_map *vm_map_t;
/* STRUCTURE */
struct sce_mmap_attr {
    TAILQ_ENTRY(sce_mmap_attr) link;
    uint64_t start, end;
    enum { SCE_MMAP_OTHER, SCE_MMAP_DIRECT, SCE_MMAP_FLEXIBLE, SCE_MMAP_RESERVATION, SCE_MMAP_POOL } kind;
    unsigned gpu_prot;
    bool committed;
};
struct sce_aspace { TAILQ_HEAD(, sce_mmap_attr) mmap_attrs; struct gc_export *gpu_exports; };
struct sce_proc { struct sce_aspace *aspace; uint32_t gpu_context; uint64_t gpu_epoch; };
struct vmspace { struct vm_map vm_map; };
struct proc { struct vmspace *p_vmspace; struct sce_proc *state; };
struct thread { struct proc *td_proc; };
static struct sce_proc *sce_proc_get(struct proc *p) { return p->state; }
#define M_GC_EXEC 0
#define M_WAITOK 0
#define M_ZERO 0
#define PAGE_SIZE 4096
#define GC_MAX_PAGES 262144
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
static unsigned held_exports, faults, removals, wire_maps;
static unsigned cpu_protection = 3, fault_protection;
static bool fault_error;
static struct object object;
static struct page pages[16];
static struct vm_map kernel;
static vm_map_t kernel_map = &kernel;
static void vm_object_reference(vm_object_t o) { o->refs++; }
static void vm_object_deallocate(vm_object_t o) { assert(o->refs);o->refs--; }
static void vm_page_unhold_pages(vm_page_t *p, unsigned n) {
    for (unsigned i=0;i<n;i++) { assert(p[i]->holds);p[i]->holds--; }
}
static int gc_object(vm_map_t map, uint64_t va, uint64_t *end, bool write,
    vm_object_t *out, vm_ooffset_t *offset, uint32_t *cpu) {
    (void)map;(void)end;(void)write;
    *out=&object;vm_object_reference(*out);*offset=va;*cpu=cpu_protection;return 0;
}
static int vm_map_find(vm_map_t map, vm_object_t o, uint64_t offset,
    uint64_t *alias, uint64_t size, int a, int b, unsigned prot, unsigned max, int c) {
    (void)map;(void)o;(void)size;(void)a;(void)b;(void)max;(void)c;
    *alias=offset;fault_protection=prot;return 0;
}
static int vm_fault_quick_hold_pages(vm_map_t map, uint64_t alias, uint64_t size,
    unsigned prot, vm_page_t *out, unsigned n) {
    (void)map;(void)prot;assert(size==n*PAGE_SIZE);faults++;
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
#define atomic_add_int(p,n) (*(p)+=(n))
#define atomic_subtract_int(p,n) (*(p)-=(n))
#define malloc(n,t,f) calloc(1,n)
#define free(p,t) free(p)
/* PIN */
struct opgpu_header { uint32_t magic; uint16_t version,type; uint32_t len,seq; };
struct opgpu_transfer { void *frame; size_t size; uint64_t epoch; uint32_t ctx,count; };
static int opgpu_transfer(struct opgpu_transfer *x) {
    /* All physical spans must be within the requested surface, never the heap. */
    assert(x->size==52 && x->count<=OPGPU_MAP_BATCH);
    for(unsigned i=0;i<x->count;i++) {
        const unsigned char *body=(const unsigned char *)x->frame+i*x->size;
        uint64_t va,size,offset;uint32_t attr;
        memcpy(&va,body+20,8);memcpy(&size,body+28,8);
        memcpy(&attr,body+36,4);memcpy(&offset,body+44,8);
        assert(va>=0x12000&&va+size<=0x15000&&size==PAGE_SIZE);
        assert((attr&0x10)&&!(attr&0x20)&&offset==pages[(va/PAGE_SIZE)%16].pa);
        wire_maps++;
    }
    return 0;
}
/* PUBLISH */
static void release(struct sce_aspace *sa) {
    gc_unpin(sa->gpu_exports);sa->gpu_exports=NULL;
    assert(!held_exports&&!object.refs);
    for(unsigned i=0;i<16;i++)assert(!pages[i].holds);
}
int main(void) {
    struct sce_aspace sa={0};TAILQ_INIT(&sa.mmap_attrs);
    struct sce_proc sp={&sa,7,1};struct vmspace vm={0};struct proc p={&vm,&sp};struct thread td={&p};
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
    direct.kind=SCE_MMAP_DIRECT;direct.end=0x10000ULL+((uint64_t)GC_MAX_PAGES+1)*PAGE_SIZE;
    assert(gc_pin(&td,&sa.gpu_exports,direct.start,direct.end)==E2BIG);release(&sa);
    puts("bounded CPU direct/flexible pins, COW fault rights, MAP cache and failure ownership PASS");
}
