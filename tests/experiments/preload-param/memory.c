/* SPDX-License-Identifier: BSD-2-Clause
 * Compiler support for struct copies/zeroing, independent of any provider.
 */
#include "ps4abi.h"
void *memcpy(void *to, const void *from, ps4abi_size n)
{
    unsigned char *d = to;
    const unsigned char *s = from;
    for (ps4abi_size i = 0; i < n; i++) d[i] = s[i];
    return to;
}
void *memset(void *to, int value, ps4abi_size n)
{
    unsigned char *d = to;
    for (ps4abi_size i = 0; i < n; i++) d[i] = (unsigned char)value;
    return to;
}
