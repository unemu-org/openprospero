/* SPDX-License-Identifier: BSD-2-Clause
 * An ordinary foreground title with bounded service queries, no kit runtime.
 */
#include "menu.h"
#include <orbis/Pad.h>
#include <orbis/SystemService.h>
#include <orbis/UserService.h>
#include <orbis/libkernel.h>
#include <stdint.h>

enum { ATTEMPTS = 5, RETRY_TICKS = 60 };

/* Avoid stdio, allocation and any formatting path into the SDK libc. */
void menu_log(const char *event, int value)
{
    static const char hex[] = "0123456789abcdef";
    char line[128] = "S28MENU ";
    unsigned at = 8;
    for (unsigned i = 0; i < 96 && event[i]; ++i) line[at++] = event[i];
    line[at++] = ' ';
    line[at++] = '0';
    line[at++] = 'x';
    for (unsigned i = 0; i < 8; ++i)
        line[at++] = hex[((uint32_t)value >> (28 - 4 * i)) & 15];
    line[at++] = '\n';
    line[at] = '\0';
    sceKernelDebugOutText(0, line);
}

int main(void)
{
    menu_log("main entered", 0);
    int rc = sceSystemServiceHideSplashScreen();
    menu_log("hide splash", rc);
    int video_ready = 0, pad = -1, user_ready = 0, pad_ready = 0;
    unsigned video_tries = 0, pad_tries = 0, tick = 0;
    unsigned highlight = 0, selected = 0;
    uint32_t previous = 0;
    int was_connected = -1, read_error = 0, flip_error = 0;
    const char *pad_error = "PAD OPEN PENDING";
    const char *video_error = "VIDEOOUT OPEN PENDING";

    /* The title intentionally lives until Shell closes it. Work and waits per
     * iteration are bounded; failed setup stops after five spaced attempts. */
    for (;;) {
        if (!tick && !video_ready && video_tries < ATTEMPTS) {
            ++video_tries;
            menu_log("VideoOut attempt", (int)video_tries);
            rc = screen_open();
            menu_log("VideoOut setup", rc);
            video_ready = rc == 0;
            video_error = video_ready ? 0 : "VIDEOOUT SETUP FAILED";
            if (video_tries == ATTEMPTS && !video_ready)
                menu_log("VideoOut retries exhausted", rc);
        }
        if (!tick && pad < 0 && pad_tries < ATTEMPTS) {
            ++pad_tries;
            menu_log("pad attempt", (int)pad_tries);
            if (!user_ready) {
                OrbisUserServiceInitializeParams params = { ORBIS_KERNEL_PRIO_FIFO_NORMAL };
                rc = sceUserServiceInitialize(&params);
                menu_log("UserService initialize", rc);
                user_ready = rc == 0;
            }
            if (!pad_ready) {
                rc = scePadInit();
                menu_log("pad initialize", rc);
                pad_ready = rc == 0;
            }
            if (user_ready && pad_ready) {
                int32_t user = ORBIS_USER_SERVICE_USER_ID_INVALID;
                rc = sceUserServiceGetInitialUser(&user);
                menu_log("initial user result", rc);
                if (rc == 0 && user != ORBIS_USER_SERVICE_USER_ID_INVALID) {
                    pad = scePadOpen(user, ORBIS_PAD_PORT_TYPE_STANDARD, 0, 0);
                    menu_log(pad >= 0 ? "pad opened" : "pad open failed", pad);
                }
            }
            pad_error = pad >= 0 ? 0 : "PAD OPEN FAILED";
            if (pad_tries == ATTEMPTS && pad < 0)
                menu_log("pad retries exhausted", (int)pad_tries);
        }
        if (pad >= 0) {
            OrbisPadData data = {0};
            rc = scePadReadState(pad, &data);
            if (rc < 0) {
                if (!read_error) menu_log("pad read failed", rc);
                read_error = 1;
                pad_error = "PAD READ FAILED";
                previous = 0;
            } else {
                if (read_error) menu_log("pad read recovered", 0);
                read_error = 0;
                int connected = data.connected != 0;
                if (connected != was_connected)
                    menu_log("pad connected", connected);
                was_connected = connected;
                pad_error = connected ? 0 : "PAD DISCONNECTED";
                uint32_t buttons = connected ? data.buttons : 0;
                uint32_t pressed = buttons & ~previous;
                if (buttons != previous) {
                    menu_log("buttons pressed", (int)pressed);
                    menu_log("buttons released", (int)(previous & ~buttons));
                }
                if ((pressed & ORBIS_PAD_BUTTON_UP) && !(pressed & ORBIS_PAD_BUTTON_DOWN))
                    highlight = (highlight + 2) % 3;
                if ((pressed & ORBIS_PAD_BUTTON_DOWN) && !(pressed & ORBIS_PAD_BUTTON_UP))
                    highlight = (highlight + 1) % 3;
                if (pressed & (ORBIS_PAD_BUTTON_UP | ORBIS_PAD_BUTTON_DOWN))
                    menu_log("highlight", (int)highlight + 1);
                if (pressed & ORBIS_PAD_BUTTON_CROSS) {
                    selected = highlight + 1;
                    menu_log("selected", (int)selected);
                    if (selected == 2) services_run();
                }
                previous = buttons;
            }
        }
        if (video_ready) {
            rc = screen_show(highlight, selected, video_error ? video_error : pad_error);
            if (rc < 0) {
                if (!flip_error) menu_log("frame failed", rc);
                flip_error = 1;
                video_error = "VIDEOOUT FLIP FAILED";
            } else if (flip_error) {
                menu_log("frame recovered", 0);
                flip_error = 0;
                video_error = 0;
            }
        }
        tick = (tick + 1) % RETRY_TICKS;
        sceKernelUsleep(16667);
    }
}
