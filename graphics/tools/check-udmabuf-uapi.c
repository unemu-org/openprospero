/* SPDX-License-Identifier: BSD-2-Clause */
/* Compile on Linux: cc -std=c11 -fsyntax-only graphics/tools/check-udmabuf-uapi.c */
#include <stddef.h>
#include <linux/udmabuf.h>

_Static_assert(sizeof(struct udmabuf_create) == 24, "Rust Create size");
_Static_assert(offsetof(struct udmabuf_create, memfd) == 0, "Rust memfd offset");
_Static_assert(offsetof(struct udmabuf_create, flags) == 4, "Rust flags offset");
_Static_assert(offsetof(struct udmabuf_create, offset) == 8, "Rust offset offset");
_Static_assert(offsetof(struct udmabuf_create, size) == 16, "Rust size offset");
_Static_assert(UDMABUF_FLAGS_CLOEXEC == 1, "Rust CLOEXEC flag");
#if defined(__x86_64__) || defined(__aarch64__)
_Static_assert(UDMABUF_CREATE == 0x40187542UL, "Rust CREATE ioctl");
#endif
