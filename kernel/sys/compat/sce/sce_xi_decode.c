/*-
 * SPDX-License-Identifier: BSD-2-Clause
 * XI v5 gate and native policy (runtime/orbis-xlate/XI.md sections 3 and 6).
 */
#include <sys/param.h>
#include <sys/types.h>
#include <sys/fcntl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <compat/sce/sce_xi.h>
#include <compat/sce/sce_xi_decode.h>

struct sce_xi_decoded
sce_xi_decode(uint64_t rax, bool registered, bool has_ctx, u_int size)
{
	struct sce_xi_decoded d = { .code = (uint32_t)rax };

	switch (rax >> XI_TAG_SHIFT) {
	case XI_TAG_GUEST:
		d.class = SCE_XI_REFUSED;
		d.error = EPROTO;
		if (!registered) {
			d.reason = XI_REFUSE_UNREGISTERED;
			break;
		}
		if (!has_ctx) {
			d.reason = XI_REFUSE_NO_CTX;
			break;
		}
		d.error = ENOSYS;
		switch (d.code) {
		case 0: case 198:
			d.reason = XI_REFUSE_INDIRECT;
			return (d);
		case 2: case 66: case 251:
			d.reason = XI_REFUSE_ESCAPE;
			return (d);
		}
		d.error = 0;
		d.class = d.code < size ? SCE_XI_GUEST : SCE_XI_NOSYS;
		break;
	case XI_TAG_CTL:
		d.class = SCE_XI_CTL;
		switch (d.code) {
		case XI_CTL_REGISTER_PROCESS: case XI_CTL_REPORT:
		case XI_CTL_THR_PREPARE: case XI_CTL_HOST_SIGRETURN:
			break;
		case XI_CTL_RAISE_TRAP: case XI_CTL_SIG_DELIVER: case XI_CTL_QUERY_FETCH:
		case XI_CTL_CHECKPOINT: case XI_CTL_DYNLIB_RECORD:
			if (!has_ctx) {
				d.class = SCE_XI_REFUSED;
				d.error = EPROTO;
				d.reason = XI_REFUSE_NO_CTX;
			}
			break;
		/* Packet A reserves narg3 but does not grant lifecycle authority. */
		case XI_CTL_LIFECYCLE_BEGIN:
		case XI_CTL_LIFECYCLE_QUIESCE:
		case XI_CTL_LIFECYCLE_ARM:
		case XI_CTL_LIFECYCLE_FINISH:
		case XI_CTL_LIFECYCLE_ABORT:
		default:
			d.class = SCE_XI_REFUSED;
			d.error = EINVAL;
			d.reason = XI_REFUSE_CTL;
			break;
		}
		break;
	case XI_TAG_NATIVE:
		d.class = d.code == SYS_syscall || d.code == SYS___syscall ?
		    SCE_XI_NATIVE_INDIRECT : SCE_XI_NATIVE;
		break;
	default:
		d.class = SCE_XI_REFUSED;
		d.error = ENOSYS;
		d.reason = XI_REFUSE_TAG;
		break;
	}
	return (d);
}

bool
sce_xi_va_conflict(uint64_t start, uint64_t end)
{
#if defined(__aarch64__) && defined(__FreeBSD__) && !defined(SCE_HOST_AMD64)
	if (start != end && end > XI_GUEST_MAXUSER)
		return (true);
#endif
	if (end < start)
		return (true);
	return (start != end &&
	    ((start < XI_HOST_HOLE_HI && end > XI_HOST_HOLE_LO) ||
	    (start < XI_HOST_BAND_HI && end > XI_HOST_BAND_LO)));
}

struct sce_xi_native_decoded
sce_xi_native_decode(u_int code, const uint64_t args[6])
{
	struct sce_xi_native_decoded d = { .class = SCE_XI_ALLOW };
	uint64_t end;

	switch (code) {
	case SYS_mmap:
		if ((args[3] & MAP_FIXED) == 0) {
			d.class = SCE_XI_PLACE;
			d.start = args[0] >= XI_HOST_BAND_LO &&
			    args[0] < XI_HOST_BAND_HI ? args[0] : XI_HOST_BAND_LO;
			return (d);
		}
		/* FALLTHROUGH */
	case SYS_munmap: case SYS_mprotect: case SYS_madvise:
	case SYS_minherit: case SYS_msync: case SYS_mlock: case SYS_munlock:
		d.class = SCE_XI_CHECK_VA;
		d.start = trunc_page(args[0]);
		/* READ: FreeBSD vm_map.c:3829 expands zero to the containing entry.
		 * Refuse it even inside the band: that entry may extend outside. */
		if (args[1] == 0 && code != SYS_msync) {
			d.end = d.start;
			return (d);
		}
		end = args[0] + args[1];
		d.end = round_page(end);
		if (args[1] != 0 && end >= args[0] && d.end >= end &&
		    ((d.start >= XI_HOST_HOLE_LO && d.end <= XI_HOST_HOLE_HI) ||
		    (d.start >= XI_HOST_BAND_LO && d.end <= XI_HOST_BAND_HI)))
			return (d);
		/* FALLTHROUGH */
	case SYS_break: case SYS_shmat: case SYS_mlockall:
	case 197: /* READ: FreeBSD syscalls.master:1186, freebsd6_mmap ABI. */
		d.reason = XI_REFUSE_NATIVE_VA;
		d.error = ENOMEM;
		break;
	case SYS_fcntl:
		switch ((int)args[1]) {
		case F_DUPFD: case F_DUP2FD: case F_DUPFD_CLOEXEC:
		case F_DUP2FD_CLOEXEC: case F_DUPFD_CLOFORK:
			break;
		default:
			if ((args[1] & 0xffff) != F_DUP3FD)
				return (d);
			break;
		}
		/* FALLTHROUGH */
	case SYS_open: case SYS_openat: case SYS_socket: case SYS_socketpair:
	case SYS_pipe2: case SYS_kqueue: case SYS_kqueuex: case SYS_dup:
	case SYS_dup2: case SYS_accept: case SYS_accept4: case SYS_shm_open2:
	case SYS_fhopen: case SYS_posix_openpt: case SYS___specialfd:
	case SYS_timerfd_create: case SYS_kmq_open: case SYS_pdopenpid:
	case SYS_pddupfd: case SYS_sctp_peeloff: case SYS_jail_get:
	case SYS_jail_set: case SYS_close: case SYS_close_range:
	case SYS_freebsd10_pipe: case SYS_freebsd12_shm_open:
	case SYS_freebsd12_closefrom:
	/* READ: FreeBSD uipc_usrreq.c:3548 (SCM_RIGHTS), uipc_sem.c:484 (fd). */
	case SYS_recvmsg: case SYS_ksem_init: case SYS_ksem_open:
	case SYS_ksem_close: case SYS_ksem_destroy:
		d.reason = XI_REFUSE_NATIVE_FD;
		d.error = EPERM;
		break;
	case SYS_fork: case SYS_vfork: case SYS_rfork: case SYS_pdfork:
	case SYS_pdrfork: case SYS_execve: case SYS_fexecve:
	case SYS_thr_create:
		d.reason = XI_REFUSE_NATIVE_PROC;
		d.error = ENOSYS;
		break;
	case SYS_sigaction: case SYS_sigprocmask: case SYS_sigaltstack:
	case SYS_sigfastblock: case SYS_sigreturn:
	case 342: case 344: /* READ: FreeBSD 15 freebsd4 sigaction/sigreturn. */
	case SYS_setcontext: case SYS_swapcontext:
		d.class = SCE_XI_SIGNAL;
		return (d);
	default:
		return (d);
	}
	d.class = SCE_XI_NATIVE_REFUSED;
	return (d);
}
