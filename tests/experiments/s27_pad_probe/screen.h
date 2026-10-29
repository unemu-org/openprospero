/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef S27_SCREEN_H
#define S27_SCREEN_H
int screen_open(void);
int screen_show(const char *phase, const char *action, const char *detail);
#endif
