/* Copyright (c) 2026 Mikołaj Mikołajczyk
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * S04 console experiment E7/b3 (op-5ry.8). Are a module's relocations applied by the kernel before
 * anything in user space runs its initialiser? Load a system module with the RAW load_prx (594),
 * which calls no DT_INIT (libkernel does that after 594 returns), then call one of its exports
 * that itself calls into libkernel (so it only works when its imports are bound). Print 608 before
 * and after a second 594 of the same path (ref_count), then unload twice with 595.
 *
 * ps4-abi table
 * call random sceRandomGetRandomNumber library=libSceRandom module=/system/common/lib/libSceRandom.sprx
 *
 * Expected output: tests/experiments/dynlib_loadstart.expected (blank until run on the console).
 */
#include "dynlib_common.h"

static void show(const char *when, int h)
{
    struct s04_info_ex ie;
    int f;
    s04_zero(&ie, sizeof ie);
    ie.size = sizeof ie;
    long rc = s04_sys4(608, h, 1, (long)&ie, 0, &f);
    ps4abi_record("load", "%s 608 rc %ld failed %d name %s refs %u init +0x%lx", when, rc, f, ie.name,
                  ie.ref_count, ie.init_proc ? ie.init_proc - ie.segments[0].addr : 0);
}

void ps4abi_main(void)
{
    const char *path = "/system/common/lib/libSceRandom.sprx";
    int h = -1, h2 = -1, f;
    long rc = s04_sys4(594, (long)path, 0, (long)&h, 0, &f);
    ps4abi_record("load", "594 rc %ld failed %d handle %d", rc, f, h);
    if (f)
        return;
    show("first", h);
    {
        void *fn = 0;
        rc = s04_sys4(591, h, (long)"sceRandomGetRandomNumber", (long)&fn, 0, &f);
        ps4abi_record("load", "591 sceRandomGetRandomNumber rc %ld failed %d found %d", rc, f, fn != 0);
        if (fn) {
            unsigned char buf[16];
            int r = ((int (*)(void *, ps4abi_size))fn)(buf, sizeof buf);
            ps4abi_record("load", "sceRandomGetRandomNumber before any DT_INIT rc 0x%08x", (unsigned)r);
        }
    }
    rc = s04_sys4(594, (long)path, 0, (long)&h2, 0, &f);
    ps4abi_record("load", "594 again rc %ld failed %d handle %d same %d", rc, f, h2, h2 == h);
    show("second", h);
    rc = s04_sys4(595, h, 0, 0, 0, &f);
    ps4abi_record("load", "595 rc %ld failed %d", rc, f);
    show("after one unload", h);
    rc = s04_sys4(595, h, 0, 0, 0, &f);
    ps4abi_record("load", "595 again rc %ld failed %d", rc, f);
}
