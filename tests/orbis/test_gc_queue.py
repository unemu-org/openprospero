"""Production gc_queue.c and gc_queue.h on the host: Gnm compute-queue ioctls (S35 batch 10)."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from test_metadbg import KERNEL_WARNINGS

REPO = Path(__file__).resolve().parents[2]

SHIM = r'''
#include <assert.h>
#include <errno.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define _KERNEL 1
typedef unsigned long u_long;
typedef unsigned int u_int;
typedef struct vm_object *vm_object_t;
#include <compat/orbis/dev/gc/graphics.h>
#include <compat/orbis/dev/gc/gc_queue.h>
struct vm_object { int id; };
struct vm_map_entry {
 uint64_t start, end, offset; unsigned eflags;
 union { vm_object_t vm_object; } object;
};
typedef struct vm_map_entry *vm_map_entry_t;
struct vm_map { int locked; };
typedef struct vm_map *vm_map_t;
struct vmspace { struct vm_map vm_map; };
struct proc { struct vmspace *p_vmspace; };
struct thread { struct proc *td_proc; };
struct sce_proc { uint32_t gpu_context; u_int gpu_retired; uint64_t gpu_epoch; unsigned refs, controls; };
#define MAP_ENTRY_GUARD 0x1
#define MAP_ENTRY_IS_SUB_MAP 0x2
#define atomic_thread_fence_rel() __atomic_thread_fence(__ATOMIC_RELEASE)
static u_int atomic_load_acq_int(volatile u_int *p) { return *p; }

#define PAGE_VA 0x200000000ULL
#define OTHER_VA 0x200004000ULL
#define RING 0x300000000ULL
#define RPTR 0x300100000ULL
static struct vm_object ram = {1}, other = {2};
static struct vm_map_entry entries[2] = {
 {PAGE_VA, PAGE_VA + ORBIS_GPU_PAGE, 0, 0, {&ram}},
 {OTHER_VA, OTHER_VA + ORBIS_GPU_PAGE, 0, 0, {&other}},
};
static uint32_t page[ORBIS_GPU_PAGE / 4];
static struct sce_proc state;
static struct vmspace space;
static struct proc process = {&space};
static struct thread thread = {&process};
static int graphics_locked = 1, attached = 1, context_error, send_error, range_error, store_error;
static unsigned sends, traces, ranges, contexts, kicks, watches;
static bool runtime_queue[ORBIS_GC_QUEUES];
static int kick_error;
static void refcount_acquire(unsigned *n) { (*n)++; }
static void sce_proc_release(struct sce_proc *sp) { assert(sp->refs); sp->refs--; }
void orbis_gpu_control_begin(struct sce_proc *sp) { assert(!sp->controls); sp->controls++; }
void orbis_gpu_control_end(struct sce_proc *sp) { assert(sp->controls == 1); sp->controls--; }
void orbis_gc_queue_watch(struct sce_proc *sp, unsigned id, uint64_t doorbell) {
 assert(id >= 1 && id <= ORBIS_GC_QUEUES); bool add = doorbell != 0;
 assert(sp == &state); if(add) watches++; else { assert(watches); watches--; }
}
int orbis_gc_forward(struct thread *td, const struct orbis_gc_ib *ibs, unsigned count, unsigned queue) {
 assert(td == &thread && graphics_locked && ibs == NULL && count == 0 && queue == 0);
 kicks++; return kick_error;
}
static int suword32(volatile void *, int32_t);
int orbis_gc_kick(struct thread *td, unsigned id, uint32_t wptr, uint64_t va) {
 assert(id >= 1 && id <= ORBIS_GC_QUEUES && wptr < 1024);
 int error = orbis_gc_forward(td, NULL, 0, 0);
 if (!error && suword32((void *)(uintptr_t)va, wptr)) error = EFAULT;
 return error;
}
static uint16_t sent_type;
static uint32_t sent_ctx;
static uint64_t sent_epoch;
static unsigned char sent_body[64];
static size_t sent_size;
static struct { uint64_t va, size; int prot; } range_calls[8];

static struct sce_proc *sce_proc_get(struct proc *p) { assert(p == &process); return &state; }
static void vm_map_lock_read(vm_map_t m) { assert(!m->locked); m->locked = 1; }
static void vm_map_unlock_read(vm_map_t m) { assert(m->locked); m->locked = 0; }
static bool vm_map_lookup_entry(vm_map_t m, uint64_t va, vm_map_entry_t *e) {
 assert(m->locked);
 for (unsigned i = 0; i < 2; i++)
  if (entries[i].start <= va && va < entries[i].end) { *e = &entries[i]; return true; }
 return false;
}
static int suword32(volatile void *base, int32_t word) {
 uint64_t va = (uint64_t)(uintptr_t)base;
 assert(graphics_locked && (va & 3) == 0);
 if (store_error || va < PAGE_VA || va >= PAGE_VA + ORBIS_GPU_PAGE) return -1;
 page[(va - PAGE_VA) / 4] = (uint32_t)word;
 return 0;
}
void orbis_graphics_enter(void) { assert(!graphics_locked); graphics_locked = 1; }
void orbis_graphics_leave(void) { assert(graphics_locked); graphics_locked = 0; }
void orbis_graphics_trace(enum orbis_graphics_kind k, const char *p, uint64_t c, uint64_t *w) {
 (void)k; (void)p; (void)c; (void)w; traces++;
}
int orbis_graphics_range(struct thread *td, uint64_t va, uint64_t size, int prot, bool ib) {
 assert(td == &thread && graphics_locked && ib);
 if (ranges < 8) {
  range_calls[ranges].va = va; range_calls[ranges].size = size; range_calls[ranges].prot = prot;
 }
 ranges++;
 return range_error;
}
bool orbis_gpu_attached(void) { return attached; }
int orbis_gpu_context(struct thread *td) {
 assert(td == &thread && graphics_locked);
 contexts++;
 if (context_error) return context_error;
 if (state.gpu_context == 0) { state.gpu_context = 7; state.gpu_epoch = 3; }
 return 0;
}
int orbis_gpu_send_owned(struct sce_proc *sp, uint64_t epoch, uint32_t ctx, uint16_t type,
    const void *body, size_t size, uint64_t submit, void (*receive)(void *, const void *, size_t),
    void *arg) {
 assert(sp == &state && !graphics_locked && submit == 0 && receive == NULL && arg == NULL);
 assert(size <= sizeof(sent_body));
 sends++; sent_type = type; sent_ctx = ctx; sent_epoch = epoch; sent_size = size;
 memcpy(sent_body, body, size);
 if (!send_error) {
  uint32_t id; memcpy(&id, (const char *)body + 4, 4);
  assert(id >= 1 && id <= ORBIS_GC_QUEUES);
  if(type == 0x32) { assert(!runtime_queue[id-1]); runtime_queue[id-1] = true; }
  else { assert(type == 0x34 && runtime_queue[id-1]); runtime_queue[id-1] = false; }
 }
 return send_error;
}
'''

MAIN = r'''
static uint32_t u32(size_t at) { uint32_t v; memcpy(&v, sent_body + at, 4); return v; }
static uint64_t u64(size_t at) { uint64_t v; memcpy(&v, sent_body + at, 8); return v; }
static struct orbis_gc_map_queue valid(unsigned me, unsigned pipe, unsigned queue) {
 return (struct orbis_gc_map_queue){me, pipe, queue, 1 + queue + 8 * ((me - 1) * 4 + pipe),
  RING, RPTR, PAGE_VA, 10, 0xdeadbeef};
}
static int call(struct orbis_graphics_file *f, u_long c, void *d) {
 int e = orbis_gc_queue_ioctl(f, c, d, &thread);
 assert(graphics_locked && !space.vm_map.locked);
 return e;
}

int main(void) {
 struct orbis_graphics_file file = {0};
 struct orbis_gc_map_queue m;
 struct orbis_gc_unmap_queue u;
 struct orbis_gc_ding_dong d;
 unsigned id;
 file.ram = &ram;

 /* Identity: Gnm's global pipe split and virtual queue id (1..56). */
 assert(orbis_gc_queue_id(1, 0, 0, &id) == 0 && id == 1);
 assert(orbis_gc_queue_id(1, 3, 7, &id) == 0 && id == 32);
 assert(orbis_gc_queue_id(2, 2, 7, &id) == 0 && id == ORBIS_GC_QUEUES);
 assert(orbis_gc_queue_id(2, 3, 0, &id) == EINVAL);
 assert(orbis_gc_queue_id(0, 0, 0, &id) == EINVAL);
 assert(orbis_gc_queue_id(3, 0, 0, &id) == EINVAL);
 assert(orbis_gc_queue_id(1, 4, 0, &id) == EINVAL);
 assert(orbis_gc_queue_id(1, 0, 8, &id) == EINVAL);
 assert(orbis_gc_queue_doorbell(PAGE_VA, 56) == PAGE_VA + 220);

 /* Argument checks: every field, priority only for the priority form. */
 m = valid(2, 1, 3);
 assert(orbis_gc_queue_map_check(&m, false, &id) == 0 && id == 1 + 3 + 8 * 5);
 assert(orbis_gc_queue_map_check(&m, true, &id) == EINVAL);
 m.priority = 1; assert(orbis_gc_queue_map_check(&m, true, &id) == 0);
#define BAD(field, value) do { m = valid(1, 2, 4); m.field = value; \
  assert(orbis_gc_queue_map_check(&m, false, &id) == EINVAL); } while (0)
 BAD(vqid, 1); BAD(vqid, 0); BAD(ring, RING + 0x80); BAD(ring, 0);
 BAD(ring_log2, 1); BAD(ring_log2, 23); BAD(ring, (1ULL << 40) - 0x100);
 BAD(rptr, RPTR + 2); BAD(rptr, 0); BAD(rptr, RING + 0x40); BAD(rptr, RING + 4092);
 BAD(doorbell, 0); BAD(doorbell, PAGE_VA + 2); BAD(me, 3); BAD(queue, 8);
 m = valid(1, 2, 4); m.rptr = RING + 4096; assert(orbis_gc_queue_map_check(&m, false, &id) == 0);

 /* Map announces the queue with the protocol identity and zeroes its word. */
 memset(page, 0xff, sizeof(page));
 m = valid(1, 2, 4);
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == 0);
 id = 1 + 4 + 8 * 2;
 assert(contexts == 1 && sends == 1 && sent_type == 0x32 && sent_size == 48);
 assert(sent_ctx == 7 && sent_epoch == 3);
 assert(u32(0) == 7 && u32(4) == id && u32(8) == 2 && u32(12) == 4);
 assert(u32(16) == 0 && "0xc030810d priority is stack garbage");
 assert(u32(20) == 12 && u64(24) == RING && u64(32) == RPTR);
 assert(u64(40) == PAGE_VA + 4 * (id - 1));
 assert(page[id - 1] == 0 && page[id] == 0xffffffff);
 assert(ranges == 3 && traces == 1);
 assert(range_calls[0].va == PAGE_VA + 4 * (id - 1) && range_calls[0].size == 4 && range_calls[0].prot == 0x20);
 assert(range_calls[1].va == RING && range_calls[1].size == 4096 && range_calls[1].prot == 0x10);
 assert(range_calls[2].va == RPTR && range_calls[2].size == 4 && range_calls[2].prot == 0x20);
 assert(file.queue[id - 1].state == ORBIS_GC_QUEUE_MAPPED && file.queue[id - 1].dwords == 1024);
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == EBUSY && sends == 1);

 /* Compute-only doorbell must enqueue a kick without a graphics IB. */
 unsigned prior_kicks = kicks;
 d = (struct orbis_gc_ding_dong){1, 2, 4, 17};
 assert(call(&file, ORBIS_GC_DING_DONG, &d) == 0 && page[id - 1] == 17 && sends == 1);
 assert(kicks == prior_kicks + 1 && watches == 1 && state.refs == 1);
 d.offset = 1024; assert(call(&file, ORBIS_GC_DING_DONG, &d) == EINVAL && page[id - 1] == 17);
 d = (struct orbis_gc_ding_dong){1, 2, 5, 1}; assert(call(&file, ORBIS_GC_DING_DONG, &d) == EINVAL);
 d = (struct orbis_gc_ding_dong){2, 3, 0, 1}; assert(call(&file, ORBIS_GC_DING_DONG, &d) == EINVAL);
 kick_error = EAGAIN; d = (struct orbis_gc_ding_dong){1, 2, 4, 19};
 assert(call(&file, ORBIS_GC_DING_DONG, &d) == EAGAIN && page[id - 1] == 17);
 kick_error = 0;
 store_error = 1; d = (struct orbis_gc_ding_dong){1, 2, 4, 3};
 assert(call(&file, ORBIS_GC_DING_DONG, &d) == EFAULT); store_error = 0;

 /* Unmap tells the same context and epoch, then frees the identity. */
 u = (struct orbis_gc_unmap_queue){1, 2, 4};
 assert(call(&file, ORBIS_GC_UNMAP_QUEUE, &u) == 0);
 assert(sends == 2 && sent_type == 0x34 && sent_size == 8 && u32(0) == 7 && u32(4) == id);
 assert(file.queue[id - 1].state == ORBIS_GC_QUEUE_FREE && traces == 2);
 assert(call(&file, ORBIS_GC_UNMAP_QUEUE, &u) == EINVAL && sends == 2);
 assert(call(&file, ORBIS_GC_DING_DONG, &d) == EINVAL);

 /* The priority form forwards its priority. */
 m = valid(2, 0, 0); m.priority = 1;
 assert(call(&file, ORBIS_GC_MAP_QUEUE_PRIORITY, &m) == 0 && sent_type == 0x32);
 assert(u32(4) == 33 && u32(8) == 4 && u32(12) == 0 && u32(16) == 1);
 m.priority = 2; m.queue = 1; m.vqid = 34;
 assert(call(&file, ORBIS_GC_MAP_QUEUE_PRIORITY, &m) == EINVAL);

 /* A queue of an earlier runtime epoch died with it: no message, freed. */
 state.gpu_epoch = 4;
 memset(runtime_queue, 0, sizeof(runtime_queue));
 u = (struct orbis_gc_unmap_queue){2, 0, 0};
 sends = 0; assert(call(&file, ORBIS_GC_UNMAP_QUEUE, &u) == 0 && sends == 0);
 assert(file.queue[32].state == ORBIS_GC_QUEUE_FREE);

 /* A refused QUEUE_MAP or context leaves no identity behind. */
 m = valid(1, 0, 1); send_error = EINVAL;
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == EINVAL && sends == 1);
 assert(file.queue[1].state == ORBIS_GC_QUEUE_FREE); send_error = 0;
 context_error = ENXIO; assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == ENXIO); context_error = 0;
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == 0 && sends == 2);
 range_error = EACCES; m = valid(1, 0, 2);
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == EACCES && file.queue[2].state == ORBIS_GC_QUEUE_FREE);
 range_error = 0;

 /* The doorbell must be a word of this file's own page. */
 m = valid(1, 1, 0); m.doorbell = OTHER_VA;
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == EINVAL);
 entries[0].offset = ORBIS_GPU_PAGE - 16; m.doorbell = PAGE_VA;
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == EINVAL && "word past the page"); entries[0].offset = 0;
 m.doorbell = 0x100000000ULL; assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == EINVAL);
 entries[0].eflags = MAP_ENTRY_GUARD; m.doorbell = PAGE_VA;
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == EINVAL); entries[0].eflags = 0;

 /* Last close unmaps all queues, including a blocked runtime snapshot.
  * Reopening the file may immediately map the same context/identity. */
 unsigned refs_before = state.refs;
 assert(refs_before == 1 && runtime_queue[1]);
 orbis_gc_queue_destroy(&file);
 assert(state.refs == 0 && watches == 0 && !runtime_queue[1]);
 for (unsigned i = 0; i < ORBIS_GC_QUEUES; i++) assert(!runtime_queue[i]);
 struct orbis_graphics_file reopened = {.ram = &ram};
 m = valid(1, 0, 1);
 assert(call(&reopened, ORBIS_GC_MAP_QUEUE, &m) == 0 && runtime_queue[1]);
 orbis_gc_queue_destroy(&reopened);
 assert(!runtime_queue[1] && !state.refs && !watches);
 /* Exit already destroys the runtime context. An inherited descriptor's
  * later close must use its held image and send no stale QUEUE_UNMAP. */
 assert(call(&reopened, ORBIS_GC_MAP_QUEUE, &m) == 0);
 state.gpu_retired = 1; state.gpu_context = 0;
 memset(runtime_queue, 0, sizeof(runtime_queue));
 unsigned before_close = sends;
 orbis_gc_queue_destroy(&reopened);
 assert(sends == before_close && !state.refs && !watches);
 state.gpu_retired = 0;

 /* Without a runtime the identity is still admitted; nothing is sent. */
 attached = 0; sends = 0; m = valid(1, 1, 0);
 assert(call(&file, ORBIS_GC_MAP_QUEUE, &m) == 0 && sends == 0 && file.queue[8].ctx == 0);
 u = (struct orbis_gc_unmap_queue){1, 1, 0};
 assert(call(&file, ORBIS_GC_UNMAP_QUEUE, &u) == 0 && sends == 0);
 assert(call(&file, 0xc0088101UL, &u) == ENOTTY);
 puts("gc compute queues host PASS");
 return 0;
}
'''


def program():
    text = (REPO / 'kernel/sys/compat/orbis/dev/gc/gc_queue.c').read_text()
    text = re.sub(r'^#include .*\n', '', text, flags=re.M)
    return SHIM + text + MAIN


class GraphicsComputeQueues(unittest.TestCase):
    def test_production_map_unmap_and_doorbell(self):
        with tempfile.TemporaryDirectory(prefix='orbis-gcqueue-') as directory:
            src, exe = Path(directory, 'test.c'), Path(directory, 'test')
            src.write_text(program())
            compiled = subprocess.run([os.environ.get('CC') or shutil.which('clang'), '-O1', '-g',
                *KERNEL_WARNINGS, '-Wno-missing-prototypes', '-Wno-unused-function',
                '-fsanitize=address,undefined', '-I', str(REPO / 'kernel/sys'), str(src), '-o', str(exe)],
                capture_output=True, text=True)
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=20)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('gc compute queues host PASS', result.stdout)


if __name__ == '__main__':
    unittest.main()
