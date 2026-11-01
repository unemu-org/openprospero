/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef S28_MENU_H
#define S28_MENU_H
#include <stdint.h>

void menu_log(const char *event, int value);
enum { SERVICE_LINES = 17, SERVICE_LINE_SIZE = 96 };
void services_run(void);
unsigned services_count(void);
const char *services_line(unsigned index);
int screen_open(void);
int screen_show(unsigned highlight, unsigned selected, const char *error);
#endif
