/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef LNC_KICK_LAUNCH_H
#define LNC_KICK_LAUNCH_H
#include <stddef.h>
#include <stdint.h>

/* READ PS4 11.00 ShellUI LncProxy::LaunchAppParamInit +0x33f0,
 * platform.dll.sprx LaunchAppParam metadata, and SystemService +0xc130.
 * The SDK's LncAppParam has different alignment; do not include it here.
 * Evidence and the development identity contract: docs/research/s28-launch.md.
 */
struct launch_param {
    uint32_t size;
    int32_t user_id;
    int32_t app_attr;
    int32_t enable_crash_report;
    uint64_t check_flag;
};
_Static_assert(sizeof(struct launch_param) == 24, "11.00 LNC IPC parameter size");
_Static_assert(offsetof(struct launch_param, user_id) == 4, "userId");
_Static_assert(offsetof(struct launch_param, app_attr) == 8, "appAttr");
_Static_assert(offsetof(struct launch_param, enable_crash_report) == 12, "enableCrashReport");
_Static_assert(offsetof(struct launch_param, check_flag) == 16, "checkFlag");
typedef int32_t (*launch_app_fn)(const char *, const char *const *,
    const struct launch_param *);
void kick_log(const char *, uint64_t);
#endif
