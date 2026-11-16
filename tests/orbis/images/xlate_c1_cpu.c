/* SPDX-License-Identifier: BSD-2-Clause
 * Our orbsdk entry. Measured payloads and records share the static assembly.
 */
#include "xlate_c1_protocol.h"
#if C1_WORKLOAD == C1_CONTENTION
/* Same opaque libkernel handles as xlate_lk_thr.c; no host libc ABI. */
typedef void *Pthread;
typedef void *PthreadAttr;
typedef void *Barrier;
typedef void *BarrierAttr;
extern int scePthreadCreate(Pthread *, const PthreadAttr *, void *(*)(void *), void *, const char *);
extern int scePthreadJoin(Pthread, void **);
extern int scePthreadBarrierInit(Barrier *, const BarrierAttr *, unsigned, const char *);
extern int scePthreadBarrierWait(Barrier *);
extern int scePthreadBarrierDestroy(Barrier *);
static Barrier barrier;
extern int xlate_c1_run(unsigned long thread_id);
int xlate_c1_barrier(void)
{
    int status = scePthreadBarrierWait(&barrier);
    return status == 0 || status == -1 ? 0 : 3;
}
static void *worker(void *id)
{
    return (void *)(unsigned long)xlate_c1_run((unsigned long)id);
}
int main(void)
{
    Pthread threads[2];
    void *status[2];
    if (scePthreadBarrierInit(&barrier, 0, 2, "c1-cold-chains")) return 3;
    /* Creation failure must terminate the process: the peer may await barrier. */
    for (unsigned long i = 0; i < 2; ++i)
        if (scePthreadCreate(&threads[i], 0, worker, (void *)i, "c1-chain")) return 3;
    for (int i = 0; i < 2; ++i)
        if (scePthreadJoin(threads[i], &status[i])) return 3;
    if (scePthreadBarrierDestroy(&barrier)) return 3;
    return (unsigned long)status[0] || (unsigned long)status[1];
}
#else
extern int xlate_c1_run(void);
int main(void)
{
    return xlate_c1_run();
}
#endif
