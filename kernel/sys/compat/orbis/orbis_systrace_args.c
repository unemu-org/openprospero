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
	/* write */
	case 4: {
		struct write_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->buf; /* const void * */
		uarg[a++] = p->nbyte; /* size_t */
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
	/* orbis_sysarch */
	case 165: {
		struct orbis_sysarch_args *p = params;
		iarg[a++] = p->op; /* int */
		uarg[a++] = (intptr_t)p->parms; /* char * */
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
	/* orbis_mdbg_service */
	case 601: {
		struct orbis_mdbg_service_args *p = params;
		iarg[a++] = p->op; /* int */
		uarg[a++] = (intptr_t)p->arg1; /* const void * */
		uarg[a++] = (intptr_t)p->arg2; /* const void * */
		*n_args = 3;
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
	/* dynlib_get_obj_member */
	case 649: {
		struct dynlib_get_obj_member_args *p = params;
		iarg[a++] = p->handle; /* int */
		iarg[a++] = p->index; /* int */
		uarg[a++] = (intptr_t)p->out; /* void ** */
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
	/* write */
	case 4:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
		break;
	/* close */
	case 6:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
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
	/* orbis_sysarch */
	case 165:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_sysctl */
	case 202:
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
	/* kqueue */
	case 362:
	/* orbis_kevent */
	case 363:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_mmap */
	case 477:
		if (ndx == 0 || ndx == 1)
			p = "void *";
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
	/* orbis_mdbg_service */
	case 601:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_info_ex */
	case 608:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_obj_member */
	case 649:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* dynlib_get_list2 */
	case 659:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	default:
		break;
	};
	if (p != NULL)
		strlcpy(desc, p, descsz);
}
