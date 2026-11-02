/* Checked doubles for descriptor lifetime and the native allocation boundary. */
#include <assert.h>
#include <errno.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#define _KERNEL
#include <compat/sce/sce_file.h>
#define OFF_MAX INT64_MAX
#define FWRITE 2
#define DTYPE_VNODE 1
#define VREG 1
#define VDIR 2
#ifndef ENOTCAPABLE
#define ENOTCAPABLE 93
#endif
struct vnode { int v_type; };
struct file { int f_flag, f_type, refs; struct vnode *f_vnode; uint64_t length; };
struct filedesc { int locked; };
struct proc { void *p_sysent; struct filedesc *p_fd; };
struct thread { struct proc *td_proc; };
static int sysvec;
static void *sce_exec_sysvec = &sysvec;
static struct filedesc fdp;
static struct proc process = { &sysvec, &fdp };
static struct thread td = { &process };
static struct vnode vnode = { VREG };
static struct file file = { FWRITE, DTYPE_VNODE, 0, &vnode, 0 }, other;
static struct file *slot = &file;
static int cap_pwrite_rights, rights_error, ioctl_error, hold_fail;
static int alloc_error, output_fault, calls, copies, native_calls, reuse;
static void slock(struct filedesc *p) { assert(!p->locked); p->locked = 1; }
static void sunlock(struct filedesc *p) { assert(p->locked); p->locked = 0; }
#define FILEDESC_SLOCK(p) slock(p)
#define FILEDESC_SUNLOCK(p) sunlock(p)
static int fget_cap_noref(struct filedesc *p, int fd, const int *rights,
    struct file **fp, void *caps)
{
    assert(p->locked && rights == &cap_pwrite_rights && !caps);
    *fp = NULL;
    if (fd != 3) return EBADF;
    if (rights_error) return rights_error;
    *fp = slot;
    return 0;
}
#ifdef CAPABILITIES
static int cap_ioctl_check(struct filedesc *p, int fd, unsigned long cmd)
{
    assert(p->locked && fd == 3 && cmd == SCE_FILE_ALLOCATE);
    return ioctl_error;
}
#endif
static int fhold(struct file *fp)
{
    assert(fdp.locked && fp == &file && !fp->refs);
    if (hold_fail) return 0;
    fp->refs++;
    return 1;
}
static void fdrop(struct file *fp, struct thread *t)
{
    assert(!fdp.locked && fp == &file && fp->refs == 1 && t == &td);
    fp->refs--;
}
static int fo_fallocate(struct file *fp, off_t offset, off_t length, struct thread *t)
{
    assert(!fdp.locked && fp == &file && fp->refs == 1 && t == &td);
    assert(offset == 0 && length > 0);
    calls++;
    if (reuse) slot = &other; /* fd close/reuse during a blocking allocation */
    if (alloc_error) return alloc_error;
    if ((uint64_t)length > fp->length) fp->length = length;
    return 0;
}
static int copyin(const void *src, void *dst, size_t size)
{
    if ((uintptr_t)src <= 1) return EFAULT;
    memcpy(dst, src, size);
    return 0;
}
static int copyout(const void *src, void *dst, size_t size)
{
    assert(!fdp.locked && !file.refs);
    copies++;
    if (output_fault) return EFAULT;
    memcpy(dst, src, size);
    return 0;
}

/* Production sce_file.c and sys_orbis_ioctl are inserted here by Python. */

#define SCE_LOCAL_PEER_ENABLE 0x80049301U
#define SCE_LOCAL_PEER_PID 0x40049303U
#define SCE_NET_P2P_INIT 0x802450c9U
#define SCE_DMEM_ALLOCATE 0xc0288001U
#define SCE_DMEM_ALLOCATE_MINIAPP 0xc0288010U
#define SCE_DMEM_ALLOCATE_MAIN 0xc0288011U
#include <compat/sce/sce_lvd.h>
int sce_lvd_user_ioctl(struct thread *t, int fd, void *data)
{ (void)t; (void)fd; (void)data; return ENOTTY; }
struct sce_dmem_alloc_io { uint64_t arg[5]; void *user_arg; int delivered; };
struct orbis_ioctl_args { int fd; unsigned long com; char *data; };
struct ioctl_args { int fd; unsigned long com; char *data; };
static struct ioctl_args last_native_ioctl;
static unsigned audio_result_calls;
static uint32_t last_audio_cmd;
static int sys_ioctl(struct thread *t, struct ioctl_args *a)
{ assert(t == &td && a->fd == 3); last_native_ioctl = *a; native_calls++; return ENOTTY; }
static int kern_ioctl(struct thread *t, int fd, unsigned long cmd, char *data)
{ (void)t; (void)fd; (void)cmd; (void)data; return ENOTTY; }
static int sce_net_local_ioctl(struct thread *t, int fd, unsigned long cmd, void *data)
{ (void)t; (void)fd; (void)cmd; (void)data; return ENOTTY; }
static int sce_net_ioctl(struct thread *t, int fd, void *data)
{ (void)t; (void)fd; (void)data; return ENOTTY; }

static void sce_audio_ioctl_result(struct thread *t, uint32_t cmd, int error)
{ assert(t == &td && error == ENOTTY); audio_result_calls++; last_audio_cmd = cmd; }
/* DISPATCH */

static struct sce_file_allocate_args valid(void)
{ return (struct sce_file_allocate_args){ 32768, 0, 0x80, -2 }; }
static int allocate(struct sce_file_allocate_args *a)
{
    int error = sce_file_allocate(&td, 3, a);
    assert(!fdp.locked && !file.refs && !other.refs);
    return error;
}
int main(int argc, char **argv)
{
    assert(argc == 2);
    struct sce_file_allocate_args a = valid(), before = a;
    if (!strcmp(argv[1], "success")) {
        reuse = 1;
        assert(!allocate(&a) && calls == 1 && copies == 1);
        assert(!memcmp(&a, &before, sizeof(a)) && file.length == a.length);
        assert(slot == &other && !other.length);
        slot = &file;
        a.length = 4096; before = a;
        assert(!allocate(&a) && file.length == 32768); /* never truncate */
        assert(!memcmp(&a, &before, sizeof(a)));
        /* READ: ShellCore passes flag word 0 when its registry boolean is set. */
        reuse = 0; slot = &file;
        a = valid(); a.flags = 0; a.length = 65536; before = a;
        assert(!allocate(&a) && file.length == 65536);
        assert(!memcmp(&a, &before, sizeof(a)));
    } else if (!strcmp(argv[1], "invalid")) {
        uint64_t lengths[] = {0, UINT64_C(1) << 63, UINT64_MAX};
        for (unsigned i = 0; i < 3; i++) {
            a = valid(); a.length = lengths[i]; before = a;
            assert(allocate(&a) == EINVAL && !memcmp(&a, &before, sizeof(a)));
        }
        for (unsigned i = 0; i < 3; i++) {
            a = valid();
            if (i == 0) a.reserved = 1;
            if (i == 1) a.flags = -1;
            if (i == 2) a.sentinel2 = 0;
            before = a;
            assert(allocate(&a) == EINVAL && !memcmp(&a, &before, sizeof(a)));
        }
        assert(!calls && !copies);
    } else if (!strcmp(argv[1], "descriptors")) {
        assert(sce_file_allocate(&td, -1, &a) == EBADF);
        file.f_flag = 1; assert(allocate(&a) == EBADF); file.f_flag = FWRITE;
        vnode.v_type = VDIR; assert(allocate(&a) == ENODEV); vnode.v_type = VREG;
        file.f_type = 2; file.f_vnode = NULL;
        assert(allocate(&a) == ENODEV); file.f_type = DTYPE_VNODE; file.f_vnode = &vnode;
        rights_error = ENOTCAPABLE; assert(allocate(&a) == ENOTCAPABLE); rights_error = 0;
#ifdef CAPABILITIES
        ioctl_error = ENOTCAPABLE;
        assert(allocate(&a) == ENOTCAPABLE);
        ioctl_error = 0;
#else
        (void)ioctl_error;
#endif
        hold_fail = 1; assert(allocate(&a) == EBADF);
        assert(!calls && !copies);
    } else if (!strcmp(argv[1], "failures")) {
        assert(sce_file_allocate(&td, 3, NULL) == EFAULT);
        assert(sce_file_allocate(&td, 3, (void *)1) == EFAULT);
        int errors[] = { ENOSPC, EFBIG, EINTR, EOPNOTSUPP, EIO };
        for (unsigned i = 0; i < sizeof(errors)/sizeof(errors[0]); i++) {
            alloc_error = errors[i];
            assert(allocate(&a) == errors[i] && !copies && !file.length);
            assert(!memcmp(&a, &before, sizeof(a)));
        }
        alloc_error = 0; output_fault = 1;
        assert(allocate(&a) == EFAULT && file.length == a.length && copies == 1);
    } else if (!strcmp(argv[1], "dispatch")) {
        struct orbis_ioctl_args uap = { 3, SCE_FILE_ALLOCATE, (char *)&a };
        assert(!sys_orbis_ioctl(&td, &uap) && calls == 1 && !native_calls);
        uap.com = (unsigned long)(int64_t)(int32_t)SCE_FILE_ALLOCATE;
        assert(!sys_orbis_ioctl(&td, &uap) && calls == 2);
        unsigned long altered[] = { 0xc01866a1, 0x802066a1, 0x402066a1, 0xc02066a2 };
        for (unsigned i = 0; i < sizeof(altered)/sizeof(altered[0]); i++) {
            uap.com = altered[i]; assert(sys_orbis_ioctl(&td, &uap) == ENOTTY);
        }
        /* OSS and Sony audio controls retain the native call's full arguments,
         * pointer, return value and single descriptor lookup. Only diagnostics
         * see the uint32 truncation used by native sys_ioctl. */
        unsigned long audio[] = {0xc004500a,0x40045004,0xc0045005,0xc0045002,
            0xc0045006,0xc048501c,0x8004501d,0x20005000,0x4010500c,
            0xc004505c,0x80085062,(unsigned long)(int64_t)(int32_t)0xc004505cU};
        for (unsigned i = 0; i < sizeof(audio)/sizeof(audio[0]); i++) {
            int before_calls = native_calls;
            unsigned before_audio = audio_result_calls;
            uap.com = audio[i];
            assert(sys_orbis_ioctl(&td, &uap) == ENOTTY);
            assert(native_calls == before_calls + 1 && audio_result_calls == before_audio + 1);
            assert(last_native_ioctl.com == audio[i] && last_native_ioctl.data == (char *)&a);
            assert(last_audio_cmd == (uint32_t)audio[i]);
        }
        process.p_sysent = NULL;
        assert(allocate(&a) == EPERM);
        struct ioctl_args native = { 3, SCE_FILE_ALLOCATE, (char *)&a };
        assert(sys_ioctl(&td, &native) == ENOTTY && calls == 2);
        sce_exec_sysvec = NULL; assert(allocate(&a) == EPERM);
    } else abort();
    assert(!file.refs && !fdp.locked);
    puts("file allocate host PASS");
    return 0;
}
