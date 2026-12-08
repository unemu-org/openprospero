#include <stdio.h>
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/sce/sce_vm_query.h>
#define M_ORBIS_GRAPHICS 0
#define M_ORBIS_GC 0
bool orbis_gc_pinned(void) { return false; }
static bool gc_attached;
static unsigned gc_forward_calls, gc_forward_count, gc_forward_queue;
static uint64_t gc_forward_token;
static int gc_forward_error;
static struct orbis_gc_ib gc_forward_ibs[ORBIS_GPU_IB_MAX];
static int gc_record_forward(const struct orbis_gc_ib *ibs, unsigned count, uint64_t token) {
 assert(count<=ORBIS_GPU_IB_MAX);gc_forward_calls++;gc_forward_count=count;gc_forward_token=token;
 memcpy(gc_forward_ibs,ibs,count*sizeof(*ibs));return gc_forward_error;
}
int orbis_gc_forward(struct thread *td, const struct orbis_gc_ib *ibs, unsigned count, unsigned queue) {
 (void)td;gc_forward_queue=queue;return gc_record_forward(ibs,count,0);
}
#define VM_PROT_DEFAULT 3
#define VM_PROT_READ 1
#define VM_PROT_EXECUTE 4
#define MAP_ENTRY_GUARD 0x10000
#define SX_SYSINIT(n,l,s)
#define ERESTART 85
static int graphics_lock_error, graphics_lock_waits;
static int sx_xlock_sig(struct sx *s) {
 graphics_lock_waits++;
 if(graphics_lock_error) { assert(s->locked); return graphics_lock_error; }
 sx_xlock(s); return 0;
}
#define IOC_IN 0x80000000UL
#define IOC_DIRMASK 0xe0000000UL
#define IOCPARM_LEN(c) (((c)>>16)&0x1fff)
#define SDT_PROVIDER_DECLARE(p)
#define SDT_PROBE_DEFINE4(p,m,f,n,a,b,c,d)
static unsigned observations;
#define SDT_PROBE4(p,m,f,n,a,b,c,d) do { (void)(a);(void)(b);(void)(c);(void)(d);observations++; } while(0)
struct orbis_virtual_query_args { const void *addr; int flags; void *info; size_t size; };
struct graphics_fd { void *data; void (*destroy)(void *); };
static struct graphics_fd descriptors[8];
static unsigned current_fd;
static int fail_priv;
static int devfs_set_cdevpriv(void *data, void (*destroy)(void *)) {
 if(fail_priv) return ENOMEM;
 assert(!descriptors[current_fd].data);
 descriptors[current_fd]=(struct graphics_fd){data,destroy};return 0;
}
static int devfs_get_cdevpriv(void **data) {
 *data=descriptors[current_fd].data;return *data?0:ENOENT;
}
static u_int atomic_load_acq_int(u_int *p) { return *p; }
static void atomic_add_acq_int(u_int *p,u_int n) { *p+=n; }
static void atomic_subtract_rel_int(u_int *p,u_int n) { assert(*p>=n);*p-=n; }

int orbis_gc_forward_flip(struct thread *td, const struct orbis_gc_ib *ib, unsigned n, unsigned queue, uint64_t t) {
 (void)td;gc_forward_queue=queue;return gc_record_forward(ib,n,t);
}
int orbis_dce_live_open(struct orbis_graphics_file *f,struct thread *t,unsigned n) {(void)f;(void)t;(void)n;return 0;}
int orbis_dce_unregister(struct orbis_graphics_port *p,unsigned i) {(void)p;(void)i;return 0;}
void orbis_dce_live_close(struct orbis_graphics_port *p) {(void)p;}
static unsigned gc_queue_destroys;
void orbis_gc_queue_destroy(struct orbis_graphics_file *f) {(void)f;gc_queue_destroys++;}
void orbis_dce_destroy(struct orbis_graphics_file *f) {(void)f;}
void orbis_dce_status(struct orbis_graphics_port *p,uint8_t *s) {(void)p;(void)s;}
void orbis_dce_vblank_status(struct orbis_graphics_port *p,uint8_t *s) {(void)p;(void)s;}
int orbis_dce_register(struct orbis_graphics_port *p,struct thread *t,const struct orbis_dce_buffer *b) {(void)p;(void)t;(void)b;return 0;}
int orbis_dce_flip(struct orbis_graphics_port *p,struct thread *t,const struct orbis_dce_flip *f) {(void)p;(void)t;(void)f;return ENXIO;}

bool orbis_gpu_attached(void) {return gc_attached;}
/* gc_queue.c is covered by test_gc_queue.py; boot only routes the commands. */
static unsigned gc_queue_calls;
int orbis_gc_queue_ioctl(struct orbis_graphics_file *f,u_long c,void *d,struct thread *t) {
 (void)f;(void)c;(void)d;(void)t;gc_queue_calls++;return EINVAL;
}

int orbis_dce_access(struct orbis_graphics_port *p,struct thread *t) {(void)p;(void)t;return 0;}

int orbis_gc_service_load(void) {return 0;}
void orbis_gc_service_unload(void) {}
int orbis_dce_bind(struct orbis_graphics_port *p,struct thread *td,uint64_t base) {
 int error=orbis_graphics_range(td,base,16*8,0x30,false);
 if(!error){p->labels=true;p->label_base=base;}return error;
}
