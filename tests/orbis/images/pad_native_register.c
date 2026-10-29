/* SPDX-License-Identifier: BSD-2-Clause
 * S24-only FreeBSD fasttrap registration. Sony processes have no FreeBSD
 * rtld AT_BASE: libdtrace's symbol resolver cannot register their pid probes.
 * Use the public fasttrap ioctl with already resolved, validated addresses.
 * No Sony bytes, ptrace writes, kernel module or input-value modification.
 */
#include "sce_test.h"

/* FreeBSD sys/cddl/.../sys/{dtrace,fasttrap}.h, amd64 native ABI. */
struct probe_spec {
    int pid, type;
    char function[192], module[64];
    u64 pc, size, noffs, offsets[1];
};
_Static_assert(sizeof(struct probe_spec) == 296, "native fasttrap ABI");

void *memset(void *p, int value, unsigned long size)
{
    volatile unsigned char *dst = p;
    for (unsigned long i = 0; i < size; i++) dst[i] = value;
    return p;
}

static int number(const char *s, u64 *out)
{
    unsigned base = 10, digits = 0;
    u64 n = 0;
    if (s[0] == '0' && s[1] == 'x') { base = 16; s += 2; }
    for (; *s; s++, digits++) {
        unsigned d = *s >= '0' && *s <= '9' ? *s - '0' :
            *s >= 'a' && *s <= 'f' ? *s - 'a' + 10 : 99;
        if (d >= base || n > (~(u64)0 - d) / base) return 0;
        n = n * base + d;
    }
    *out = n;
    return digits != 0;
}

/* Numeric errors identify a failed native syscall without exporting addresses,
 * process IDs or any bytes from the observed images. */
static void decimal(u64 n)
{
    char digits[20];
    unsigned count = 0;
    int failed;
    do { digits[19-count++] = '0' + n % 10; n /= 10; } while (n);
    sc6(NR_WRITE, 1, (i64)(digits+20-count), count, 0, 0, 0, &failed);
}

static int failure(const char *operation, i64 result, int failed, int status)
{
    out("pad-native-register failure operation "); out(operation);
    out(" errno "); decimal(failed ? (u64)result : 0);
    out(" result ");
    if (result < 0) { out("-"); decimal((u64)(-(result+1))+1); }
    else decimal((u64)result);
    out("\n");
    return status;
}

int main(u64 *initial)
{
    const char **args = (const char **)(initial + 1);
    struct probe_spec spec = {0};
    u64 target, address;
    unsigned i;
    int f;
    i64 fd, rc;
    if (initial[0] != 4 || !number(args[1], &target) || target < 2 ||
        target > 0x7fffffff || !number(args[2], &address) ||
        address < 4096 || address >= ((u64)1 << 47))
        return failure("arguments", 0, 0, 2);
    for (i = 0; args[3][i]; i++) {
        char c = args[3][i];
        if (i >= 40 || !((c >= 'a' && c <= 'z') || c == '-'))
            return failure("stage", 0, 0, 2);
        spec.function[i] = c;
    }
    if (!i) return failure("stage", 0, 0, 2);
    spec.pid = (int)target;
    spec.type = 3; /* DTFTP_OFFSETS, before the instruction executes */
    spec.pc = address;
    spec.size = spec.noffs = 1;
    spec.module[0]='s'; spec.module[1]='2'; spec.module[2]='7';
    spec.module[3]='-'; spec.module[4]='p'; spec.module[5]='a'; spec.module[6]='d';
    fd = sc6(5, (i64)"/dev/dtrace/fasttrap", 2, 0, 0, 0, 0, &f);
    if (f) return failure("open", fd, f, 1);
    rc = sc6(54, fd, 0x20006603, (i64)&spec, 0, 0, 0, &f);
    if (f || rc) return failure("ioctl", rc, f, 1);
    rc = sc6(6, fd, 0, 0, 0, 0, 0, &f);
    return f ? failure("close", rc, f, 1) : 0;
}
