/* S34 host tests, GPL-2.0-or-later. Build against the actual patched core. */
#include <assert.h>
#include <stdio.h>
#include "s34-core.h"
typedef struct Model { uint64_t dirty; bool protected, fault_queued, dma; } Model;
static void protect(void *opaque, uint64_t bits)
{
    Model *m = opaque;
    assert(bits == 1);
    m->protected = true;
    /* A guest store between protect and clear cannot finish its first-write
     * exit until the BQL/barrier is released. A software DMA store can OR now. */
    m->fault_queued = true;
    if (m->dma) { __atomic_fetch_or(&m->dirty, 1, __ATOMIC_RELEASE); }
}
static void finish_fault(Model *m)
{
    assert(m->protected && m->fault_queued);
    __atomic_fetch_or(&m->dirty, 1, __ATOMIC_RELEASE);
    m->protected = false;
    m->fault_queued = false;
}
int main(void)
{
    Model m = {.dirty = 1};
    assert(s34_take(&m.dirty, 1, protect, &m) == 1);
    assert(m.protected && m.dirty == 0);
    finish_fault(&m); /* next harvest must observe the racing store */
    assert(m.dirty == 1);
    assert(s34_take(&m.dirty, 1, protect, &m) == 1);
    m.dirty = 0; m.dma = true;
    assert(s34_take(&m.dirty, 1, protect, &m) == 1);
    finish_fault(&m); assert(m.dirty == 1);
    /* P1: same host bytes OR same file offsets at different GPAs reject. */
    assert(s34_overlap(0x1000, 0x4000, 0x2000, 0x1000));
    assert(!s34_overlap(0x1000, 0x1000, 0x2000, 0x1000));
    assert(s34_overlap(UINT64_MAX - 1, 4, 0, 1));
    /* P2: ordinary log_stop must leave privately clean pages protected. */
    assert(!s34_write_allowed(true, false));
    assert(s34_write_allowed(true, true));
    assert(s34_write_allowed(false, false));
    /* Ordinary clear may re-protect a dirty page; fault re-dirties both logs.
     * A region re-add is rejected by the tracker before any future proof. */
    puts("S34 protect/clear race, DMA, alias and arbiter core tests passed");
}
