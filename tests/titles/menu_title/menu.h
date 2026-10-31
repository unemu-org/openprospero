/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef S28_MENU_H
#define S28_MENU_H
#include <stdint.h>

void menu_log(const char *event, int value);
int screen_open(void);
int screen_show(unsigned highlight, unsigned selected, const char *error);
#endif
