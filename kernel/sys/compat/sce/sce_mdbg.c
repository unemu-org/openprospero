/*-
 * SPDX-License-Identifier: BSD-2-Clause
 *
 * Syscall 601, mdbg_service: Sony's debug multiplexer (chapter 06).
 *
 * Measured (orbdata measured/libkernel.json): the export mdbg_service
 * (NID LYbbZxXNAns, libkernel 11.00 at 0x1dd0) is one `syscall` with
 * rax = 601 and nothing moved; sceKernelDebugOutText (9JYNqN6jAKI, 0x22d80)
 * calls it with rdi = 7. Settled on the console (ps4-abi-console-run,
 * docs/console-experiments.md, 2026-09-26): with op 7 the text is in rsi;
 * rdx (channel) decides nothing visible.
 *
 * Op 7 prints text. OpenProspero-private OPLT routes the owned resolver
 * through stock signal delivery; see sce_dynlib_bind.c and the 601 contract.
 * The text goes to the kernel message buffer and
 * the console as one line per call, "[pid comm] " + text, the text byte for
 * byte (the console's klog lines carry no prefix; the VM capture cuts it at
 * the payload's own "<118>", tests/orbis/klog.py). Any other op is reported
 * like an unknown syscall and fails with ENOSYS (assumption: what the
 * console returns for those ops is not measured).
 */

#include <sys/param.h>
#include <sys/systm.h>
#include <sys/kernel.h>
#include <sys/lock.h>
#include <sys/malloc.h>
#include <sys/mutex.h>
#include <sys/proc.h>
#include <sys/sdt.h>
#include <sys/stdarg.h>
#include <sys/syslog.h>

#include <compat/sce/sce.h>
#include <compat/sce/sce_dynlib.h>

SDT_PROVIDER_DEFINE(sce);
/* sce:::mdbg-out-text(pid, text) */
SDT_PROBE_DEFINE2(sce, , , mdbg__out__text, "pid_t", "char *");

int	sce_mdbg_service(struct thread *td, int op, const void *arg1,
	    const void *arg2);

bool
sce_unsupported(struct thread *td, const char *what, const char *fmt, ...)
{
	static struct timeval last;
	static int curpps;
	char buf[128];
	va_list ap;

	if (!ppsratecheck(&last, &curpps, 10))
		return (false);
	va_start(ap, fmt);
	vsnprintf(buf, sizeof(buf), fmt, ap);
	va_end(ap);
	log(LOG_WARNING, "sce: pid %d (%s): unsupported %s: %s\n",
	    td->td_proc->p_pid, td->td_proc->p_comm, what, buf);
	return (true);
}

/* A failed rdup (603) leaves the caller without a descriptor it relies on,
 * often on a spawn path with no other diagnostics. Rate limited; the
 * caller's original parent is there for comparison with the requested pid. */
void
sce_rdup_log_failure(struct thread *td, int pid, int fd, int error)
{
	static struct timeval last;
	static int curpps;

	if (ppsratecheck(&last, &curpps, 10))
		log(LOG_WARNING, "sce: pid %d (%s): rdup pid %d fd %d: errno %d "
		    "(caller original parent %d)\n", td->td_proc->p_pid,
		    td->td_proc->p_comm, pid, fd, error, td->td_proc->p_oppid);
}

int
sce_mdbg_service(struct thread *td, int op, const void *arg1,
    const void *arg2)
{
	char *line;
	size_t len;
	int error;

	if (op == SCE_MDBG_LAZY_MISS)
		return (sce_dynlib_lazy_miss(td, (uintptr_t)arg1, (uintptr_t)arg2));
	if (op != SCE_MDBG_OUT_TEXT) {
		sce_unsupported(td, "mdbg_service", "op %d", op);
		return (ENOSYS);
	}
	line = malloc(SCE_MDBG_LINE_MAX, M_TEMP, M_WAITOK);
	error = copyinstr(arg1, line, SCE_MDBG_LINE_MAX, &len);
	if (error == ENAMETOOLONG) {
		/* Longer than a line: print what fits, like a truncated klog. */
		line[SCE_MDBG_LINE_MAX - 1] = '\0';
		error = 0;
	}
	if (error == 0) {
		len = strlen(line);
		if (len > 0 && line[len - 1] == '\n')
			line[--len] = '\0';
		SDT_PROBE2(sce, , , mdbg__out__text, td->td_proc->p_pid, line);
		printf("[%d %s] %s\n", td->td_proc->p_pid,
		    td->td_proc->p_comm, line);
		td->td_retval[0] = 0;
	}
	free(line, M_TEMP);
	return (error);
}
