/* SPDX-License-Identifier: BSD-2-Clause
 * Offline probe control-flow checks; no real syscalls or console connection.
 */
#include <assert.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define T2_NAMEDOBJ_LIMIT_TEST
static long raw6(long, long, long, long, long, long, long, int *);
#include "../t2_namedobj_limit.c"

static struct owned scratch[LIMIT];
static unsigned types[3 * LIMIT + 65];
static unsigned max_length, capacity, phase, next_id, live, index_in_phase;
static unsigned length_attempts, last_length, unmaps, delete_attempts;
static int calibrating = 1, fail_cleanup;

static long raw6(long nr, long a, long b, long c, long d, long e, long f, int *cf)
{
    *cf = 0;
    assert(!f);
    switch (nr) {
    case 477:
        assert(!a && b == MAP_SIZE && c == 3 && d == 0x1002 && e == -1);
        return (long)scratch;
    case 73:
        assert(a == (long)scratch && b == MAP_SIZE && !c && !d && !e && !live);
        unmaps++;
        return 0;
    case 557: {
        const char *name = (const char *)a;
        unsigned length = (unsigned)strlen(name);
        assert(!d && !e);
        if (calibrating) {
            length_attempts++;
            assert(length == ++last_length && length <= 64 && !live && c == 0x101);
            for (unsigned i = 0; i < length; i++) assert(name[i] == 'n');
            assert(b == (long)scratch[0].content);
            if (length > max_length) { *cf = 1; return 63; }
        } else {
            const char *alphabet = "0123456789abcdefghijklmnopqrstuvwxyz";
            unsigned decoded = 0, prefix = length == 6 ? 2 : 0;
            assert(length && length <= max_length && phase < 3);
            if (prefix) assert(name[0] == 'n' && name[1] == "mcx"[phase]);
            for (unsigned i = prefix; i < length; i++) {
                const char *digit = strchr(alphabet, name[i]);
                assert(digit);
                decoded = decoded * 36 + (unsigned)(digit - alphabet);
            }
            assert(decoded == index_in_phase);
            assert(b == (long)scratch[index_in_phase].content);
            assert(c == (long)(phase == 0 ? 0x101 : phase == 1 ? 0x102 : 0x101 + (index_in_phase & 1)));
            if (live == capacity) { *cf = 1; return 35; } /* retail EAGAIN */
            index_in_phase++;
        }
        assert(next_id + 1 < sizeof(types) / sizeof(types[0]));
        types[++next_id] = (unsigned)c;
        live++;
        return next_id;
    }
    case 558:
        assert(!c && !d && !e && a > 0 && (unsigned long)a <= next_id);
        assert(types[a] == (unsigned)b && live);
        delete_attempts++;
        if (fail_cleanup) { *cf = 1; return 22; }
        types[a] = 0;
        live--;
        return 0;
    default:
        abort(); /* Reject every syscall outside the probe's declared scope. */
    }
}

void ps4abi_record(const char *tag, const char *fmt, ...)
{
    va_list ap;
    assert(!strcmp(tag, "namedobj_limit"));
    assert(!strstr(fmt, "%s") && !strstr(fmt, "%p") && !strstr(fmt, "%x"));
    printf("sce.%s ", tag);
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    putchar('\n');
    if (strstr(fmt, "stage name_length")) calibrating = 0;
    if (strstr(fmt, "cleanup_created")) {
        assert(!live);
        phase++;
        index_in_phase = 0;
    }
}

int main(int argc, char **argv)
{
    assert(argc == 4);
    max_length = (unsigned)strtoul(argv[1], NULL, 10);
    capacity = (unsigned)strtoul(argv[2], NULL, 10);
    fail_cleanup = atoi(argv[3]);
    ps4abi_main();
    if (fail_cleanup) {
        assert(live == 1 && length_attempts == 1 && delete_attempts == 2 && !unmaps && !phase);
    } else {
        assert(!live && length_attempts == 64 && unmaps == 1);
        assert(phase == (max_length ? 3U : 0U));
    }
    return 0;
}
