/*
 * System call argument to DTrace register array conversion.
 *
 * This file is part of the DTrace syscall provider.
 *
 * DO NOT EDIT-- this file is automatically @generated.
 */

static void
systrace_args(int sysnum, void *params, uint64_t *uarg, int *n_args)
{
	int64_t *iarg = (int64_t *)uarg;
	int a = 0;
	switch (sysnum) {
	/* _exit */
	case 1: {
		struct _exit_args *p = params;
		iarg[a++] = p->rval; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_fork */
	case 2: {
		*n_args = 0;
		break;
	}
	/* read */
	case 3: {
		struct read_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->buf; /* void * */
		uarg[a++] = p->nbyte; /* size_t */
		*n_args = 3;
		break;
	}
	/* write */
	case 4: {
		struct write_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->buf; /* const void * */
		uarg[a++] = p->nbyte; /* size_t */
		*n_args = 3;
		break;
	}
	/* open */
	case 5: {
		struct open_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->flags; /* int */
		iarg[a++] = p->mode; /* mode_t */
		*n_args = 3;
		break;
	}
	/* close */
	case 6: {
		struct close_args *p = params;
		iarg[a++] = p->fd; /* int */
		*n_args = 1;
		break;
	}
	/* wait4 */
	case 7: {
		struct wait4_args *p = params;
		iarg[a++] = p->pid; /* int */
		uarg[a++] = (intptr_t)p->status; /* int * */
		iarg[a++] = p->options; /* int */
		uarg[a++] = (intptr_t)p->rusage; /* struct rusage * */
		*n_args = 4;
		break;
	}
	/* link */
	case 9: {
		struct link_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = (intptr_t)p->link; /* const char * */
		*n_args = 2;
		break;
	}
	/* unlink */
	case 10: {
		struct unlink_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		*n_args = 1;
		break;
	}
	/* chdir */
	case 12: {
		struct chdir_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		*n_args = 1;
		break;
	}
	/* fchdir */
	case 13: {
		struct fchdir_args *p = params;
		iarg[a++] = p->fd; /* int */
		*n_args = 1;
		break;
	}
	/* chmod */
	case 15: {
		struct chmod_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->mode; /* mode_t */
		*n_args = 2;
		break;
	}
	/* chown */
	case 16: {
		struct chown_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->uid; /* int */
		iarg[a++] = p->gid; /* int */
		*n_args = 3;
		break;
	}
	/* getpid */
	case 20: {
		*n_args = 0;
		break;
	}
	/* orbis_unmount */
	case 22: {
		struct orbis_unmount_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->flags; /* int */
		*n_args = 2;
		break;
	}
	/* setuid */
	case 23: {
		struct setuid_args *p = params;
		uarg[a++] = p->uid; /* uid_t */
		*n_args = 1;
		break;
	}
	/* getuid */
	case 24: {
		*n_args = 0;
		break;
	}
	/* geteuid */
	case 25: {
		*n_args = 0;
		break;
	}
	/* recvmsg */
	case 27: {
		struct recvmsg_args *p = params;
		iarg[a++] = p->s; /* int */
		uarg[a++] = (intptr_t)p->msg; /* struct msghdr * */
		iarg[a++] = p->flags; /* int */
		*n_args = 3;
		break;
	}
	/* sendmsg */
	case 28: {
		struct sendmsg_args *p = params;
		iarg[a++] = p->s; /* int */
		uarg[a++] = (intptr_t)p->msg; /* const struct msghdr * */
		iarg[a++] = p->flags; /* int */
		*n_args = 3;
		break;
	}
	/* recvfrom */
	case 29: {
		struct recvfrom_args *p = params;
		iarg[a++] = p->s; /* int */
		uarg[a++] = (intptr_t)p->buf; /* void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->flags; /* int */
		uarg[a++] = (intptr_t)p->from; /* struct sockaddr * */
		uarg[a++] = (intptr_t)p->fromlenaddr; /* __socklen_t * */
		*n_args = 6;
		break;
	}
	/* accept */
	case 30: {
		struct accept_args *p = params;
		iarg[a++] = p->s; /* int */
		uarg[a++] = (intptr_t)p->name; /* struct sockaddr * */
		uarg[a++] = (intptr_t)p->anamelen; /* __socklen_t * */
		*n_args = 3;
		break;
	}
	/* getpeername */
	case 31: {
		struct getpeername_args *p = params;
		iarg[a++] = p->fdes; /* int */
		uarg[a++] = (intptr_t)p->asa; /* struct sockaddr * */
		uarg[a++] = (intptr_t)p->alen; /* __socklen_t * */
		*n_args = 3;
		break;
	}
	/* getsockname */
	case 32: {
		struct getsockname_args *p = params;
		iarg[a++] = p->fdes; /* int */
		uarg[a++] = (intptr_t)p->asa; /* struct sockaddr * */
		uarg[a++] = (intptr_t)p->alen; /* __socklen_t * */
		*n_args = 3;
		break;
	}
	/* access */
	case 33: {
		struct access_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->amode; /* int */
		*n_args = 2;
		break;
	}
	/* chflags */
	case 34: {
		struct chflags_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = p->flags; /* u_long */
		*n_args = 2;
		break;
	}
	/* fchflags */
	case 35: {
		struct fchflags_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = p->flags; /* u_long */
		*n_args = 2;
		break;
	}
	/* sync */
	case 36: {
		*n_args = 0;
		break;
	}
	/* kill */
	case 37: {
		struct kill_args *p = params;
		iarg[a++] = p->pid; /* int */
		iarg[a++] = p->signum; /* int */
		*n_args = 2;
		break;
	}
	/* getppid */
	case 39: {
		*n_args = 0;
		break;
	}
	/* dup */
	case 41: {
		struct dup_args *p = params;
		uarg[a++] = p->fd; /* u_int */
		*n_args = 1;
		break;
	}
	/* getegid */
	case 43: {
		*n_args = 0;
		break;
	}
	/* getgid */
	case 47: {
		*n_args = 0;
		break;
	}
	/* getlogin */
	case 49: {
		struct getlogin_args *p = params;
		uarg[a++] = (intptr_t)p->namebuf; /* char * */
		uarg[a++] = p->namelen; /* u_int */
		*n_args = 2;
		break;
	}
	/* sigaltstack */
	case 53: {
		struct sigaltstack_args *p = params;
		uarg[a++] = (intptr_t)p->ss; /* const struct sigaltstack * */
		uarg[a++] = (intptr_t)p->oss; /* struct sigaltstack * */
		*n_args = 2;
		break;
	}
	/* orbis_ioctl */
	case 54: {
		struct orbis_ioctl_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = p->com; /* u_long */
		uarg[a++] = (intptr_t)p->data; /* char * */
		*n_args = 3;
		break;
	}
	/* orbis_reboot */
	case 55: {
		struct orbis_reboot_args *p = params;
		iarg[a++] = p->opt; /* int */
		*n_args = 1;
		break;
	}
	/* symlink */
	case 57: {
		struct symlink_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = (intptr_t)p->link; /* const char * */
		*n_args = 2;
		break;
	}
	/* readlink */
	case 58: {
		struct readlink_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = (intptr_t)p->buf; /* char * */
		uarg[a++] = p->count; /* size_t */
		*n_args = 3;
		break;
	}
	/* execve */
	case 59: {
		struct execve_args *p = params;
		uarg[a++] = (intptr_t)p->fname; /* const char * */
		uarg[a++] = (intptr_t)p->argv; /* char ** */
		uarg[a++] = (intptr_t)p->envv; /* char ** */
		*n_args = 3;
		break;
	}
	/* umask */
	case 60: {
		struct umask_args *p = params;
		iarg[a++] = p->newmask; /* mode_t */
		*n_args = 1;
		break;
	}
	/* orbis_chroot */
	case 61: {
		struct orbis_chroot_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* char * */
		*n_args = 1;
		break;
	}
	/* orbis_vfork */
	case 66: {
		*n_args = 0;
		break;
	}
	/* orbis_munmap */
	case 73: {
		struct orbis_munmap_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		*n_args = 2;
		break;
	}
	/* orbis_mprotect */
	case 74: {
		struct orbis_mprotect_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->prot; /* int */
		*n_args = 3;
		break;
	}
	/* madvise */
	case 75: {
		struct madvise_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->behav; /* int */
		*n_args = 3;
		break;
	}
	/* orbis_mincore */
	case 78: {
		struct orbis_mincore_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* const void * */
		uarg[a++] = p->len; /* size_t */
		uarg[a++] = (intptr_t)p->vec; /* char * */
		*n_args = 3;
		break;
	}
	/* getitimer */
	case 86: {
		struct getitimer_args *p = params;
		iarg[a++] = p->which; /* int */
		uarg[a++] = (intptr_t)p->itv; /* struct itimerval * */
		*n_args = 2;
		break;
	}
	/* getdtablesize */
	case 89: {
		*n_args = 0;
		break;
	}
	/* dup2 */
	case 90: {
		struct dup2_args *p = params;
		uarg[a++] = p->from; /* u_int */
		uarg[a++] = p->to; /* u_int */
		*n_args = 2;
		break;
	}
	/* fcntl */
	case 92: {
		struct fcntl_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->cmd; /* int */
		uarg[a++] = (intptr_t)p->arg; /* intptr_t */
		*n_args = 3;
		break;
	}
	/* select */
	case 93: {
		struct select_args *p = params;
		iarg[a++] = p->nd; /* int */
		uarg[a++] = (intptr_t)p->in; /* fd_set * */
		uarg[a++] = (intptr_t)p->ou; /* fd_set * */
		uarg[a++] = (intptr_t)p->ex; /* fd_set * */
		uarg[a++] = (intptr_t)p->tv; /* struct timeval * */
		*n_args = 5;
		break;
	}
	/* fsync */
	case 95: {
		struct fsync_args *p = params;
		iarg[a++] = p->fd; /* int */
		*n_args = 1;
		break;
	}
	/* setpriority */
	case 96: {
		struct setpriority_args *p = params;
		iarg[a++] = p->which; /* int */
		iarg[a++] = p->who; /* int */
		iarg[a++] = p->prio; /* int */
		*n_args = 3;
		break;
	}
	/* socket */
	case 97: {
		struct socket_args *p = params;
		iarg[a++] = p->domain; /* int */
		iarg[a++] = p->type; /* int */
		iarg[a++] = p->protocol; /* int */
		*n_args = 3;
		break;
	}
	/* connect */
	case 98: {
		struct connect_args *p = params;
		iarg[a++] = p->s; /* int */
		uarg[a++] = (intptr_t)p->name; /* const struct sockaddr * */
		iarg[a++] = p->namelen; /* __socklen_t */
		*n_args = 3;
		break;
	}
	/* orbis_netcontrol */
	case 99: {
		struct orbis_netcontrol_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->op; /* int */
		uarg[a++] = (intptr_t)p->buf; /* void * */
		uarg[a++] = p->size; /* unsigned int */
		*n_args = 4;
		break;
	}
	/* getpriority */
	case 100: {
		struct getpriority_args *p = params;
		iarg[a++] = p->which; /* int */
		iarg[a++] = p->who; /* int */
		*n_args = 2;
		break;
	}
	/* bind */
	case 104: {
		struct bind_args *p = params;
		iarg[a++] = p->s; /* int */
		uarg[a++] = (intptr_t)p->name; /* const struct sockaddr * */
		iarg[a++] = p->namelen; /* __socklen_t */
		*n_args = 3;
		break;
	}
	/* orbis_setsockopt */
	case 105: {
		struct orbis_setsockopt_args *p = params;
		iarg[a++] = p->s; /* int */
		iarg[a++] = p->level; /* int */
		iarg[a++] = p->name; /* int */
		uarg[a++] = (intptr_t)p->val; /* const void * */
		iarg[a++] = p->valsize; /* __socklen_t */
		*n_args = 5;
		break;
	}
	/* listen */
	case 106: {
		struct listen_args *p = params;
		iarg[a++] = p->s; /* int */
		iarg[a++] = p->backlog; /* int */
		*n_args = 2;
		break;
	}
	/* orbis_socketex */
	case 113: {
		struct orbis_socketex_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		iarg[a++] = p->domain; /* int */
		iarg[a++] = p->type; /* int */
		iarg[a++] = p->protocol; /* int */
		*n_args = 4;
		break;
	}
	/* orbis_socketclose */
	case 114: {
		struct orbis_socketclose_args *p = params;
		iarg[a++] = p->fd; /* int */
		*n_args = 1;
		break;
	}
	/* gettimeofday */
	case 116: {
		struct gettimeofday_args *p = params;
		uarg[a++] = (intptr_t)p->tp; /* struct timeval * */
		uarg[a++] = (intptr_t)p->tzp; /* struct timezone * */
		*n_args = 2;
		break;
	}
	/* getrusage */
	case 117: {
		struct getrusage_args *p = params;
		iarg[a++] = p->who; /* int */
		uarg[a++] = (intptr_t)p->rusage; /* struct rusage * */
		*n_args = 2;
		break;
	}
	/* orbis_getsockopt */
	case 118: {
		struct orbis_getsockopt_args *p = params;
		iarg[a++] = p->s; /* int */
		iarg[a++] = p->level; /* int */
		iarg[a++] = p->name; /* int */
		uarg[a++] = (intptr_t)p->val; /* void * */
		uarg[a++] = (intptr_t)p->avalsize; /* __socklen_t * */
		*n_args = 5;
		break;
	}
	/* readv */
	case 120: {
		struct readv_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->iovp; /* const struct iovec * */
		uarg[a++] = p->iovcnt; /* u_int */
		*n_args = 3;
		break;
	}
	/* writev */
	case 121: {
		struct writev_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->iovp; /* const struct iovec * */
		uarg[a++] = p->iovcnt; /* u_int */
		*n_args = 3;
		break;
	}
	/* fchown */
	case 123: {
		struct fchown_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->uid; /* int */
		iarg[a++] = p->gid; /* int */
		*n_args = 3;
		break;
	}
	/* fchmod */
	case 124: {
		struct fchmod_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->mode; /* mode_t */
		*n_args = 2;
		break;
	}
	/* orbis_netgetiflist */
	case 125: {
		struct orbis_netgetiflist_args *p = params;
		uarg[a++] = (intptr_t)p->buf; /* void * */
		iarg[a++] = p->count; /* int */
		iarg[a++] = p->flags; /* int */
		*n_args = 3;
		break;
	}
	/* setreuid */
	case 126: {
		struct setreuid_args *p = params;
		iarg[a++] = p->ruid; /* int */
		iarg[a++] = p->euid; /* int */
		*n_args = 2;
		break;
	}
	/* setregid */
	case 127: {
		struct setregid_args *p = params;
		iarg[a++] = p->rgid; /* int */
		iarg[a++] = p->egid; /* int */
		*n_args = 2;
		break;
	}
	/* rename */
	case 128: {
		struct rename_args *p = params;
		uarg[a++] = (intptr_t)p->from; /* const char * */
		uarg[a++] = (intptr_t)p->to; /* const char * */
		*n_args = 2;
		break;
	}
	/* flock */
	case 131: {
		struct flock_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->how; /* int */
		*n_args = 2;
		break;
	}
	/* sendto */
	case 133: {
		struct sendto_args *p = params;
		iarg[a++] = p->s; /* int */
		uarg[a++] = (intptr_t)p->buf; /* const void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->flags; /* int */
		uarg[a++] = (intptr_t)p->to; /* const struct sockaddr * */
		iarg[a++] = p->tolen; /* __socklen_t */
		*n_args = 6;
		break;
	}
	/* shutdown */
	case 134: {
		struct shutdown_args *p = params;
		iarg[a++] = p->s; /* int */
		iarg[a++] = p->how; /* int */
		*n_args = 2;
		break;
	}
	/* socketpair */
	case 135: {
		struct socketpair_args *p = params;
		iarg[a++] = p->domain; /* int */
		iarg[a++] = p->type; /* int */
		iarg[a++] = p->protocol; /* int */
		uarg[a++] = (intptr_t)p->rsv; /* int * */
		*n_args = 4;
		break;
	}
	/* mkdir */
	case 136: {
		struct mkdir_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->mode; /* mode_t */
		*n_args = 2;
		break;
	}
	/* rmdir */
	case 137: {
		struct rmdir_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		*n_args = 1;
		break;
	}
	/* utimes */
	case 138: {
		struct utimes_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = (intptr_t)p->tptr; /* const struct timeval * */
		*n_args = 2;
		break;
	}
	/* orbis_kqueueex */
	case 141: {
		struct orbis_kqueueex_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		*n_args = 1;
		break;
	}
	/* setsid */
	case 147: {
		*n_args = 0;
		break;
	}
	/* orbis_sysarch */
	case 165: {
		struct orbis_sysarch_args *p = params;
		iarg[a++] = p->op; /* int */
		uarg[a++] = (intptr_t)p->parms; /* char * */
		*n_args = 2;
		break;
	}
	/* setegid */
	case 182: {
		struct setegid_args *p = params;
		iarg[a++] = p->egid; /* gid_t */
		*n_args = 1;
		break;
	}
	/* seteuid */
	case 183: {
		struct seteuid_args *p = params;
		uarg[a++] = p->euid; /* uid_t */
		*n_args = 1;
		break;
	}
	/* pathconf */
	case 191: {
		struct pathconf_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->name; /* int */
		*n_args = 2;
		break;
	}
	/* fpathconf */
	case 192: {
		struct fpathconf_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->name; /* int */
		*n_args = 2;
		break;
	}
	/* getrlimit */
	case 194: {
		struct getrlimit_args *p = params;
		uarg[a++] = p->which; /* u_int */
		uarg[a++] = (intptr_t)p->rlp; /* struct rlimit * */
		*n_args = 2;
		break;
	}
	/* setrlimit */
	case 195: {
		struct setrlimit_args *p = params;
		uarg[a++] = p->which; /* u_int */
		uarg[a++] = (intptr_t)p->rlp; /* struct rlimit * */
		*n_args = 2;
		break;
	}
	/* orbis_sysctl */
	case 202: {
		struct orbis_sysctl_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const int * */
		uarg[a++] = p->namelen; /* u_int */
		uarg[a++] = (intptr_t)p->old; /* void * */
		uarg[a++] = (intptr_t)p->oldlenp; /* size_t * */
		uarg[a++] = (intptr_t)p->new; /* const void * */
		uarg[a++] = p->newlen; /* size_t */
		*n_args = 6;
		break;
	}
	/* mlock */
	case 203: {
		struct mlock_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* const void * */
		uarg[a++] = p->len; /* size_t */
		*n_args = 2;
		break;
	}
	/* munlock */
	case 204: {
		struct munlock_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* const void * */
		uarg[a++] = p->len; /* size_t */
		*n_args = 2;
		break;
	}
	/* futimes */
	case 206: {
		struct futimes_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->tptr; /* const struct timeval * */
		*n_args = 2;
		break;
	}
	/* poll */
	case 209: {
		struct poll_args *p = params;
		uarg[a++] = (intptr_t)p->fds; /* struct pollfd * */
		uarg[a++] = p->nfds; /* u_int */
		iarg[a++] = p->timeout; /* int */
		*n_args = 3;
		break;
	}
	/* orbis_clock_gettime */
	case 232: {
		struct orbis_clock_gettime_args *p = params;
		iarg[a++] = p->clock_id; /* clockid_t */
		uarg[a++] = (intptr_t)p->tp; /* struct timespec * */
		*n_args = 2;
		break;
	}
	/* orbis_clock_getres */
	case 234: {
		struct orbis_clock_getres_args *p = params;
		iarg[a++] = p->clock_id; /* clockid_t */
		uarg[a++] = (intptr_t)p->tp; /* struct timespec * */
		*n_args = 2;
		break;
	}
	/* nanosleep */
	case 240: {
		struct nanosleep_args *p = params;
		uarg[a++] = (intptr_t)p->rqtp; /* const struct timespec * */
		uarg[a++] = (intptr_t)p->rmtp; /* struct timespec * */
		*n_args = 2;
		break;
	}
	/* orbis_rfork */
	case 251: {
		struct orbis_rfork_args *p = params;
		iarg[a++] = p->flags; /* int */
		*n_args = 1;
		break;
	}
	/* issetugid */
	case 253: {
		*n_args = 0;
		break;
	}
	/* lchown */
	case 254: {
		struct lchown_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->uid; /* int */
		iarg[a++] = p->gid; /* int */
		*n_args = 3;
		break;
	}
	/* lchmod */
	case 274: {
		struct lchmod_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->mode; /* mode_t */
		*n_args = 2;
		break;
	}
	/* lutimes */
	case 276: {
		struct lutimes_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = (intptr_t)p->tptr; /* const struct timeval * */
		*n_args = 2;
		break;
	}
	/* preadv */
	case 289: {
		struct preadv_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->iovp; /* struct iovec * */
		uarg[a++] = p->iovcnt; /* u_int */
		iarg[a++] = p->offset; /* off_t */
		*n_args = 4;
		break;
	}
	/* pwritev */
	case 290: {
		struct pwritev_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->iovp; /* struct iovec * */
		uarg[a++] = p->iovcnt; /* u_int */
		iarg[a++] = p->offset; /* off_t */
		*n_args = 4;
		break;
	}
	/* getsid */
	case 310: {
		struct getsid_args *p = params;
		iarg[a++] = p->pid; /* pid_t */
		*n_args = 1;
		break;
	}
	/* mlockall */
	case 324: {
		struct mlockall_args *p = params;
		iarg[a++] = p->how; /* int */
		*n_args = 1;
		break;
	}
	/* munlockall */
	case 325: {
		*n_args = 0;
		break;
	}
	/* __getcwd */
	case 326: {
		struct __getcwd_args *p = params;
		uarg[a++] = (intptr_t)p->buf; /* char * */
		uarg[a++] = p->buflen; /* size_t */
		*n_args = 2;
		break;
	}
	/* sched_setparam */
	case 327: {
		struct sched_setparam_args *p = params;
		iarg[a++] = p->pid; /* pid_t */
		uarg[a++] = (intptr_t)p->param; /* const struct sched_param * */
		*n_args = 2;
		break;
	}
	/* sched_getparam */
	case 328: {
		struct sched_getparam_args *p = params;
		iarg[a++] = p->pid; /* pid_t */
		uarg[a++] = (intptr_t)p->param; /* struct sched_param * */
		*n_args = 2;
		break;
	}
	/* sched_setscheduler */
	case 329: {
		struct sched_setscheduler_args *p = params;
		iarg[a++] = p->pid; /* pid_t */
		iarg[a++] = p->policy; /* int */
		uarg[a++] = (intptr_t)p->param; /* const struct sched_param * */
		*n_args = 3;
		break;
	}
	/* sched_getscheduler */
	case 330: {
		struct sched_getscheduler_args *p = params;
		iarg[a++] = p->pid; /* pid_t */
		*n_args = 1;
		break;
	}
	/* sched_yield */
	case 331: {
		*n_args = 0;
		break;
	}
	/* orbis_sched_get_priority_max */
	case 332: {
		struct orbis_sched_get_priority_max_args *p = params;
		iarg[a++] = p->policy; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_sched_get_priority_min */
	case 333: {
		struct orbis_sched_get_priority_min_args *p = params;
		iarg[a++] = p->policy; /* int */
		*n_args = 1;
		break;
	}
	/* sched_rr_get_interval */
	case 334: {
		struct sched_rr_get_interval_args *p = params;
		iarg[a++] = p->pid; /* pid_t */
		uarg[a++] = (intptr_t)p->interval; /* struct timespec * */
		*n_args = 2;
		break;
	}
	/* sigprocmask */
	case 340: {
		struct sigprocmask_args *p = params;
		iarg[a++] = p->how; /* int */
		uarg[a++] = (intptr_t)p->set; /* const sigset_t * */
		uarg[a++] = (intptr_t)p->oset; /* sigset_t * */
		*n_args = 3;
		break;
	}
	/* sigsuspend */
	case 341: {
		struct sigsuspend_args *p = params;
		uarg[a++] = (intptr_t)p->sigmask; /* const sigset_t * */
		*n_args = 1;
		break;
	}
	/* sigpending */
	case 343: {
		struct sigpending_args *p = params;
		uarg[a++] = (intptr_t)p->set; /* sigset_t * */
		*n_args = 1;
		break;
	}
	/* sigtimedwait */
	case 345: {
		struct sigtimedwait_args *p = params;
		uarg[a++] = (intptr_t)p->set; /* const sigset_t * */
		uarg[a++] = (intptr_t)p->info; /* struct __siginfo * */
		uarg[a++] = (intptr_t)p->timeout; /* const struct timespec * */
		*n_args = 3;
		break;
	}
	/* sigwaitinfo */
	case 346: {
		struct sigwaitinfo_args *p = params;
		uarg[a++] = (intptr_t)p->set; /* const sigset_t * */
		uarg[a++] = (intptr_t)p->info; /* struct __siginfo * */
		*n_args = 2;
		break;
	}
	/* kqueue */
	case 362: {
		*n_args = 0;
		break;
	}
	/* orbis_kevent */
	case 363: {
		struct orbis_kevent_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->changelist; /* const void * */
		iarg[a++] = p->nchanges; /* int */
		uarg[a++] = (intptr_t)p->eventlist; /* void * */
		iarg[a++] = p->nevents; /* int */
		uarg[a++] = (intptr_t)p->timeout; /* const struct timespec * */
		*n_args = 6;
		break;
	}
	/* orbis_nmount */
	case 378: {
		struct orbis_nmount_args *p = params;
		uarg[a++] = (intptr_t)p->iovp; /* struct iovec * */
		uarg[a++] = p->iovcnt; /* unsigned int */
		iarg[a++] = p->flags; /* int */
		*n_args = 3;
		break;
	}
	/* orbis_mtypeprotect */
	case 379: {
		struct orbis_mtypeprotect_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->type; /* int */
		iarg[a++] = p->prot; /* int */
		*n_args = 4;
		break;
	}
	/* lchflags */
	case 391: {
		struct lchflags_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = p->flags; /* u_long */
		*n_args = 2;
		break;
	}
	/* uuidgen */
	case 392: {
		struct uuidgen_args *p = params;
		uarg[a++] = (intptr_t)p->store; /* struct uuid * */
		iarg[a++] = p->count; /* int */
		*n_args = 2;
		break;
	}
	/* orbis_getfsstat */
	case 395: {
		struct orbis_getfsstat_args *p = params;
		uarg[a++] = (intptr_t)p->buf; /* struct freebsd11_statfs * */
		iarg[a++] = p->bufsize; /* long */
		iarg[a++] = p->mode; /* int */
		*n_args = 3;
		break;
	}
	/* ksem_close */
	case 400: {
		struct ksem_close_args *p = params;
		iarg[a++] = p->id; /* semid_t */
		*n_args = 1;
		break;
	}
	/* ksem_post */
	case 401: {
		struct ksem_post_args *p = params;
		iarg[a++] = p->id; /* semid_t */
		*n_args = 1;
		break;
	}
	/* ksem_wait */
	case 402: {
		struct ksem_wait_args *p = params;
		iarg[a++] = p->id; /* semid_t */
		*n_args = 1;
		break;
	}
	/* ksem_trywait */
	case 403: {
		struct ksem_trywait_args *p = params;
		iarg[a++] = p->id; /* semid_t */
		*n_args = 1;
		break;
	}
	/* ksem_init */
	case 404: {
		struct ksem_init_args *p = params;
		uarg[a++] = (intptr_t)p->idp; /* semid_t * */
		uarg[a++] = p->value; /* unsigned int */
		*n_args = 2;
		break;
	}
	/* ksem_open */
	case 405: {
		struct ksem_open_args *p = params;
		uarg[a++] = (intptr_t)p->idp; /* semid_t * */
		uarg[a++] = (intptr_t)p->name; /* const char * */
		iarg[a++] = p->oflag; /* int */
		iarg[a++] = p->mode; /* mode_t */
		uarg[a++] = p->value; /* unsigned int */
		*n_args = 5;
		break;
	}
	/* ksem_unlink */
	case 406: {
		struct ksem_unlink_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		*n_args = 1;
		break;
	}
	/* ksem_getvalue */
	case 407: {
		struct ksem_getvalue_args *p = params;
		iarg[a++] = p->id; /* semid_t */
		uarg[a++] = (intptr_t)p->val; /* int * */
		*n_args = 2;
		break;
	}
	/* ksem_destroy */
	case 408: {
		struct ksem_destroy_args *p = params;
		iarg[a++] = p->id; /* semid_t */
		*n_args = 1;
		break;
	}
	/* sigaction */
	case 416: {
		struct sigaction_args *p = params;
		iarg[a++] = p->sig; /* int */
		uarg[a++] = (intptr_t)p->act; /* const struct sigaction * */
		uarg[a++] = (intptr_t)p->oact; /* struct sigaction * */
		*n_args = 3;
		break;
	}
	/* orbis_sigreturn */
	case 417: {
		struct orbis_sigreturn_args *p = params;
		uarg[a++] = (intptr_t)p->context; /* const void * */
		*n_args = 1;
		break;
	}
	/* sigwait */
	case 429: {
		struct sigwait_args *p = params;
		uarg[a++] = (intptr_t)p->set; /* const sigset_t * */
		uarg[a++] = (intptr_t)p->sig; /* int * */
		*n_args = 2;
		break;
	}
	/* thr_exit */
	case 431: {
		struct thr_exit_args *p = params;
		uarg[a++] = (intptr_t)p->state; /* long * */
		*n_args = 1;
		break;
	}
	/* thr_self */
	case 432: {
		struct thr_self_args *p = params;
		uarg[a++] = (intptr_t)p->id; /* long * */
		*n_args = 1;
		break;
	}
	/* orbis_thr_kill */
	case 433: {
		struct orbis_thr_kill_args *p = params;
		iarg[a++] = p->id; /* long */
		iarg[a++] = p->sig; /* int */
		*n_args = 2;
		break;
	}
	/* ksem_timedwait */
	case 441: {
		struct ksem_timedwait_args *p = params;
		iarg[a++] = p->id; /* semid_t */
		uarg[a++] = (intptr_t)p->abstime; /* const struct timespec * */
		*n_args = 2;
		break;
	}
	/* thr_suspend */
	case 442: {
		struct thr_suspend_args *p = params;
		uarg[a++] = (intptr_t)p->timeout; /* const struct timespec * */
		*n_args = 1;
		break;
	}
	/* thr_wake */
	case 443: {
		struct thr_wake_args *p = params;
		iarg[a++] = p->id; /* long */
		*n_args = 1;
		break;
	}
	/* orbis_umtx_op */
	case 454: {
		struct orbis_umtx_op_args *p = params;
		uarg[a++] = (intptr_t)p->obj; /* void * */
		iarg[a++] = p->op; /* int */
		uarg[a++] = p->val; /* unsigned long */
		uarg[a++] = (intptr_t)p->uaddr1; /* void * */
		uarg[a++] = (intptr_t)p->uaddr2; /* void * */
		*n_args = 5;
		break;
	}
	/* orbis_thr_new */
	case 455: {
		struct orbis_thr_new_args *p = params;
		uarg[a++] = (intptr_t)p->param; /* struct thr_param * */
		iarg[a++] = p->param_size; /* int */
		*n_args = 2;
		break;
	}
	/* kmq_open */
	case 457: {
		struct kmq_open_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->flags; /* int */
		iarg[a++] = p->mode; /* mode_t */
		uarg[a++] = (intptr_t)p->attr; /* const struct mq_attr * */
		*n_args = 4;
		break;
	}
	/* kmq_setattr */
	case 458: {
		struct kmq_setattr_args *p = params;
		iarg[a++] = p->mqd; /* int */
		uarg[a++] = (intptr_t)p->attr; /* const struct mq_attr * */
		uarg[a++] = (intptr_t)p->oattr; /* struct mq_attr * */
		*n_args = 3;
		break;
	}
	/* kmq_timedreceive */
	case 459: {
		struct kmq_timedreceive_args *p = params;
		iarg[a++] = p->mqd; /* int */
		uarg[a++] = (intptr_t)p->msg_ptr; /* char * */
		uarg[a++] = p->msg_len; /* size_t */
		uarg[a++] = (intptr_t)p->msg_prio; /* unsigned * */
		uarg[a++] = (intptr_t)p->abs_timeout; /* const struct timespec * */
		*n_args = 5;
		break;
	}
	/* kmq_timedsend */
	case 460: {
		struct kmq_timedsend_args *p = params;
		iarg[a++] = p->mqd; /* int */
		uarg[a++] = (intptr_t)p->msg_ptr; /* const char * */
		uarg[a++] = p->msg_len; /* size_t */
		uarg[a++] = p->msg_prio; /* unsigned */
		uarg[a++] = (intptr_t)p->abs_timeout; /* const struct timespec * */
		*n_args = 5;
		break;
	}
	/* kmq_unlink */
	case 462: {
		struct kmq_unlink_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		*n_args = 1;
		break;
	}
	/* orbis_thr_set_name */
	case 464: {
		struct orbis_thr_set_name_args *p = params;
		iarg[a++] = p->id; /* long */
		uarg[a++] = (intptr_t)p->name; /* const char * */
		*n_args = 2;
		break;
	}
	/* orbis_rtprio_thread */
	case 466: {
		struct orbis_rtprio_thread_args *p = params;
		iarg[a++] = p->function; /* int */
		iarg[a++] = p->lwpid; /* lwpid_t */
		uarg[a++] = (intptr_t)p->rtp; /* struct rtprio * */
		*n_args = 3;
		break;
	}
	/* pread */
	case 475: {
		struct pread_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->buf; /* void * */
		uarg[a++] = p->nbyte; /* size_t */
		iarg[a++] = p->offset; /* off_t */
		*n_args = 4;
		break;
	}
	/* pwrite */
	case 476: {
		struct pwrite_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->buf; /* const void * */
		uarg[a++] = p->nbyte; /* size_t */
		iarg[a++] = p->offset; /* off_t */
		*n_args = 4;
		break;
	}
	/* orbis_mmap */
	case 477: {
		struct orbis_mmap_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->prot; /* int */
		iarg[a++] = p->flags; /* int */
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->pos; /* off_t */
		*n_args = 6;
		break;
	}
	/* lseek */
	case 478: {
		struct lseek_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->offset; /* off_t */
		iarg[a++] = p->whence; /* int */
		*n_args = 3;
		break;
	}
	/* truncate */
	case 479: {
		struct truncate_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->length; /* off_t */
		*n_args = 2;
		break;
	}
	/* orbis_ftruncate */
	case 480: {
		struct orbis_ftruncate_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->length; /* off_t */
		*n_args = 2;
		break;
	}
	/* orbis_shm_open */
	case 482: {
		struct orbis_shm_open_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->flags; /* int */
		iarg[a++] = p->mode; /* mode_t */
		*n_args = 3;
		break;
	}
	/* shm_unlink */
	case 483: {
		struct shm_unlink_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		*n_args = 1;
		break;
	}
	/* cpuset */
	case 484: {
		struct cpuset_args *p = params;
		uarg[a++] = (intptr_t)p->setid; /* cpusetid_t * */
		*n_args = 1;
		break;
	}
	/* cpuset_setid */
	case 485: {
		struct cpuset_setid_args *p = params;
		iarg[a++] = p->which; /* cpuwhich_t */
		iarg[a++] = p->id; /* id_t */
		iarg[a++] = p->setid; /* cpusetid_t */
		*n_args = 3;
		break;
	}
	/* cpuset_getid */
	case 486: {
		struct cpuset_getid_args *p = params;
		iarg[a++] = p->level; /* cpulevel_t */
		iarg[a++] = p->which; /* cpuwhich_t */
		iarg[a++] = p->id; /* id_t */
		uarg[a++] = (intptr_t)p->setid; /* cpusetid_t * */
		*n_args = 4;
		break;
	}
	/* cpuset_getaffinity */
	case 487: {
		struct cpuset_getaffinity_args *p = params;
		iarg[a++] = p->level; /* cpulevel_t */
		iarg[a++] = p->which; /* cpuwhich_t */
		iarg[a++] = p->id; /* id_t */
		uarg[a++] = p->cpusetsize; /* size_t */
		uarg[a++] = (intptr_t)p->mask; /* cpuset_t * */
		*n_args = 5;
		break;
	}
	/* orbis_cpuset_setaffinity */
	case 488: {
		struct orbis_cpuset_setaffinity_args *p = params;
		iarg[a++] = p->level; /* cpulevel_t */
		iarg[a++] = p->which; /* cpuwhich_t */
		iarg[a++] = p->id; /* id_t */
		uarg[a++] = p->cpusetsize; /* size_t */
		uarg[a++] = (intptr_t)p->mask; /* const cpuset_t * */
		*n_args = 5;
		break;
	}
	/* fchmodat */
	case 490: {
		struct fchmodat_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->mode; /* mode_t */
		iarg[a++] = p->flag; /* int */
		*n_args = 4;
		break;
	}
	/* fchownat */
	case 491: {
		struct fchownat_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = p->uid; /* uid_t */
		iarg[a++] = p->gid; /* gid_t */
		iarg[a++] = p->flag; /* int */
		*n_args = 5;
		break;
	}
	/* futimesat */
	case 494: {
		struct futimesat_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = (intptr_t)p->times; /* const struct timeval * */
		*n_args = 3;
		break;
	}
	/* linkat */
	case 495: {
		struct linkat_args *p = params;
		iarg[a++] = p->fd1; /* int */
		uarg[a++] = (intptr_t)p->path1; /* const char * */
		iarg[a++] = p->fd2; /* int */
		uarg[a++] = (intptr_t)p->path2; /* const char * */
		iarg[a++] = p->flag; /* int */
		*n_args = 5;
		break;
	}
	/* mkdirat */
	case 496: {
		struct mkdirat_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->mode; /* mode_t */
		*n_args = 3;
		break;
	}
	/* openat */
	case 499: {
		struct openat_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->flag; /* int */
		iarg[a++] = p->mode; /* mode_t */
		*n_args = 4;
		break;
	}
	/* renameat */
	case 501: {
		struct renameat_args *p = params;
		iarg[a++] = p->oldfd; /* int */
		uarg[a++] = (intptr_t)p->old; /* const char * */
		iarg[a++] = p->newfd; /* int */
		uarg[a++] = (intptr_t)p->new; /* const char * */
		*n_args = 4;
		break;
	}
	/* symlinkat */
	case 502: {
		struct symlinkat_args *p = params;
		uarg[a++] = (intptr_t)p->path1; /* const char * */
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->path2; /* const char * */
		*n_args = 3;
		break;
	}
	/* unlinkat */
	case 503: {
		struct unlinkat_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->flag; /* int */
		*n_args = 3;
		break;
	}
	/* pselect */
	case 522: {
		struct pselect_args *p = params;
		iarg[a++] = p->nd; /* int */
		uarg[a++] = (intptr_t)p->in; /* fd_set * */
		uarg[a++] = (intptr_t)p->ou; /* fd_set * */
		uarg[a++] = (intptr_t)p->ex; /* fd_set * */
		uarg[a++] = (intptr_t)p->ts; /* const struct timespec * */
		uarg[a++] = (intptr_t)p->sm; /* const sigset_t * */
		*n_args = 6;
		break;
	}
	/* orbis_regmgr_call */
	case 532: {
		struct orbis_regmgr_call_args *p = params;
		iarg[a++] = p->op; /* int */
		iarg[a++] = p->id; /* int */
		uarg[a++] = (intptr_t)p->result; /* int * */
		uarg[a++] = (intptr_t)p->value; /* void * */
		uarg[a++] = p->len; /* size_t */
		*n_args = 5;
		break;
	}
	/* orbis_evf_create */
	case 538: {
		struct orbis_evf_create_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		uarg[a++] = p->attr; /* uint32_t */
		uarg[a++] = p->bits; /* uint64_t */
		*n_args = 3;
		break;
	}
	/* orbis_evf_delete */
	case 539: {
		struct orbis_evf_delete_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		*n_args = 1;
		break;
	}
	/* orbis_evf_open */
	case 540: {
		struct orbis_evf_open_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		*n_args = 1;
		break;
	}
	/* orbis_evf_close */
	case 541: {
		struct orbis_evf_close_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		*n_args = 1;
		break;
	}
	/* orbis_evf_wait */
	case 542: {
		struct orbis_evf_wait_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		uarg[a++] = p->bits; /* uint64_t */
		uarg[a++] = p->mode; /* uint32_t */
		uarg[a++] = (intptr_t)p->result; /* uint64_t * */
		uarg[a++] = (intptr_t)p->timeout; /* uint32_t * */
		*n_args = 5;
		break;
	}
	/* orbis_evf_trywait */
	case 543: {
		struct orbis_evf_trywait_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		uarg[a++] = p->bits; /* uint64_t */
		uarg[a++] = p->mode; /* uint32_t */
		uarg[a++] = (intptr_t)p->result; /* uint64_t * */
		*n_args = 4;
		break;
	}
	/* orbis_evf_set */
	case 544: {
		struct orbis_evf_set_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		uarg[a++] = p->bits; /* uint64_t */
		*n_args = 2;
		break;
	}
	/* orbis_evf_clear */
	case 545: {
		struct orbis_evf_clear_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		uarg[a++] = p->bits; /* uint64_t */
		*n_args = 2;
		break;
	}
	/* orbis_evf_cancel */
	case 546: {
		struct orbis_evf_cancel_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		uarg[a++] = p->bits; /* uint64_t */
		uarg[a++] = (intptr_t)p->count; /* int * */
		*n_args = 3;
		break;
	}
	/* orbis_batch_map */
	case 548: {
		struct orbis_batch_map_args *p = params;
		iarg[a++] = p->fd; /* int */
		iarg[a++] = p->flags; /* int */
		uarg[a++] = (intptr_t)p->entries; /* void * */
		iarg[a++] = p->count; /* int */
		uarg[a++] = (intptr_t)p->done; /* int * */
		*n_args = 5;
		break;
	}
	/* orbis_osem_create */
	case 549: {
		struct orbis_osem_create_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		uarg[a++] = p->attr; /* uint32_t */
		iarg[a++] = p->init; /* int */
		iarg[a++] = p->max; /* int */
		*n_args = 4;
		break;
	}
	/* orbis_osem_delete */
	case 550: {
		struct orbis_osem_delete_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		*n_args = 1;
		break;
	}
	/* orbis_osem_open */
	case 551: {
		struct orbis_osem_open_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		*n_args = 1;
		break;
	}
	/* orbis_osem_close */
	case 552: {
		struct orbis_osem_close_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		*n_args = 1;
		break;
	}
	/* orbis_osem_wait */
	case 553: {
		struct orbis_osem_wait_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		iarg[a++] = p->need; /* int */
		uarg[a++] = (intptr_t)p->timeout; /* uint32_t * */
		*n_args = 3;
		break;
	}
	/* orbis_osem_trywait */
	case 554: {
		struct orbis_osem_trywait_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		iarg[a++] = p->need; /* int */
		*n_args = 2;
		break;
	}
	/* orbis_osem_post */
	case 555: {
		struct orbis_osem_post_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		iarg[a++] = p->count; /* int */
		*n_args = 2;
		break;
	}
	/* orbis_osem_cancel */
	case 556: {
		struct orbis_osem_cancel_args *p = params;
		uarg[a++] = p->id; /* uint32_t */
		iarg[a++] = p->count; /* int */
		uarg[a++] = (intptr_t)p->waiters; /* int * */
		*n_args = 3;
		break;
	}
	/* orbis_namedobj_create */
	case 557: {
		struct orbis_namedobj_create_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		uarg[a++] = (intptr_t)p->object; /* uintptr_t */
		iarg[a++] = p->type; /* int */
		*n_args = 3;
		break;
	}
	/* orbis_namedobj_delete */
	case 558: {
		struct orbis_namedobj_delete_args *p = params;
		iarg[a++] = p->id; /* int */
		iarg[a++] = p->type; /* int */
		*n_args = 2;
		break;
	}
	/* orbis_suspend_process */
	case 561: {
		struct orbis_suspend_process_args *p = params;
		iarg[a++] = p->pid; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_resume_process */
	case 562: {
		struct orbis_resume_process_args *p = params;
		iarg[a++] = p->pid; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_budget_create */
	case 568: {
		struct orbis_budget_create_args *p = params;
		uarg[a++] = (intptr_t)p->name; /* const char * */
		iarg[a++] = p->ptype; /* int */
		uarg[a++] = (intptr_t)p->entries; /* const void * */
		iarg[a++] = p->count; /* int */
		uarg[a++] = (intptr_t)p->granted; /* void * */
		*n_args = 5;
		break;
	}
	/* orbis_budget_delete */
	case 569: {
		struct orbis_budget_delete_args *p = params;
		iarg[a++] = p->id; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_budget_get */
	case 570: {
		struct orbis_budget_get_args *p = params;
		iarg[a++] = p->id; /* int */
		uarg[a++] = (intptr_t)p->entries; /* void * */
		uarg[a++] = (intptr_t)p->count; /* int * */
		*n_args = 3;
		break;
	}
	/* orbis_budget_set */
	case 571: {
		struct orbis_budget_set_args *p = params;
		iarg[a++] = p->id; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_virtual_query */
	case 572: {
		struct orbis_virtual_query_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* const void * */
		iarg[a++] = p->flags; /* int */
		uarg[a++] = (intptr_t)p->info; /* void * */
		uarg[a++] = p->size; /* size_t */
		*n_args = 4;
		break;
	}
	/* orbis_is_in_sandbox */
	case 585: {
		*n_args = 0;
		break;
	}
	/* orbis_dmem_container */
	case 586: {
		struct orbis_dmem_container_args *p = params;
		iarg[a++] = p->container; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_get_authinfo */
	case 587: {
		struct orbis_get_authinfo_args *p = params;
		iarg[a++] = p->pid; /* int */
		uarg[a++] = (intptr_t)p->info; /* void * */
		*n_args = 2;
		break;
	}
	/* orbis_mname */
	case 588: {
		struct orbis_mname_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		uarg[a++] = (intptr_t)p->name; /* const char * */
		*n_args = 3;
		break;
	}
	/* dynlib_dlsym */
	case 591: {
		struct dynlib_dlsym_args *p = params;
		iarg[a++] = p->handle; /* int */
		uarg[a++] = (intptr_t)p->name; /* const char * */
		uarg[a++] = (intptr_t)p->addr; /* void ** */
		*n_args = 3;
		break;
	}
	/* dynlib_get_list */
	case 592: {
		struct dynlib_get_list_args *p = params;
		uarg[a++] = (intptr_t)p->handles; /* int * */
		uarg[a++] = p->max; /* size_t */
		uarg[a++] = (intptr_t)p->count; /* size_t * */
		*n_args = 3;
		break;
	}
	/* dynlib_get_info */
	case 593: {
		struct dynlib_get_info_args *p = params;
		iarg[a++] = p->handle; /* int */
		uarg[a++] = (intptr_t)p->info; /* void * */
		*n_args = 2;
		break;
	}
	/* dynlib_load_prx */
	case 594: {
		struct dynlib_load_prx_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		iarg[a++] = p->flags; /* int */
		uarg[a++] = (intptr_t)p->handle; /* int * */
		iarg[a++] = p->unused; /* int */
		*n_args = 4;
		break;
	}
	/* dynlib_unload_prx */
	case 595: {
		struct dynlib_unload_prx_args *p = params;
		iarg[a++] = p->handle; /* int */
		iarg[a++] = p->flags; /* int */
		iarg[a++] = p->unused; /* int */
		*n_args = 3;
		break;
	}
	/* dynlib_do_copy_relocations */
	case 596: {
		*n_args = 0;
		break;
	}
	/* dynlib_get_proc_param */
	case 598: {
		struct dynlib_get_proc_param_args *p = params;
		uarg[a++] = (intptr_t)p->param; /* void ** */
		uarg[a++] = (intptr_t)p->size; /* size_t * */
		*n_args = 2;
		break;
	}
	/* dynlib_process_needed_and_relocate */
	case 599: {
		*n_args = 0;
		break;
	}
	/* orbis_sandbox_path */
	case 600: {
		struct orbis_sandbox_path_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		*n_args = 1;
		break;
	}
	/* orbis_mdbg_service */
	case 601: {
		struct orbis_mdbg_service_args *p = params;
		iarg[a++] = p->op; /* int */
		uarg[a++] = (intptr_t)p->arg1; /* const void * */
		uarg[a++] = (intptr_t)p->arg2; /* const void * */
		*n_args = 3;
		break;
	}
	/* orbis_randomized_path */
	case 602: {
		struct orbis_randomized_path_args *p = params;
		uarg[a++] = (intptr_t)p->word; /* const char * */
		uarg[a++] = (intptr_t)p->buf; /* char * */
		uarg[a++] = (intptr_t)p->len; /* size_t * */
		*n_args = 3;
		break;
	}
	/* orbis_rdup */
	case 603: {
		struct orbis_rdup_args *p = params;
		iarg[a++] = p->pid; /* int */
		iarg[a++] = p->fd; /* int */
		*n_args = 2;
		break;
	}
	/* orbis_workaround8849 */
	case 605: {
		struct orbis_workaround8849_args *p = params;
		iarg[a++] = p->id; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_get_self_auth_info */
	case 607: {
		struct orbis_get_self_auth_info_args *p = params;
		uarg[a++] = (intptr_t)p->path; /* const char * */
		uarg[a++] = (intptr_t)p->info; /* void * */
		*n_args = 2;
		break;
	}
	/* dynlib_get_info_ex */
	case 608: {
		struct dynlib_get_info_ex_args *p = params;
		iarg[a++] = p->handle; /* int */
		iarg[a++] = p->flags; /* int */
		uarg[a++] = (intptr_t)p->info; /* void * */
		*n_args = 3;
		break;
	}
	/* orbis_budget_getid */
	case 609: {
		*n_args = 0;
		break;
	}
	/* orbis_budget_get_ptype */
	case 610: {
		struct orbis_budget_get_ptype_args *p = params;
		iarg[a++] = p->pid; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_get_proc_type_info */
	case 612: {
		struct orbis_get_proc_type_info_args *p = params;
		uarg[a++] = (intptr_t)p->info; /* void * */
		*n_args = 1;
		break;
	}
	/* orbis_prepare_to_suspend_process */
	case 614: {
		struct orbis_prepare_to_suspend_process_args *p = params;
		iarg[a++] = p->pid; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_get_resident_fmem_count */
	case 615: {
		struct orbis_get_resident_fmem_count_args *p = params;
		iarg[a++] = p->pid; /* int */
		uarg[a++] = (intptr_t)p->resident; /* uint64_t * */
		uarg[a++] = (intptr_t)p->total; /* uint64_t * */
		*n_args = 3;
		break;
	}
	/* orbis_thr_get_name */
	case 616: {
		struct orbis_thr_get_name_args *p = params;
		iarg[a++] = p->id; /* int */
		uarg[a++] = (intptr_t)p->name; /* char * */
		*n_args = 2;
		break;
	}
	/* orbis_ipmimgr_call */
	case 622: {
		struct orbis_ipmimgr_call_args *p = params;
		uarg[a++] = p->op; /* uint32_t */
		uarg[a++] = p->kid; /* uint32_t */
		uarg[a++] = (intptr_t)p->result; /* int32_t * */
		uarg[a++] = (intptr_t)p->args; /* const void * */
		uarg[a++] = p->args_size; /* size_t */
		uarg[a++] = p->cookie; /* uint64_t */
		*n_args = 6;
		break;
	}
	/* orbis_mmap_dmem */
	case 628: {
		struct orbis_mmap_dmem_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->type; /* int */
		iarg[a++] = p->prot; /* int */
		iarg[a++] = p->flags; /* int */
		iarg[a++] = p->pos; /* off_t */
		*n_args = 6;
		break;
	}
	/* orbis_thr_suspend_ucontext */
	case 632: {
		struct orbis_thr_suspend_ucontext_args *p = params;
		iarg[a++] = p->tid; /* long */
		*n_args = 1;
		break;
	}
	/* orbis_thr_resume_ucontext */
	case 633: {
		struct orbis_thr_resume_ucontext_args *p = params;
		iarg[a++] = p->tid; /* long */
		*n_args = 1;
		break;
	}
	/* orbis_thr_get_ucontext */
	case 634: {
		struct orbis_thr_get_ucontext_args *p = params;
		iarg[a++] = p->tid; /* long */
		uarg[a++] = (intptr_t)p->context; /* void * */
		*n_args = 2;
		break;
	}
	/* orbis_set_timezone_info */
	case 636: {
		struct orbis_set_timezone_info_args *p = params;
		uarg[a++] = (intptr_t)p->records; /* const void * */
		uarg[a++] = p->count; /* uint32_t */
		*n_args = 2;
		break;
	}
	/* orbis_utc_to_localtime */
	case 638: {
		struct orbis_utc_to_localtime_args *p = params;
		iarg[a++] = p->seconds; /* int64_t */
		uarg[a++] = (intptr_t)p->converted; /* int64_t * */
		uarg[a++] = (intptr_t)p->info; /* void * */
		uarg[a++] = (intptr_t)p->offset; /* int32_t * */
		*n_args = 4;
		break;
	}
	/* orbis_localtime_to_utc */
	case 639: {
		struct orbis_localtime_to_utc_args *p = params;
		iarg[a++] = p->seconds; /* int64_t */
		iarg[a++] = p->hint; /* int */
		uarg[a++] = (intptr_t)p->converted; /* int64_t * */
		uarg[a++] = (intptr_t)p->info; /* void * */
		uarg[a++] = (intptr_t)p->offset; /* int32_t * */
		*n_args = 5;
		break;
	}
	/* orbis_enable_dmem_aliasing */
	case 643: {
		struct orbis_enable_dmem_aliasing_args *p = params;
		iarg[a++] = p->mode; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_app_state_change */
	case 648: {
		struct orbis_app_state_change_args *p = params;
		iarg[a++] = p->state; /* int */
		*n_args = 1;
		break;
	}
	/* dynlib_get_obj_member */
	case 649: {
		struct dynlib_get_obj_member_args *p = params;
		iarg[a++] = p->handle; /* int */
		iarg[a++] = p->index; /* int */
		uarg[a++] = (intptr_t)p->out; /* void ** */
		*n_args = 3;
		break;
	}
	/* orbis_budget_get_ptype_of_budget */
	case 650: {
		struct orbis_budget_get_ptype_of_budget_args *p = params;
		iarg[a++] = p->id; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_prepare_to_resume_process */
	case 651: {
		struct orbis_prepare_to_resume_process_args *p = params;
		iarg[a++] = p->pid; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_blockpool_open */
	case 653: {
		struct orbis_blockpool_open_args *p = params;
		iarg[a++] = p->flags; /* int */
		*n_args = 1;
		break;
	}
	/* orbis_blockpool_map */
	case 654: {
		struct orbis_blockpool_map_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->type; /* int */
		iarg[a++] = p->prot; /* int */
		iarg[a++] = p->flags; /* int */
		*n_args = 5;
		break;
	}
	/* orbis_blockpool_unmap */
	case 655: {
		struct orbis_blockpool_unmap_args *p = params;
		uarg[a++] = (intptr_t)p->addr; /* void * */
		uarg[a++] = p->len; /* size_t */
		iarg[a++] = p->flags; /* int */
		*n_args = 3;
		break;
	}
	/* dynlib_get_list2 */
	case 659: {
		struct dynlib_get_list2_args *p = params;
		uarg[a++] = (intptr_t)p->handles; /* int * */
		uarg[a++] = p->max; /* size_t */
		uarg[a++] = (intptr_t)p->count; /* size_t * */
		*n_args = 3;
		break;
	}
	/* dynlib_get_info2 */
	case 660: {
		struct dynlib_get_info2_args *p = params;
		iarg[a++] = p->handle; /* int */
		uarg[a++] = (intptr_t)p->info; /* void * */
		*n_args = 2;
		break;
	}
	/* orbis_reserve_2mb_page */
	case 675: {
		struct orbis_reserve_2mb_page_args *p = params;
		uarg[a++] = p->amount; /* uint64_t */
		iarg[a++] = p->mode; /* int */
		*n_args = 2;
		break;
	}
	default:
		*n_args = 0;
		break;
	};
}
static void
systrace_entry_setargdesc(int sysnum, int ndx, char *desc, size_t descsz)
{
	const char *p = NULL;
	switch (sysnum) {
	/* _exit */
	case 1:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_fork */
	case 2:
		break;
	/* read */
	case 3:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland void *";
			break;
		case 2:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* write */
	case 4:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const void *";
			break;
		case 2:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* open */
	case 5:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* close */
	case 6:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* wait4 */
	case 7:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland int *";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "userland struct rusage *";
			break;
		default:
			break;
		};
		break;
	/* link */
	case 9:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* unlink */
	case 10:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* chdir */
	case 12:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* fchdir */
	case 13:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* chmod */
	case 15:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* chown */
	case 16:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* getpid */
	case 20:
		break;
	/* orbis_unmount */
	case 22:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* setuid */
	case 23:
		switch (ndx) {
		case 0:
			p = "uid_t";
			break;
		default:
			break;
		};
		break;
	/* getuid */
	case 24:
		break;
	/* geteuid */
	case 25:
		break;
	/* recvmsg */
	case 27:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland struct msghdr *";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* sendmsg */
	case 28:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const struct msghdr *";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* recvfrom */
	case 29:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland void *";
			break;
		case 2:
			p = "size_t";
			break;
		case 3:
			p = "int";
			break;
		case 4:
			p = "userland struct sockaddr *";
			break;
		case 5:
			p = "userland __socklen_t *";
			break;
		default:
			break;
		};
		break;
	/* accept */
	case 30:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland struct sockaddr *";
			break;
		case 2:
			p = "userland __socklen_t *";
			break;
		default:
			break;
		};
		break;
	/* getpeername */
	case 31:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland struct sockaddr *";
			break;
		case 2:
			p = "userland __socklen_t *";
			break;
		default:
			break;
		};
		break;
	/* getsockname */
	case 32:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland struct sockaddr *";
			break;
		case 2:
			p = "userland __socklen_t *";
			break;
		default:
			break;
		};
		break;
	/* access */
	case 33:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* chflags */
	case 34:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "u_long";
			break;
		default:
			break;
		};
		break;
	/* fchflags */
	case 35:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "u_long";
			break;
		default:
			break;
		};
		break;
	/* sync */
	case 36:
		break;
	/* kill */
	case 37:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* getppid */
	case 39:
		break;
	/* dup */
	case 41:
		switch (ndx) {
		case 0:
			p = "u_int";
			break;
		default:
			break;
		};
		break;
	/* getegid */
	case 43:
		break;
	/* getgid */
	case 47:
		break;
	/* getlogin */
	case 49:
		switch (ndx) {
		case 0:
			p = "userland char *";
			break;
		case 1:
			p = "u_int";
			break;
		default:
			break;
		};
		break;
	/* sigaltstack */
	case 53:
		switch (ndx) {
		case 0:
			p = "userland const struct sigaltstack *";
			break;
		case 1:
			p = "userland struct sigaltstack *";
			break;
		default:
			break;
		};
		break;
	/* orbis_ioctl */
	case 54:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "u_long";
			break;
		case 2:
			p = "userland char *";
			break;
		default:
			break;
		};
		break;
	/* orbis_reboot */
	case 55:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* symlink */
	case 57:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* readlink */
	case 58:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland char *";
			break;
		case 2:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* execve */
	case 59:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland char **";
			break;
		case 2:
			p = "userland char **";
			break;
		default:
			break;
		};
		break;
	/* umask */
	case 60:
		switch (ndx) {
		case 0:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_chroot */
	case 61:
		switch (ndx) {
		case 0:
			p = "userland char *";
			break;
		default:
			break;
		};
		break;
	/* orbis_vfork */
	case 66:
		break;
	/* orbis_munmap */
	case 73:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_mprotect */
	case 74:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* madvise */
	case 75:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_mincore */
	case 78:
		switch (ndx) {
		case 0:
			p = "userland const void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "userland char *";
			break;
		default:
			break;
		};
		break;
	/* getitimer */
	case 86:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland struct itimerval *";
			break;
		default:
			break;
		};
		break;
	/* getdtablesize */
	case 89:
		break;
	/* dup2 */
	case 90:
		switch (ndx) {
		case 0:
			p = "u_int";
			break;
		case 1:
			p = "u_int";
			break;
		default:
			break;
		};
		break;
	/* fcntl */
	case 92:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "intptr_t";
			break;
		default:
			break;
		};
		break;
	/* select */
	case 93:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland fd_set *";
			break;
		case 2:
			p = "userland fd_set *";
			break;
		case 3:
			p = "userland fd_set *";
			break;
		case 4:
			p = "userland struct timeval *";
			break;
		default:
			break;
		};
		break;
	/* fsync */
	case 95:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* setpriority */
	case 96:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* socket */
	case 97:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* connect */
	case 98:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const struct sockaddr *";
			break;
		case 2:
			p = "__socklen_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_netcontrol */
	case 99:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland void *";
			break;
		case 3:
			p = "unsigned int";
			break;
		default:
			break;
		};
		break;
	/* getpriority */
	case 100:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* bind */
	case 104:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const struct sockaddr *";
			break;
		case 2:
			p = "__socklen_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_setsockopt */
	case 105:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "userland const void *";
			break;
		case 4:
			p = "__socklen_t";
			break;
		default:
			break;
		};
		break;
	/* listen */
	case 106:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_socketex */
	case 113:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_socketclose */
	case 114:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* gettimeofday */
	case 116:
		switch (ndx) {
		case 0:
			p = "userland struct timeval *";
			break;
		case 1:
			p = "userland struct timezone *";
			break;
		default:
			break;
		};
		break;
	/* getrusage */
	case 117:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland struct rusage *";
			break;
		default:
			break;
		};
		break;
	/* orbis_getsockopt */
	case 118:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "userland void *";
			break;
		case 4:
			p = "userland __socklen_t *";
			break;
		default:
			break;
		};
		break;
	/* readv */
	case 120:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const struct iovec *";
			break;
		case 2:
			p = "u_int";
			break;
		default:
			break;
		};
		break;
	/* writev */
	case 121:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const struct iovec *";
			break;
		case 2:
			p = "u_int";
			break;
		default:
			break;
		};
		break;
	/* fchown */
	case 123:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* fchmod */
	case 124:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_netgetiflist */
	case 125:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* setreuid */
	case 126:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* setregid */
	case 127:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* rename */
	case 128:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* flock */
	case 131:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* sendto */
	case 133:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const void *";
			break;
		case 2:
			p = "size_t";
			break;
		case 3:
			p = "int";
			break;
		case 4:
			p = "userland const struct sockaddr *";
			break;
		case 5:
			p = "__socklen_t";
			break;
		default:
			break;
		};
		break;
	/* shutdown */
	case 134:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* socketpair */
	case 135:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "userland int *";
			break;
		default:
			break;
		};
		break;
	/* mkdir */
	case 136:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* rmdir */
	case 137:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* utimes */
	case 138:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland const struct timeval *";
			break;
		default:
			break;
		};
		break;
	/* orbis_kqueueex */
	case 141:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* setsid */
	case 147:
		break;
	/* orbis_sysarch */
	case 165:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland char *";
			break;
		default:
			break;
		};
		break;
	/* setegid */
	case 182:
		switch (ndx) {
		case 0:
			p = "gid_t";
			break;
		default:
			break;
		};
		break;
	/* seteuid */
	case 183:
		switch (ndx) {
		case 0:
			p = "uid_t";
			break;
		default:
			break;
		};
		break;
	/* pathconf */
	case 191:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* fpathconf */
	case 192:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* getrlimit */
	case 194:
		switch (ndx) {
		case 0:
			p = "u_int";
			break;
		case 1:
			p = "userland struct rlimit *";
			break;
		default:
			break;
		};
		break;
	/* setrlimit */
	case 195:
		switch (ndx) {
		case 0:
			p = "u_int";
			break;
		case 1:
			p = "userland struct rlimit *";
			break;
		default:
			break;
		};
		break;
	/* orbis_sysctl */
	case 202:
		switch (ndx) {
		case 0:
			p = "userland const int *";
			break;
		case 1:
			p = "u_int";
			break;
		case 2:
			p = "userland void *";
			break;
		case 3:
			p = "userland size_t *";
			break;
		case 4:
			p = "userland const void *";
			break;
		case 5:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* mlock */
	case 203:
		switch (ndx) {
		case 0:
			p = "userland const void *";
			break;
		case 1:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* munlock */
	case 204:
		switch (ndx) {
		case 0:
			p = "userland const void *";
			break;
		case 1:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* futimes */
	case 206:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const struct timeval *";
			break;
		default:
			break;
		};
		break;
	/* poll */
	case 209:
		switch (ndx) {
		case 0:
			p = "userland struct pollfd *";
			break;
		case 1:
			p = "u_int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_clock_gettime */
	case 232:
		switch (ndx) {
		case 0:
			p = "clockid_t";
			break;
		case 1:
			p = "userland struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* orbis_clock_getres */
	case 234:
		switch (ndx) {
		case 0:
			p = "clockid_t";
			break;
		case 1:
			p = "userland struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* nanosleep */
	case 240:
		switch (ndx) {
		case 0:
			p = "userland const struct timespec *";
			break;
		case 1:
			p = "userland struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* orbis_rfork */
	case 251:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* issetugid */
	case 253:
		break;
	/* lchown */
	case 254:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* lchmod */
	case 274:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* lutimes */
	case 276:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland const struct timeval *";
			break;
		default:
			break;
		};
		break;
	/* preadv */
	case 289:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland struct iovec *";
			break;
		case 2:
			p = "u_int";
			break;
		case 3:
			p = "off_t";
			break;
		default:
			break;
		};
		break;
	/* pwritev */
	case 290:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland struct iovec *";
			break;
		case 2:
			p = "u_int";
			break;
		case 3:
			p = "off_t";
			break;
		default:
			break;
		};
		break;
	/* getsid */
	case 310:
		switch (ndx) {
		case 0:
			p = "pid_t";
			break;
		default:
			break;
		};
		break;
	/* mlockall */
	case 324:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* munlockall */
	case 325:
		break;
	/* __getcwd */
	case 326:
		switch (ndx) {
		case 0:
			p = "userland char *";
			break;
		case 1:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* sched_setparam */
	case 327:
		switch (ndx) {
		case 0:
			p = "pid_t";
			break;
		case 1:
			p = "userland const struct sched_param *";
			break;
		default:
			break;
		};
		break;
	/* sched_getparam */
	case 328:
		switch (ndx) {
		case 0:
			p = "pid_t";
			break;
		case 1:
			p = "userland struct sched_param *";
			break;
		default:
			break;
		};
		break;
	/* sched_setscheduler */
	case 329:
		switch (ndx) {
		case 0:
			p = "pid_t";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland const struct sched_param *";
			break;
		default:
			break;
		};
		break;
	/* sched_getscheduler */
	case 330:
		switch (ndx) {
		case 0:
			p = "pid_t";
			break;
		default:
			break;
		};
		break;
	/* sched_yield */
	case 331:
		break;
	/* orbis_sched_get_priority_max */
	case 332:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_sched_get_priority_min */
	case 333:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* sched_rr_get_interval */
	case 334:
		switch (ndx) {
		case 0:
			p = "pid_t";
			break;
		case 1:
			p = "userland struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* sigprocmask */
	case 340:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const sigset_t *";
			break;
		case 2:
			p = "userland sigset_t *";
			break;
		default:
			break;
		};
		break;
	/* sigsuspend */
	case 341:
		switch (ndx) {
		case 0:
			p = "userland const sigset_t *";
			break;
		default:
			break;
		};
		break;
	/* sigpending */
	case 343:
		switch (ndx) {
		case 0:
			p = "userland sigset_t *";
			break;
		default:
			break;
		};
		break;
	/* sigtimedwait */
	case 345:
		switch (ndx) {
		case 0:
			p = "userland const sigset_t *";
			break;
		case 1:
			p = "userland struct __siginfo *";
			break;
		case 2:
			p = "userland const struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* sigwaitinfo */
	case 346:
		switch (ndx) {
		case 0:
			p = "userland const sigset_t *";
			break;
		case 1:
			p = "userland struct __siginfo *";
			break;
		default:
			break;
		};
		break;
	/* kqueue */
	case 362:
		break;
	/* orbis_kevent */
	case 363:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const void *";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "userland void *";
			break;
		case 4:
			p = "int";
			break;
		case 5:
			p = "userland const struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* orbis_nmount */
	case 378:
		switch (ndx) {
		case 0:
			p = "userland struct iovec *";
			break;
		case 1:
			p = "unsigned int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_mtypeprotect */
	case 379:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* lchflags */
	case 391:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "u_long";
			break;
		default:
			break;
		};
		break;
	/* uuidgen */
	case 392:
		switch (ndx) {
		case 0:
			p = "userland struct uuid *";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_getfsstat */
	case 395:
		switch (ndx) {
		case 0:
			p = "userland struct freebsd11_statfs *";
			break;
		case 1:
			p = "long";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* ksem_close */
	case 400:
		switch (ndx) {
		case 0:
			p = "semid_t";
			break;
		default:
			break;
		};
		break;
	/* ksem_post */
	case 401:
		switch (ndx) {
		case 0:
			p = "semid_t";
			break;
		default:
			break;
		};
		break;
	/* ksem_wait */
	case 402:
		switch (ndx) {
		case 0:
			p = "semid_t";
			break;
		default:
			break;
		};
		break;
	/* ksem_trywait */
	case 403:
		switch (ndx) {
		case 0:
			p = "semid_t";
			break;
		default:
			break;
		};
		break;
	/* ksem_init */
	case 404:
		switch (ndx) {
		case 0:
			p = "userland semid_t *";
			break;
		case 1:
			p = "unsigned int";
			break;
		default:
			break;
		};
		break;
	/* ksem_open */
	case 405:
		switch (ndx) {
		case 0:
			p = "userland semid_t *";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "mode_t";
			break;
		case 4:
			p = "unsigned int";
			break;
		default:
			break;
		};
		break;
	/* ksem_unlink */
	case 406:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* ksem_getvalue */
	case 407:
		switch (ndx) {
		case 0:
			p = "semid_t";
			break;
		case 1:
			p = "userland int *";
			break;
		default:
			break;
		};
		break;
	/* ksem_destroy */
	case 408:
		switch (ndx) {
		case 0:
			p = "semid_t";
			break;
		default:
			break;
		};
		break;
	/* sigaction */
	case 416:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const struct sigaction *";
			break;
		case 2:
			p = "userland struct sigaction *";
			break;
		default:
			break;
		};
		break;
	/* orbis_sigreturn */
	case 417:
		switch (ndx) {
		case 0:
			p = "userland const void *";
			break;
		default:
			break;
		};
		break;
	/* sigwait */
	case 429:
		switch (ndx) {
		case 0:
			p = "userland const sigset_t *";
			break;
		case 1:
			p = "userland int *";
			break;
		default:
			break;
		};
		break;
	/* thr_exit */
	case 431:
		switch (ndx) {
		case 0:
			p = "userland long *";
			break;
		default:
			break;
		};
		break;
	/* thr_self */
	case 432:
		switch (ndx) {
		case 0:
			p = "userland long *";
			break;
		default:
			break;
		};
		break;
	/* orbis_thr_kill */
	case 433:
		switch (ndx) {
		case 0:
			p = "long";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* ksem_timedwait */
	case 441:
		switch (ndx) {
		case 0:
			p = "semid_t";
			break;
		case 1:
			p = "userland const struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* thr_suspend */
	case 442:
		switch (ndx) {
		case 0:
			p = "userland const struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* thr_wake */
	case 443:
		switch (ndx) {
		case 0:
			p = "long";
			break;
		default:
			break;
		};
		break;
	/* orbis_umtx_op */
	case 454:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "unsigned long";
			break;
		case 3:
			p = "userland void *";
			break;
		case 4:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* orbis_thr_new */
	case 455:
		switch (ndx) {
		case 0:
			p = "userland struct thr_param *";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* kmq_open */
	case 457:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "mode_t";
			break;
		case 3:
			p = "userland const struct mq_attr *";
			break;
		default:
			break;
		};
		break;
	/* kmq_setattr */
	case 458:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const struct mq_attr *";
			break;
		case 2:
			p = "userland struct mq_attr *";
			break;
		default:
			break;
		};
		break;
	/* kmq_timedreceive */
	case 459:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland char *";
			break;
		case 2:
			p = "size_t";
			break;
		case 3:
			p = "userland unsigned *";
			break;
		case 4:
			p = "userland const struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* kmq_timedsend */
	case 460:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "size_t";
			break;
		case 3:
			p = "unsigned";
			break;
		case 4:
			p = "userland const struct timespec *";
			break;
		default:
			break;
		};
		break;
	/* kmq_unlink */
	case 462:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* orbis_thr_set_name */
	case 464:
		switch (ndx) {
		case 0:
			p = "long";
			break;
		case 1:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* orbis_rtprio_thread */
	case 466:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "lwpid_t";
			break;
		case 2:
			p = "userland struct rtprio *";
			break;
		default:
			break;
		};
		break;
	/* pread */
	case 475:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland void *";
			break;
		case 2:
			p = "size_t";
			break;
		case 3:
			p = "off_t";
			break;
		default:
			break;
		};
		break;
	/* pwrite */
	case 476:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const void *";
			break;
		case 2:
			p = "size_t";
			break;
		case 3:
			p = "off_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_mmap */
	case 477:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "int";
			break;
		case 4:
			p = "int";
			break;
		case 5:
			p = "off_t";
			break;
		default:
			break;
		};
		break;
	/* lseek */
	case 478:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "off_t";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* truncate */
	case 479:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "off_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_ftruncate */
	case 480:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "off_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_shm_open */
	case 482:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* shm_unlink */
	case 483:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* cpuset */
	case 484:
		switch (ndx) {
		case 0:
			p = "userland cpusetid_t *";
			break;
		default:
			break;
		};
		break;
	/* cpuset_setid */
	case 485:
		switch (ndx) {
		case 0:
			p = "cpuwhich_t";
			break;
		case 1:
			p = "id_t";
			break;
		case 2:
			p = "cpusetid_t";
			break;
		default:
			break;
		};
		break;
	/* cpuset_getid */
	case 486:
		switch (ndx) {
		case 0:
			p = "cpulevel_t";
			break;
		case 1:
			p = "cpuwhich_t";
			break;
		case 2:
			p = "id_t";
			break;
		case 3:
			p = "userland cpusetid_t *";
			break;
		default:
			break;
		};
		break;
	/* cpuset_getaffinity */
	case 487:
		switch (ndx) {
		case 0:
			p = "cpulevel_t";
			break;
		case 1:
			p = "cpuwhich_t";
			break;
		case 2:
			p = "id_t";
			break;
		case 3:
			p = "size_t";
			break;
		case 4:
			p = "userland cpuset_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_cpuset_setaffinity */
	case 488:
		switch (ndx) {
		case 0:
			p = "cpulevel_t";
			break;
		case 1:
			p = "cpuwhich_t";
			break;
		case 2:
			p = "id_t";
			break;
		case 3:
			p = "size_t";
			break;
		case 4:
			p = "userland const cpuset_t *";
			break;
		default:
			break;
		};
		break;
	/* fchmodat */
	case 490:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "mode_t";
			break;
		case 3:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* fchownat */
	case 491:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "uid_t";
			break;
		case 3:
			p = "gid_t";
			break;
		case 4:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* futimesat */
	case 494:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "userland const struct timeval *";
			break;
		default:
			break;
		};
		break;
	/* linkat */
	case 495:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "userland const char *";
			break;
		case 4:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* mkdirat */
	case 496:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* openat */
	case 499:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "mode_t";
			break;
		default:
			break;
		};
		break;
	/* renameat */
	case 501:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* symlinkat */
	case 502:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* unlinkat */
	case 503:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* pselect */
	case 522:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland fd_set *";
			break;
		case 2:
			p = "userland fd_set *";
			break;
		case 3:
			p = "userland fd_set *";
			break;
		case 4:
			p = "userland const struct timespec *";
			break;
		case 5:
			p = "userland const sigset_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_regmgr_call */
	case 532:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland int *";
			break;
		case 3:
			p = "userland void *";
			break;
		case 4:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_create */
	case 538:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "uint32_t";
			break;
		case 2:
			p = "uint64_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_delete */
	case 539:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_open */
	case 540:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_close */
	case 541:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_wait */
	case 542:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "uint64_t";
			break;
		case 2:
			p = "uint32_t";
			break;
		case 3:
			p = "userland uint64_t *";
			break;
		case 4:
			p = "userland uint32_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_trywait */
	case 543:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "uint64_t";
			break;
		case 2:
			p = "uint32_t";
			break;
		case 3:
			p = "userland uint64_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_set */
	case 544:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "uint64_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_clear */
	case 545:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "uint64_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_evf_cancel */
	case 546:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "uint64_t";
			break;
		case 2:
			p = "userland int *";
			break;
		default:
			break;
		};
		break;
	/* orbis_batch_map */
	case 548:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland void *";
			break;
		case 3:
			p = "int";
			break;
		case 4:
			p = "userland int *";
			break;
		default:
			break;
		};
		break;
	/* orbis_osem_create */
	case 549:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "uint32_t";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_osem_delete */
	case 550:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_osem_open */
	case 551:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* orbis_osem_close */
	case 552:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_osem_wait */
	case 553:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland uint32_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_osem_trywait */
	case 554:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_osem_post */
	case 555:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_osem_cancel */
	case 556:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland int *";
			break;
		default:
			break;
		};
		break;
	/* orbis_namedobj_create */
	case 557:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "uintptr_t";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_namedobj_delete */
	case 558:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_suspend_process */
	case 561:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_resume_process */
	case 562:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_budget_create */
	case 568:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland const void *";
			break;
		case 3:
			p = "int";
			break;
		case 4:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* orbis_budget_delete */
	case 569:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_budget_get */
	case 570:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland void *";
			break;
		case 2:
			p = "userland int *";
			break;
		default:
			break;
		};
		break;
	/* orbis_budget_set */
	case 571:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_virtual_query */
	case 572:
		switch (ndx) {
		case 0:
			p = "userland const void *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland void *";
			break;
		case 3:
			p = "size_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_is_in_sandbox */
	case 585:
		break;
	/* orbis_dmem_container */
	case 586:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_get_authinfo */
	case 587:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* orbis_mname */
	case 588:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* dynlib_dlsym */
	case 591:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const char *";
			break;
		case 2:
			p = "userland void **";
			break;
		default:
			break;
		};
		break;
	/* dynlib_get_list */
	case 592:
		switch (ndx) {
		case 0:
			p = "userland int *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "userland size_t *";
			break;
		default:
			break;
		};
		break;
	/* dynlib_get_info */
	case 593:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* dynlib_load_prx */
	case 594:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland int *";
			break;
		case 3:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* dynlib_unload_prx */
	case 595:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* dynlib_do_copy_relocations */
	case 596:
		break;
	/* dynlib_get_proc_param */
	case 598:
		switch (ndx) {
		case 0:
			p = "userland void **";
			break;
		case 1:
			p = "userland size_t *";
			break;
		default:
			break;
		};
		break;
	/* dynlib_process_needed_and_relocate */
	case 599:
		break;
	/* orbis_sandbox_path */
	case 600:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		default:
			break;
		};
		break;
	/* orbis_mdbg_service */
	case 601:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland const void *";
			break;
		case 2:
			p = "userland const void *";
			break;
		default:
			break;
		};
		break;
	/* orbis_randomized_path */
	case 602:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland char *";
			break;
		case 2:
			p = "userland size_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_rdup */
	case 603:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_workaround8849 */
	case 605:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_get_self_auth_info */
	case 607:
		switch (ndx) {
		case 0:
			p = "userland const char *";
			break;
		case 1:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* dynlib_get_info_ex */
	case 608:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* orbis_budget_getid */
	case 609:
		break;
	/* orbis_budget_get_ptype */
	case 610:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_get_proc_type_info */
	case 612:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* orbis_prepare_to_suspend_process */
	case 614:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_get_resident_fmem_count */
	case 615:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland uint64_t *";
			break;
		case 2:
			p = "userland uint64_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_thr_get_name */
	case 616:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland char *";
			break;
		default:
			break;
		};
		break;
	/* orbis_ipmimgr_call */
	case 622:
		switch (ndx) {
		case 0:
			p = "uint32_t";
			break;
		case 1:
			p = "uint32_t";
			break;
		case 2:
			p = "userland int32_t *";
			break;
		case 3:
			p = "userland const void *";
			break;
		case 4:
			p = "size_t";
			break;
		case 5:
			p = "uint64_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_mmap_dmem */
	case 628:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "int";
			break;
		case 4:
			p = "int";
			break;
		case 5:
			p = "off_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_thr_suspend_ucontext */
	case 632:
		switch (ndx) {
		case 0:
			p = "long";
			break;
		default:
			break;
		};
		break;
	/* orbis_thr_resume_ucontext */
	case 633:
		switch (ndx) {
		case 0:
			p = "long";
			break;
		default:
			break;
		};
		break;
	/* orbis_thr_get_ucontext */
	case 634:
		switch (ndx) {
		case 0:
			p = "long";
			break;
		case 1:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* orbis_set_timezone_info */
	case 636:
		switch (ndx) {
		case 0:
			p = "userland const void *";
			break;
		case 1:
			p = "uint32_t";
			break;
		default:
			break;
		};
		break;
	/* orbis_utc_to_localtime */
	case 638:
		switch (ndx) {
		case 0:
			p = "int64_t";
			break;
		case 1:
			p = "userland int64_t *";
			break;
		case 2:
			p = "userland void *";
			break;
		case 3:
			p = "userland int32_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_localtime_to_utc */
	case 639:
		switch (ndx) {
		case 0:
			p = "int64_t";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland int64_t *";
			break;
		case 3:
			p = "userland void *";
			break;
		case 4:
			p = "userland int32_t *";
			break;
		default:
			break;
		};
		break;
	/* orbis_enable_dmem_aliasing */
	case 643:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_app_state_change */
	case 648:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* dynlib_get_obj_member */
	case 649:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "int";
			break;
		case 2:
			p = "userland void **";
			break;
		default:
			break;
		};
		break;
	/* orbis_budget_get_ptype_of_budget */
	case 650:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_prepare_to_resume_process */
	case 651:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_blockpool_open */
	case 653:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_blockpool_map */
	case 654:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "int";
			break;
		case 3:
			p = "int";
			break;
		case 4:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* orbis_blockpool_unmap */
	case 655:
		switch (ndx) {
		case 0:
			p = "userland void *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "int";
			break;
		default:
			break;
		};
		break;
	/* dynlib_get_list2 */
	case 659:
		switch (ndx) {
		case 0:
			p = "userland int *";
			break;
		case 1:
			p = "size_t";
			break;
		case 2:
			p = "userland size_t *";
			break;
		default:
			break;
		};
		break;
	/* dynlib_get_info2 */
	case 660:
		switch (ndx) {
		case 0:
			p = "int";
			break;
		case 1:
			p = "userland void *";
			break;
		default:
			break;
		};
		break;
	/* orbis_reserve_2mb_page */
	case 675:
		switch (ndx) {
		case 0:
			p = "uint64_t";
			break;
		case 1:
			p = "int";
			break;
		default:
			break;
		};
		break;
	default:
		break;
	};
	if (p != NULL)
		strlcpy(desc, p, descsz);
}
static void
systrace_return_setargdesc(int sysnum, int ndx, char *desc, size_t descsz)
{
	const char *p = NULL;
	switch (sysnum) {
	/* _exit */
	case 1:
		if (ndx == 0 || ndx == 1)
			p = "void";
		break;
	/* orbis_fork */
	case 2:
	/* read */
	case 3:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* write */
	case 4:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* open */
	case 5:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* close */
	case 6:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* wait4 */
	case 7:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* link */
	case 9:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* unlink */
	case 10:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* chdir */
	case 12:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* fchdir */
	case 13:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* chmod */
	case 15:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* chown */
	case 16:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getpid */
	case 20:
	/* orbis_unmount */
	case 22:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* setuid */
	case 23:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getuid */
	case 24:
	/* geteuid */
	case 25:
	/* recvmsg */
	case 27:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* sendmsg */
	case 28:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* recvfrom */
	case 29:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* accept */
	case 30:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getpeername */
	case 31:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getsockname */
	case 32:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* access */
	case 33:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* chflags */
	case 34:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* fchflags */
	case 35:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sync */
	case 36:
	/* kill */
	case 37:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getppid */
	case 39:
	/* dup */
	case 41:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getegid */
	case 43:
	/* getgid */
	case 47:
	/* getlogin */
	case 49:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sigaltstack */
	case 53:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_ioctl */
	case 54:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_reboot */
	case 55:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* symlink */
	case 57:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* readlink */
	case 58:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* execve */
	case 59:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* umask */
	case 60:
		if (ndx == 0 || ndx == 1)
			p = "mode_t";
		break;
	/* orbis_chroot */
	case 61:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_vfork */
	case 66:
	/* orbis_munmap */
	case 73:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_mprotect */
	case 74:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* madvise */
	case 75:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_mincore */
	case 78:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getitimer */
	case 86:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getdtablesize */
	case 89:
	/* dup2 */
	case 90:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* fcntl */
	case 92:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* select */
	case 93:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* fsync */
	case 95:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* setpriority */
	case 96:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* socket */
	case 97:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* connect */
	case 98:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_netcontrol */
	case 99:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getpriority */
	case 100:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* bind */
	case 104:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_setsockopt */
	case 105:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* listen */
	case 106:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_socketex */
	case 113:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_socketclose */
	case 114:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* gettimeofday */
	case 116:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getrusage */
	case 117:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_getsockopt */
	case 118:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* readv */
	case 120:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* writev */
	case 121:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* fchown */
	case 123:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* fchmod */
	case 124:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_netgetiflist */
	case 125:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* setreuid */
	case 126:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* setregid */
	case 127:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* rename */
	case 128:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* flock */
	case 131:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sendto */
	case 133:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* shutdown */
	case 134:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* socketpair */
	case 135:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* mkdir */
	case 136:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* rmdir */
	case 137:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* utimes */
	case 138:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_kqueueex */
	case 141:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* setsid */
	case 147:
	/* orbis_sysarch */
	case 165:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* setegid */
	case 182:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* seteuid */
	case 183:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* pathconf */
	case 191:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* fpathconf */
	case 192:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* getrlimit */
	case 194:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* setrlimit */
	case 195:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_sysctl */
	case 202:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* mlock */
	case 203:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* munlock */
	case 204:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* futimes */
	case 206:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* poll */
	case 209:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_clock_gettime */
	case 232:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_clock_getres */
	case 234:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* nanosleep */
	case 240:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_rfork */
	case 251:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* issetugid */
	case 253:
	/* lchown */
	case 254:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* lchmod */
	case 274:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* lutimes */
	case 276:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* preadv */
	case 289:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* pwritev */
	case 290:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* getsid */
	case 310:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* mlockall */
	case 324:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* munlockall */
	case 325:
	/* __getcwd */
	case 326:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sched_setparam */
	case 327:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sched_getparam */
	case 328:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sched_setscheduler */
	case 329:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sched_getscheduler */
	case 330:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sched_yield */
	case 331:
	/* orbis_sched_get_priority_max */
	case 332:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_sched_get_priority_min */
	case 333:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sched_rr_get_interval */
	case 334:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sigprocmask */
	case 340:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sigsuspend */
	case 341:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sigpending */
	case 343:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sigtimedwait */
	case 345:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sigwaitinfo */
	case 346:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* kqueue */
	case 362:
	/* orbis_kevent */
	case 363:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_nmount */
	case 378:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_mtypeprotect */
	case 379:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* lchflags */
	case 391:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* uuidgen */
	case 392:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_getfsstat */
	case 395:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_close */
	case 400:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_post */
	case 401:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_wait */
	case 402:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_trywait */
	case 403:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_init */
	case 404:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_open */
	case 405:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_unlink */
	case 406:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_getvalue */
	case 407:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_destroy */
	case 408:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sigaction */
	case 416:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_sigreturn */
	case 417:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* sigwait */
	case 429:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* thr_exit */
	case 431:
		if (ndx == 0 || ndx == 1)
			p = "void";
		break;
	/* thr_self */
	case 432:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_thr_kill */
	case 433:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* ksem_timedwait */
	case 441:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* thr_suspend */
	case 442:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* thr_wake */
	case 443:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_umtx_op */
	case 454:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_thr_new */
	case 455:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* kmq_open */
	case 457:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* kmq_setattr */
	case 458:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* kmq_timedreceive */
	case 459:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* kmq_timedsend */
	case 460:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* kmq_unlink */
	case 462:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_thr_set_name */
	case 464:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_rtprio_thread */
	case 466:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* pread */
	case 475:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* pwrite */
	case 476:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* orbis_mmap */
	case 477:
		if (ndx == 0 || ndx == 1)
			p = "void *";
		break;
	/* lseek */
	case 478:
		if (ndx == 0 || ndx == 1)
			p = "off_t";
		break;
	/* truncate */
	case 479:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_ftruncate */
	case 480:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_shm_open */
	case 482:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* shm_unlink */
	case 483:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* cpuset */
	case 484:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* cpuset_setid */
	case 485:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* cpuset_getid */
	case 486:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* cpuset_getaffinity */
	case 487:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_cpuset_setaffinity */
	case 488:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* fchmodat */
	case 490:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* fchownat */
	case 491:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* futimesat */
	case 494:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* linkat */
	case 495:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* mkdirat */
	case 496:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* openat */
	case 499:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* renameat */
	case 501:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* symlinkat */
	case 502:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* unlinkat */
	case 503:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* pselect */
	case 522:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_regmgr_call */
	case 532:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_create */
	case 538:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_delete */
	case 539:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_open */
	case 540:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_close */
	case 541:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_wait */
	case 542:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_trywait */
	case 543:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_set */
	case 544:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_clear */
	case 545:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_evf_cancel */
	case 546:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_batch_map */
	case 548:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_osem_create */
	case 549:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_osem_delete */
	case 550:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_osem_open */
	case 551:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_osem_close */
	case 552:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_osem_wait */
	case 553:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_osem_trywait */
	case 554:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_osem_post */
	case 555:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_osem_cancel */
	case 556:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_namedobj_create */
	case 557:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_namedobj_delete */
	case 558:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_suspend_process */
	case 561:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_resume_process */
	case 562:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_budget_create */
	case 568:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_budget_delete */
	case 569:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_budget_get */
	case 570:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_budget_set */
	case 571:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_virtual_query */
	case 572:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_is_in_sandbox */
	case 585:
	/* orbis_dmem_container */
	case 586:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_get_authinfo */
	case 587:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_mname */
	case 588:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_dlsym */
	case 591:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_list */
	case 592:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_info */
	case 593:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_load_prx */
	case 594:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_unload_prx */
	case 595:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_do_copy_relocations */
	case 596:
	/* dynlib_get_proc_param */
	case 598:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_process_needed_and_relocate */
	case 599:
	/* orbis_sandbox_path */
	case 600:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_mdbg_service */
	case 601:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_randomized_path */
	case 602:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_rdup */
	case 603:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_workaround8849 */
	case 605:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_get_self_auth_info */
	case 607:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_info_ex */
	case 608:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_budget_getid */
	case 609:
	/* orbis_budget_get_ptype */
	case 610:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_get_proc_type_info */
	case 612:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_prepare_to_suspend_process */
	case 614:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_get_resident_fmem_count */
	case 615:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_thr_get_name */
	case 616:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_ipmimgr_call */
	case 622:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_mmap_dmem */
	case 628:
		if (ndx == 0 || ndx == 1)
			p = "void *";
		break;
	/* orbis_thr_suspend_ucontext */
	case 632:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_thr_resume_ucontext */
	case 633:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_thr_get_ucontext */
	case 634:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_set_timezone_info */
	case 636:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_utc_to_localtime */
	case 638:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_localtime_to_utc */
	case 639:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_enable_dmem_aliasing */
	case 643:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_app_state_change */
	case 648:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_obj_member */
	case 649:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_budget_get_ptype_of_budget */
	case 650:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_prepare_to_resume_process */
	case 651:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_blockpool_open */
	case 653:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_blockpool_map */
	case 654:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_blockpool_unmap */
	case 655:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_list2 */
	case 659:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_info2 */
	case 660:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_reserve_2mb_page */
	case 675:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	default:
		break;
	};
	if (p != NULL)
		strlcpy(desc, p, descsz);
}
