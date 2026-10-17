/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S03 console experiment E1 (op-5ry.7): the equeue exports of libkernel 11.00 and the raw events
 * the kernel returns, for what reading cannot settle.
 *   U1 sceKernelCreateEqueue(&eq, "s03"): the handle (READ: fd in the low 32 bits, namedobj id high)
 *   U2 AddUserEvent 7, AddUserEventEdge 8, Trigger both with udata; WaitEqueue twice
 *      READ: level event 7 comes back on the second wait, edge event 8 does not; udata = trigger's
 *   U3 AddTimerEvent(1, 1000 us) and AddHRTimerEvent(1, {0, 1 ms}) on the same id: filters, data
 *   U4 raw kevent, unknown filter -30 and filter -12, with room for an error event:
 *      where the errno goes (data, fflags or both; sceKernelGetEventError reads fflags)
 *   U5 raw kevent with filter -13 (EVFILT_EMPTY on FreeBSD 12+) on ident 0: Sony's meaning or EBADF
 *   U6 sceKernelDeleteEqueue
 * Expected output: tests/experiments/s03_equeue_user.expected (blank until run on the console).
 */
#include "s03_common.h"

typedef int (*s03_create)(ps4abi_u64 *eq, const char *name);
typedef int (*s03_ev2)(ps4abi_u64 eq, int id);
typedef int (*s03_trig)(ps4abi_u64 eq, int id, void *udata);
typedef int (*s03_wait)(ps4abi_u64 eq, struct s03_kev *ev, int num, int *out, ps4abi_u32 *timo);
typedef int (*s03_timer)(ps4abi_u64 eq, int id, ps4abi_u32 usec, void *udata);
typedef int (*s03_hrtimer)(ps4abi_u64 eq, int id, struct s03_ts *ts, void *udata);
typedef int (*s03_delete)(ps4abi_u64 eq);

void ps4abi_main(void)
{
    s03_create create = (s03_create)ps4abi_call("s03", "sceKernelCreateEqueue");
    s03_ev2 add_user = (s03_ev2)ps4abi_call("s03", "sceKernelAddUserEvent");
    s03_ev2 add_edge = (s03_ev2)ps4abi_call("s03", "sceKernelAddUserEventEdge");
    s03_trig trigger = (s03_trig)ps4abi_call("s03", "sceKernelTriggerUserEvent");
    s03_wait wait = (s03_wait)ps4abi_call("s03", "sceKernelWaitEqueue");
    s03_timer add_timer = (s03_timer)ps4abi_call("s03", "sceKernelAddTimerEvent");
    s03_hrtimer add_hr = (s03_hrtimer)ps4abi_call("s03", "sceKernelAddHRTimerEvent");
    s03_delete del = (s03_delete)ps4abi_call("s03", "sceKernelDeleteEqueue");
    struct s03_kev ev[8], ch;
    struct s03_ts hr;
    ps4abi_u64 eq = 0;
    ps4abi_u32 timo;
    int out, r, f;
    long n;

    if (!create || !add_user || !add_edge || !trigger || !wait || !add_timer || !add_hr || !del)
        return;
    r = create(&eq, "s03");
    ps4abi_record("equeue", "U1 create rc 0x%x handle 0x%lx", r, eq);
    if (r)
        return;

    r = add_user(eq, 7);
    ps4abi_record("equeue", "U2 add user 7 rc 0x%x", r);
    r = add_edge(eq, 8);
    ps4abi_record("equeue", "U2 add edge 8 rc 0x%x", r);
    r = trigger(eq, 7, (void *)0x1234);
    ps4abi_record("equeue", "U2 trigger 7 rc 0x%x", r);
    r = trigger(eq, 8, (void *)0x5678);
    ps4abi_record("equeue", "U2 trigger 8 rc 0x%x", r);
    out = -1;
    timo = 0;
    r = wait(eq, ev, 8, &out, &timo);
    ps4abi_record("equeue", "U2 wait 1 rc 0x%x out %d", r, out);
    s03_print("equeue", "U2 wait 1", ev, out);
    out = -1;
    r = wait(eq, ev, 8, &out, &timo);
    ps4abi_record("equeue", "U2 wait 2 rc 0x%x out %d", r, out);
    s03_print("equeue", "U2 wait 2", ev, out);

    r = add_timer(eq, 1, 1000, (void *)0x71);
    ps4abi_record("equeue", "U3 add timer rc 0x%x", r);
    hr.sec = 0;
    hr.nsec = 1000000;
    r = add_hr(eq, 1, &hr, (void *)0x72);
    ps4abi_record("equeue", "U3 add hrtimer rc 0x%x", r);
    out = -1;
    timo = 100000;
    r = wait(eq, ev, 8, &out, &timo);
    ps4abi_record("equeue", "U3 wait rc 0x%x out %d", r, out);
    s03_print("equeue", "U3 wait", ev, out);

    s03_set(&ch, 3, -30, 1, 0, 0, 0);
    n = s03_kevent((int)eq, &ch, 1, ev, 1, 0, &f);
    ps4abi_record("equeue", "U4 filter -30 rc %ld failed %d", n, f);
    if (!f)
        s03_print("equeue", "U4 filter -30", ev, n);
    s03_set(&ch, 3, -12, 1, 0, 0, 0);
    n = s03_kevent((int)eq, &ch, 1, ev, 1, 0, &f);
    ps4abi_record("equeue", "U4 filter -12 rc %ld failed %d", n, f);
    if (!f)
        s03_print("equeue", "U4 filter -12", ev, n);

    s03_set(&ch, 0, -13, 1, 0, 0, 0);
    n = s03_kevent((int)eq, &ch, 1, ev, 1, 0, &f);
    ps4abi_record("equeue", "U5 filter -13 ident 0 rc %ld failed %d", n, f);
    if (!f)
        s03_print("equeue", "U5 filter -13", ev, n);

    r = del(eq);
    ps4abi_record("equeue", "U6 delete rc 0x%x", r);
}
