/* exp-loader (F1, OpenProspero side): run a console payload the way the
 * console's payload loader (GoldHEN BinLoader, TCP 9090) does, so that the
 * same payload bytes can be compared on both sides (op-5ry.1).
 *
 * The payload is embedded unchanged (exp_payload.S). It is either the
 * linked ELF that ps4-abi-console-run sends (`ps4-abi run`), whose PT_LOAD
 * segments are placed at base + p_vaddr, or a flat image placed at base.
 * Memory comes from mmap (477) as RW, the bytes are copied, and the whole
 * image gets the union of its segments' protections through mprotect (74);
 * a flat image gets R+X. Then the entry is called as a function and exp-loader exits 0 when
 * it returns.
 *
 * ⚠ ASSUMED, NOT MEASURED: the register state at the payload's entry. The
 * ps4-abi-console-run sources and docs do not document what BinLoader puts
 * in the registers; its payloads use none (abi-core/runtime/ps4abi.c: the
 * entry realigns the stack, calls the runtime and returns). exp-loader calls
 * the entry like a C function `void entry(void)` with rdi = rsi = 0 and the
 * stack 16-byte aligned at the call. A payload that reads an argument
 * register sees 0 here; on the console it sees whatever BinLoader passes.
 *
 * exp-loader's own lines go through mdbg_service (601) WITHOUT the <118>
 * priority, like GoldHEN's own lines on the console, so the run's klog cut
 * (lines with <118>run., <118>sce., <118>stamp ) leaves them out.
 */
#include "sce_test.h"

#define ET_HDR_PHOFF 0x20
#define PT_LOAD 1
#define PF_X 1
#define PF_W 2
#define PF_R 4
#define MAP_SIZE_ALIGN 0x4000UL

extern const unsigned char payload_start[], payload_end[];

typedef struct {
    unsigned int p_type, p_flags;
    u64 p_offset, p_vaddr, p_paddr, p_filesz, p_memsz, p_align;
} phdr_t;

static void say(const char *s)
{
    int f;
    klog(s, &f);
}

static char hexd(unsigned v) { return (char)(v < 10 ? '0' + v : 'a' + v - 10); }

static void say_hex(const char *what, u64 v)
{
    char line[96];
    u64 i = 0, n;
    int shift;
    for (n = 0; what[n] && i < 60; n++)
        line[i++] = what[n];
    line[i++] = '0';
    line[i++] = 'x';
    for (shift = 60; shift >= 0; shift -= 4)
        line[i++] = hexd((unsigned)(v >> shift) & 0xf);
    line[i++] = '\n';
    line[i] = 0;
    say(line);
}

static u64 round_up(u64 v) { return (v + MAP_SIZE_ALIGN - 1) & ~(MAP_SIZE_ALIGN - 1); }

static void copy(unsigned char *d, const unsigned char *s, u64 n)
{
    while (n--)
        *d++ = *s++;
}

static void fail(const char *why)
{
    say(why);
    sys_exit(1);
}

static void call_entry(u64 entry)
{
    /* rdi = rsi = 0; the C call keeps rsp 16-aligned at the call. */
    __asm__ volatile("xor %%edi, %%edi\n\txor %%esi, %%esi\n\tcall *%0"
                     :
                     : "r"(entry)
                     : "rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11",
                       "memory", "cc");
}

int main(void)
{
    const unsigned char *img = payload_start;
    u64 size = (u64)(payload_end - payload_start), lo = ~0UL, hi = 0, span, entry;
    const phdr_t *ph;
    unsigned short phnum, i;
    unsigned char *base;
    int f;
    i64 r;
    int elf = size >= 64 && img[0] == 0x7f && img[1] == 'E' && img[2] == 'L' && img[3] == 'F';

    say_hex("exp-loader: payload bytes ", size);
    if (elf) {
        ph = (const phdr_t *)(img + *(const u64 *)(img + ET_HDR_PHOFF));
        phnum = *(const unsigned short *)(img + 0x38);
        for (i = 0; i < phnum; i++) {
            if (ph[i].p_type != PT_LOAD)
                continue;
            if (ph[i].p_vaddr < lo)
                lo = ph[i].p_vaddr;
            if (ph[i].p_vaddr + ph[i].p_memsz > hi)
                hi = ph[i].p_vaddr + ph[i].p_memsz;
        }
        if (hi <= lo)
            fail("exp-loader: payload ELF has no PT_LOAD\n");
        span = round_up(hi - lo);
    } else {
        span = round_up(size);
    }

    r = sc6(NR_MMAP, 0, (i64)span, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0, &f);
    if (f)
        fail("exp-loader: mmap failed\n");
    base = (unsigned char *)r;

    if (elf) {
        for (i = 0; i < phnum; i++)
            if (ph[i].p_type == PT_LOAD)
                copy(base + (ph[i].p_vaddr - lo), img + ph[i].p_offset, ph[i].p_filesz);
        /* One protection for the whole image, the union of its segments' flags: segments
         * share pages (text R+X, rodata R in the same 4 KiB page), and a payload carries no
         * writable byte by ps4-abi's rule. ⚠ Assumed: what BinLoader maps is not measured. */
        {
            int prot = PROT_READ;
            for (i = 0; i < phnum; i++) {
                if (ph[i].p_type != PT_LOAD)
                    continue;
                if (ph[i].p_flags & PF_W)
                    prot |= PROT_WRITE;
                if (ph[i].p_flags & PF_X)
                    prot |= PROT_EXEC;
            }
            sc6(NR_MPROTECT, (i64)base, (i64)span, prot, 0, 0, 0, &f);
            if (f)
                fail("exp-loader: mprotect failed\n");
        }
        entry = (u64)base + (*(const u64 *)(img + 0x18) - lo);
    } else {
        copy(base, img, size);
        sc6(NR_MPROTECT, (i64)base, (i64)span, PROT_READ | PROT_EXEC, 0, 0, 0, &f);
        if (f)
            fail("exp-loader: mprotect failed\n");
        entry = (u64)base;
    }

    say_hex("exp-loader: entry ", entry);
    call_entry(entry);
    say("exp-loader: payload returned\n");
    sc6(NR_MUNMAP, (i64)base, (i64)span, 0, 0, 0, 0, &f);
    return 0;
}
