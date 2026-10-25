/* SPDX-License-Identifier: BSD-2-Clause
 * Offline safety model, NOT retail expected results. Real host fork/pipes;
 * one temporary file models only the experiment's allocation and aliases.
 */
#define _GNU_SOURCE
#define _DARWIN_C_SOURCE
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define T2_DMEM_SHARE_TEST
static long raw6(long, long, long, long, long, long, long, int *);
static long raw_pipe(int *, int *);
#include "../t2_dmem_share.c"

struct model {
    long child;
    unsigned active, grant, transfers, protects, batches, released, reaped;
};
static struct model *model;
static const char *mode;
static long parent_pid;
static int backing, is_device[4096], pipefds[4], pipes, records;
static long view = -1;
static int direct_view;
static struct sigaction old_chld, old_pipe;

static int named(const char *s) { return !strcmp(mode, s); }
static long error(int *cf, long e) { *cf = 1; return e; }
static long native(long rc, int *cf)
{
    return rc == -1 ? error(cf, errno == EAGAIN ? 35 : errno) : rc;
}
static long arena(int prot, int fd)
{
    void *all = mmap(NULL, 2 * LENGTH, PROT_NONE, MAP_PRIVATE | MAP_ANON, -1, 0);
    assert(all != MAP_FAILED);
    unsigned long first = (unsigned long)all;
    unsigned long aligned = (first + LENGTH - 1) & ~(LENGTH - 1);
    if (aligned > first) assert(!munmap((void *)first, aligned - first));
    if (aligned + LENGTH < first + 2 * LENGTH)
        assert(!munmap((void *)(aligned + LENGTH), first + 2 * LENGTH - aligned - LENGTH));
    if (fd >= 0) {
        void *p = mmap((void *)aligned, LENGTH, prot, MAP_SHARED | MAP_FIXED, fd, 0);
        assert(p == (void *)aligned);
    }
    return (long)aligned;
}
static long raw_pipe(int *fds, int *cf)
{
    *cf = 0;
    if (named("pipe_fail") && pipes == 1) return error(cf, 24);
    assert(pipes < 2 && !pipe(fds));
    pipefds[pipes * 2] = fds[0]; pipefds[pipes * 2 + 1] = fds[1]; pipes++;
    return 0;
}
static long raw6(long nr, long a, long b, long c, long d, long e, long f, int *cf)
{
    *cf = 0;
    switch (nr) {
    case 1: assert(getpid() != parent_pid); _exit(0);
    case 2: {
        assert(getpid() == parent_pid && !model->active);
        if (named("fork_refused")) return error(cf, 35);
        long pid = native(fork(), cf);
        if (!*cf && pid > 0) model->child = pid;
        return pid;
    }
    case 20: return getpid();
    case 37:
        assert((a == parent_pid && b == 0) || (a == model->child && b == 9 && !model->reaped));
        return native(kill((pid_t)a, (int)b), cf);
    case 7: {
        assert(a == model->child && c == 1 && !model->reaped);
        long rc = native(waitpid((pid_t)a, (int *)b, WNOHANG), cf);
        if (!*cf && rc == a) model->reaped = 1;
        return rc;
    }
    case 232: {
        assert(a == 4);
        struct timespec t;
        assert(!clock_gettime(CLOCK_MONOTONIC, &t));
        ((struct timespec9 *)b)->sec = t.tv_sec;
        ((struct timespec9 *)b)->nsec = t.tv_nsec;
        return 0;
    }
    case 240: {
        struct timespec t = { ((struct timespec9 *)a)->sec, ((struct timespec9 *)a)->nsec };
        return native(nanosleep(&t, NULL), cf);
    }
    case 209: {
        assert(b == 1 && c >= 0 && c <= 100);
        struct poll9 *p = (void *)a;
        struct pollfd fd = { p->fd, p->events, 0 };
        long rc = native(poll(&fd, 1, (int)c), cf); p->revents = fd.revents;
        return rc;
    }
    case 92:
        if (b == 3) return native(fcntl((int)a, F_GETFL), cf);
        assert(b == 4);
        return native(fcntl((int)a, F_SETFL, O_NONBLOCK), cf);
    case 3: return native(read((int)a, (void *)b, (size_t)c), cf);
    case 4: {
        /* Exercise fragmentation and EINTR without touching a console log. */
        static int interrupted;
        if (named("short_io") && !interrupted++) return error(cf, 4);
        size_t size = named("short_io") && c > 23 ? 23 : (size_t)c;
        long rc = native(write((int)a, (void *)b, size), cf);
        if (named("early_eof") && getpid() != parent_pid && c == (long)sizeof(struct report) &&
            ((struct report *)b)->phase == READY) _exit(0);
        return rc;
    }
    case 340: {
        assert(getpid() != parent_pid && a == 3);
        sigset_t mask;
        sigfillset(&mask); sigdelset(&mask, SIGILL); sigdelset(&mask, SIGBUS); sigdelset(&mask, SIGSEGV);
        return native(sigprocmask(SIG_SETMASK, &mask, NULL), cf);
    }
    case 416: {
        struct sigaction sa;
        memset(&sa, 0, sizeof sa);
        struct action9 *action = (void *)b;
        sa.sa_handler = action->handler == 1 ? SIG_IGN : SIG_DFL;
        int sig = a == 20 ? SIGCHLD : a == 13 ? SIGPIPE : a == 10 ? SIGBUS : (int)a;
        if (getpid() == parent_pid) {
            assert(a == 20 || a == 13);
            struct sigaction *saved = a == 20 ? &old_chld : &old_pipe;
            if (c) { memset((void *)c, 0, sizeof(struct action9)); return native(sigaction(sig, &sa, saved), cf); }
            return native(sigaction(sig, saved, NULL), cf);
        }
        assert(a == 4 || a == 10 || a == 11);
        return native(sigaction(sig, &sa, NULL), cf);
    }
    case 609: return 7; /* deliberately differs from process type */
    case 610: assert(a == -1); return 2;
    case 650: assert(a == 7); return 2;
    case 570: {
        assert(a == 7 && *(int *)c == 11);
        u64 *rows = (void *)b;
        for (unsigned i = 0; i < 11; i++) {
            rows[i * 3] = i + 1; rows[i * 3 + 1] = LENGTH * 2;
            rows[i * 3 + 2] = i == 0 && model->active ? LENGTH : 0;
        }
        return 0;
    }
    case 586: assert(a == -1); return 0;
    case 5: {
        assert(!strcmp((char *)a, "/dev/dmem0") && b == 2 && !c);
        int fd = dup(backing); assert(fd >= 0 && fd < 4096); is_device[fd] = 1;
        return fd;
    }
    case 6:
        assert(a >= 0 && a < 4096 && a != backing && a != STDOUT_FILENO && a != STDERR_FILENO);
        is_device[a] = 0;
        return native(close((int)a), cf);
    case 477:
        assert(!a && b == LENGTH);
        if (e == -1) { assert(c == 0 && d == 0x1002); direct_view = 0; view = arena(0, -1); }
        else {
            assert(getpid() == parent_pid && is_device[e] && model->active &&
                   c == 0x33 && d == (1 | (21U << 24)) && (u64)f == 0x2000000000UL);
            direct_view = 1;
            view = arena(named("query_fail") || named("short_vq") || named("nondirect") ?
                PROT_NONE : PROT_READ | PROT_WRITE, (int)e);
        }
        return view;
    case 73:
        assert(a == view && b == LENGTH);
        if (direct_view && !model->active && getpid() == parent_pid) assert(model->reaped);
        direct_view = 0;
        return native(munmap((void *)a, (size_t)b), cf);
    case 74:
        assert(getpid() != parent_pid && a == view && b == LENGTH && c == 0x33);
        return error(cf, 13); /* explicit host model of a read-only ceiling */
    case 548: {
        assert(getpid() != parent_pid && is_device[a] && b == 0x10 && d == 1 && !f);
        struct batch *entry = (void *)c;
        assert(entry->va == (u64)view && entry->token == 0x2000000000UL &&
               entry->len == LENGTH && entry->prot == 0x33 && entry->op == 0 &&
               !entry->opaque[0] && !entry->opaque[1] && !entry->opaque[2]);
        model->batches++;
        if (named("child_stall") && model->grant == 0x33) {
            struct timespec t = { 20, 0 }; nanosleep(&t, NULL);
        }
        *(unsigned *)e = 0;
        if (model->grant != 0x33) return error(cf, 13);
        int prot = named("query_fail") || named("short_vq") || named("nondirect") ?
                   PROT_NONE : PROT_READ | PROT_WRITE;
        assert(mmap((void *)view, LENGTH, prot, MAP_SHARED | MAP_FIXED,
                    (int)a, 0) == (void *)view);
        direct_view = 1; *(unsigned *)e = 1;
        if (named("count_guard")) ((unsigned char *)e)[4] = 0;
        return 0;
    }
    case 572: {
        assert(a == view && !b && d == 72);
        if (!direct_view || !model->active) return error(cf, 13);
        struct virtualquery *v = (void *)c;
        memset(v, 0, sizeof *v);
        v->start = (u64)a; v->end = (u64)a + LENGTH; v->offset = 0x2000000000UL;
        v->prot = getpid() == parent_pid ? 0x33 : (int)model->grant;
        v->type = 3; v->flags = 2;
        /* Valid-looking poisoned fields on an error must never authorize a
         * sentinel access. The actual model mapping is PROT_NONE in these modes. */
        if (named("query_fail")) return error(cf, 13);
        if (named("short_vq")) v->end = (u64)a + 0x4000;
        if (named("nondirect")) v->flags = 0;
        if (named("vq_guard")) ((unsigned char *)c)[72] ^= 1;
        return 0;
    }
    case 54:
        assert(a >= 0 && a < 4096 && is_device[a]);
        switch ((u64)b) {
        case 0x4008800a: *(u64 *)c = 0x30000000; return 0;
        case 0xc0288001: {
            assert(getpid() == parent_pid && model->child > 0 && !model->active);
            struct allocation *alloc = (void *)c;
            assert(!alloc->start && alloc->end == 0x30000000 && alloc->len == LENGTH &&
                   alloc->align == LENGTH && alloc->type == 3 && !alloc->pad);
            alloc->start = 0x2000000000UL; model->active = 1;
            if (named("alloc_guard")) ((unsigned char *)c)[40] ^= 1;
            return 0;
        }
        case 0xc018800d: {
            struct transfer *tr = (void *)c;
            assert(getpid() == parent_pid && model->active && tr->token == 0x2000000000UL &&
                   tr->len == LENGTH && tr->selector == 2 && !tr->pad);
            model->transfers++;
            return named("transfer_denied") ? error(cf, 1) : 0;
        }
        case 0xc018800f: {
            struct protection *p = (void *)c;
            assert(getpid() == parent_pid && model->active && p->token == 0x2000000000UL && p->len == LENGTH);
            assert(!p->pid || (p->pid == model->child && !model->reaped));
            assert(p->prot == 0 || p->prot == 0x33 || p->prot == 0x11);
            model->protects++;
            if (p->pid) {
                if (named("grant_denied") && p->prot == 0x33) return error(cf, 1);
                model->grant = p->prot;
            }
            return 0;
        }
        case 0xc0208004: {
            struct gettype *g = (void *)c;
            assert(g->token == 0x2000000000UL);
            if (!model->active) return error(cf, 2);
            g->start = g->token; g->end = g->token + LENGTH; g->type = 3; return 0;
        }
        case 0x80288012: {
            struct directquery *q = (void *)c;
            assert(q->token == 0x2000000000UL && !q->container && !q->flags && !q->zero && !q->pad && q->size == 24);
            if (!model->active) return error(cf, 2);
            struct info24 *info = (void *)q->info;
            info->start = q->token; info->end = q->token + LENGTH; info->type = 3;
            if (named("direct_guard")) ((unsigned char *)info)[24] ^= 1;
            return 0;
        }
        case 0x80108002: {
            struct release *rel = (void *)c;
            assert(getpid() == parent_pid && model->active && model->reaped &&
                   rel->token == 0x2000000000UL && rel->len == LENGTH);
            if (named("release_denied")) return error(cf, 16);
            model->active = 0; model->released++; return 0;
        }
        default: abort(); /* no service/device operation outside the plan */
        }
    default: abort(); /* in particular no networking, exec, other PID lookup */
    }
}
void ps4abi_record(const char *tag, const char *format, ...)
{
    assert(getpid() == parent_pid && !strcmp(tag, "dmem_share"));
    assert((unsigned)++records <= MAX_RECORDS + 1);
    printf("sce.%s ", tag);
    va_list ap; va_start(ap, format); vprintf(format, ap); va_end(ap);
    putchar('\n'); fflush(stdout);
}
int main(int argc, char **argv)
{
    assert(argc == 2); mode = argv[1]; parent_pid = getpid();
    model = mmap(NULL, 0x4000, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANON, -1, 0);
    assert(model != MAP_FAILED);
    char path[] = "/tmp/dmem-share-model-XXXXXX";
    backing = mkstemp(path); assert(backing >= 0 && !unlink(path) && !ftruncate(backing, LENGTH));
    ps4abi_main();
    int status;
    assert(waitpid(-1, &status, WNOHANG) == -1 && errno == ECHILD);
    for (int i = 0; i < pipes * 2; i++) assert(fcntl(pipefds[i], F_GETFD) == -1 && errno == EBADF);
    assert(fcntl(backing, F_GETFD) >= 0); /* unrelated inherited fixture fd preserved */
    assert(!model->active || named("release_denied") || named("alloc_guard"));
    if (!named("fork_refused") && !named("pipe_fail")) assert(model->reaped);
    printf("MODEL cleanup no_children 1 unrelated_fd_preserved 1 transfers %u protects %u batches %u released %u records %d\n",
        model->transfers, model->protects, model->batches, model->released, records);
    close(backing); munmap(model, 0x4000);
    return 0;
}
