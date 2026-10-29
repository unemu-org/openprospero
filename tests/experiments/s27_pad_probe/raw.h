/* SPDX-License-Identifier: BSD-2-Clause */
#ifndef S27_RAW_H
#define S27_RAW_H
struct raw { long rc; unsigned char cf; };
struct raw raw3(long nr, long a, long b, long c);
#endif
