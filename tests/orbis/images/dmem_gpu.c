/* op-mol.66: private libkernel_sys dmem mmap inputs, reproduced with raw
 * syscalls. READ inputs / ASSUMED compatibility, no Sony implementation.
 * VirtualQuery (572) is not implemented; CPU permissions use native kinfo.
 * run.py checks read/write fault modes in separate processes. */
#include "mmap_probe.h"
#include "dmem_select.h"

#define BASE 0xffc000000UL
#define LENGTH 0x1000000UL
#define EXACT_FLAGS 0x15800011
#define PRIVATE_MODE 0x800000
#define ALLOC 0xc0288001UL
#define RELEASE 0x80108002UL
#define AVAILABLE 0xc0208016UL

struct allocation { u64 start, end, len, align; unsigned type, pad; };
struct available { u64 start, end, align, size; };
struct release { u64 start, len; };

static i64 ioctl(i64 fd, u64 cmd, void *arg, int *f)
{
    return sc6(54, fd, cmd, (i64)arg, 0, 0, 0, f);
}

static i64 direct(i64 fd, u64 addr, u64 token, int flags, int prot, int *f)
{
    return sc6(NR_MMAP, addr, LENGTH, prot, flags, fd, token, f);
}

int main(long *ap)
{
    int f, ok, failed;
    i64 fd, other, r, alias;
    struct dmem_selection selected;
    struct allocation a;
    struct available av;
    struct release rel;
    struct map_info info;
    char **argv = (char **)(ap + 1);

    fd = dmem_select(&selected, &f);
    if (f) return 1;
    const u64 capacity = selected.capacity;
    a = (struct allocation){0, capacity, LENGTH, 0x200000, 10, 0};
    av = (struct available){0, capacity, 0, 0};
    ioctl(fd, ALLOC, &a, &f);
    if (f) return 2;
    if (ap[0] > 1) {
        r = direct(fd, BASE, a.start, EXACT_FLAGS, 0x30, &f);
        if (f || r != BASE) return 3;
        if (argv[1][0] == 'r') {
            out("dmem-gpu: CPU read probe armed\n");
            return *(volatile unsigned char *)BASE;
        }
        out("dmem-gpu: CPU write probe armed\n");
        *(volatile unsigned char *)BASE = 0x55;
        return 0; /* run.py must reject this instead of a signal */
    }
    check((a.start & 0x1fffff) == 0 && a.pad == 0,
          "private GPU dmem allocates 16 MiB type 10 at 2 MiB alignment");

    r = mm(BASE, LENGTH, 3, MAP_FIXED | MAP_ANON, &f);
    if (f || r != BASE) return 4;
    *(volatile unsigned char *)BASE = 0x5a;
    r = mm(BASE, LENGTH, 0x30, MAP_FIXED | MAP_ANON | PRIVATE_MODE, &f);
    ok = f && r == EINVAL && mapping(BASE, LENGTH, 3, 0, 0) &&
         *(volatile unsigned char *)BASE == 0x5a;
    check(ok, "private mode on anonymous FIXED mapping returns EINVAL and preserves old bytes");

    other = sc6(5, (i64)"/dev/zero", 2, 0, 0, 0, 0, &f);
    if (f) return 5;
    r = direct(other, BASE, 0, EXACT_FLAGS, 0x30, &f);
    check(f && r == EINVAL && mapping(BASE, LENGTH, 3, 0, 0) &&
          *(volatile unsigned char *)BASE == 0x5a,
          "private mode on non-dmem device returns EINVAL before FIXED replacement");
    sc6(6, other, 0, 0, 0, 0, 0, &f);
    other = sc6(5, (i64)"/tmp/dmem-gpu-map", 0x602, 0600, 0, 0, 0, &f);
    if (f) return 6;
    sc6(480, other, LENGTH, 0, 0, 0, 0, &f);
    if (f) return 7;
    r = direct(other, BASE, 0, EXACT_FLAGS, 0x30, &f);
    check(f && r == EINVAL && mapping(BASE, LENGTH, 3, 0, 0) &&
          *(volatile unsigned char *)BASE == 0x5a,
          "private mode on regular file returns EINVAL before FIXED replacement");
    sc6(6, other, 0, 0, 0, 0, 0, &f);
    sc6(10, (i64)"/tmp/dmem-gpu-map", 0, 0, 0, 0, 0, &f);
    other = sc6(653, 0, 0, 0, 0, 0, 0, &f);
    if (f) return 8;
    r = direct(other, BASE, 0, EXACT_FLAGS, 0x30, &f);
    check(f && r == EINVAL && mapping(BASE, LENGTH, 3, 0, 0),
          "private mode on blockpool fd returns EINVAL before FIXED replacement");
    sc6(6, other, 0, 0, 0, 0, 0, &f);

    r = direct(fd, BASE, a.start, (64U << 24) | 0x800011, 0x30, &f);
    check(f && r == EINVAL && mapping(BASE, LENGTH, 3, 0, 0),
          "private dmem mapping rejects alignment exponent 64 and preserves old mapping");
    r = direct(fd, BASE, a.start, EXACT_FLAGS | 0x80, 0x30, &f);
    check(f && (r == ENOMEM || r == 17) && mapping(BASE, LENGTH, 3, 0, 0) &&
          *(volatile unsigned char *)BASE == 0x5a,
          "private dmem NO_OVERWRITE keeps occupied fixed mapping and contents");
    r = direct(fd, BASE, a.start, EXACT_FLAGS, 0x30, &f);
    check(!f && r == BASE && mapping(BASE, LENGTH, 0, 0, 0),
          "exact private flags 0x15800011 and prot 0x30 replace fixed range with CPU PROT_NONE");
    if (f) return 9;
    ioctl(fd, AVAILABLE, &av, &f);
    check(!f && av.size == capacity - LENGTH,
          "GPU-only private mapping keeps direct allocation charged");
    alias = direct(fd, 0, a.start, EXACT_FLAGS & ~MAP_FIXED, 3, &f);
    check(!f && !(alias & 0x1fffff) && mapping(alias, LENGTH, 3, 0, 0),
          "non-fixed private dmem placement honors alignment exponent 21");
    if (f) return 10;
    *(volatile unsigned char *)alias = 0x79;
    unmap(alias, LENGTH);
    unmap(BASE, LENGTH);
    av = (struct available){0, capacity, 0, 0};
    ioctl(fd, AVAILABLE, &av, &f);
    check(!f && av.size == capacity - LENGTH && !map_info(BASE, 1, &info),
          "private GPU unmap removes VA but keeps direct allocation charged");
    rel = (struct release){a.start, LENGTH};
    ioctl(fd, RELEASE, &rel, &f);
    failed = f;
    av = (struct available){0, capacity, 0, 0};
    ioctl(fd, AVAILABLE, &av, &f);
    check(!failed && !f && av.size == capacity,
          "private GPU unmap then release restores full direct capacity");
    ioctl(fd, ALLOC, &a, &f);
    if (f) return 11;
    r = direct(fd, BASE, a.start, EXACT_FLAGS, 0x30, &f);
    if (f || r != BASE) return 12;
    rel.start = a.start;
    ioctl(fd, RELEASE, &rel, &f);
    failed = f;
    av = (struct available){0, capacity, 0, 0};
    ioctl(fd, AVAILABLE, &av, &f);
    check(!failed && !f && av.size == capacity && !map_info(BASE, 1, &info),
          "release of live private GPU mapping revokes alias and restores capacity");
    return fails;
}
