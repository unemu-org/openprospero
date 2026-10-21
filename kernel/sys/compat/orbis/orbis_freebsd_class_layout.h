/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Freeze the amd64 boundaries used by op-gf6.21's direct FreeBSD entries.
 * Compiled only in the Orbis module. Sources and measurement limits are in
 * docs/research/m3-freebsd-class.md: assertions prove the FreeBSD side, not
 * a new Sony measurement. In particular dirent/statfs/msghdr/sigevent retain
 * the FreeBSD 9 inheritance assumption; their contracts stay partial.
 */
#ifndef _COMPAT_ORBIS_FREEBSD_CLASS_LAYOUT_H_
#define _COMPAT_ORBIS_FREEBSD_CLASS_LAYOUT_H_
#define _WANT_FREEBSD11_STAT
#define _WANT_FREEBSD11_STATFS
#define _WANT_FREEBSD11_DIRENT
#include <sys/param.h>
#include <sys/types.h>
#ifdef _KERNEL
#include <sys/systm.h>
#endif
#include <sys/dirent.h>
#include <sys/fcntl.h>
#include <sys/mount.h>
#include <sys/mqueue.h>
#include <sys/poll.h>
#include <sys/_semaphore.h>
#include <sys/resource.h>
#include <sys/select.h>
#include <sys/signal.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <netinet/in.h>

#define FB_TYPE(t,s,a) \
    _Static_assert(sizeof(t)==(s), #t " Orbis ABI size"); \
    _Static_assert(_Alignof(t)==(a), #t " Orbis ABI alignment")
#define FB_FIELD(t,f,o,s) \
    _Static_assert(__offsetof(t,f)==(o), #t "." #f " Orbis ABI offset"); \
    _Static_assert(sizeof(((t *)0)->f)==(s), #t "." #f " Orbis ABI width")
FB_TYPE(struct freebsd11_stat,120,8);
FB_FIELD(struct freebsd11_stat,st_dev,0,4);
FB_FIELD(struct freebsd11_stat,st_ino,4,4);
FB_FIELD(struct freebsd11_stat,st_mode,8,2);
FB_FIELD(struct freebsd11_stat,st_nlink,10,2);
FB_FIELD(struct freebsd11_stat,st_uid,12,4);
FB_FIELD(struct freebsd11_stat,st_gid,16,4);
FB_FIELD(struct freebsd11_stat,st_atim,24,16);
FB_FIELD(struct freebsd11_stat,st_mtim,40,16);
FB_FIELD(struct freebsd11_stat,st_size,72,8);
FB_FIELD(struct freebsd11_stat,st_blocks,80,8);
FB_TYPE(struct freebsd11_dirent,264,4);
FB_FIELD(struct freebsd11_dirent,d_fileno,0,4);
FB_FIELD(struct freebsd11_dirent,d_reclen,4,2);
FB_FIELD(struct freebsd11_dirent,d_type,6,1);
FB_FIELD(struct freebsd11_dirent,d_namlen,7,1);
FB_FIELD(struct freebsd11_dirent,d_name,8,256);
FB_TYPE(struct freebsd11_statfs,472,8);
FB_FIELD(struct freebsd11_statfs,f_bsize,16,8);
FB_FIELD(struct freebsd11_statfs,f_fstypename,280,16);
FB_FIELD(struct freebsd11_statfs,f_mntonname,384,88);
FB_TYPE(struct pollfd,8,4);
FB_FIELD(struct pollfd,events,4,2);
FB_FIELD(struct pollfd,revents,6,2);
FB_TYPE(fd_set,128,8);
FB_TYPE(struct timeval,16,8);
FB_TYPE(struct timespec,16,8);
FB_TYPE(struct itimerval,32,8);
FB_TYPE(struct rusage,144,8);
FB_TYPE(struct rlimit,16,8);
FB_TYPE(struct flock,32,8);
FB_FIELD(struct flock,l_type,20,2);
FB_FIELD(struct flock,l_sysid,24,4);
FB_TYPE(struct sockaddr_in,16,4);
FB_FIELD(struct sockaddr_in,sin_family,1,1);
FB_TYPE(struct msghdr,48,8);
FB_FIELD(struct msghdr,msg_namelen,8,4);
FB_FIELD(struct msghdr,msg_iov,16,8);
FB_FIELD(struct msghdr,msg_iovlen,24,4);
FB_FIELD(struct msghdr,msg_control,32,8);
FB_FIELD(struct msghdr,msg_controllen,40,4);
FB_FIELD(struct msghdr,msg_flags,44,4);
FB_TYPE(stack_t,24,8);
FB_TYPE(siginfo_t,80,8);
FB_FIELD(siginfo_t,si_pid,12,4);
FB_FIELD(siginfo_t,si_value,32,8);
FB_TYPE(semid_t,8,8);
FB_TYPE(struct mq_attr,64,8);
FB_FIELD(struct mq_attr,mq_curmsgs,24,8);
FB_TYPE(struct sigevent,80,8);
FB_FIELD(struct sigevent,sigev_value,8,8);
_Static_assert(AF_UNIX==1 && AF_INET==2 && SOCK_STREAM==1, "Orbis socket selectors");
_Static_assert(SOL_SOCKET==0xffff && SO_KEEPALIVE==8 && MSG_WAITALL==0x40, "Orbis socket flags");
_Static_assert(POLLIN==1 && POLLOUT==4 && POLLNVAL==0x20, "Orbis poll bits");
_Static_assert(O_CREAT==0x200 && O_TRUNC==0x400 && O_EXCL==0x800 && O_NONBLOCK==4, "Orbis open flags");
_Static_assert(F_GETFD==1 && F_SETFD==2 && F_SETLK==12 && FD_CLOEXEC==1 && F_WRLCK==3 && F_UNLCK==2, "Orbis fcntl commands");
_Static_assert(AT_FDCWD==-100 && AT_REMOVEDIR==0x800 && AT_SYMLINK_NOFOLLOW==0x200, "Orbis at flags");
_Static_assert(RLIMIT_NOFILE==8 && SIGUSR1==30 && SS_DISABLE==4 && SIGEV_NONE==0, "Orbis process selectors");
#undef FB_FIELD
#undef FB_TYPE
#endif
