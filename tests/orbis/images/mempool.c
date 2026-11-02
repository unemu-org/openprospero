/* op-gf6.8: Orbis memory calls, raw: 653 blockpool_open, the pool's expand
 * and statistics ioctls, its mmap reserve, 654 commit, 655 decommit, the GPU
 * bits of 74 mprotect and 379 mtypeprotect. Arguments as the libkernel 11.00
 * wrappers pass them (READ); measured and assumed results:
 * docs/research/t1-memory.md. No Sony code. CPU protection is observed
 * through the native kern.proc.vmmap snapshot (mmap_probe.h). */
#include "mmap_probe.h"
#include "dmem_select.h"

#define BLOCK 0x10000UL
#define EXPAND 0xc020a801UL
#define STATS 0x4010a802UL
#define DMEM_RELEASE 0x80108002UL

struct expand { u64 len, start, end; unsigned flags, pad; };
struct stats { int avail_flushed, avail_cached, alloc_flushed, alloc_cached; };

static i64 ioctl(i64 fd, u64 cmd, void *p, int *f)
{
    return sc6(54, fd, cmd, (i64)p, 0, 0, 0, f);
}

static int stats_are(i64 fd, int avail, int alloc)
{
    int f;
    struct stats st = {-1, -1, -1, -1};
    ioctl(fd, STATS, &st, &f);
    return !f && st.avail_flushed == avail && st.avail_cached == 0 &&
           st.alloc_flushed == alloc && st.alloc_cached == 0;
}

static i64 commit(u64 va, u64 len, int type, int prot, int *f)
{
    return sc6(654, va, len, type, prot, 0, 0, f);
}

static i64 decommit(u64 va, u64 len, int *f)
{
    return sc6(655, va, len, 0, 0, 0, 0, f);
}

static int all_bytes(u64 va, u64 len, unsigned char value)
{
    for (u64 i = 0; i < len; i += 0x1000)
        if (((volatile unsigned char *)va)[i] != value)
            return 0;
    return 1;
}

static void fill(u64 va, u64 len, unsigned char value)
{
    for (u64 i = 0; i < len; i += 0x1000)
        ((volatile unsigned char *)va)[i] = value;
}

static void gpu_bits(void)
{
    int f, ok;
    i64 r, a = mm(0, PAGE16, 3, MAP_ANON, &f);
    if (f) { check(0, "74 GPU bits: anonymous page maps"); return; }
    ((volatile char *)a)[0] = 0x35;
    sc6(NR_MPROTECT, a, PAGE16, 0x10, 0, 0, 0, &f);
    ok = !f && mapping(a, PAGE16, 0, 0, 0);
    sc6(NR_MPROTECT, a, PAGE16, 0x13, 0, 0, 0, &f);
    ok = ok && !f && mapping(a, PAGE16, 3, 0, 0) && ((volatile char *)a)[0] == 0x35;
    check(ok, "74 GPU_READ alone leaves no CPU access; 0x13 restores CPU RW and contents");
    sc6(NR_MPROTECT, a, PAGE16, 0x31, 0, 0, 0, &f);
    check(!f && mapping(a, PAGE16, 1, 0, 0), "74 GPU_RW with CPU read: kinfo r--");
    r = sc6(NR_MPROTECT, a, PAGE16, 0x43, 0, 0, 0, &f);
    check(f && r == EINVAL && mapping(a, PAGE16, 1, 0, 0),
          "74 unknown protection bit 0x40: EINVAL, protection unchanged");

    r = sc6(379, a, PAGE16, 3, 0x33, 0, 0, &f);
    check(!f && r == 0 && mapping(a, PAGE16, 3, 0, 0) &&
          ((volatile char *)a)[0] == 0x35,
          "379 mtypeprotect type 3 with 0x33: CPU RW, contents kept (provisional)");
    r = sc6(379, a, PAGE16, 11, 3, 0, 0, &f);
    ok = f && r == EINVAL;
    r = sc6(379, a, PAGE16, 0, 0x43, 0, 0, &f);
    ok = ok && f && r == EINVAL && mapping(a, PAGE16, 3, 0, 0);
    check(ok, "379 rejects type 11 and protection bit 0x40 with EINVAL");
    unmap(a, PAGE16);
}

int main(long *ap)
{
    int f, ok;
    i64 fd, fd2, dmem, r, va, other;
    struct expand e;
    (void)ap;

    struct dmem_selection selected;
    dmem = dmem_select(&selected, &f);
    if (f) return 1;
    const u64 capacity = selected.capacity;

    gpu_bits();

    r = sc6(653, 1, 0, 0, 0, 0, 0, &f);
    check(f && r == EINVAL, "653 blockpool_open refuses flags 1 (ASSUMED)");
    fd = sc6(653, 0, 0, 0, 0, 0, 0, &f);
    check(!f && fd >= 0, "653 blockpool_open(0) returns a descriptor");
    if (f) return 1;
    check(stats_are(fd, 0, 0), "blockpool statistics start empty");
    r = ioctl(fd, 0x2000a87f, &e, &f);
    check(f && r == 25, "unknown blockpool ioctl returns ENOTTY");

    e = (struct expand){PAGE16, 0, capacity, 0, 0};
    r = ioctl(fd, EXPAND, &e, &f);
    check(f && r == EINVAL, "blockpool expand refuses a length that is not whole 64 KiB blocks");
    e = (struct expand){16 * BLOCK, 0, capacity, 20 << 24, 0x5a5a5a5a};
    ioctl(fd, EXPAND, &e, &f);
    check(!f && (e.start & ((1UL << 20) - 1)) == 0 && e.start < capacity && e.pad == 0,
          "blockpool expand takes 1 MiB of direct memory at 1 MiB alignment");
    if (f) return 1;
    fd2 = sc6(653, 0, 0, 0, 0, 0, 0, &f);
    check(!f && fd2 != fd && stats_are(fd2, 16, 0),
          "a second 653 descriptor sees the same process pool: 16 available blocks");

    r = sc6(NR_MMAP, 0, BLOCK, 3, 1, dmem, e.start, &f);
    ok = f && r == EINVAL;
    struct { u64 start, len; } rel = {e.start, BLOCK};
    r = ioctl(dmem, DMEM_RELEASE, &rel, &f);
    ok = ok && f && r == EINVAL;
    check(ok, "pool direct memory can be neither mapped nor released through the selected direct device");

    /* sceKernelMemoryPoolReserve: mmap(addr, len, 0x33, flags | SHARED | ALIGNED, fd, 0). */
    va = sc6(NR_MMAP, 0, 32 * BLOCK, 0x33, 1 | (16 << 24), fd, 0, &f);
    check(!f && (va & (BLOCK - 1)) == 0 && mapping(va, 32 * BLOCK, 0, 0, 0),
          "blockpool reserve maps 2 MiB with no CPU access");
    if (f) return 1;
    r = sc6(NR_MMAP, 0, PAGE16, 0x33, 1, fd, 0, &f);
    check(f && r == EINVAL, "blockpool reserve refuses a length that is not whole 64 KiB blocks");

    r = sc6(NR_MPROTECT, va, BLOCK, 3, 0, 0, 0, &f);
    ok = f && r == 13; /* EACCES */
    r = sc6(379, va, BLOCK, 0, 0x33, 0, 0, &f);
    ok = ok && f && r == 13;
    check(ok && mapping(va, 32 * BLOCK, 0, 0, 0) && stats_are(fd, 16, 0),
          "74 and 379 on an uncommitted pool block: EACCES, no CPU access, statistics unchanged (ASSUMED)");

    r = commit(va, 4 * BLOCK, 0, 0x33, &f);
    ok = !f && r == 0 && mapping(va, 4 * BLOCK, 3, 0, 0) && all_bytes(va, 4 * BLOCK, 0);
    if (ok) { fill(va, 4 * BLOCK, 0x77); ok = all_bytes(va, 4 * BLOCK, 0x77); }
    check(ok && stats_are(fd, 12, 4),
          "654 commit of 4 blocks with 0x33: CPU RW zero pages, statistics 12 available 4 allocated");
    r = commit(va, BLOCK, 0, 3, &f);
    check(f && r == EINVAL, "654 commit of a committed block: EINVAL (ASSUMED)");
    r = sc6(NR_MPROTECT, va, 4 * BLOCK, 0x11, 0, 0, 0, &f);
    ok = !f && mapping(va, 4 * BLOCK, 1, 0, 0);
    r = sc6(NR_MPROTECT, va, 4 * BLOCK, 3, 0, 0, 0, &f);
    ok = ok && !f && mapping(va, 4 * BLOCK, 3, 0, 0);
    r = sc6(NR_MPROTECT, va, 5 * BLOCK, 3, 0, 0, 0, &f);
    ok = ok && f && r == 13 && mapping(va + 4 * BLOCK, BLOCK, 0, 0, 0) && stats_are(fd, 12, 4);
    check(ok, "74 on committed pool blocks works; a range reaching an uncommitted block fails EACCES");
    r = commit(va + 4 * BLOCK, 16 * BLOCK, 0, 3, &f);
    check(f && r == ENOMEM && stats_are(fd, 12, 4) && mapping(va + 4 * BLOCK, BLOCK, 0, 0, 0),
          "654 commit past the expanded total: ENOMEM, nothing committed");
    r = commit(va + PAGE16, BLOCK, 0, 3, &f);
    ok = f && r == EINVAL;
    r = commit(va + 4 * BLOCK, BLOCK, 11, 3, &f);
    ok = ok && f && r == EINVAL;
    r = commit(va + 4 * BLOCK, BLOCK, 0, 0x43, &f);
    ok = ok && f && r == EINVAL;
    other = mm(0, BLOCK, 3, MAP_ANON | (16 << 24), &f);
    if (!f) {
        r = commit(other, BLOCK, 0, 3, &f);
        ok = ok && f && r == EINVAL;
        unmap(other, BLOCK);
    }
    check(ok, "654 refuses unaligned blocks, type 11, protection 0x40 and memory outside a reservation");

    r = decommit(va, 2 * BLOCK, &f);
    check(!f && r == 0 && mapping(va, 2 * BLOCK, 0, 0, 0) &&
          mapping(va + 2 * BLOCK, 2 * BLOCK, 3, 0, 0) && stats_are(fd, 14, 2),
          "655 decommit of 2 blocks: no CPU access there, the rest stays, statistics 14/2");
    r = commit(va, 2 * BLOCK, 3, 0x13, &f);
    check(!f && all_bytes(va, 2 * BLOCK, 0) && all_bytes(va + 2 * BLOCK, 2 * BLOCK, 0x77),
          "recommitted blocks read zeros; blocks that stayed keep their bytes");
    r = decommit(va, 32 * BLOCK, &f);
    check(!f && mapping(va, 32 * BLOCK, 0, 0, 0) && stats_are(fd, 16, 0),
          "655 over the whole reservation decommits only what was committed");
    r = decommit(va + 32 * BLOCK, BLOCK, &f);
    check(f && r == EINVAL, "655 outside a reservation: EINVAL");

    commit(va + 8 * BLOCK, 8 * BLOCK, 0, 3, &f);
    ok = !f && stats_are(fd, 8, 8);
    unmap(va, 32 * BLOCK);
    check(ok && stats_are(fd, 16, 0), "munmap of a reservation returns its committed blocks");
    return fails;
}
