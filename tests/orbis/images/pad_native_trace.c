/* SPDX-License-Identifier: BSD-2-Clause
 * Authored scalar fixtures for the optional S24 pid observer, no Sony code.
 * Pipe bytes bracket execution: arm before edges, stop observation before exit.
 */
#include "sce_test.h"
unsigned fixture_mode;
unsigned char fixture_suspended;
extern void fixture_callback(void);
extern void fixture_public(void *, int);
extern void fixture_gates(void *, void *);
extern void fixture_dispatch(void *, unsigned);
extern void fixture_managed(void *, void *, void *, unsigned, unsigned);
extern void fixture_page(void *, void *, void *, unsigned);

static unsigned char state[120], context[384], info[28], page[112], latch[56];
static void word(void *p, unsigned offset, unsigned value)
{ *(unsigned *)((unsigned char *)p + offset) = value; }
static void pointer(void *p, unsigned offset, u64 value)
{ *(u64 *)((unsigned char *)p + offset) = value; }

int main(void)
{
    unsigned char go;
    unsigned system_buttons, buttons;
    int f;
    struct { i64 seconds, nanoseconds; } delay = {0, 100000000};
    out("pad-native-fixture-ready\n");
    if (sc6(3, 0, (i64)&go, 1, 0, 0, 0, &f) != 1 || f) return 1;
    i64 fd = sc6(5, (i64)"/dev/hid", 0, 0, 0, 0, 0, &f);
    if (f) return 1;
    struct { unsigned selector, level; } privilege = {3, 1};
    if (sc6(54, fd, 0x80084809, (i64)&privilege, 0, 0, 0, &f) != 1 || !f) return 1;
    privilege.selector = 1;
    if (sc6(54, fd, 0x80084809, (i64)&privilege, 0, 0, 0, &f) != 1 || !f) return 1;
    privilege.selector = 3; privilege.level = 256;
    if (sc6(54, fd, 0x80084809, (i64)&privilege, 0, 0, 0, &f) != 22 || !f) return 1;
    sc6(6, fd, 0, 0, 0, 0, 0, &f);
    word(context, 0x10, 1); word(context, 0x14, 1);
    word(context, 0x20, 1); word(context, 0x24, 1);
    pointer(context, 0x148, (u64)fixture_callback);
    word(info, 12, 1); info[16] = 1;
    word(latch, 0x18, 24); pointer(page, 0x50, (u64)latch);
    state[0x4c] = 1;
    for (unsigned phase=0; phase<5; phase++) {
        buttons = phase==1 || phase>=3 ? 0x10000 : 0;
        system_buttons = phase==1 || phase==3 ? 1 : 0;
        /* Same PS with dedicated HardwareType3 must fail the page equality. */
        word(info, 12, phase<2 ? 3 : 1);
        word(context, 0x10, phase==4 ? 0 : 1);
        word(state, 0, buttons); pointer(state, 0x50, 1000*(phase+1));
        for (unsigned repeat=0; repeat<3; repeat++) {
            fixture_public(state, 0);
            fixture_gates(context, state);
            if (!repeat && (phase>=1 && phase<=3)) fixture_dispatch(context, phase!=2);
            fixture_managed(info, &system_buttons, &buttons, 0, 0);
            fixture_page(page, info, &system_buttons, 0);
            sc6(240, (i64)&delay, 0, 0, 0, 0, 0, &f);
        }
    }
    out("pad-native-fixture-pass\n");
    if (sc6(3, 0, (i64)&go, 1, 0, 0, 0, &f) != 1 || f) return 1;
    return 0;
}
