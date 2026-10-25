#include <stdio.h>
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/sce/sce_vm_query.h>
#define M_ORBIS_GRAPHICS 0
#define M_ORBIS_GC 0
#define VM_PROT_DEFAULT 3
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
