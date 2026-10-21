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
	/* getpid */
	case 20: {
		*n_args = 0;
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
	/* writev */
	case 121: {
		struct writev_args *p = params;
		iarg[a++] = p->fd; /* int */
		uarg[a++] = (intptr_t)p->iovp; /* const struct iovec * */
		uarg[a++] = p->iovcnt; /* u_int */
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
	/* nanosleep */
	case 240: {
		struct nanosleep_args *p = params;
		uarg[a++] = (intptr_t)p->rqtp; /* const struct timespec * */
		uarg[a++] = (intptr_t)p->rmtp; /* struct timespec * */
		*n_args = 2;
		break;
	}
	/* issetugid */
	case 253: {
		*n_args = 0;
		break;
	}
	/* sched_yield */
	case 331: {
		*n_args = 0;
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
	/* sigaction */
	case 416: {
		struct sigaction_args *p = params;
		iarg[a++] = p->sig; /* int */
		uarg[a++] = (intptr_t)p->act; /* const struct sigaction * */
		uarg[a++] = (intptr_t)p->oact; /* struct sigaction * */
		*n_args = 3;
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
	/* thr_new */
	case 455: {
		struct thr_new_args *p = params;
		uarg[a++] = (intptr_t)p->param; /* struct thr_param * */
		iarg[a++] = p->param_size; /* int */
		*n_args = 2;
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
	/* rtprio_thread */
	case 466: {
		struct rtprio_thread_args *p = params;
		iarg[a++] = p->function; /* int */
		iarg[a++] = p->lwpid; /* lwpid_t */
		uarg[a++] = (intptr_t)p->rtp; /* struct rtprio * */
		*n_args = 3;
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
		iarg[a++] = p->selector; /* int */
		uarg[a++] = (intptr_t)p->buf; /* char * */
		uarg[a++] = (intptr_t)p->len; /* size_t * */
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
	/* orbis_budget_get_ptype */
	case 610: {
		struct orbis_budget_get_ptype_args *p = params;
		iarg[a++] = p->pid; /* int */
		*n_args = 1;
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
	/* getpid */
	case 20:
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
	/* issetugid */
	case 253:
		break;
	/* sched_yield */
	case 331:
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
	/* thr_new */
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
	/* rtprio_thread */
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
			p = "int";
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
	/* getpid */
	case 20:
	/* orbis_ioctl */
	case 54:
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
	/* writev */
	case 121:
		if (ndx == 0 || ndx == 1)
			p = "ssize_t";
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
	/* nanosleep */
	case 240:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* issetugid */
	case 253:
	/* sched_yield */
	case 331:
	/* sigprocmask */
	case 340:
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
	/* sigaction */
	case 416:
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
	/* thr_new */
	case 455:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_thr_set_name */
	case 464:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* rtprio_thread */
	case 466:
		if (ndx == 0 || ndx == 1)
			p = "int";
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
	/* cpuset_getaffinity */
	case 487:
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
	/* dynlib_get_info_ex */
	case 608:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_budget_get_ptype */
	case 610:
		if (ndx == 0 || ndx == 1)
			p = "int";
		break;
	/* orbis_ipmimgr_call */
	case 622:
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
